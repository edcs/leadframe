// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parsePCB_TEXTBOX, parseTextBoxContent, bakeTextBoxLib) @ e3efa3e
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". A text box holds the values the file gave, which are relative to the footprint inside one; the footprint family adds the baking into the board frame. The `span` token of a table cell is read by `parse_pcb_tablecell`.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `gr_text_box` and `fp_text_box`.

use lf_board::{LineStyle, ShapeKind, Stroke, TableCell, TextBox};
use lf_geom::{ShapeLineChain, ShapePolySet};
use lf_sexpr::Node;

use super::ReadContext;
use super::eda_text::{parse_eda_text, parse_render_cache, text_angle};
use super::header::{atom, bad, child_list, double, end, int};
use super::item_tokens::{
    maybe_absent_bool, parse_board_item_layer, parse_bool, parse_custom_property, parse_margins,
    parse_outline_points, parse_point, parse_uuid,
};
use super::stroke_params::parse_stroke;
use crate::reader::ReadError;

/// `parsePCB_TEXTBOX` and `parseTextBoxContent`.
pub(crate) fn parse_pcb_textbox(node: &Node, ctx: &mut ReadContext) -> Result<TextBox, ReadError> {
    parse_textbox_content(node, ctx, TextBox::default(), None)
}

/// `parsePCB_TABLECELL`: the text box content, with the `span` token a cell also takes. `cell`
/// is the cell `PCB_TABLECELL( table )` makes; its spans are set from the token.
pub(crate) fn parse_pcb_tablecell(
    node: &Node,
    ctx: &mut ReadContext,
    mut cell: TableCell,
) -> Result<TableCell, ReadError> {
    let mut span = (cell.col_span, cell.row_span);
    cell.text_box = parse_textbox_content(node, ctx, cell.text_box, Some(&mut span))?;
    (cell.col_span, cell.row_span) = span;
    Ok(cell)
}

/// `parseTextBoxContent` on the text box `tb`; `span` is `Some` for a table cell.
fn parse_textbox_content(
    node: &Node,
    ctx: &mut ReadContext,
    mut tb: TextBox,
    mut span: Option<&mut (i32, i32)>,
) -> Result<TextBox, ReadError> {
    let section = node.head().unwrap_or("gr_text_box");
    let children = node.children();
    let mut at = 0;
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
                // `NewOutline` closes the empty chain, and the points go in after it; then a last
                // point that repeats the first is merged.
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
            "span" => match span.as_deref_mut() {
                Some(span) => {
                    span.0 = int(a.first(), section, "column span")?;
                    span.1 = int(a.get(1), section, "row span")?;
                    end(a, 2, section)?;
                }
                None => {
                    return Err(bad(
                        section,
                        "expecting locked, start, pts, angle, width, stroke, border, margins, knockout, layer, effects, render_cache, uuid or tstamp",
                    ));
                }
            },
            "custom_property" => parse_custom_property(a, &mut tb.custom_properties, section)?,
            _ => {
                return Err(bad(
                    section,
                    if span.is_some() {
                        "expecting locked, start, pts, angle, width, margins, knockout, layer, effects, span, render_cache, uuid, tstamp, or custom_property"
                    } else {
                        "expecting locked, start, pts, angle, width, stroke, border, margins, knockout, layer, effects, render_cache, uuid, tstamp, or custom_property"
                    },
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
