// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parsePCB_DRILL_MAP) @ 2608f6001b
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". A token KiCad skips with `skipCurrent` is skipped here whatever it holds.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `drill_map`.

use lf_board::{DrillMap, is_documentation_layer};
use lf_geom::Vector2I;
use lf_sexpr::Node;

use super::ReadContext;
use super::header::{bad, child_list, end, units};
use super::item_tokens::{parse_board_item_layer, parse_bool, parse_custom_property, parse_uuid};
use super::pcb_track::parse_drill_span_body;
use crate::reader::ReadError;

/// `parsePCB_DRILL_MAP`.
pub(crate) fn parse_pcb_drill_map(
    node: &Node,
    ctx: &mut ReadContext,
) -> Result<DrillMap, ReadError> {
    let section = "drill_map";
    let mut map = DrillMap::default();
    for child in node.children() {
        let (head, a) = child_list(child, section)?;
        match head {
            "uuid" => map.uuid = parse_uuid(a, section)?,
            "locked" => map.locked = parse_bool(a, section)?,
            "layer" => {
                map.layer = parse_board_item_layer(a, ctx, section)?;
            }
            "offset" => {
                let x = units(a.first(), section, "drill map x offset")?;
                let y = units(a.get(1), section, "drill map y offset")?;
                end(a, 2, section)?;
                map.offset = Vector2I::new(x, y);
            }
            "size" => {
                map.set_symbol_size(units(a.first(), section, "drill map symbol size")?);
                end(a, 1, section)?;
            }
            "span" => {
                if matches!(a.first(), Some(Node::Symbol(s)) if s == "all") {
                    map.all_spans = true;
                    end(a, 1, section)?;
                } else {
                    map.all_spans = false;
                    map.span = parse_drill_span_body(a, section)?;
                }
            }
            "outline_slots" => map.outline_slots = parse_bool(a, section)?,
            "guide_cross" => map.guide_cross = parse_bool(a, section)?,
            "custom_property" => parse_custom_property(a, &mut map.custom_properties, section)?,
            // `skipCurrent`.
            _ => {}
        }
    }
    if !is_documentation_layer(map.layer) {
        return Err(bad(
            section,
            "Invalid drill map: not on a documentation layer",
        ));
    }
    Ok(map)
}
