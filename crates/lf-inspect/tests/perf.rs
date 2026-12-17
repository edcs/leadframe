// Ported from KiCad: none (a timing test for Leadframe's find)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! In a release build, `find` over the whole of VCU118 must answer in under 100 ms, a hit
//! test of every kind in under 2 ms, on VCU118's dense footprints and over vme-wren's zone
//! fills, and what a click selects (`selection_candidates`) in under 2 ms, at the pads of
//! VCU118's and jetson-agx-thor's largest footprints.

use std::time::{Duration, Instant};

use lf_board::net_settings::NetSettings;
use lf_board::{Board, BoardChild, BoardItem, PcbLayerId};
use lf_inspect::frame::{BoxMm, Frame};
use lf_inspect::{Area, HitOptions, Inspector, Query, SelectOptions};

const CEILING: Duration = Duration::from_millis(100);
const HIT_CEILING: Duration = Duration::from_millis(2);

fn read(path: &str) -> Board {
    let path = format!("{}/../../vendor/kicad/{path}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).expect("the board is in vendor/kicad");
    lf_pcb_io::read_board(&text).expect("the board reads")
}

/// Hit tests every kind at each point with every layer shown, and checks the slowest.
fn time_hits(name: &str, board: &Board, inspector: &Inspector, points: &[lf_geom::Vector2I]) {
    let opts = HitOptions {
        visible: (0..PcbLayerId::COUNT).map(PcbLayerId).collect(),
        active_layer: PcbLayerId::F_CU,
        tolerance_iu: 50_000,
    };
    let (mut slowest, mut total, mut hits, mut zones) = (Duration::ZERO, Duration::ZERO, 0, 0);
    for at in points {
        let start = Instant::now();
        let found = inspector.hit_test(board, *at, &opts);
        let elapsed = start.elapsed();
        hits += found.len();
        zones += found
            .iter()
            .filter(|id| matches!(board.item(id), Some(lf_board::BoardItem::Zone(_))))
            .count();
        slowest = slowest.max(elapsed);
        total += elapsed;
    }
    println!(
        "hit_test, {name}, {} points: {:.3} ms on average, {:.3} ms at most, {hits} hits, {zones} of them zones",
        points.len(),
        total.as_secs_f64() * 1000.0 / points.len().max(1) as f64,
        slowest.as_secs_f64() * 1000.0
    );
    assert!(
        cfg!(debug_assertions) || slowest < HIT_CEILING,
        "hit_test, {name}, took {slowest:?} at worst"
    );
}

/// A grid of `n` by `n` points over the boxes of every item `find` reports.
fn grid_over(board: &Board, inspector: &Inspector, n: usize) -> Vec<lf_geom::Vector2I> {
    let frame = Frame::default().resolve(board);
    let q = Query {
        limit: Some(10_000),
        ..Query::default()
    };
    let found = inspector
        .find(board, &q, &frame)
        .expect("the query is valid");
    let mut b = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
    for item in found.items.iter().filter_map(|i| i.bbox_mm) {
        b = [
            b[0].min(item.x_min),
            b[1].min(item.y_min),
            b[2].max(item.x_max),
            b[3].max(item.y_max),
        ];
    }
    let mut points = Vec::new();
    for i in 0..n {
        for j in 0..n {
            let x = b[0] + (b[2] - b[0]) * (i as f64 + 0.5) / n as f64;
            let y = b[1] + (b[3] - b[1]) * (j as f64 + 0.5) / n as f64;
            points.push(lf_geom::Vector2I::new(
                lf_geom::mm_to_iu(x),
                lf_geom::mm_to_iu(y),
            ));
        }
    }
    points
}

#[test]
#[ignore = "a timing run on a 46 MB board; run in release with --ignored"]
fn find_vcu118_under_100ms() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb"
    );
    let text = std::fs::read_to_string(path).expect("VCU118 is in vendor/kicad");
    let board = lf_pcb_io::read_board(&text).expect("VCU118 reads");
    let start = Instant::now();
    let inspector = Inspector::new(&board, NetSettings::default());
    println!(
        "Inspector::new on VCU118: {:.3} s",
        start.elapsed().as_secs_f64()
    );
    let frame = Frame::default().resolve(&board);

    let whole_board = Area::Rect(BoxMm {
        x_min: -1000.0,
        y_min: -1000.0,
        x_max: 1000.0,
        y_max: 1000.0,
    });
    let queries = [
        ("no filter", Query::default()),
        (
            "no filter, the largest limit",
            Query {
                limit: Some(10_000),
                ..Query::default()
            },
        ),
        (
            "the whole board as an area, the largest limit",
            Query {
                area: Some(whole_board),
                limit: Some(10_000),
                ..Query::default()
            },
        ),
        (
            "text that nothing has",
            Query {
                text: Some("no such text anywhere".into()),
                ..Query::default()
            },
        ),
        (
            "a net that nothing is on",
            Query {
                nets: Some(vec!["no such net".into()]),
                ..Query::default()
            },
        ),
    ];
    for (name, q) in &queries {
        let start = Instant::now();
        let found = inspector
            .find(&board, q, &frame)
            .expect("the query is valid");
        let elapsed = start.elapsed();
        println!(
            "find, {name}: {:.3} ms, {} items",
            elapsed.as_secs_f64() * 1000.0,
            found.items.len()
        );
        assert!(
            cfg!(debug_assertions) || elapsed < CEILING,
            "find, {name}, took {elapsed:?}"
        );
    }
}

#[test]
#[ignore = "a timing run on large boards; run in release with --ignored"]
fn hit_test_under_2ms() {
    let board = read(
        "qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb",
    );
    let inspector = Inspector::new(&board, NetSettings::default());
    let frame = Frame::default().resolve(&board);
    // The thousand first footprints' positions: VCU118's densest places.
    let q = Query {
        kinds: Some(vec!["footprint".into()]),
        limit: Some(1000),
        ..Query::default()
    };
    let at_footprints: Vec<_> = inspector
        .find(&board, &q, &frame)
        .expect("the query is valid")
        .items
        .iter()
        .map(|fp| {
            frame
                .from_frame(fp.position_mm.expect("a footprint has a position"))
                .expect("the position is on the board")
        })
        .collect();
    time_hits("VCU118 footprints", &board, &inspector, &at_footprints);
    time_hits(
        "VCU118 grid",
        &board,
        &inspector,
        &grid_over(&board, &inspector, 40),
    );

    // vme-wren is mostly copper pours: a grid over it lands in zone fills.
    let board = read("demos/vme-wren/vme-wren.kicad_pcb");
    let inspector = Inspector::new(&board, NetSettings::default());
    time_hits(
        "vme-wren grid",
        &board,
        &inspector,
        &grid_over(&board, &inspector, 40),
    );
}

/// The pad centres of the board's `n` footprints with the most pads, at most `per` from each,
/// and each footprint's anchor.
fn pads_of_largest(board: &Board, n: usize, per: usize) -> Vec<lf_geom::Vector2I> {
    let mut fps: Vec<_> = board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) => match board.item(id) {
                Some(BoardItem::Footprint(fp)) => Some(fp),
                _ => None,
            },
            BoardChild::Raw(_) => None,
        })
        .collect();
    fps.sort_by_key(|fp| std::cmp::Reverse(fp.pads.len()));
    let mut points = Vec::new();
    for fp in fps.iter().take(n) {
        points.push(fp.position());
        let step = (fp.pads.len() / per).max(1);
        for pad in fp.pads.iter().step_by(step).take(per) {
            if let Some(BoardItem::Pad(p)) = board.item(pad) {
                points.push(p.position(Some(&fp.transform)));
            }
        }
    }
    points
}

/// Times `selection_candidates` at each point, as a viewer at 0.02 mm a pixel asks, and checks
/// the slowest.
fn time_selection(name: &str, board: &Board, inspector: &Inspector, points: &[lf_geom::Vector2I]) {
    let px = 20_000.0;
    let opts = SelectOptions {
        hit: HitOptions {
            visible: (0..PcbLayerId::COUNT).map(PcbLayerId).collect(),
            active_layer: PcbLayerId::F_CU,
            tolerance_iu: 100_000,
        },
        one_pixel_iu: px,
        viewport: Some((1600.0 * px, 1000.0 * px)),
        high_contrast: false,
    };
    let (mut slowest, mut total, mut menus, mut longest) = (Duration::ZERO, Duration::ZERO, 0, 0);
    for at in points {
        let start = Instant::now();
        let found = inspector.selection_candidates(board, *at, &opts);
        let elapsed = start.elapsed();
        if found.items.len() > 1 {
            menus += 1;
            longest = longest.max(found.items.len());
        }
        slowest = slowest.max(elapsed);
        total += elapsed;
    }
    println!(
        "selection_candidates, {name}, {} points: {:.3} ms on average, {:.3} ms at most, {menus} would ask (at most {longest} entries)",
        points.len(),
        total.as_secs_f64() * 1000.0 / points.len().max(1) as f64,
        slowest.as_secs_f64() * 1000.0
    );
    assert!(
        cfg!(debug_assertions) || slowest < HIT_CEILING,
        "selection_candidates, {name}, took {slowest:?} at worst"
    );
}

#[test]
#[ignore = "a timing run on large boards; run in release with --ignored"]
fn selection_candidates_under_2ms() {
    for path in [
        "qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb",
        "demos/jetson-agx-thor-baseboard/jetson-agx-thor-baseboard.kicad_pcb",
    ] {
        let board = read(path);
        let inspector = Inspector::new(&board, NetSettings::default());
        let name = path.rsplit('/').next().unwrap_or(path);
        time_selection(
            &format!("{name} pads"),
            &board,
            &inspector,
            &pads_of_largest(&board, 8, 60),
        );
        time_selection(
            &format!("{name} grid"),
            &board,
            &inspector,
            &grid_over(&board, &inspector, 30),
        );
    }
}
