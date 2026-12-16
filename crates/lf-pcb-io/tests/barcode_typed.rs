// Ported from KiCad: qa/tests/pcbnew/test_barcode_load_save.cpp (BarcodeWriteRead, BarcodeFootprintWriteRead) @ 2608f6001b
// Deliberate differences: the KiCad cases build a barcode in memory, save it and load it back; these build the file text, read it, write it and read it again. The checks on the polygons zint makes (BarcodePositioningAlignment, BarcodeTextVariableExpansion, BarcodeUndefinedVariable, BarcodeCode39UndefinedVariable) aren't ported: nothing here encodes or draws a barcode.
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_board::{Barcode, BarcodeEcc, BarcodeKind, Board, BoardChild, BoardItem};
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

fn barcodes(board: &Board) -> Vec<Barcode> {
    board
        .items()
        .filter_map(|(_, item)| match item {
            BoardItem::Barcode(b) => Some((**b).clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn barcodes_are_typed_on_every_corpus_board() {
    let mut paths = Vec::new();
    boards_under(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad"),
        &mut paths,
    );
    let mut count = 0;
    for path in paths {
        let text = std::fs::read_to_string(&path).unwrap();
        if !text.contains("(barcode") {
            continue;
        }
        let Ok(board) = read_board(&text) else {
            continue;
        };
        for child in &board.children {
            if let BoardChild::Raw(node) = child {
                assert_ne!(node.head(), Some("barcode"), "{}", path.display());
            }
        }
        count += barcodes(&board).len();
    }
    assert!(count >= 3, "{count} barcodes");
}

/// `BarcodeWriteRead`.
#[test]
fn a_board_barcode_writes_and_reads_back() {
    let body = "(barcode (at 1 2 0) (layer \"F.SilkS\") (size 3 3) (text \"12345\") (text_height 1.5) (type qr) (ecc_level M) (hide no) (knockout no) (uuid \"00000000-0000-0000-0000-000000000001\"))\n";
    let board = read_board(&format!("{HEADER}{body})")).unwrap();
    assert_eq!(board.raw_node_count(), 0);
    let written = write_board(&board).unwrap();
    let again = read_board(&written).unwrap();
    assert_eq!(barcodes(&board), barcodes(&again));
    let b = &barcodes(&again)[0];
    assert_eq!(b.text, "12345");
    assert_eq!(b.kind, BarcodeKind::QrCode);
    assert_eq!(b.ecc, BarcodeEcc::M);
    assert_eq!(
        (b.width, b.height, b.text_height),
        (3_000_000, 3_000_000, 1_500_000)
    );
    assert!(written.contains("(ecc_level M)"));
}

/// `BarcodeFootprintWriteRead`, in a footprint that is placed and turned.
#[test]
fn a_footprint_barcode_writes_and_reads_back() {
    let body = "(footprint \"lib:fp\" (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-0000000000f1\") (at 10 20 90)\n\
        (barcode (at 11 22 90) (layer \"F.SilkS\") (size 3 3) (text \"12345\") (text_height 1.5) (type qr) (ecc_level M) (hide no) (knockout no) (uuid \"00000000-0000-0000-0000-000000000001\")))\n";
    let board = read_board(&format!("{HEADER}{body})")).unwrap();
    assert!(board.raw_node_count() == 0, "{}", board.raw_node_count());
    let written = write_board(&board).unwrap();
    assert!(written.contains("(at 11 22 90)"), "{written}");
    let again = read_board(&written).unwrap();
    assert_eq!(barcodes(&board), barcodes(&again));
    let b = &barcodes(&again)[0];
    // Kept in the library frame: the footprint is at (10, 20) turned 90 degrees.
    assert_eq!(b.lib_angle.0, 0.0);
}

#[test]
fn only_a_qr_code_writes_an_error_correction_level_and_unknown_kinds_are_refused() {
    let body = "(barcode (at 0 0) (layer \"F.SilkS\") (size 3 1) (text \"x\") (type code128) (ecc_level H) (hide yes) (margins 1 2))\n";
    let board = read_board(&format!("{HEADER}{body})")).unwrap();
    let out = write_board(&board).unwrap();
    assert!(out.contains("(type code128)"));
    assert!(!out.contains("ecc_level"), "{out}");
    assert!(out.contains("(hide yes)"));
    assert!(out.contains("(margins 1 2)"));
    assert!(!out.contains("(uuid"));
    let bad = "(barcode (at 0 0) (type aztec))\n";
    assert!(read_board(&format!("{HEADER}{bad})")).is_err());
}

/// A group names a barcode by its UUID: the member resolves, and the group's layers include its
/// layer.
#[test]
fn a_group_member_barcode_resolves_and_adds_its_layer() {
    let group = "(group \"g\" (uuid \"00000000-0000-0000-0000-0000000000c1\") (members \"00000000-0000-0000-0000-000000000001\"))";
    let body = "(barcode (at 1 2 0) (layer \"F.SilkS\") (size 3 3) (text \"12345\") (text_height 1.5) (type qr) (ecc_level M) (hide no) (knockout no) (uuid \"00000000-0000-0000-0000-000000000001\"))\n";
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
        lf_board::LayerSet::from_layers(&[lf_board::PcbLayerId::F_SILKS])
    );
}
