// Ported from KiCad: none (Leadframe's check of one item written with its board)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;

use lf_board::{BoardChild, BoardItem, PadAttrib};
use lf_pcb_io::{item_to_sexpr_in, read_board, write_board};

/// An eight-layer demo board: every footprint written on its own with the board is the text
/// the board file holds for it, pads and fields included.
#[test]
fn a_footprint_written_with_its_board_matches_the_board_file() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/royalblue54L_feather/RoyalBlue54L-Feather.kicad_pcb");
    let board = read_board(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(board.layers.copper_layer_count(), 8);
    let file_tokens = tokens(&write_board(&board).unwrap());

    let mut through_hole = 0;
    let mut checked = 0;
    for child in &board.children {
        let BoardChild::Item(id) = child else {
            continue;
        };
        let Some(BoardItem::Footprint(fp)) = board.item(id) else {
            continue;
        };
        if fp.pads.is_empty() {
            continue;
        }
        let text = item_to_sexpr_in(&board, id).unwrap();
        assert!(text.contains("(pad "), "{text}");
        assert!(text.contains("(property \"Reference\""), "{text}");
        // In the file the footprint sits one level deeper, which moves where long lists wrap,
        // so the texts are compared token by token.
        assert!(
            file_tokens.contains(&tokens(&text)),
            "not in the board file:\n{text}"
        );
        checked += 1;
        if fp
            .pads
            .iter()
            .any(|p| matches!(board.item(p), Some(BoardItem::Pad(pad)) if pad.attribute() == PadAttrib::Pth))
        {
            through_hole += 1;
        }
    }
    assert!(checked > 10);
    assert!(
        through_hole > 0,
        "the check should cover a pad on every copper layer"
    );
}

#[test]
fn an_item_the_board_does_not_hold_is_an_error() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    let board = read_board(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert!(item_to_sexpr_in(&board, &lf_board::Kiid::nil()).is_err());
}

/// The text with every run of whitespace made one space.
fn tokens(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
