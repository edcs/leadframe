// Ported from KiCad: qa/tests/pcbnew/test_footprint_load_save.cpp (FootprintFieldLockRoundTrip, FootprintUserFieldKeepsAutoThickness, LegacyFootprintPropertyTakesBoardDefaults) @ 2608f6001b
// Deliberate differences: the KiCad tests build a FOOTPRINT, save it and load it back; these start from the file text, check the typed items of the board model, and save and load through the reader and writer.
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_board::{Board, BoardChild, BoardItem, Field, Footprint, PcbLayerId};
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

fn vendor(sub: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad")
        .join(sub)
}

fn demo_boards() -> Vec<PathBuf> {
    let mut boards = Vec::new();
    boards_under(&vendor("demos"), &mut boards);
    boards.sort();
    boards
}

fn footprints(board: &Board) -> Vec<&Footprint> {
    board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) => match board.item(id) {
                Some(BoardItem::Footprint(fp)) => Some(&**fp),
                _ => None,
            },
            BoardChild::Raw(_) => None,
        })
        .collect()
}

fn field<'a>(board: &'a Board, fp: &Footprint, name: &str) -> Option<&'a Field> {
    fp.fields.iter().find_map(|id| match board.item(id) {
        Some(BoardItem::Field(f)) if f.name() == name => Some(&**f),
        _ => None,
    })
}

/// Footprints are typed on every demo board: none is a raw node, every field and drawing is a
/// typed item with nothing raw inside it, and a footprint keeps no raw child.
#[test]
fn footprints_typed() {
    let boards = demo_boards();
    assert!(!boards.is_empty(), "no demo boards found");
    let (mut count, mut fields, mut drawings, mut pads) = (0, 0, 0, 0);
    for path in &boards {
        let text = std::fs::read_to_string(path).unwrap();
        let board = read_board(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        for child in &board.children {
            if let BoardChild::Raw(node) = child {
                let head = node.head().unwrap_or("");
                assert!(
                    !matches!(head, "footprint" | "module"),
                    "{}: `{head}` is still a raw node",
                    path.display()
                );
            }
        }
        for fp in footprints(&board) {
            count += 1;
            assert!(
                fp.raw.is_empty(),
                "{}: footprint {} keeps a child raw",
                path.display(),
                fp.fpid.format()
            );
            pads += fp.pads.len();
            for id in fp.fields.iter().chain(&fp.drawings).chain(&fp.pads) {
                let item = board.item(id).expect("a footprint child is in the arena");
                assert_eq!(item.raw_node_count(), 0);
                match item {
                    BoardItem::Field(_) => fields += 1,
                    BoardItem::Pad(_) => {}
                    _ => drawings += 1,
                }
            }
            // Every footprint has its four mandatory fields.
            for name in ["Reference", "Value", "Datasheet", "Description"] {
                assert!(
                    field(&board, fp, name).is_some(),
                    "{}: footprint {} has no {name}",
                    path.display(),
                    fp.fpid.format()
                );
            }
        }
    }
    assert!(
        count > 0 && drawings > 0 && pads > 0,
        "{count} footprints, {fields} fields, {drawings} drawings, {pads} pads"
    );
}

/// A board in the current file layout with one footprint holding `children`.
fn board_with_footprint(children: &str) -> String {
    format!(
        "(kicad_pcb\n\t(version 20261031)\n\t(generator \"pcbnew\")\n\t(generator_version \"10.99\")\n\t(general\n\t\t(thickness 1.6)\n\t)\n\t(paper \"A4\")\n\t(layers\n\t\t(0 \"F.Cu\" signal)\n\t\t(2 \"B.Cu\" signal)\n\t\t(5 \"F.SilkS\" user \"F.Silkscreen\")\n\t\t(35 \"F.Fab\" user)\n\t)\n\t(footprint \"Lib:Part\"\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"00000000-0000-0000-0000-000000000001\")\n\t\t(transform\n\t\t\t(translate 20 0)\n\t\t\t(rotate 0)\n\t\t\t(scale 1 1)\n\t\t)\n{children}\t)\n)\n"
    )
}

fn saved_and_loaded(text: &str) -> Board {
    let board = read_board(text).unwrap();
    read_board(&write_board(&board).unwrap()).unwrap()
}

/// A locked field, a locked user field and a locked footprint text keep their locks through
/// a save and load.
#[test]
fn footprint_field_lock_round_trip() {
    let board = saved_and_loaded(&board_with_footprint(
        "\t\t(property \"Reference\" \"U1\"\n\t\t\t(locked yes)\n\t\t\t(at 0 0 0)\n\t\t\t(layer \"F.SilkS\")\n\t\t\t(effects\n\t\t\t\t(font\n\t\t\t\t\t(size 1 1)\n\t\t\t\t)\n\t\t\t)\n\t\t)\n\t\t(property \"Label\" \"BezelSW0\"\n\t\t\t(locked yes)\n\t\t\t(at 0 0 0)\n\t\t\t(layer \"F.SilkS\")\n\t\t\t(effects\n\t\t\t\t(font\n\t\t\t\t\t(size 1 1)\n\t\t\t\t)\n\t\t\t)\n\t\t)\n\t\t(fp_text user \"fp text\"\n\t\t\t(locked yes)\n\t\t\t(at 0 0 0)\n\t\t\t(layer \"F.SilkS\")\n\t\t\t(effects\n\t\t\t\t(font\n\t\t\t\t\t(size 1 1)\n\t\t\t\t)\n\t\t\t)\n\t\t)\n",
    ));
    let fp = footprints(&board)[0];
    assert!(field(&board, fp, "Reference").unwrap().text.locked);
    assert!(field(&board, fp, "Label").unwrap().text.locked);
    let mut texts = 0;
    for id in &fp.drawings {
        if let Some(BoardItem::Text(t)) = board.item(id) {
            texts += 1;
            assert!(t.locked);
        }
    }
    assert_eq!(texts, 1);
}

/// A user field with no thickness token keeps auto thickness through a save and load, even
/// when the board's default thickness for its layer isn't zero.
#[test]
fn footprint_user_field_keeps_auto_thickness() {
    let text = board_with_footprint(
        "\t\t(property \"Label\" \"BezelSW0\"\n\t\t\t(at 0 0 0)\n\t\t\t(layer \"F.SilkS\")\n\t\t\t(effects\n\t\t\t\t(font\n\t\t\t\t\t(size 1 1)\n\t\t\t\t)\n\t\t\t)\n\t\t)\n",
    );
    let text = text.replace(
        "\t(footprint",
        "\t(setup\n\t\t(pad_to_mask_clearance 0)\n\t)\n\t(footprint",
    );
    let mut board = read_board(&text).unwrap();
    // Auto thickness only differs from the board default when that default is not zero.
    board.design_settings.legacy.text_thickness[0] = 150_000;
    let fp = footprints(&board)[0];
    assert!(
        field(&board, fp, "Label")
            .unwrap()
            .text
            .text
            .auto_thickness()
    );
    let restored = saved_and_loaded(&write_board(&board).unwrap());
    let fp = footprints(&restored)[0];
    assert!(
        field(&restored, fp, "Label")
            .unwrap()
            .text
            .text
            .auto_thickness()
    );
}

/// A legacy property carries no effects at all, so the board defaults are the only style it
/// can get.
#[test]
fn legacy_footprint_property_takes_board_defaults() {
    let text = std::fs::read_to_string(vendor("qa/data/pcbnew/custom_fields.kicad_pcb")).unwrap();
    let board = read_board(&text).unwrap();
    let fp = footprints(&board)[0];
    let f = field(&board, fp, "myfield").expect("myfield");
    assert_eq!(f.text.layer, PcbLayerId::F_FAB);
    assert!(!f.text.text.auto_thickness());
    // F.Fab is the fab layer class.
    assert_eq!(
        f.text.text.attributes.stroke_width,
        board.design_settings.legacy.text_thickness[4]
    );
    // A legacy property is hidden: it had no effects to say otherwise.
    assert!(!f.text.text.visible);
}

/// Boards with a footprint dimension whose text position `Update` doesn't work out again (an
/// aligned dimension in manual text mode, or a radial one). KiCad writes a dimension's text
/// in the board frame and reads it back as the library frame, so such a text moves on every
/// save and load, here as in KiCad.
const MOVING_DIMENSION_TEXT: [&str; 2] = [
    "jetson-agx-thor-baseboard.kicad_pcb",
    "RoyalBlue54L-NFC-Antenna.kicad_pcb",
];

/// The text with the position of each dimension's text masked: KiCad moves that on every save
/// and load of a dimension it doesn't work out again, so that is the one place a second save
/// may differ.
fn without_dimension_text_at(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    // The tab depth of the open dimension, and whether its text has started.
    let mut dimension: Option<usize> = None;
    let mut in_text = false;
    for line in text.lines() {
        let depth = line.len() - line.trim_start_matches('\t').len();
        let trimmed = line.trim_start_matches('\t');
        match dimension {
            None if trimmed == "(dimension" => dimension = Some(depth),
            Some(d) if depth == d && trimmed == ")" => {
                dimension = None;
                in_text = false;
            }
            Some(_) if trimmed.starts_with("(gr_text") => in_text = true,
            _ => {}
        }
        if in_text && trimmed.starts_with("(at ") {
            out.push_str(&line[..depth]);
            out.push_str("(at masked)\n");
            in_text = false;
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// What the board writer writes reads back and writes again unchanged: footprints are written
/// in the library frame they are read in.
#[test]
fn written_footprints_write_back_unchanged() {
    let mut checked = 0;
    for path in demo_boards() {
        let text = std::fs::read_to_string(&path).unwrap();
        // An old board with raw items left can't be written in the current version.
        let Ok(once) = write_board(&read_board(&text).unwrap()) else {
            continue;
        };
        let twice = write_board(&read_board(&once).unwrap()).unwrap();
        if MOVING_DIMENSION_TEXT.iter().any(|n| path.ends_with(n)) {
            assert_eq!(
                without_dimension_text_at(&once),
                without_dimension_text_at(&twice),
                "{}",
                path.display()
            );
        } else {
            assert_eq!(once, twice, "{}", path.display());
        }
        checked += 1;
    }
    assert!(checked > 0, "no demo board could be written");
}

/// Older files write a model's `hide` as a bare token, and the footprint still reads.
#[test]
fn model_with_a_bare_hide_reads() {
    let text = "(kicad_pcb (version 20230620) (generator pcbnew)\n  (footprint \"R\" (layer \"F.Cu\")\n    (at 1 2)\n    (model \"a.wrl\" hide (offset (xyz 0 0 0)))\n  )\n)\n";
    let board = read_board(text).unwrap();
    let fp = footprints(&board)[0];
    assert_eq!(fp.models.len(), 1);
    assert!(!fp.models[0].show);
}
