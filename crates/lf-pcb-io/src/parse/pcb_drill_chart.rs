// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parseGeneratedTable, parseGeneratedTableExtra) @ 2608f6001b
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". A token KiCad skips with `skipCurrent` is skipped here whatever it holds. Only the drill chart is read: the stackup table has no model yet, so it stays raw. The cells are kept as the file gave them, as KiCad's parser keeps them: a save, an edit and a plot rebuild them from the board's holes (`RefreshGeneratedTables`).
// SPDX-License-Identifier: GPL-3.0-or-later

//! `drill_chart`.

use lf_board::{
    DRILL_CHART_COLUMNS, DrillChart, GeneratedAlign, GeneratedColumn, GeneratedUnits,
    is_documentation_layer,
};
use lf_sexpr::Node;

use super::ReadContext;
use super::header::{bad, child_list, end, int, symbol_or_number, units};
use super::item_tokens::{parse_board_item_layer, parse_bool, parse_uuid};
use super::pcb_table::parse_table_body_token;
use crate::reader::ReadError;

/// `parseGeneratedTable` for a drill chart.
pub(crate) fn parse_pcb_drill_chart(
    node: &Node,
    ctx: &mut ReadContext,
) -> Result<DrillChart, ReadError> {
    let section = "drill_chart";
    let mut chart = DrillChart::default();
    // The file's columns replace the defaults a new chart starts with rather than adding to them.
    let mut columns: Vec<GeneratedColumn> = Vec::new();

    for child in node.children() {
        let (head, a) = child_list(child, section)?;
        match head {
            "uuid" => chart.table.uuid = parse_uuid(a, section)?,
            "locked" => chart.table.locked = parse_bool(a, section)?,
            "layer" => {
                let layer = parse_board_item_layer(a, ctx, section)?;
                chart.table.set_layer(layer);
            }
            "units" => {
                let token = symbol_or_number(a.first(), section, "units")?;
                if let Some(units) = GeneratedUnits::from_token(&token) {
                    chart.units = units;
                }
                end(a, 1, section)?;
            }
            "precision" => {
                // `SetPrecision` clamps: the value reaches a `%.*f` format.
                chart.precision = int(a.first(), section, "generated table precision")?.clamp(0, 6);
                end(a, 1, section)?;
            }
            "column" => columns.push(parse_column(a, section)?),
            "row_keys" => {
                for child in a {
                    let (head, b) = child_list(child, section)?;
                    if head == "key" {
                        let row = int(b.first(), section, "row key row")?;
                        let key = symbol_or_number(b.get(1), section, "row key")?;
                        end(b, 2, section)?;
                        chart.row_keys.insert(row, key);
                    } else {
                        end(b, 0, section)?;
                    }
                }
            }
            "filter" => {
                for child in a {
                    let (head, b) = child_list(child, section)?;
                    let filter = &mut chart.filter;
                    match head {
                        "plated" => filter.plated = parse_bool(b, section)?,
                        "npth" => filter.non_plated = parse_bool(b, section)?,
                        "vias" => filter.vias = parse_bool(b, section)?,
                        "slots" => filter.slots = parse_bool(b, section)?,
                        "backdrill" => filter.backdrills = parse_bool(b, section)?,
                        "castellated" => filter.castellated = parse_bool(b, section)?,
                        // `skipCurrent`.
                        _ => {}
                    }
                }
            }
            "totals" => chart.show_totals = parse_bool(a, section)?,
            "row_shapes" => {
                for child in a {
                    let (head, b) = child_list(child, section)?;
                    match head {
                        "column" => {
                            chart.symbol_column = int(b.first(), section, "symbol column")?;
                            end(b, 1, section)?;
                        }
                        "shape" => {
                            let row = int(b.first(), section, "row shape row")?;
                            let shape = int(b.get(1), section, "row shape index")?;
                            end(b, 2, section)?;
                            chart.row_shapes.insert(row, shape);
                        }
                        _ => end(b, 0, section)?,
                    }
                }
            }
            // A generated table is a table, so whatever is left is the geometry and cells it
            // shares with one rather than something to skip.
            // A token that isn't the table's either is skipped, as `skipCurrent` does.
            _ => {
                parse_table_body_token(&mut chart.table, head, a, ctx, None, false, section)?;
            }
        }
    }

    if columns.is_empty() {
        columns = lf_board::DrillChart::default().columns;
    }
    // No columns leaves every later consumer dividing by the column count. Repeats and
    // implausible widths reach table geometry.
    if chart.table.col_count < 1
        || !lf_board::validate_columns(&mut columns)
        || !columns.iter().any(|c| c.visible)
    {
        return Err(bad(section, "Invalid drill chart: bad column set"));
    }
    chart.columns = columns;

    // Manufacturing inputs that table artwork would corrupt rather than document.
    if !is_documentation_layer(chart.table.layer) {
        return Err(bad(
            section,
            "Invalid drill chart: not on a documentation layer",
        ));
    }
    Ok(chart)
}

/// One `(column ...)`.
fn parse_column(args: &[Node], section: &str) -> Result<GeneratedColumn, ReadError> {
    // Not a schema's first id, or an unrecognized id token that never sets it would become a
    // real column instead of being dropped as the unknown id it is.
    let mut col = GeneratedColumn {
        id: -1,
        ..GeneratedColumn::default()
    };
    for child in args {
        let (head, a) = child_list(child, section)?;
        match head {
            "id" => {
                let token = symbol_or_number(a.first(), section, "column id")?;
                if let Some(id) = lf_board::find_column_token(&token) {
                    // The writer's own default is this literal, so a heading it left out
                    // reads back the same whatever language is active now.
                    let def = &DRILL_CHART_COLUMNS[id as usize];
                    col.id = id;
                    col.heading = def.heading.to_string();
                    col.align = def.align;
                }
                end(a, 1, section)?;
            }
            "name" => {
                col.heading = symbol_or_number(a.first(), section, "column name")?;
                end(a, 1, section)?;
            }
            "justify" => {
                let token = symbol_or_number(a.first(), section, "column justification")?;
                if let Some(align) = GeneratedAlign::from_token(&token) {
                    col.align = align;
                }
                end(a, 1, section)?;
            }
            "width" => {
                col.width = units(a.first(), section, "generated table column width")?;
                end(a, 1, section)?;
            }
            "hide" => col.visible = !parse_bool(a, section)?,
            // `skipCurrent`.
            _ => {}
        }
    }
    Ok(col)
}
