// Ported from KiCad: none (Leadframe's check of one item read with its board)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;

use lf_board::{BoardChild, BoardItem};
use lf_pcb_io::{item_from_sexpr_in, item_to_sexpr_in, read_board, write_board};

/// An eight-layer demo board: each footprint written with its board and read back in place
/// keeps its pads, its layers (inner copper included) and its place in the board.
#[test]
fn a_footprint_read_back_in_its_board_replaces_itself() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/royalblue54L_feather/RoyalBlue54L-Feather.kicad_pcb");
    let mut board = read_board(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(board.layers.copper_layer_count(), 8);
    let original = write_board(&board).unwrap();
    let before_count = board.items().count();

    let ids: Vec<_> = board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) if matches!(board.item(id), Some(BoardItem::Footprint(_))) => {
                Some(*id)
            }
            _ => None,
        })
        .collect();
    let mut with_pads = 0;
    for id in ids {
        let text = item_to_sexpr_in(&board, &id).unwrap();
        let tree = item_from_sexpr_in(&board, &text).unwrap();
        assert_eq!(tree.id(), id);
        assert_eq!(tree.insert_into(&mut board, Some(&id)).unwrap(), id);
        if let Some(BoardItem::Footprint(fp)) = board.item(&id) {
            with_pads += usize::from(!fp.pads.is_empty());
        }
    }
    assert!(with_pads > 0);
    assert_eq!(board.items().count(), before_count);
    let after = write_board(&board).unwrap();
    if after != original {
        let a: Vec<_> = original.lines().collect();
        let b: Vec<_> = after.lines().collect();
        let i = a
            .iter()
            .zip(&b)
            .position(|(x, y)| x != y)
            .unwrap_or(a.len().min(b.len()));
        panic!("line {i}: {:?} vs {:?}", a.get(i), b.get(i));
    }
}

/// An item whose key another board item already holds is refused and the board is untouched.
#[test]
fn an_id_the_board_already_uses_is_refused() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    let mut board = read_board(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let ids: Vec<_> = board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) if matches!(board.item(id), Some(BoardItem::Footprint(_))) => {
                Some(*id)
            }
            _ => None,
        })
        .collect();
    let text = item_to_sexpr_in(&board, &ids[0]).unwrap();
    let tree = item_from_sexpr_in(&board, &text).unwrap();
    let before = write_board(&board).unwrap();
    // Adding it as new, while the old one is still there.
    assert!(tree.insert_into(&mut board, None).is_err());
    assert_eq!(write_board(&board).unwrap(), before);
}
