// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parsePCB_TEXTBOX, parseTextBoxContent, bakeTextBoxLib) @ 2608f6001b
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". A text box holds the values the file gave, which are relative to the footprint inside one; the footprint family adds the baking into the board frame. A table cell's `span` token isn't read: the table family reads its cells.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `gr_text_box` and `fp_text_box`.

use lf_board::{LineStyle, ShapeKind, Stroke, TextBox};
use lf_geom::{ShapeLineChain, ShapePolySet};
use lf_sexpr::Node;

use super::ReadContext;
use super::eda_text::{parse_eda_text, parse_render_cache, text_angle};
use super::header::{atom, bad, child_list, double, end};
use super::item_tokens::{
    maybe_absent_bool, parse_board_item_layer, parse_bool, parse_custom_property, parse_margins,
    parse_outline_points, parse_point, parse_uuid,
};
use super::stroke_params::parse_stroke;
use crate::reader::ReadError;

/// `parsePCB_TEXTBOX` and `parseTextBoxContent`.
pub(crate) fn parse_pcb_textbox(node: &Node, ctx: &mut ReadContext) -> Result<TextBox, ReadError> {
    let section = node.head().unwrap_or("gr_text_box");
    let children = node.children();
    let mut at = 0;
    let mut tb = TextBox::default();
    let mut stroke = Stroke::new(-1, LineStyle::Solid);
    let mut found_margins = false;

    // Legacy locked.
    if matches!(children.first(), Some(Node::Symbol(s)) if s == "locked") {
        tb.locked = true;
        at = 1;
    }
    let value = children
        .get(at)
        .and_then(atom)
        .ok_or_else(|| bad(section, "expecting text value"))?;
    tb.text.text = value.to_string();
    at += 1;

    let rest = &children[at..];
    let mut i = 0;
    while i < rest.len() {
        let child = &rest[i];
        i += 1;
        let (head, a) = child_list(child, section)?;
        match head {
            "locked" => tb.locked = maybe_absent_bool(child, true, section)?,
            "start" => {
                tb.shape.start = parse_point(a, section)?;
                // The `end` comes straight after.
                match rest.get(i) {
                    Some(n) if n.head() == Some("end") => {
                        tb.shape.end = parse_point(n.children(), section)?;
                        i += 1;
                    }
                    _ => return Err(bad(section, "expecting (end")),
                }
            }
            "pts" => {
                tb.shape.kind = ShapeKind::Poly;
                tb.shape.poly = ShapePolySet::new();
                let mut outline = ShapeLineChain::new();
                for point in a {
                    parse_outline_points(point, &mut outline, section)?;
                }
                outline.set_closed(true);
                tb.shape.poly.add_outline(outline);
            }
            // Set the angle of the text only; the coordinates of the box (a polygon) are
            // already at the right position, and must not be rotated.
            "angle" => {
                tb.text.attributes.angle =
                    text_angle(double(a.first(), section, "text box angle")?);
                end(a, 1, section)?;
            }
            "stroke" => parse_stroke(a, &mut stroke, section)?,
            "border" => tb.border = parse_bool(a, section)?,
            "margins" => {
                tb.margins = parse_margins(a, section)?;
                found_margins = true;
                end(a, 4, section)?;
            }
            "layer" => tb.shape.layer = parse_board_item_layer(a, ctx, section)?,
            "knockout" => tb.knockout = parse_bool(a, section)?,
            "tstamp" | "uuid" => tb.uuid = parse_uuid(a, section)?,
            "effects" => parse_eda_text(a, &mut tb.text, ctx.version, section)?,
            "render_cache" => tb.text.render_cache = Some(parse_render_cache(a, section)?),
            "custom_property" => parse_custom_property(a, &mut tb.custom_properties, section)?,
            _ => {
                return Err(bad(
                    section,
                    "expecting locked, start, pts, angle, width, stroke, border, margins, knockout, layer, effects, render_cache, uuid, tstamp, or custom_property",
                ));
            }
        }
    }

    tb.shape.stroke = stroke;

    // Compat: we moved to an explicit flag.
    if ctx.version < 20230825 {
        tb.border = stroke.width >= 0;
    }

    if !found_margins {
        tb.margins = [tb.legacy_text_margin(); 4];
    }
    Ok(tb)
}
