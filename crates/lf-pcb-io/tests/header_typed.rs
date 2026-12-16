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

/// The `(stackup ...)` node of a board's `(setup ...)`, if the file has one.
fn setup_child<'a>(root: &'a lf_sexpr::Node, head: &str) -> Option<&'a lf_sexpr::Node> {
    root.children()
        .iter()
        .find(|n| n.head() == Some("setup"))?
        .children()
        .iter()
        .find(|n| n.head() == Some(head))
}

/// Header, general, paper, title block, layers, properties, net and net-class sections and
/// the whole of `setup`, stackup and plot parameters included, hold no raw nodes.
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
        // The setup block is typed through and through: the raw nodes on the board are the
        // top-level and item ones, and none of them is `setup`.
        let root = lf_sexpr::parse(&text).unwrap();
        // The stackup is typed when the file has one, and each of its `layer` nodes is an item.
        let stackup_node = setup_child(&root, "stackup");
        assert_eq!(ds.has_stackup, stackup_node.is_some(), "{}", path.display());
        if let Some(node) = stackup_node {
            let layers = node
                .children()
                .iter()
                .filter(|n| n.head() == Some("layer"))
                .count();
            assert_eq!(ds.stackup.items.len(), layers, "{}", path.display());
        } else {
            // The default stackup is built for the board's layers.
            assert!(!ds.stackup.items.is_empty(), "{}", path.display());
        }
        // The stackup and plot parameters survive a write and a read of their own.
        let mut copy = board.clone();
        copy.header.version = lf_pcb_io::CURRENT_FORMAT_VERSION;
        let written = lf_pcb_io::write_board(&copy).unwrap();
        let again = read_board(&written).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        assert_eq!(
            again.design_settings.plot_params,
            ds.plot_params,
            "{}",
            path.display()
        );
        assert_eq!(
            again.design_settings.stackup,
            ds.stackup,
            "{}",
            path.display()
        );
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
