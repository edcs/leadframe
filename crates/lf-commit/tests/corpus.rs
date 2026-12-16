// Ported from KiCad: none (corpus test of removal and undo)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;

use lf_board::{BoardChild, BoardItem};
use lf_commit::{Commit, History};
use lf_pcb_io::{read_board, write_board};

#[test]
fn removing_a_footprint_from_a_demo_board_and_undoing_it_writes_the_same_bytes() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    let text = std::fs::read_to_string(&path).expect("demo board");
    let mut board = read_board(&text).unwrap();
    let before = write_board(&board).unwrap();
    let original = board.clone();

    let (index, footprint) = board
        .children
        .iter()
        .enumerate()
        .find_map(|(i, c)| match c {
            BoardChild::Item(id) => match board.item(id) {
                Some(BoardItem::Footprint(fp)) if fp.pads.len() > 1 => Some((i, *id)),
                _ => None,
            },
            BoardChild::Raw(_) => None,
        })
        .expect("a footprint with pads");
    assert!(index > 0 || board.children.len() > 1);

    let items_before = board.items().count();
    let commit = Commit::remove(&board, &footprint).unwrap();
    let mut history = History::default();
    history.commit(&mut board, commit).unwrap();
    assert!(board.items().count() < items_before - 1);
    assert_ne!(write_board(&board).unwrap(), before);

    history.undo(&mut board).unwrap();
    assert_eq!(board, original);
    assert_eq!(write_board(&board).unwrap(), before);
}
