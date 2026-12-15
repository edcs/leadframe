// Ported from KiCad: qa/tests/pcbnew/test_footprint_transform_sync.cpp (a table in a rotated footprint survives a save and load) @ 2608f6001b
// Deliberate differences: the KiCad case builds the table in memory and saves it through its test helpers; this builds the file text, and turns the footprint with the board operations. The cell address case lives with the table model.
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_board::{Board, BoardChild, BoardItem, ItemId, PcbLayerId, Table};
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

const LAYERS: &str = "(layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (5 \"F.SilkS\" user \"F.Silkscreen\") (7 \"B.SilkS\" user \"B.Silkscreen\"))";

fn board_text(body: &str) -> String {
    format!(
        "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")\n{LAYERS}\n{body})"
    )
}

const TABLE: &str = "(table (uuid \"00000000-0000-0000-0000-0000000000a1\") (layer \"F.SilkS\") (column_count 2) (border (external yes) (header yes) (stroke (width 0.1) (type solid))) (separators (rows yes) (cols yes) (stroke (width 0.1) (type solid))) (column_widths 20 10) (row_heights 5 5) (cells (table_cell \"left\" (span 1 1) (start 0 0) (end 20 5) (margins 0.5 0.5 0.5 0.5) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-0000000000b1\") (effects (font (size 1 1) (thickness 0.15)) (justify left))) (table_cell \"right\" (span 1 1) (start 20 0) (end 30 5) (margins 0.5 0.5 0.5 0.5) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-0000000000b2\") (effects (font (size 1 1) (thickness 0.15)) (justify left))) (table_cell \"c\" (span 1 1) (start 0 5) (end 20 10) (margins 0.5 0.5 0.5 0.5) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-0000000000b3\") (effects (font (size 1 1) (thickness 0.15)) (justify left))) (table_cell \"d\" (span 1 1) (start 20 5) (end 30 10) (margins 0.5 0.5 0.5 0.5) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-0000000000b4\") (effects (font (size 1 1) (thickness 0.15)) (justify left)))))";

fn footprint_text(at: &str) -> String {
    format!(
        "(footprint \"lib:fp\" (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-0000000000f1\") (at {at}) {TABLE})\n"
    )
}

fn tables(board: &Board) -> Vec<Table> {
    board
        .items()
        .filter_map(|(_, item)| match item {
            BoardItem::Table(t) => Some((**t).clone()),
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
fn tables_are_typed_on_every_corpus_board() {
    let mut paths = Vec::new();
    boards_under(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad"),
        &mut paths,
    );
    let mut count = 0;
    for path in paths {
        let text = std::fs::read_to_string(&path).unwrap();
        if !text.contains("(table") {
            continue;
        }
        let Ok(board) = read_board(&text) else {
            continue;
        };
        for child in &board.children {
            if let BoardChild::Raw(node) = child {
                assert_ne!(node.head(), Some("table"), "{}", path.display());
            }
        }
        count += tables(&board).len();
    }
    assert!(count >= 1, "{count} tables");
}

#[test]
fn a_board_table_writes_and_reads_back() {
    let board = read_board(&board_text(TABLE)).unwrap();
    assert_eq!(board.raw_node_count(), 0);
    let t = &tables(&board)[0];
    assert_eq!((t.col_count, t.row_count(), t.cells.len()), (2, 2, 4));
    assert_eq!(t.col_width(0), 20_000_000);
    assert_eq!(t.cells[1].text_box.text.text, "right");
    let written = write_board(&board).unwrap();
    assert!(written.contains("(table_cell \"left\""), "{written}");
    assert!(written.contains("(span 1 1)"));
    let again = read_board(&written).unwrap();
    assert_eq!(tables(&board), tables(&again));
}

/// A table's border with no width (-1, which `PCB_TABLE` draws without its outside edge,
/// pcb_table.cpp:759) is written as stored, `(width -0.000001)`, as `STROKE_PARAMS::Format`
/// writes `GetBorderStroke()`; the getter doesn't clamp the way a shape's does.
#[test]
fn a_table_border_with_no_width_keeps_it() {
    let text = TABLE.replacen(
        "(border (external yes) (header yes) (stroke (width 0.1)",
        "(border (external yes) (header yes) (stroke (width -0.000001)",
        1,
    );
    let board = read_board(&board_text(&text)).unwrap();
    assert_eq!(tables(&board)[0].border_stroke.width, -1);
    let written = write_board(&board).unwrap();
    assert!(written.contains("(width -0.000001)"), "{written}");
    let again = read_board(&written).unwrap();
    assert_eq!(tables(&board), tables(&again));
}

/// A cell that spans columns keeps its `span`, and a table that gives no UUID writes none.
#[test]
fn a_spanning_cell_and_a_missing_uuid_are_kept() {
    let text = TABLE
        .replace("(uuid \"00000000-0000-0000-0000-0000000000a1\") ", "")
        .replace("\"left\" (span 1 1)", "\"left\" (span 2 1)");
    let board = read_board(&board_text(&text)).unwrap();
    let t = &tables(&board)[0];
    assert_eq!(t.uuid, None);
    assert_eq!(t.cells[0].col_span, 2);
    let written = write_board(&board).unwrap();
    assert!(written.contains("(span 2 1)"));
    assert!(!written.contains("0000-0000-0000-0000000000a1"));
}

#[test]
fn an_unknown_table_token_is_refused() {
    let text = TABLE.replace("(column_count 2)", "(column_count 2) (bogus 1)");
    assert!(read_board(&board_text(&text)).is_err());
}

/// A table in a footprint turned by the board operations keeps its cell values through a save
/// and a load, to the unit.
#[test]
fn a_footprint_table_survives_a_turn_a_save_and_a_load() {
    let mut board = read_board(&board_text(&footprint_text("1.2345 -7.6543"))).unwrap();
    assert_eq!(board.raw_node_count(), 0);
    let id = the_footprint(&board);
    for deg in [90.0, 180.0, 270.0] {
        board.set_footprint_orientation(&id, EdaAngle(deg)).unwrap();
        let before = tables(&board);
        let again = read_board(&write_board(&board).unwrap()).unwrap();
        assert_eq!(before.len(), 1);
        assert_eq!(before, tables(&again), "{deg}");
    }
}

/// `PCB_TABLE::Flip` in a footprint: the cells of each row swap ends, the column widths
/// reverse, and the table goes to the other side's layer.
#[test]
fn flipping_a_footprint_reverses_its_table_columns() {
    let mut board = read_board(&board_text(&footprint_text("10 10"))).unwrap();
    let id = the_footprint(&board);
    board
        .flip_footprint(&id, Vector2I::new(0, 0), FlipDirection::TopBottom)
        .unwrap();
    let t = &tables(&board)[0];
    assert_eq!(t.layer, PcbLayerId::B_SILKS);
    assert!(
        t.cells
            .iter()
            .all(|c| c.text_box.shape.layer == PcbLayerId::B_SILKS)
    );
    assert_eq!((t.col_width(0), t.col_width(1)), (10_000_000, 20_000_000));
    let names: Vec<&str> = t
        .cells
        .iter()
        .map(|c| c.text_box.text.text.as_str())
        .collect();
    assert_eq!(names, ["right", "left", "d", "c"]);
}

/// A group names a table by its UUID: the member resolves, and the group's layers include the
/// table's.
#[test]
fn a_group_member_table_resolves_and_adds_its_layer() {
    let group = "(group \"g\" (uuid \"00000000-0000-0000-0000-0000000000c1\") (members \"00000000-0000-0000-0000-0000000000a1\"))";
    let board = read_board(&board_text(&format!("{TABLE}\n{group}"))).unwrap();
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
            .contains(PcbLayerId::F_SILKS)
    );
}
