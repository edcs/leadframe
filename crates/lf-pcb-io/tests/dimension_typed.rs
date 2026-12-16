// Ported from KiCad: qa/tests/pcbnew/test_footprint_transform_sync.cpp (dimensions follow their footprint through a save and a load), qa/tests/pcbnew/test_dimension_zero_suppression.cpp (with the model) @ 2608f6001b
// Deliberate differences: the KiCad cases build the dimensions in memory; these build the file text, and turn the footprint with the board operations. `test_odb_dimension_export.cpp` checks an export Leadframe doesn't have, so it isn't ported.
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_board::{Board, BoardChild, BoardItem, Dimension, DimensionKind, ItemId, PcbLayerId};
use lf_geom::{EdaAngle, FlipDirection, Vector2I};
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

const LAYERS: &str = "(layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (5 \"F.SilkS\" user \"F.Silkscreen\") (7 \"B.SilkS\" user \"B.Silkscreen\") (17 \"Dwgs.User\" user \"User.Drawings\"))";

fn board_text(body: &str) -> String {
    format!(
        "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")\n{LAYERS}\n{body})"
    )
}

const ALIGNED: &str = "(dimension (type aligned) (layer \"Dwgs.User\") (uuid \"00000000-0000-0000-0000-0000000000a1\") (pts (xy 10 20) (xy 30 20)) (height 5) (format (prefix \"\") (suffix \"\") (units 2) (units_format 1) (precision 3)) (style (thickness 0.1) (arrow_length 1.27) (text_position_mode 0) (arrow_direction outward) (extension_height 0.58642) (extension_offset 0) (keep_text_aligned yes)) (gr_text \"stale\" (at 0 0 0) (layer \"Dwgs.User\") (uuid \"00000000-0000-0000-0000-0000000000a1\") (effects (font (size 1 1) (thickness 0.15)))))";

fn dimensions(board: &Board) -> Vec<Dimension> {
    board
        .items()
        .filter_map(|(_, item)| match item {
            BoardItem::Dimension(d) => Some((**d).clone()),
            _ => None,
        })
        .collect()
}

fn the_footprint(board: &Board) -> ItemId {
    board
        .children
        .iter()
        .find_map(|c| match c {
            BoardChild::Item(id) if matches!(board.item(id), Some(BoardItem::Footprint(_))) => {
                Some(*id)
            }
            _ => None,
        })
        .unwrap()
}

#[test]
fn dimensions_are_typed_on_every_corpus_board() {
    let mut paths = Vec::new();
    boards_under(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad"),
        &mut paths,
    );
    let (mut count, mut in_footprints) = (0, 0);
    for path in paths {
        let text = std::fs::read_to_string(&path).unwrap();
        if !text.contains("(dimension") {
            continue;
        }
        let Ok(board) = read_board(&text) else {
            continue;
        };
        // Only a dimension in the format before 6.0 is still raw.
        for child in &board.children {
            if let BoardChild::Raw(node) = child
                && node.head() == Some("dimension")
            {
                assert!(
                    node.children().iter().any(|c| c.head() == Some("width")),
                    "{}",
                    path.display()
                );
            }
        }
        for (_, item) in board.items() {
            if let BoardItem::Footprint(fp) = item {
                assert!(fp.raw.is_empty(), "{}", path.display());
                in_footprints += fp
                    .drawings
                    .iter()
                    .filter(|d| matches!(board.item(d), Some(BoardItem::Dimension(_))))
                    .count();
            }
        }
        count += dimensions(&board).len();
    }
    assert!(count >= 100, "{count} dimensions");
    assert!(in_footprints >= 5, "{in_footprints} in footprints");
}

/// The text a dimension shows, and where it sits, are worked out again from its geometry,
/// whatever the file said.
#[test]
fn a_board_dimension_works_out_its_text_and_writes_back() {
    let board = read_board(&board_text(ALIGNED)).unwrap();
    assert_eq!(board.raw_node_count(), 0);
    let d = &dimensions(&board)[0];
    assert_eq!(d.kind, DimensionKind::Aligned);
    assert_eq!(d.measured_value, 20_000_000);
    assert_eq!(d.text.text.text, "20.000 mm");
    // Outside the crossbar, which is 5 mm above the line.
    assert_eq!(d.text.text.pos.x, 20_000_000);
    let written = write_board(&board).unwrap();
    assert!(written.contains("(gr_text \"20.000 mm\""), "{written}");
    assert_eq!(
        dimensions(&read_board(&written).unwrap()),
        dimensions(&board)
    );
}

#[test]
fn the_dimension_and_its_text_share_one_uuid_and_a_center_has_no_text() {
    let center = "(dimension (type center) (layer \"Dwgs.User\") (uuid \"00000000-0000-0000-0000-0000000000a2\") (pts (xy 10 10) (xy 15 10)) (style (thickness 0.1) (arrow_length 1.27) (text_position_mode 0) (extension_offset 0)))";
    let board = read_board(&board_text(&format!("{ALIGNED}\n{center}"))).unwrap();
    let out = write_board(&board).unwrap();
    assert_eq!(out.matches("0000-0000-0000-0000000000a1").count(), 2);
    assert_eq!(out.matches("(gr_text").count(), 1);
    let c = dimensions(&board)
        .into_iter()
        .find(|d| d.kind == DimensionKind::Center)
        .unwrap();
    assert_eq!(c.text.text.pos, Vector2I::new(10_000_000, 10_000_000));
}

/// A dimension in the format before 6.0 stays raw, in its place.
#[test]
fn a_legacy_dimension_stays_raw() {
    let legacy = "(dimension 5 (width 0.15) (layer \"Dwgs.User\") (gr_text \"5.0 mm\" (at 1 2) (layer \"Dwgs.User\") (effects (font (size 1 1) (thickness 0.15)))) (feature1 (pts (xy 0 0) (xy 0 1))) (feature2 (pts (xy 5 0) (xy 5 1))))";
    let board = read_board(&board_text(legacy)).unwrap();
    assert_eq!(board.raw_node_count(), 1);
    assert!(dimensions(&board).is_empty());
}

#[test]
fn an_unknown_dimension_type_or_token_is_refused() {
    let bad_type = ALIGNED.replace("(type aligned)", "(type diagonal)");
    assert!(read_board(&board_text(&bad_type)).is_err());
    let bad_token = ALIGNED.replace("(height 5)", "(height 5) (bogus 1)");
    assert!(read_board(&board_text(&bad_token)).is_err());
    let bad_style = ALIGNED.replace("(thickness 0.1)", "(thickness 0.1) (text_frame 1)");
    assert!(
        read_board(&board_text(&bad_style)).is_err(),
        "only a leader takes text_frame"
    );
    // A flag older files write bare.
    let bare = ALIGNED.replace("(keep_text_aligned yes)", "keep_text_aligned");
    assert_eq!(read_board(&board_text(&bare)).unwrap().raw_node_count(), 0);
}

fn footprint_with(at: &str, dim: &str) -> String {
    board_text(&format!(
        "(footprint \"lib:fp\" (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-0000000000f1\") (at {at}) {dim})\n"
    ))
}

/// A dimension in a footprint stays where its footprint puts it through every turn, a save
/// and a load.
#[test]
fn a_footprint_dimension_survives_a_turn_a_save_and_a_load() {
    let mut board = read_board(&footprint_with("1.2345 -7.6543", ALIGNED)).unwrap();
    assert_eq!(board.raw_node_count(), 0);
    let id = the_footprint(&board);
    for deg in [90.0, 180.0, 270.0, 30.0] {
        board.set_footprint_orientation(&id, EdaAngle(deg)).unwrap();
        let again = read_board(&write_board(&board).unwrap()).unwrap();
        let (before, after) = (dimensions(&board), dimensions(&again));
        assert_eq!(before.len(), 1);
        // The file holds board values, which a reading turns into library ones: one unit of
        // rounding can differ.
        assert!(
            before[0].measured_value.abs_diff(after[0].measured_value) <= 1,
            "{deg}"
        );
        assert_eq!(before[0].text.text.text, after[0].text.text.text, "{deg}");
    }
}

/// Moving a footprint moves its dimension's points and text with it.
#[test]
fn a_footprint_dimension_moves_with_its_footprint() {
    let mut board = read_board(&footprint_with("0 0", ALIGNED)).unwrap();
    let id = the_footprint(&board);
    let before = dimensions(&board)[0].clone();
    board
        .move_footprint(&id, Vector2I::new(5_000_000, 3_000_000))
        .unwrap();
    let after = dimensions(&board)[0].clone();
    // The library points don't change, and the text is placed again from the moved board
    // points.
    assert_eq!(before.start, after.start);
    let t = match board.item(&id) {
        Some(BoardItem::Footprint(fp)) => fp.transform,
        _ => unreachable!(),
    };
    assert_eq!(
        after.text_pos(Some(&t)),
        before.text_pos(None) + Vector2I::new(5_000_000, 3_000_000)
    );
}

/// A flip mirrors the dimension's library points, takes the opposite layer, and keeps its
/// measured value.
#[test]
fn flipping_a_footprint_flips_its_dimension() {
    let dim = ALIGNED.replace("\"Dwgs.User\"", "\"F.SilkS\"");
    let mut board = read_board(&footprint_with("10 10", &dim)).unwrap();
    let id = the_footprint(&board);
    let before = dimensions(&board)[0].clone();
    board
        .flip_footprint(&id, Vector2I::new(0, 0), FlipDirection::TopBottom)
        .unwrap();
    let after = dimensions(&board)[0].clone();
    assert_eq!(after.text.layer, PcbLayerId::B_SILKS);
    assert_eq!(after.measured_value, before.measured_value);
    assert_eq!(after.height, -before.height);
    assert_eq!(after.start.y, -before.start.y);
    let again = read_board(&write_board(&board).unwrap()).unwrap();
    assert_eq!(dimensions(&again)[0].text.layer, PcbLayerId::B_SILKS);
}

/// A group names a dimension by its UUID: the member resolves and adds its layer.
#[test]
fn a_group_member_dimension_resolves_and_adds_its_layer() {
    let group = "(group \"g\" (uuid \"00000000-0000-0000-0000-0000000000c1\") (members \"00000000-0000-0000-0000-0000000000a1\"))";
    let board = read_board(&board_text(&format!("{ALIGNED}\n{group}"))).unwrap();
    assert_eq!(board.raw_node_count(), 0);
    let group_id = board
        .items()
        .find_map(|(id, item)| matches!(item, BoardItem::Group(_)).then_some(*id))
        .unwrap();
    let uuid = lf_board::Kiid::parse("00000000-0000-0000-0000-0000000000a1").unwrap();
    assert!(board.resolve_uuid(&uuid).is_some());
    assert!(
        board
            .item_layer_set(&group_id)
            .contains(PcbLayerId::DWGS_USER)
    );
}
