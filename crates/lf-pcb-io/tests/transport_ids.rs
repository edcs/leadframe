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

/// What decides the order of a board's items: the top-level children, each footprint's
/// children by kind, and each group's members.
fn order(board: &Board) -> Vec<String> {
    let mut out = Vec::new();
    for child in &board.children {
        match child {
            BoardChild::Raw(node) => out.push(format!("raw {}", lf_sexpr::to_kicad_text(node))),
            BoardChild::Item(id) => {
                out.push(format!("item {id}"));
                out.extend(children_order(board, id));
            }
        }
    }
    out
}

fn children_order(board: &Board, id: &ItemId) -> Vec<String> {
    let list = |kind: &str, ids: &[ItemId]| format!("{id} {kind} {ids:?}");
    match board.item(id) {
        Some(BoardItem::Footprint(fp)) => vec![
            list("fields", &fp.fields),
            list("drawings", &fp.drawings),
            list("pads", &fp.pads),
            list("zones", &fp.zones),
            list("points", &fp.points),
            list("groups", &fp.groups),
            list("constraints", &fp.constraints),
        ],
        Some(BoardItem::Group(group)) => vec![list("members", &group.members)],
        _ => Vec::new(),
    }
}

#[track_caller]
fn assert_same_order(a: &[String], b: &[String], what: &str) {
    if let Some(at) = (0..a.len().max(b.len())).find(|i| a.get(*i) != b.get(*i)) {
        panic!(
            "{what}: the order differs at {at}: {:?} against {:?}",
            a.get(at),
            b.get(at)
        );
    }
}

/// The board with every list the writer sorts turned round, as edits can leave it. A footprint's
/// fields aren't sorted, and a reader puts the mandatory ones first, as KiCad does.
fn turned_round(board: &Board) -> Board {
    let mut board = board.clone();
    board.children.reverse();
    let ids: Vec<ItemId> = board.items().map(|(id, _)| *id).collect();
    for id in ids {
        match board.item_mut(&id) {
            Some(BoardItem::Footprint(fp)) => {
                for list in [
                    &mut fp.drawings,
                    &mut fp.pads,
                    &mut fp.zones,
                    &mut fp.points,
                    &mut fp.groups,
                    &mut fp.constraints,
                ] {
                    list.reverse();
                }
            }
            Some(BoardItem::Group(group)) => group.members.reverse(),
            _ => {}
        }
    }
    board
}

#[test]
fn transport_text_keeps_the_boards_order() {
    for path in [
        "demos/pic_programmer/pic_programmer.kicad_pcb",
        "qa/data/pcbnew/issue24312/issue24312.kicad_pcb",
        // A group on the board, and one in a footprint.
        "qa/data/pcbnew/issue26111.kicad_pcb",
        "qa/data/pcbnew/issue24192/issue24192.kicad_pcb",
    ] {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad")
            .join(path);
        let file = read_board(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let saved = write_board(&file).unwrap();
        let server = turned_round(&file);
        assert_ne!(
            order(&server),
            order(&file),
            "{path:?}: nothing was turned round"
        );

        let replica = read_board(&write_board_transport(&server).unwrap()).unwrap();
        assert_same_order(
            &order(&replica),
            &order(&server),
            &format!("{path:?}: the snapshot"),
        );

        // A change set's footprint keeps the order of its children too.
        let mut replica = replica;
        for id in footprints(&server) {
            let text = item_to_sexpr_transport(&server, &id).unwrap();
            let tree = item_from_sexpr_in(&replica, &text).unwrap();
            tree.insert_into(&mut replica, Some(&id)).unwrap();
            assert_same_order(
                &children_order(&replica, &id),
                &children_order(&server, &id),
                &format!("{path:?}: footprint {id}"),
            );
        }

        // Saving still sorts, after a transport write as before it.
        assert_eq!(
            write_board(&server).unwrap(),
            saved,
            "{path:?}: the saved text"
        );
    }
}
