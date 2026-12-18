// Ported from KiCad: none (a timing test for Leadframe's connectivity)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! In a release build, the contacts of VCU118 and of vme-wren must be found, and their nets
//! spread, well within the time a board takes to load, and be the same for any number of
//! threads. Large fills with many teeth must not take long either, moving a small part must be
//! followed quickly, and taking away or putting back the largest part must not look through the
//! whole board for each pad. The lines that follow a drag of the largest part must keep up with
//! the pointer.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::time::{Duration, Instant};

use std::collections::HashMap;

use lf_board::{Board, BoardChild, BoardItem, ItemId};
use lf_connectivity::{Connectivity, NetChange};
use lf_geom::{Vector2I, maths};

const CEILING: Duration = Duration::from_millis(750);

/// The median time to follow the move of a small part and work out its missing connections.
const COMMIT_CEILING: Duration = Duration::from_millis(50);

/// The median time, on one thread, to follow the largest part of a board taken away or put
/// back. It guards against looking through the whole board for each pad again. Most of the time
/// goes on the missing connections of every net the part touches, which KiCad works out again
/// too.
const WHOLE_PART_CEILING: Duration = Duration::from_millis(250);

/// The 95th percentile, on one thread, of working out the lines of a drag of the largest part
/// for one step: the browser has 4 ms a frame for them, and runs several times slower.
const DRAG_LINES_CEILING: Duration = Duration::from_millis(1);

const BOARDS: [&str; 2] = [
    "qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb",
    "demos/vme-wren/vme-wren.kicad_pcb",
];

/// Run with `cargo test --release -p lf-connectivity --test perf -- --ignored --nocapture`.
#[test]
#[ignore = "reads boards of tens of megabytes; run it in release"]
fn large_boards_build_in_time() {
    for path in BOARDS {
        let board = support::vendor(path);
        let time = |label: &str, build: &dyn Fn() -> Connectivity| {
            let mut runs: Vec<(Duration, Connectivity)> = (0..3)
                .map(|_| {
                    let start = Instant::now();
                    let c = build();
                    (start.elapsed(), c)
                })
                .collect();
            runs.sort_by_key(|r| r.0);
            let (best, c) = runs.swap_remove(0);
            println!("{path}, {label}: {:.0} ms", best.as_secs_f64() * 1000.0);
            (best, c)
        };
        let (_, one) = time("one thread", &|| Connectivity::build_on(&board, 1));
        let (elapsed, many) = time("default threads", &|| Connectivity::build(&board));
        let mut contacts = 0;
        for (id, _) in board.items() {
            let touching = one.touching(id);
            assert_eq!(touching, many.touching(id), "{id}");
            assert_eq!(
                one.flashing().copper_layers(&board, id),
                many.flashing().copper_layers(&board, id),
                "{id}"
            );
            contacts += touching.len();
        }
        println!("{path}: {contacts} contacts, counted from both sides");
        assert!(contacts > 10_000, "only {contacts} contacts");
        assert!(
            cfg!(debug_assertions) || elapsed < CEILING,
            "{path} took {elapsed:?}"
        );

        // Loading spreads nets, so each run needs a board of its own.
        type Load = fn(&mut Board) -> (Connectivity, Vec<NetChange>);
        let loads: [(&str, Load); 2] = [
            ("one thread", |b| Connectivity::load_on(b, 1)),
            ("default threads", Connectivity::load),
        ];
        for (label, load) in loads {
            let elapsed = (0..3)
                .map(|_| {
                    let mut board = board.clone();
                    let start = Instant::now();
                    let loaded = load(&mut board);
                    let elapsed = start.elapsed();
                    drop(loaded);
                    elapsed
                })
                .min()
                .unwrap();
            println!(
                "{path}, load, {label}: {:.0} ms",
                elapsed.as_secs_f64() * 1000.0
            );
            assert!(
                cfg!(debug_assertions) || elapsed < CEILING,
                "{path} took {elapsed:?} to load"
            );
        }
    }
}

/// Two combs of one net with their teeth between each other's, which don't touch, so every
/// point of each is looked for in the other.
///
/// Run with `cargo test --release -p lf-connectivity --test perf -- --ignored --nocapture`.
#[test]
#[ignore = "tests fills of a hundred thousand points; run it in release"]
fn interleaved_combs_build_in_time() {
    // Millimetres, round the origin: each comb has `TEETH` teeth of four points.
    const TEETH: usize = 25_000;
    const PITCH: f64 = 0.04;
    let half = TEETH as f64 * PITCH / 2.0;
    let comb = |shift: f64, up: f64| -> Vec<(f64, f64)> {
        let mut points = vec![
            (half + 1.0, -up * (half + 1.0)),
            (-half - 1.0, -up * (half + 1.0)),
        ];
        for tooth in 0..TEETH {
            let x = -half + tooth as f64 * PITCH + shift;
            let (root, tip) = (-up * half, up * (half - 1.0));
            points.extend([(x, root), (x, tip), (x + 0.01, tip), (x + 0.01, root)]);
        }
        points
    };
    let combs = [comb(0.0, 1.0), comb(0.02, -1.0)];
    for (label, degrees) in [
        ("vertical", 0.0_f64),
        ("horizontal", 90.0),
        ("45 degree", 45.0),
    ] {
        let (sin, cos) = maths::sin_cos(degrees.to_radians());
        let turned = |points: &[(f64, f64)]| -> Vec<(f64, f64)> {
            let to_nm = |v: f64| (v * 1e6).round() / 1e6;
            points
                .iter()
                .map(|(x, y)| (to_nm(x * cos - y * sin), to_nm(x * sin + y * cos)))
                .collect()
        };
        let (a, b) = (turned(&combs[0]), turned(&combs[1]));
        let board = support::board(&[
            support::zone(1, "F.Cu", "GND", &[&a], ""),
            support::zone(2, "F.Cu", "GND", &[&b], ""),
        ]);
        let start = Instant::now();
        let c = Connectivity::build_on(&board, 1);
        let elapsed = start.elapsed();
        println!(
            "{label} teeth, {} points each: {:.1} ms",
            a.len(),
            elapsed.as_secs_f64() * 1000.0
        );
        assert!(c.touching(&support::id(1)).is_empty());
        // Bands run along X or Y, so neither helps with long diagonal teeth.
        assert!(
            cfg!(debug_assertions) || degrees == 45.0 || elapsed < CEILING,
            "{label} teeth took {elapsed:?}"
        );
    }
}

/// A part and the nets of its two pads.
type TwoPads = (ItemId, [String; 2]);

/// The parts with two pads that have copper, in the board's order, and how many pads each net
/// has.
fn two_pad_parts(board: &Board) -> (Vec<TwoPads>, HashMap<String, usize>) {
    let mut pads_on: HashMap<String, usize> = HashMap::new();
    let mut parts = Vec::new();
    for child in &board.children {
        let BoardChild::Item(id) = child else {
            continue;
        };
        let Some(BoardItem::Footprint(fp)) = board.item(id) else {
            continue;
        };
        let nets: Vec<String> = fp
            .pads
            .iter()
            .filter_map(|p| board.item(p))
            .filter(|p| matches!(p, BoardItem::Pad(pad) if pad.layer_set().0 & lf_board::LayerSet::all_cu_mask().0 != 0))
            .map(|p| p.net().unwrap_or("").to_string())
            .collect();
        for net in &nets {
            *pads_on.entry(net.clone()).or_default() += 1;
        }
        if let [a, b] = &nets[..] {
            parts.push((*id, [a.clone(), b.clone()]));
        }
    }
    (parts, pads_on)
}

/// Run with `cargo test --release -p lf-connectivity --test perf -- --ignored --nocapture`.
#[test]
#[ignore = "reads boards of tens of megabytes; run it in release"]
fn moving_a_small_part_is_followed_in_time() {
    for path in BOARDS {
        let board = support::vendor(path);
        let (parts, pads_on) = two_pad_parts(&board);
        // The ground net has the most pads.
        let ground = pads_on
            .iter()
            .filter(|(net, _)| !net.is_empty())
            .max_by_key(|(net, count)| (**count, std::cmp::Reverse((*net).clone())))
            .map(|(net, _)| net.clone())
            .expect("a net");
        let few = |net: &String| !net.is_empty() && pads_on[net] <= 10;
        let signal = parts
            .iter()
            .find(|(_, nets)| nets.iter().all(few))
            .expect("a part on signal nets");
        let grounded = parts
            .iter()
            .find(|(_, nets)| nets.contains(&ground) && nets.iter().any(few))
            .expect("a part on the ground net");
        println!(
            "{path}: signal part on {:?}, ground part on {:?}, ground net {ground} with {} pads",
            signal.1, grounded.1, pads_on[&ground]
        );

        type Load = fn(&mut Board) -> (Connectivity, Vec<NetChange>);
        let loads: [(&str, Load); 2] = [
            ("one thread", |b| Connectivity::load_on(b, 1)),
            ("default threads", Connectivity::load),
        ];
        for (label, load) in loads {
            let mut b = board.clone();
            let start = Instant::now();
            let (mut c, _) = load(&mut b);
            println!(
                "{path}, load, {label}: {:.0} ms",
                start.elapsed().as_secs_f64() * 1000.0
            );
            for (kind, part) in [("signal", signal.0), ("ground", grounded.0)] {
                let mut times: Vec<Duration> = (0..50)
                    .map(|i| {
                        // A tenth of a millimetre back and forth.
                        let step = if i % 2 == 0 { 100_000 } else { -100_000 };
                        b.move_items(&[part], Vector2I::new(step, 0)).unwrap();
                        let start = Instant::now();
                        c.commit(&mut b, &[part]);
                        c.refresh_unconnected(&b);
                        start.elapsed()
                    })
                    .collect();
                times.sort_unstable();
                let (median, worst) = (times[times.len() / 2], times[times.len() - 1]);
                println!(
                    "{path}, commit, {kind} part, {label}: median {:.2} ms, worst {:.2} ms",
                    median.as_secs_f64() * 1000.0,
                    worst.as_secs_f64() * 1000.0
                );
                assert!(
                    cfg!(debug_assertions) || median < COMMIT_CEILING,
                    "{path}: following a {kind} part took {median:?}"
                );
            }
        }
    }
}

/// Takes a part and everything it owns off the board.
fn take_away(board: &mut Board, part: ItemId) -> Vec<(ItemId, BoardItem)> {
    let item = board.item(&part).cloned().expect("the part is there");
    let mut gone: Vec<(ItemId, BoardItem)> = Board::referenced_ids(&item)
        .into_iter()
        .filter_map(|id| Some((id, board.remove_owned_item(&id)?)))
        .collect();
    gone.push((part, board.remove_item(&part).unwrap()));
    gone
}

/// Puts back what [`take_away`] took, the part last, at the end of the board's list.
fn put_back(board: &mut Board, items: &[(ItemId, BoardItem)]) {
    let (part, owned) = items.split_last().unwrap();
    for (id, item) in owned {
        board.add_owned_item(*id, item.clone()).unwrap();
    }
    board.add_item(part.0, part.1.clone()).unwrap();
}

/// Run with `cargo test --release -p lf-connectivity --test perf -- --ignored --nocapture`.
#[test]
#[ignore = "reads boards of tens of megabytes; run it in release"]
fn taking_away_and_putting_back_the_largest_part_is_followed_in_time() {
    for path in BOARDS {
        let board = support::vendor(path);
        let largest = board
            .children
            .iter()
            .filter_map(|c| match c {
                BoardChild::Item(id) => match board.item(id) {
                    Some(BoardItem::Footprint(fp)) => Some((fp.pads.len(), *id)),
                    _ => None,
                },
                BoardChild::Raw(_) => None,
            })
            .max_by_key(|(pads, _)| *pads)
            .expect("a part");
        println!("{path}: the largest part has {} pads", largest.0);
        let part = largest.1;
        let mut slow = Vec::new();

        type Load = fn(&mut Board) -> (Connectivity, Vec<NetChange>);
        let loads: [(&str, Load); 2] = [
            ("one thread", |b| Connectivity::load_on(b, 1)),
            ("default threads", Connectivity::load),
        ];
        for (label, load) in loads {
            let mut b = board.clone();
            let start = Instant::now();
            let (mut c, _) = load(&mut b);
            println!(
                "{path}, load, {label}: {:.0} ms",
                start.elapsed().as_secs_f64() * 1000.0
            );
            let (mut away, mut back) = (Vec::new(), Vec::new());
            for _ in 0..50 {
                let items = take_away(&mut b, part);
                let start = Instant::now();
                c.commit(&mut b, &[part]);
                c.refresh_unconnected(&b);
                away.push(start.elapsed());
                put_back(&mut b, &items);
                let start = Instant::now();
                c.commit(&mut b, &[part]);
                c.refresh_unconnected(&b);
                back.push(start.elapsed());
            }
            for (kind, mut times) in [("taking it away", away), ("putting it back", back)] {
                times.sort_unstable();
                let (median, worst) = (times[times.len() / 2], times[times.len() - 1]);
                println!(
                    "{path}, commit, {kind}, {label}: median {:.2} ms, worst {:.2} ms",
                    median.as_secs_f64() * 1000.0,
                    worst.as_secs_f64() * 1000.0
                );
                if !cfg!(debug_assertions) && label == "one thread" && median >= WHOLE_PART_CEILING
                {
                    slow.push(format!("{kind}, {label}: {median:?}"));
                }
            }
        }
        assert!(slow.is_empty(), "{path}: {slow:?}");
    }
}

/// The lines that follow a drag of each board's largest part, which has hundreds of ground pads.
#[test]
#[ignore = "reads boards of tens of megabytes; run it in release"]
fn drag_lines_of_the_largest_part() {
    for path in BOARDS {
        let board = support::vendor(path);
        let c = Connectivity::build_on(&board, 1);
        let (id, pads) = board
            .items()
            .filter_map(|(id, item)| match item {
                BoardItem::Footprint(fp) => Some((*id, fp.pads.len())),
                _ => None,
            })
            .max_by_key(|(_, pads)| *pads)
            .unwrap();
        let start = Instant::now();
        let mut local = c.local(&board, &[id]);
        let made = start.elapsed();
        let mut times = Vec::new();
        let mut count = 0;
        for i in 0..48 {
            let start = Instant::now();
            count = local
                .lines(&c, Vector2I::new(i * 100_000, i * 50_000))
                .len();
            times.push(start.elapsed());
        }
        times.sort();
        let p95 = times[45];
        println!(
            "{path}: {pads} pads, {count} lines, made in {:.2} ms, lines median {:.3} ms, p95 {:.3} ms",
            made.as_secs_f64() * 1e3,
            times[24].as_secs_f64() * 1e3,
            p95.as_secs_f64() * 1e3
        );
        assert!(p95 <= DRAG_LINES_CEILING, "{path}: {p95:?}");
    }
}
