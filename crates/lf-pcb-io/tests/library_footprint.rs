// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (PCB_IO_KICAD_SEXPR_PARSER::Parse, ParseFootprintLib, parseFOOTPRINT_unchecked) @ 717864d
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! A footprint read from a library file is read at the file's own version, not the board's.

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_board::footprint::FP_THROUGH_HOLE;
use lf_board::{Board, BoardItem, Footprint, PcbLayerId};
use lf_geom::EdaAngle;
use lf_pcb_io::read_footprint;

fn data(name: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(name);
    std::fs::read_to_string(path).unwrap()
}

fn only_footprint(board: &Board) -> &Footprint {
    let mut footprints = board.items().filter_map(|(_, item)| match item {
        BoardItem::Footprint(fp) => Some(&**fp),
        _ => None,
    });
    let fp = footprints.next().expect("one footprint");
    assert!(footprints.next().is_none(), "exactly one footprint");
    fp
}

fn pad_of<'a>(board: &'a Board, fp: &Footprint) -> &'a lf_board::Pad {
    match board.item(&fp.pads[0]) {
        Some(BoardItem::Pad(pad)) => pad,
        other => panic!("not a pad: {other:?}"),
    }
}

#[test]
fn an_old_footprint_parses_with_its_own_version() {
    let board = read_footprint(&data("old_module_20211014.kicad_mod")).unwrap();
    let fp = only_footprint(&board);
    assert_eq!(fp.fpid.format(), "Old_Custom");
    assert_eq!(fp.lib_description, "An old footprint with a custom pad");
    assert_eq!(fp.keywords, "old custom");
    // The old `fp_text` syntax reads as the Reference and Value fields.
    let fields: Vec<(String, String)> = fp
        .fields
        .iter()
        .filter_map(|key| match board.item(key) {
            Some(BoardItem::Field(f)) => Some((f.name(), f.text.text.text.clone())),
            _ => None,
        })
        .collect();
    assert!(fields.contains(&("Reference".into(), "REF**".into())));
    assert!(fields.contains(&("Value".into(), "Old_Custom".into())));
    // Version 20211014 and older gave a custom pad with a circular anchor a 90 degree spoke
    // angle; the current format gives 45. Reading it at the board's version would say 45.
    let pad = pad_of(&board, fp);
    assert_eq!(
        pad.padstack.thermal_spoke_angle(PcbLayerId::F_CU),
        EdaAngle::ANGLE_90
    );
}

#[test]
fn a_footprint_with_no_version_reads_at_the_oldest() {
    let board = read_footprint(&data("unversioned_module.kicad_mod")).unwrap();
    let fp = only_footprint(&board);
    // No `(attr)` in a file before 20200826 meant through hole.
    assert_ne!(fp.attributes & FP_THROUGH_HOLE, 0);
    // `~RST~` is the overbar syntax before 20210606.
    let pad = pad_of(&board, fp);
    assert_eq!(pad.net.as_deref(), Some("~{RST}"));
}

fn stock_dir() -> PathBuf {
    PathBuf::from("/usr/share/kicad-nightly/footprints")
}

/// KiCad's own library reads every footprint in it.
#[test]
fn every_stock_footprint_reads() {
    let root = stock_dir();
    if !root.is_dir() {
        eprintln!("skipped: {} is not installed", root.display());
        return;
    }
    let mut files: Vec<PathBuf> = Vec::new();
    for lib in std::fs::read_dir(&root).unwrap() {
        let lib = lib.unwrap().path();
        if lib.extension().is_some_and(|e| e == "pretty") {
            for file in std::fs::read_dir(&lib).unwrap() {
                let file = file.unwrap().path();
                if file.extension().is_some_and(|e| e == "kicad_mod") {
                    files.push(file);
                }
            }
        }
    }
    files.sort();
    assert!(!files.is_empty());
    let workers = 8;
    let failures: Vec<String> = std::thread::scope(|scope| {
        let chunk = files.len().div_ceil(workers);
        let handles: Vec<_> = files
            .chunks(chunk)
            .map(|part| {
                scope.spawn(move || {
                    let mut failed = Vec::new();
                    for file in part {
                        let text = std::fs::read_to_string(file).unwrap();
                        match read_footprint(&text) {
                            Ok(board) => {
                                let count = board
                                    .items()
                                    .filter(|(_, i)| matches!(i, BoardItem::Footprint(_)))
                                    .count();
                                if count != 1 {
                                    failed.push(format!("{}: {count} footprints", file.display()));
                                }
                            }
                            Err(e) => failed.push(format!("{}: {e}", file.display())),
                        }
                    }
                    failed
                })
            })
            .collect();
        handles
            .into_iter()
            .flat_map(|h| h.join().unwrap())
            .collect()
    });
    eprintln!("{} footprint files read", files.len());
    assert!(
        failures.is_empty(),
        "{} failed, the first 20:\n{}",
        failures.len(),
        failures[..failures.len().min(20)].join("\n")
    );
}
