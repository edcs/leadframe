// Ported from KiCad: none (Leadframe's check that a replica gets the server's keys)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::collections::BTreeSet;
use std::path::Path;

use lf_board::{Board, BoardChild, BoardItem, ItemId};
use lf_pcb_io::{
    item_from_sexpr_in, item_to_sexpr_transport, read_board, write_board, write_board_transport,
};

/// A demo board with every `(uuid ...)` taken out, as an older file has it.
fn legacy_board() -> Board {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    let text = std::fs::read_to_string(path).unwrap();
    let stripped: String = text
        .lines()
        .filter(|l| !l.trim_start().starts_with("(uuid \""))
        .map(|l| format!("{l}\n"))
        .collect();
    read_board(&stripped).unwrap()
}

fn keys(board: &Board) -> BTreeSet<ItemId> {
    board.items().map(|(id, _)| *id).collect()
}

fn footprints(board: &Board) -> Vec<ItemId> {
    board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) if matches!(board.item(id), Some(BoardItem::Footprint(_))) => {
                Some(*id)
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_saved_legacy_board_gets_no_invented_uuids() {
    let board = legacy_board();
    assert!(board.items().count() > 100);
    let saved = write_board(&board).unwrap();
    assert!(!saved.contains("(uuid"), "the writer made up a UUID");
}

#[test]
fn the_snapshot_gives_the_replica_the_servers_keys() {
    let server = legacy_board();
    let replica = read_board(&write_board_transport(&server).unwrap()).unwrap();
    assert_eq!(keys(&server), keys(&replica));
}

#[test]
fn a_replaced_footprint_keeps_its_keys_on_both_sides() {
    let server = legacy_board();
    let mut replica = read_board(&write_board_transport(&server).unwrap()).unwrap();
    let id = footprints(&server)
        .into_iter()
        .find(|id| match server.item(id) {
            Some(BoardItem::Footprint(fp)) => fp.pads.len() >= 2,
            _ => false,
        })
        .unwrap();
    let count = replica.items().count();
    for _ in 0..2 {
        let text = item_to_sexpr_transport(&server, &id).unwrap();
        let tree = item_from_sexpr_in(&replica, &text).unwrap();
        assert_eq!(tree.id(), id);
        assert_eq!(
            tree.ids().into_iter().collect::<BTreeSet<_>>(),
            std::iter::once(id)
                .chain(match server.item(&id) {
                    Some(item) => Board::referenced_ids(item),
                    None => vec![],
                })
                .collect::<BTreeSet<_>>()
        );
        tree.insert_into(&mut replica, Some(&id)).unwrap();
        assert_eq!(replica.items().count(), count);
        assert_eq!(keys(&server), keys(&replica));
    }
}

#[test]
fn transport_text_for_a_board_with_uuids_keeps_them() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/royalblue54L_feather/RoyalBlue54L-Feather.kicad_pcb");
    let server = read_board(&std::fs::read_to_string(path).unwrap()).unwrap();
    let replica = read_board(&write_board_transport(&server).unwrap()).unwrap();
    assert_eq!(keys(&server), keys(&replica));
}
