// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (format( const PCB_GENERATED_TABLE* ), formatGeneratedTableExtras) @ 2608f6001b
// Deliberate differences: KiCad prints to the output formatter; this builds the node and the board writer prettifies the whole tree. A chart without a UUID writes none, where KiCad writes the one it made up. Only the drill chart is written: the stackup table has no model yet.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `drill_chart`.

use lf_board::{DrillChart, DrillChartFilter, GeneratedColumn, GeneratedUnits};
use lf_sexpr::Node;

use super::eda_text::{format_layer, format_uuid};
use super::header::{boolean, list, num, sym, text};
use super::pcb_table::format_table_data;

/// `format( const PCB_GENERATED_TABLE* )` for a drill chart.
pub(crate) fn format_drill_chart(chart: &DrillChart) -> Node {
    let mut items = vec![sym("drill_chart")];
    if let Some(uuid) = &chart.table.uuid {
        items.push(format_uuid(uuid));
    }
    if chart.table.locked {
        items.push(boolean("locked", true));
    }
    items.push(format_layer(chart.table.layer, false));

    // Anything the reader would arrive at on its own is left out.
    if chart.units != lf_board::DRILL_CHART_DEFAULT_UNITS {
        items.push(list("units", vec![sym(GeneratedUnits::token(chart.units))]));
    }
    if chart.precision != lf_board::DRILL_CHART_DEFAULT_PRECISION {
        items.push(list(
            "precision",
            vec![Node::Number(chart.precision.to_string())],
        ));
    }

    for col in &chart.columns {
        items.push(format_column(col));
    }

    if !chart.row_keys.is_empty() {
        let keys = chart
            .row_keys
            .iter()
            .map(|(row, key)| list("key", vec![Node::Number(row.to_string()), text(key)]))
            .collect();
        items.push(list("row_keys", keys));
    }

    if chart.filter != DrillChartFilter::default() {
        let f = &chart.filter;
        items.push(list(
            "filter",
            vec![
                boolean("plated", f.plated),
                boolean("npth", f.non_plated),
                boolean("vias", f.vias),
                boolean("slots", f.slots),
                boolean("backdrill", f.backdrills),
                boolean("castellated", f.castellated),
            ],
        ));
    }
    // `DRILL_CHART_TEMPLATE::MakeDefault().GetShowTotals()` is true.
    if !chart.show_totals {
        items.push(boolean("totals", chart.show_totals));
    }
    if chart.symbol_column >= 0 && !chart.row_shapes.is_empty() {
        // Generated payload, like the cell text: a shape mark has no text of its own.
        let mut shapes = vec![list(
            "column",
            vec![Node::Number(chart.symbol_column.to_string())],
        )];
        for (row, shape) in &chart.row_shapes {
            shapes.push(list(
                "shape",
                vec![
                    Node::Number(row.to_string()),
                    Node::Number(shape.to_string()),
                ],
            ));
        }
        items.push(list("row_shapes", shapes));
    }

    format_table_data(&chart.table, None, &mut items);
    Node::List(items)
}

/// One `(column ...)`.
fn format_column(col: &GeneratedColumn) -> Node {
    let def = lf_board::find_column(col.id);
    let mut items = vec![list("id", vec![sym(lf_board::column_token(col.id))])];
    // Compared against the def's own literal, so a heading written under one language reads
    // back unchanged under another.
    if def.is_none_or(|d| col.heading != d.heading) {
        items.push(list("name", vec![text(&col.heading)]));
    }
    if def.is_none_or(|d| col.align != d.align) {
        items.push(list("justify", vec![sym(col.align.token())]));
    }
    if col.width > 0 {
        items.push(list("width", vec![num(col.width)]));
    }
    if !col.visible {
        items.push(boolean("hide", true));
    }
    list("column", items)
}
