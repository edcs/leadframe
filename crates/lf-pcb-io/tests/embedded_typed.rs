// Ported from KiCad: common/embedded_files.cpp (ParseEmbedded, DecompressAndDecode, WriteEmbeddedFiles) and pcbnew/board.cpp (FixupEmbeddedData) @ 2608f6001b
// Deliberate differences: the files are the ones the corpus holds, so the checksums are KiCad's. Nothing here compresses data, so a file whose data doesn't decode stands in for a corrupt one.
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_board::{Board, BoardChild, EmbeddedFileType};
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

fn corpus_file(rel: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad")
            .join(rel),
    )
    .unwrap()
}

#[test]
fn embedded_families_are_never_raw_on_a_corpus_board() {
    let mut paths = Vec::new();
    boards_under(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad"),
        &mut paths,
    );
    let mut with_files = 0;
    for path in paths {
        let text = std::fs::read_to_string(&path).unwrap();
        let Ok(board) = read_board(&text) else {
            continue;
        };
        for child in &board.children {
            if let BoardChild::Raw(node) = child {
                assert!(
                    !matches!(node.head(), Some("embedded_fonts" | "embedded_files")),
                    "{}",
                    path.display()
                );
            }
        }
        if !board.embedded_files.is_empty() {
            with_files += 1;
        }
    }
    assert!(with_files >= 2, "{with_files}");
}

/// The checksum is worked out again from the decompressed data: one saved before the hash
/// was corrected comes back as the current one, and the data stays.
#[test]
fn a_checksum_from_before_the_hash_was_corrected_is_replaced() {
    let text = corpus_file("qa/data/pcbnew/connect/connect.kicad_pcb");
    let board = read_board(&text).unwrap();
    let file = &board.embedded_files["V2_A4_Empty.kicad_wks"];
    assert_eq!(file.file_type, EmbeddedFileType::Worksheet);
    assert_eq!(file.checksum, "71E74CDACAAE09365C4A409D86F15DEE");
    assert!(text.contains("00BCE598336E5951A5D0C187D2E96FE2"));
    let out = write_board(&board).unwrap();
    assert!(out.contains("71E74CDACAAE09365C4A409D86F15DEE"));
    assert!(!out.contains("00BCE598336E5951A5D0C187D2E96FE2"));
    // And it reads back as it was written.
    let again = read_board(&out).unwrap();
    assert_eq!(again.embedded_files, board.embedded_files);
    assert_eq!(write_board(&again).unwrap(), out);
}

/// A file whose data doesn't match its checksum is refused, with the files before it kept.
#[test]
fn a_file_that_does_not_decode_cuts_the_section_short() {
    let text = corpus_file("qa/data/pcbnew/connect/connect.kicad_pcb");
    assert_eq!(read_board(&text).unwrap().embedded_files.len(), 1);
    let bad = text.replace(
        "(checksum \"00BCE598336E5951A5D0C187D2E96FE2\")",
        "(checksum \"0000\")",
    );
    let board = read_board(&bad).unwrap();
    assert!(board.embedded_files.is_empty());
    assert!(!write_board(&board).unwrap().contains("(embedded_files"));
}

fn bare(extra: &str) -> Board {
    read_board(&format!(
        "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\") {extra})"
    ))
    .unwrap()
}

#[test]
fn the_fonts_flag_is_kept_and_a_board_without_one_writes_no() {
    assert!(!bare("").embedded_fonts);
    assert!(
        write_board(&bare(""))
            .unwrap()
            .contains("(embedded_fonts no)")
    );
    let yes = bare("(embedded_fonts yes)");
    assert!(yes.embedded_fonts);
    assert!(write_board(&yes).unwrap().contains("(embedded_fonts yes)"));
    assert!(read_board("(kicad_pcb (version 20261031) (embedded_fonts maybe))").is_err());
}

/// `ClearEmbeddedFonts`: with the flag off, the font files the board holds aren't written.
#[test]
fn font_files_go_when_fonts_are_not_embedded() {
    let text = corpus_file("qa/data/pcbnew/connect/connect.kicad_pcb");
    let mut board = read_board(&text).unwrap();
    board
        .embedded_files
        .get_mut("V2_A4_Empty.kicad_wks")
        .unwrap()
        .file_type = EmbeddedFileType::Font;
    assert!(!write_board(&board).unwrap().contains("(embedded_files"));
    board.embedded_fonts = true;
    assert!(write_board(&board).unwrap().contains("(embedded_files"));
}
