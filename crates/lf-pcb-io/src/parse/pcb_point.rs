// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parsePCB_POINT, parsePCB_TARGET) @ 2608f6001b
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". A token that is not a list where KiCad's parser steps over a `(` is an error here.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `point` and `target`.

use lf_board::{Point, Target};
use lf_sexpr::Node;

use super::ReadContext;
use super::header::{bad, child_list, end, units};
use super::item_tokens::{parse_board_item_layer, parse_custom_property, parse_point, parse_uuid};
use crate::reader::ReadError;

/// `parsePCB_POINT`. The position is the one the file gives, which is the library position
/// inside a footprint.
pub(crate) fn parse_pcb_point(node: &Node, ctx: &mut ReadContext) -> Result<Point, ReadError> {
    let section = "point";
    let mut point = Point::default();
    for child in node.children() {
        let (head, a) = child_list(child, section)?;
        match head {
            "at" => point.lib_pos = parse_point(a, section)?,
            "size" => {
                point.size = units(a.first(), section, "point size")?;
                end(a, 1, section)?;
            }
            "layer" => point.layer = parse_board_item_layer(a, ctx, section)?,
            "uuid" => point.uuid = parse_uuid(a, section)?,
            "custom_property" => parse_custom_property(a, &mut point.custom_properties, section)?,
            _ => return Err(bad(section, "expecting at, size, layer or uuid")),
        }
    }
    Ok(point)
}

/// `parsePCB_TARGET`.
pub(crate) fn parse_pcb_target(node: &Node, ctx: &mut ReadContext) -> Result<Target, ReadError> {
    let section = "target";
    let mut target = Target::default();
    for child in node.children() {
        // `x` and `plus` stand alone, as symbols.
        if let Node::Symbol(s) = child {
            match s.as_str() {
                "x" => target.shape = 1,
                "plus" => target.shape = 0,
                _ => return Err(bad(section, expecting())),
            }
            continue;
        }
        let (head, a) = child_list(child, section)?;
        match head {
            "x" => target.shape = 1,
            "plus" => target.shape = 0,
            "at" => target.pos = parse_point(a, section)?,
            "size" => {
                target.size = units(a.first(), section, "target size")?;
                end(a, 1, section)?;
            }
            "width" => {
                target.width = units(a.first(), section, "target thickness")?;
                end(a, 1, section)?;
            }
            "layer" => target.layer = parse_board_item_layer(a, ctx, section)?,
            "tstamp" | "uuid" => target.uuid = parse_uuid(a, section)?,
            "custom_property" => {
                parse_custom_property(a, &mut target.custom_properties, section)?;
            }
            _ => return Err(bad(section, expecting())),
        }
    }
    Ok(target)
}

fn expecting() -> &'static str {
    "expecting x, plus, at, size, width, layer, uuid, or tstamp"
}
