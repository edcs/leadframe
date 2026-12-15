// Ported from KiCad: qa/tests/pcbnew/test_board_item.cpp, qa/tests/pcbnew/test_pcb_group.cpp (group membership), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (resolveGroups) @ 2608f6001b
// Deliberate differences: the KiCad tests build items in memory; these start from the file text, check the typed items of the board model, and save and load through the reader and writer.
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_board::{BoardChild, BoardItem};
use lf_pcb_io::{read_board, write_board};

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
    let mut boards = Vec::new();
    boards_under(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/demos"),
        &mut boards,
    );
    boards.sort();
    boards
}

const HEADER: &str = "(kicad_pcb (version 20260206) (generator \"pcbnew\")\n";

fn roundtrip(body: &str) -> String {
    let board = read_board(&format!("{HEADER}{body})")).unwrap();
    assert_eq!(board.raw_node_count(), 0);
    write_board(&board).unwrap()
}

/// Groups, generators, constraints, points and targets are typed on every demo board: none of
/// them is a raw node, at the top level or inside a footprint.
#[test]
fn groups_generators_constraints_points_targets_typed() {
    let boards = demo_boards();
    assert!(!boards.is_empty(), "no demo boards found");
    let (mut groups, mut points, mut targets) = (0, 0, 0);
    for path in &boards {
        let text = std::fs::read_to_string(path).unwrap();
        let board = read_board(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        for child in &board.children {
            if let BoardChild::Raw(node) = child {
                let head = node.head().unwrap_or("");
                assert!(
                    !matches!(
                        head,
                        "group" | "generated" | "constraint" | "point" | "target"
                    ),
                    "{}: `{head}` is still a raw node",
                    path.display()
                );
            }
        }
        for (_, item) in board.items() {
            match item {
                BoardItem::Group(_) => groups += 1,
                BoardItem::Point(_) => points += 1,
                BoardItem::Target(_) => targets += 1,
                BoardItem::Footprint(fp) => {
                    for (_, node) in &fp.raw {
                        let head = node.head().unwrap_or("");
                        assert!(
                            !matches!(head, "group" | "constraint" | "point"),
                            "{}: footprint keeps `{head}` raw",
                            path.display()
                        );
                    }
                }
                _ => {}
            }
        }
    }
    assert!(
        groups + points + targets > 0,
        "{groups} groups, {points} points, {targets} targets"
    );
}

/// `resolveGroups` drops a member no item answers to, and a group left with none isn't written.
#[test]
fn group_members_are_resolved_and_empty_groups_are_not_written() {
    let out = roundtrip(
        "(gr_line (start 0 0) (end 1 1) (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-000000000001\"))\n\
         (group \"g\" (uuid \"00000000-0000-0000-0000-0000000000a1\") (members \"00000000-0000-0000-0000-000000000001\" \"00000000-0000-0000-0000-0000000000ff\"))\n\
         (group \"empty\" (uuid \"00000000-0000-0000-0000-0000000000a2\") (members \"00000000-0000-0000-0000-0000000000fe\"))\n",
    );
    assert!(out.contains("(group \"g\""));
    assert!(out.contains("\"00000000-0000-0000-0000-000000000001\""));
    assert!(!out.contains("0000000000ff"));
    assert!(!out.contains("empty"));
}

/// An item belongs to one group: a later group takes it from an earlier one.
#[test]
fn an_item_is_in_one_group() {
    let out = roundtrip(
        "(gr_line (start 0 0) (end 1 1) (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-000000000001\"))\n\
         (group \"first\" (uuid \"00000000-0000-0000-0000-0000000000a1\") (members \"00000000-0000-0000-0000-000000000001\"))\n\
         (group \"second\" (uuid \"00000000-0000-0000-0000-0000000000a2\") (members \"00000000-0000-0000-0000-000000000001\"))\n",
    );
    assert!(out.contains("(group \"second\""));
    assert!(!out.contains("(group \"first\""));
}

/// A point is written with the default size and layer left explicit, and a target with its
/// shape, as KiCad writes them.
#[test]
fn point_and_target_roundtrip() {
    let out = roundtrip(
        "(point (at 1 2) (size 0.5) (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-000000000001\"))\n\
         (target x (at 3 4) (size 5) (width 0.1) (layer \"Edge.Cuts\") (uuid \"00000000-0000-0000-0000-000000000002\"))\n",
    );
    assert!(out.contains("(point"));
    assert!(out.contains("(target x"));
    assert!(out.contains("(width 0.1)"));
}

/// A constraint whose member no item answers to keeps it, and one with no members isn't
/// written.
#[test]
fn constraints_keep_dangling_members() {
    let out = roundtrip(
        "(constraint (type fixed_length) (uuid \"00000000-0000-0000-0000-0000000000c1\") (members (member \"00000000-0000-0000-0000-0000000000ff\" start)) (value 2.5))\n\
         (constraint (type coincident) (uuid \"00000000-0000-0000-0000-0000000000c2\") (members))\n",
    );
    assert!(out.contains("(type fixed_length)"));
    assert!(out.contains("(value 2.5)"));
    assert!(!out.contains("coincident"));
}

/// A tuning pattern with no members is a ghost old versions could save, and is dropped; a
/// generator of an unknown type is an error.
#[test]
fn ghost_generators_are_dropped_and_unknown_types_refused() {
    let out = roundtrip(
        "(generated (uuid \"00000000-0000-0000-0000-0000000000d1\") (type tuning_pattern) (name \"x\") (layer \"F.Cu\") (members))\n",
    );
    assert!(!out.contains("generated"));
    let bad = read_board(&format!(
        "{HEADER}(generated (uuid \"00000000-0000-0000-0000-0000000000d1\") (type nonsense) (layer \"F.Cu\") (members \"00000000-0000-0000-0000-000000000001\"))\n)"
    ));
    assert!(bad.is_err());
}

/// An item the model still keeps as a raw node (an image here) can be a group member, as in
/// KiCad, where it is an item like any other.
#[test]
fn a_group_keeps_a_member_that_is_a_raw_node() {
    let board = read_board(&format!(
        "{HEADER}(gr_line (start 0 0) (end 1 1) (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-000000000001\"))\n\
         (image (at 5 5) (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-000000000002\"))\n\
         (group \"g\" (uuid \"00000000-0000-0000-0000-0000000000a1\") (members \"00000000-0000-0000-0000-000000000001\" \"00000000-0000-0000-0000-000000000002\" \"00000000-0000-0000-0000-0000000000ff\"))\n)"
    ))
    .unwrap();
    let out = write_board(&board).unwrap();
    assert!(out.contains("(members \"00000000-0000-0000-0000-000000000001\" \"00000000-0000-0000-0000-000000000002\")"));
    let group = board
        .items()
        .find_map(|(_, i)| match i {
            BoardItem::Group(g) => Some(g.members.clone()),
            _ => None,
        })
        .unwrap();
    let ids: Vec<String> = group.iter().map(|m| m.as_string()).collect();
    assert_eq!(
        ids,
        [
            "00000000-0000-0000-0000-000000000001",
            "00000000-0000-0000-0000-000000000002"
        ]
    );
}

const CHAIN_BOARD: &str = "(kicad_pcb (version 20260206) (generator \"pcbnew\")\n\
    (footprint \"R\" (layer \"F.Cu\") (at 0 0)\n\
      (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\") (net \"a\") (uuid \"00000000-0000-0000-0000-0000000000b1\")))\n\
    (net_chains (net_chain (name \"C\") (members (net \"a\")) (terminal_pad \"00000000-0000-0000-0000-0000000000b1\")))\n\
    )";

/// KiCad rebuilds the net list after every load, which clears the resolved terminal pads, so a
/// loaded board saves without `terminal_pad`; the UUIDs stay in the model, and pads set in this
/// session are written.
#[test]
fn terminal_pads_are_dropped_after_a_read_and_written_once_set() {
    let mut board = read_board(CHAIN_BOARD).unwrap();
    assert_eq!(
        board.nets[0].terminal_pad_uuids_text(),
        ["00000000-0000-0000-0000-0000000000b1", ""]
    );
    let out = write_board(&board).unwrap();
    assert!(out.contains("(net_chain"));
    assert!(!out.contains("terminal_pad"));
    board.nets[0].terminal_pads_set = true;
    assert!(
        write_board(&board)
            .unwrap()
            .contains("(terminal_pad \"00000000-0000-0000-0000-0000000000b1\")")
    );
}
