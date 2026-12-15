// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (format( const PCB_TABLE* ), formatTableData) @ 2608f6001b
// Deliberate differences: KiCad prints to the output formatter; this builds the node and the board writer prettifies the whole tree. A table without a UUID writes none, where KiCad writes the one it made up. `format_table_data` is the part a drill chart shares.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `table`.

use lf_board::Table;
use lf_geom::TransformTrs;
use lf_sexpr::Node;

use super::eda_text::{format_custom_properties, format_layer, format_uuid};
use super::header::{boolean, list, num, sym};
use super::pcb_shape::format_stroke;
use super::pcb_text::format_table_cell;

/// `format( const PCB_TABLE* )`. `fp` places a table that is in a footprint.
pub(crate) fn format_table(table: &Table, fp: Option<&TransformTrs>) -> Node {
    let mut items = vec![sym("table")];
    if let Some(uuid) = &table.uuid {
        items.push(format_uuid(uuid));
    }
    if table.locked {
        items.push(boolean("locked", true));
    }
    items.push(format_layer(table.layer, false));
    format_table_data(table, fp, &mut items);
    Node::List(items)
}

/// `formatTableData`: the geometry and cells, without identity.
pub(crate) fn format_table_data(table: &Table, fp: Option<&TransformTrs>, items: &mut Vec<Node>) {
    items.push(list(
        "column_count",
        vec![Node::Number(table.col_count.to_string())],
    ));

    let mut border = vec![
        boolean("external", table.stroke_external),
        boolean("header", table.stroke_header_separator),
    ];
    if table.stroke_external || table.stroke_header_separator {
        border.push(format_stroke(&table.border_stroke));
    }
    items.push(list("border", border));

    let mut separators = vec![
        boolean("rows", table.stroke_rows),
        boolean("cols", table.stroke_columns),
    ];
    if table.stroke_rows || table.stroke_columns {
        separators.push(format_stroke(&table.separators_stroke));
    }
    items.push(list("separators", separators));

    items.push(list(
        "column_widths",
        (0..table.col_count)
            .map(|col| num(table.col_width(col)))
            .collect(),
    ));
    items.push(list(
        "row_heights",
        (0..table.row_count())
            .map(|row| num(table.row_height(row)))
            .collect(),
    ));
    items.push(list(
        "cells",
        table
            .cells
            .iter()
            .map(|cell| format_table_cell(cell, fp))
            .collect(),
    ));
    format_custom_properties(&table.custom_properties, items);
}
