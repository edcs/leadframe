// Ported from KiCad: none (a timing test for Leadframe's connectivity)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! In a release build, the contacts of VCU118 and of vme-wren must be found well within the
//! time a board takes to load, and be the same for any number of threads.

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::time::{Duration, Instant};

use lf_connectivity::Connectivity;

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
    }
}
