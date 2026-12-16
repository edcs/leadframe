// Ported from KiCad: none (tests of the typed board-level sections)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_board::{Board, BoardChild, PcbLayerId};
use lf_pcb_io::read_board;

fn boards_under(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            boards_under(&path, out);
        } else if path.extension().is_some_and(|e| e == "kicad_pcb") {
            out.push(path);
        }
    }
}

fn demo_boards() -> Vec<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/demos");
    let mut boards = Vec::new();
    boards_under(&root, &mut boards);
    boards.sort();
    boards
}

/// Every top-level node the board-level sections come from.
const BOARD_LEVEL: [&str; 11] = [
    "general",
    "paper",
    "page",
    "title_block",
    "layers",
    "setup",
    "property",
    "variants",
    "net",
    "net_class",
    "net_chains",
];

fn raw_heads(board: &Board) -> Vec<String> {
    board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Raw(n) => n.head().map(str::to_string),
            BoardChild::Item(_) => None,
        })
        .collect()
}

/// Header, general, paper, title block, layers, properties, net and net-class sections and
/// the setup sections the board owns hold no raw nodes. The stackup and plot parameters stay
/// raw until they are typed, and are the only raw nodes the design settings may hold.
#[test]
fn header_typed() {
    let boards = demo_boards();
    assert!(!boards.is_empty(), "no demo boards found");
    for path in &boards {
        let text = std::fs::read_to_string(path).unwrap();
        let board = read_board(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        for head in raw_heads(&board) {
            assert!(
                !BOARD_LEVEL.contains(&head.as_str()),
                "{}: `{head}` is still a raw node",
                path.display()
            );
        }
        let ds = &board.design_settings;
        let held = usize::from(ds.stackup.is_some()) + usize::from(ds.plot_params.is_some());
        assert_eq!(ds.raw_node_count(), held, "{}", path.display());
        // The layer table always has the layers KiCad forces on.
        for id in [
            PcbLayerId::F_CU,
            PcbLayerId::B_CU,
            PcbLayerId::EDGE_CUTS,
            PcbLayerId::MARGIN,
        ] {
            assert!(board.layers.is_enabled(id), "{}", path.display());
        }
    }
}
