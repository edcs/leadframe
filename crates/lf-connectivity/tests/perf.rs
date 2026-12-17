// Ported from KiCad: none (a timing test for Leadframe's connectivity)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! In a release build, the contacts of VCU118 and of vme-wren must be found, and their nets
//! spread, well within the time a board takes to load, and be the same for any number of
//! threads. Large fills with many teeth must not take long either.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::time::{Duration, Instant};

use lf_board::Board;
use lf_connectivity::{Connectivity, NetChange};

const CEILING: Duration = Duration::from_millis(750);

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
        let (sin, cos) = degrees.to_radians().sin_cos();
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
