// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parsePCB_TABLE, parseTableBody, parseTableBodyToken, parsePCB_TABLECELL) @ 2608f6001b
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". A cell is a text box read as `parseTextBoxContent` reads one, and its text is as the file gave it, relative to the footprint inside one, as for a text box. `parseTableBodyToken` is shared with the drill chart, which takes the table body without its identity, so it is here as `parse_table_body_token`.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `table`.

use lf_board::{LineStyle, Stroke, Table, TableCell};
use lf_sexpr::Node;

use super::ReadContext;
use super::header::{bad, child_list, end, int, units};
use super::item_tokens::{parse_board_item_layer, parse_bool, parse_custom_property, parse_uuid};
use super::pcb_textbox::parse_pcb_tablecell;
use super::stroke_params::parse_stroke;
use crate::reader::ReadError;

/// `parsePCB_TABLE`. `fp_flipped` is `Some` inside a footprint: whether the footprint is on
/// the back, which cells start mirrored for.
pub(crate) fn parse_pcb_table(
    node: &Node,
    ctx: &mut ReadContext,
    fp_flipped: Option<bool>,
) -> Result<Table, ReadError> {
    let section = "table";
    let mut table = Table::default();
    for child in node.children() {
        let (head, a) = child_list(child, section)?;
        if !parse_table_body_token(&mut table, head, a, ctx, fp_flipped, true, section)? {
            return Err(bad(
                section,
                "expecting columns, layer, col_widths, row_heights, border, separators, header or cells",
            ));
        }
    }
    Ok(table)
}

/// `parseTableBodyToken`: one token of a table body. `false` for a token it doesn't know.
pub(crate) fn parse_table_body_token(
    table: &mut Table,
    head: &str,
    a: &[Node],
    ctx: &mut ReadContext,
    fp_flipped: Option<bool>,
    allow_identity: bool,
    section: &str,
) -> Result<bool, ReadError> {
    let identity = |allowed: bool| -> Result<(), ReadError> {
        if allowed {
            Ok(())
        } else {
            Err(bad(section, "expecting table geometry without identity"))
        }
    };
    match head {
        "column_count" => {
            table.col_count = int(a.first(), section, "column count")?;
            end(a, 1, section)?;
        }
        "uuid" => {
            identity(allow_identity)?;
            table.uuid = parse_uuid(a, section)?;
        }
        "locked" => {
            identity(allow_identity)?;
            table.locked = parse_bool(a, section)?;
        }
        // A legacy token no longer used.
        "angle" => end(a, 0, section)?,
        "layer" => {
            identity(allow_identity)?;
            let layer = parse_board_item_layer(a, ctx, section)?;
            table.set_layer(layer);
        }
        "column_widths" => {
            for (col, width) in a.iter().enumerate() {
                let width = units(Some(width), section, "column width")?;
                table.col_widths.insert(col as i32, width);
            }
        }
        "row_heights" => {
            for (row, height) in a.iter().enumerate() {
                let height = units(Some(height), section, "row height")?;
                table.row_heights.insert(row as i32, height);
            }
        }
        "cells" => {
            for child in a {
                let (head, _) = child_list(child, section)?;
                if head != "table_cell" {
                    return Err(bad(section, "expecting table_cell"));
                }
                // `PCB_TABLECELL( table )`: mirrored on a flipped footprint, or a back layer.
                let mirrored = match fp_flipped {
                    Some(flipped) => flipped,
                    None => lf_board::padstack::is_back_layer(table.layer),
                };
                let cell = parse_pcb_tablecell(child, ctx, TableCell::new(mirrored))?;
                table.add_cell(cell);
            }
        }
        "border" => {
            for child in a {
                let (head, b) = child_list(child, section)?;
                match head {
                    "external" => table.stroke_external = parse_bool(b, section)?,
                    "header" => table.stroke_header_separator = parse_bool(b, section)?,
                    "stroke" => {
                        let mut stroke = Stroke::new(-1, LineStyle::Solid);
                        parse_stroke(b, &mut stroke, section)?;
                        table.border_stroke = stroke;
                    }
                    _ => return Err(bad(section, "expecting external, header or stroke")),
                }
            }
        }
        "separators" => {
            for child in a {
                let (head, b) = child_list(child, section)?;
                match head {
                    "rows" => table.stroke_rows = parse_bool(b, section)?,
                    "cols" => table.stroke_columns = parse_bool(b, section)?,
                    "stroke" => {
                        let mut stroke = Stroke::new(-1, LineStyle::Solid);
                        parse_stroke(b, &mut stroke, section)?;
                        table.separators_stroke = stroke;
                    }
                    _ => return Err(bad(section, "expecting rows, cols, or stroke")),
                }
            }
        }
        "custom_property" => parse_custom_property(a, &mut table.custom_properties, section)?,
        _ => return Ok(false),
    }
    Ok(true)
}
