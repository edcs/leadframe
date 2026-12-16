// Ported from KiCad: none (a timing test for Leadframe's find)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `find` over the whole of VCU118 must answer in under 100 ms in a release build; hit tests
//! are timed alongside.

use std::time::{Duration, Instant};

use lf_board::PcbLayerId;
use lf_board::net_settings::NetSettings;
use lf_inspect::frame::{BoxMm, Frame};
use lf_inspect::{Area, HitOptions, Inspector, Query};

const CEILING: Duration = Duration::from_millis(100);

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

    // Hit tests at the first thousand footprints' positions, every layer shown.
    let q = Query {
        kinds: Some(vec!["footprint".into()]),
        limit: Some(1000),
        ..Query::default()
    };
    let footprints = inspector
        .find(&board, &q, &frame)
        .expect("the query is valid");
    let opts = HitOptions {
        visible: (0..PcbLayerId::COUNT).map(PcbLayerId).collect(),
        active_layer: PcbLayerId::F_CU,
        tolerance_iu: 50_000,
    };
    let (mut slowest, mut total, mut hits) = (Duration::ZERO, Duration::ZERO, 0);
    for fp in &footprints.items {
        let at = frame
            .from_frame(fp.position_mm.expect("a footprint has a position"))
            .expect("the position is on the board");
        let start = Instant::now();
        hits += inspector.hit_test(&board, at, &opts).len();
        let elapsed = start.elapsed();
        slowest = slowest.max(elapsed);
        total += elapsed;
    }
    println!(
        "hit_test at {} footprints: {:.3} ms on average, {:.3} ms at most, {hits} hits",
        footprints.items.len(),
        total.as_secs_f64() * 1000.0 / footprints.items.len().max(1) as f64,
        slowest.as_secs_f64() * 1000.0
    );
}
