// Ported from KiCad: none (the drill chart's file form; `qa/tests/pcbnew/test_drill_chart.cpp` is ported in `lf-board/tests/drill_chart.rs`) @ 2608f6001b
// Deliberate differences: KiCad has no test of its own for the drill chart's tokens; this reads every corpus board that holds one and checks the chart is typed, then reads and writes text of its own. A chart is rebuilt from the board's holes as it is read, so what comes back is compared as written text.
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_board::{
    Board, BoardChild, BoardItem, DrillChart, DrillChartFilter, GeneratedAlign, GeneratedUnits,
    PcbLayerId,
};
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

const LAYERS: &str = "(layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (5 \"F.SilkS\" user \"F.Silkscreen\") (7 \"B.SilkS\" user \"B.Silkscreen\") (17 \"Dwgs.User\" user \"User.Drawings\") (39 \"User.1\" user))";

fn board_text(body: &str) -> String {
    format!(
        "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")\n{LAYERS}\n{body})"
    )
}

const CELL: &str = "(table_cell \"1.00\" (span 1 1) (start 0 0) (end 20 5) (margins 0.5 0.5 0.5 0.5) (layer \"Dwgs.User\") (uuid \"00000000-0000-0000-0000-0000000000b1\") (effects (font (size 1 1) (thickness 0.15)) (justify left)) (knockout no))";

fn chart_text(extra: &str, layer: &str) -> String {
    format!(
        "(drill_chart (uuid \"00000000-0000-0000-0000-0000000000a1\") (layer \"{layer}\") {extra} (column_count 1) (border (external yes) (header yes) (stroke (width 0.15) (type default))) (separators (rows yes) (cols yes) (stroke (width 0.15) (type default))) (column_widths 20) (row_heights 5) (cells {CELL}))"
    )
}

fn charts(board: &Board) -> Vec<DrillChart> {
    board
        .items()
        .filter_map(|(_, item)| match item {
            BoardItem::DrillChart(c) => Some((**c).clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn drill_charts_are_typed_on_every_corpus_board() {
    let mut paths = Vec::new();
    boards_under(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad"),
        &mut paths,
    );
    let mut count = 0;
    for path in paths {
        let text = std::fs::read_to_string(&path).unwrap();
        if !text.contains("(drill_chart") {
            continue;
        }
        let board = read_board(&text).unwrap();
        for child in &board.children {
            if let BoardChild::Raw(node) = child {
                assert_ne!(node.head(), Some("drill_chart"), "{}", path.display());
            }
        }
        count += charts(&board).len();
    }
    assert!(count >= 1, "{count} drill charts");
}

/// The row keys and shapes a read rebuilds come back from a save and a load, which a rebuild
/// after a load needs to match the loaded rows against.
#[test]
fn row_keys_and_shapes_survive_a_save_and_a_load() {
    let via = "(via (at 0 0) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"B.Cu\") (uuid \"00000000-0000-0000-0000-0000000000d1\"))";
    let extra = "(row_keys (key 1 \"v1|d300000|s-|p1|L0-31|k0|m0:0:0:0/0:0:0:0\") (key 2 \"v1|d1143000\")) (row_shapes (column 0) (shape 1 0) (shape 2 1))";
    let text = board_text(&format!("{via}\n{}", chart_text(extra, "Dwgs.User")));
    let board = read_board(&text).unwrap();
    assert_eq!(board.raw_node_count(), 0);
    let chart = &charts(&board)[0];
    // The one hole size the board has.
    assert_eq!(
        chart.row_keys.values().collect::<Vec<_>>(),
        ["v1|d300000|s-|p1|L0-31|k0|m0:0:0:0/0:0:0:0"]
    );
    assert_eq!(chart.symbol_column, 0);
    assert_eq!(chart.row_shapes.get(&1), Some(&0));
    let written = write_board(&board).unwrap();
    let again = read_board(&written).unwrap();
    assert_eq!(charts(&again)[0].row_keys, chart.row_keys);
    assert_eq!(charts(&again)[0].row_shapes, chart.row_shapes);
    assert_eq!(write_board(&again).unwrap(), written);
}

/// What the reader would arrive at on its own isn't written: a chart nobody has reconfigured
/// is a handful of tokens.
#[test]
fn defaults_are_left_out_and_everything_else_is_kept() {
    let plain = read_board(&board_text(&chart_text("", "Dwgs.User"))).unwrap();
    let chart = &charts(&plain)[0];
    assert_eq!(chart.units, GeneratedUnits::Mm);
    assert_eq!(chart.precision, 3);
    assert_eq!(chart.filter, DrillChartFilter::default());
    assert!(chart.show_totals);
    let out = write_board(&plain).unwrap();
    for left_out in ["(units", "(precision", "(filter", "(totals", "(row_shapes"] {
        assert!(!out.contains(left_out), "{left_out}: {out}");
    }
    // The six default columns, none of them named or justified.
    assert_eq!(
        out.matches("(column\n").count() + out.matches("(column (id").count(),
        6
    );

    let extra = "(units inch) (precision 9) (column (id layer_span) (name \"SPAN\") (justify right) (width 4) (hide yes)) (column (id description)) (filter (plated no) (npth yes) (vias yes) (slots yes) (backdrill yes) (castellated no)) (totals no)";
    let board = read_board(&board_text(&chart_text(extra, "Dwgs.User"))).unwrap();
    let chart = &charts(&board)[0];
    assert_eq!(chart.units, GeneratedUnits::Inch);
    // `SetPrecision` clamps.
    assert_eq!(chart.precision, 6);
    assert_eq!(chart.columns.len(), 2);
    assert!(!chart.columns[0].visible);
    assert_eq!(chart.columns[0].heading, "SPAN");
    assert_eq!(chart.columns[0].align, GeneratedAlign::Right);
    assert_eq!(chart.columns[0].width, 4_000_000);
    assert!(!chart.filter.plated && !chart.filter.castellated);
    assert!(!chart.show_totals);
    let written = write_board(&board).unwrap();
    assert_eq!(
        write_board(&read_board(&written).unwrap()).unwrap(),
        written
    );
}

#[test]
fn a_bad_column_set_or_layer_is_refused() {
    // Only a column the schema doesn't know.
    let unknown = "(column (id colour))";
    assert!(read_board(&board_text(&chart_text(unknown, "Dwgs.User"))).is_err());
    // Every column hidden.
    let hidden = "(column (id symbol) (hide yes))";
    assert!(read_board(&board_text(&chart_text(hidden, "Dwgs.User"))).is_err());
    // No columns in the table.
    let none = chart_text("", "Dwgs.User").replace("(column_count 1)", "(column_count 0)");
    assert!(read_board(&board_text(&none)).is_err());
    // A manufacturing layer.
    assert!(read_board(&board_text(&chart_text("", "F.SilkS"))).is_err());
    // A repeated column keeps the first one.
    let repeat = "(column (id symbol) (width 1)) (column (id symbol) (width 2))";
    let board = read_board(&board_text(&chart_text(repeat, "Dwgs.User"))).unwrap();
    assert_eq!(charts(&board)[0].columns.len(), 1);
    assert_eq!(charts(&board)[0].columns[0].width, 1_000_000);
}

#[test]
fn a_group_member_drill_chart_resolves_and_adds_its_layer() {
    let group = "(group \"g\" (uuid \"00000000-0000-0000-0000-0000000000c1\") (members \"00000000-0000-0000-0000-0000000000a1\"))";
    let board = read_board(&board_text(&format!(
        "{}\n{group}",
        chart_text("", "User.1")
    )))
    .unwrap();
    assert_eq!(board.raw_node_count(), 0);
    let group_id = board
        .items()
        .find_map(|(id, item)| matches!(item, BoardItem::Group(_)).then_some(*id))
        .unwrap();
    let uuid = lf_board::Kiid::parse("00000000-0000-0000-0000-0000000000a1").unwrap();
    assert!(board.resolve_uuid(&uuid).is_some());
    assert!(board.item_layer_set(&group_id).contains(PcbLayerId::USER_1));
}

/// Two drill charts on one layer are written in `PCB_TABLE::Compare` order, as `cmp_drawings`
/// sorts a chart as the table it is: the narrower column first, whatever the UUIDs say. The
/// columns are as wide as the charts' authored widths, which a rebuild keeps as minimums.
#[test]
fn drill_charts_on_one_layer_are_written_in_table_order() {
    let chart = |uuid: &str, width: &str| {
        format!(
            "(drill_chart (uuid \"{uuid}\") (layer \"Dwgs.User\") (column (id symbol) (width {width})) (column_count 1) (border (external yes) (header yes) (stroke (width 0.15) (type default))) (separators (rows yes) (cols yes) (stroke (width 0.15) (type default))) (column_widths {width}) (row_heights 5) (cells {CELL}))"
        )
    };
    let wide = "00000000-0000-0000-0000-0000000000a1";
    let narrow = "00000000-0000-0000-0000-0000000000a2";
    let text = board_text(&format!("{}\n{}", chart(wide, "30"), chart(narrow, "20")));
    let written = write_board(&read_board(&text).unwrap()).unwrap();
    let (at_narrow, at_wide) = (written.find(narrow).unwrap(), written.find(wide).unwrap());
    assert!(at_narrow < at_wide, "{written}");
}
