// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parsePCB_DRILL_MAP) @ 2608f6001b
// Deliberate differences: KiCad has no test of its own for the drill map's file form; this reads every corpus board that holds one and checks the map is typed, then reads and writes text of its own for the tokens KiCad reads.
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

const HEADER: &str = "(kicad_pcb (version 20260206) (generator \"pcbnew\")\n";

#[test]
fn drill_maps_are_typed_on_every_corpus_board() {
    let mut boards = Vec::new();
    boards_under(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad"),
        &mut boards,
    );
    let mut maps = 0;
    for path in boards {
        let text = std::fs::read_to_string(&path).unwrap();
        if !text.contains("(drill_map") {
            continue;
        }
        let Ok(board) = read_board(&text) else {
            continue;
        };
        for child in &board.children {
            if let BoardChild::Raw(node) = child {
                assert_ne!(node.head(), Some("drill_map"), "{}", path.display());
            }
        }
        maps += board
            .items()
            .filter(|(_, i)| matches!(i, BoardItem::DrillMap(_)))
            .count();
    }
    assert!(maps >= 2, "{maps} drill maps");
}

#[test]
fn a_span_and_flags_round_trip() {
    let body = "(drill_map (uuid \"00000000-0000-0000-0000-000000000001\") (locked yes) (layer \"Dwgs.User\") (offset 1 2) (size 0.5) (span \"F.Cu\" \"In1.Cu\" backdrill npth) (outline_slots no) (guide_cross yes) (custom_property \"k\" \"v\"))\n";
    let board = read_board(&format!("{HEADER}{body})")).unwrap();
    assert_eq!(board.raw_node_count(), 0);
    let out = write_board(&board).unwrap();
    assert!(
        out.contains("(span \"F.Cu\" \"In1.Cu\" backdrill npth)"),
        "{out}"
    );
    assert!(out.contains("(locked yes)"));
    assert!(out.contains("(guide_cross yes)"));
    assert!(out.contains("(custom_property \"k\" \"v\")"));
    assert!(out.contains("(offset 1 2)"));
}

#[test]
fn a_map_without_a_uuid_writes_none_and_unknown_tokens_are_skipped() {
    let body = "(drill_map (layer \"Cmts.User\") (nonsense 1) (span all))\n";
    let board = read_board(&format!("{HEADER}{body})")).unwrap();
    let out = write_board(&board).unwrap();
    assert!(out.contains("(drill_map"));
    assert!(!out.contains("(uuid"), "{out}");
    assert!(out.contains("(span all)"));
    assert!(out.contains("(outline_slots yes)"));
}

#[test]
fn a_map_off_a_documentation_layer_is_refused() {
    let body = "(drill_map (layer \"F.SilkS\") (span all))\n";
    let err = read_board(&format!("{HEADER}{body})")).unwrap_err();
    assert!(err.to_string().contains("documentation layer"), "{err}");
}

/// A group names a drill map by its UUID: the member resolves, and the group's layers include its
/// layer.
#[test]
fn a_group_member_drill_map_resolves_and_adds_its_layer() {
    let group = "(group \"g\" (uuid \"00000000-0000-0000-0000-0000000000c1\") (members \"00000000-0000-0000-0000-000000000001\"))";
    let body = "(drill_map (uuid \"00000000-0000-0000-0000-000000000001\") (layer \"Dwgs.User\") (offset 1 2) (size 0.5))\n";
    let board = read_board(&format!("{HEADER}{body}{group})")).unwrap();
    assert_eq!(board.raw_node_count(), 0);
    let group_id = board
        .items()
        .find_map(|(id, item)| matches!(item, BoardItem::Group(_)).then_some(*id))
        .unwrap();
    let uuid = lf_board::Kiid::parse("00000000-0000-0000-0000-000000000001").unwrap();
    assert!(board.resolve_uuid(&uuid).is_some());
    assert_eq!(
        board.item_layer_set(&group_id),
        lf_board::LayerSet::from_layers(&[lf_board::PcbLayerId::DWGS_USER])
    );
}
