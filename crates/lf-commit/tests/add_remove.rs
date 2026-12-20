// Ported from KiCad: none (a timing test of building a removal on a large board)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! In a release build, building the commit that removes one track from VCU118 must take a
//! median of under 1 ms: the board's indices answer who owns and who names the track, so no
//! step looks at every item. Run it with
//! `cargo test --release -p lf-commit --test add_remove -- --ignored`.

#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;
use std::time::Instant;

use lf_board::{BoardChild, BoardItem};
use lf_commit::Commit;
use lf_pcb_io::read_board;

const CEILING_MS: f64 = 1.0;

#[test]
#[ignore = "a timing run on a 46 MB board; run in release with --ignored"]
fn remove_many_scans_nothing() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb",
    );
    let board = read_board(&std::fs::read_to_string(path).unwrap()).unwrap();
    let tracks: Vec<_> = board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) => Some(*id),
            BoardChild::Raw(_) => None,
        })
        .filter(|id| matches!(board.item(id), Some(BoardItem::Track(_))))
        .collect();
    // From the middle of the board's children, as a later track costs a longer search.
    let track = tracks[tracks.len() / 2];

    // The first removal builds the indices.
    Commit::remove_many(&board, &[track]).unwrap();
    let mut times: Vec<f64> = (0..50)
        .map(|_| {
            let start = Instant::now();
            let commit = Commit::remove_many(&board, &[track]).unwrap();
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            assert_eq!(commit.changes.len(), 1);
            ms
        })
        .collect();
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    println!("VCU118 removal of one track: {median:.3} ms median");
    assert!(
        median < CEILING_MS,
        "removing one track took a median of {median:.3} ms, over {CEILING_MS} ms"
    );
}
