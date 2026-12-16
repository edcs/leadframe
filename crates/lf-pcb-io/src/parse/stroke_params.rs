// Ported from KiCad: common/stroke_params.cpp (STROKE_PARAMS_PARSER::ParseStroke), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parseLineEnding) @ 2608f6001b
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children".
// SPDX-License-Identifier: GPL-3.0-or-later

//! `(stroke ...)` and `(start_shape ...)` blocks.

use lf_board::{Color4, LineEnding, LineEndingStyle, LineStyle, Stroke};
use lf_geom::ki_round;
use lf_sexpr::Node;

use super::header::{bad, child_list, double, end, int, units};
use crate::reader::ReadError;

/// `STROKE_PARAMS_PARSER::ParseStroke`: reads the children of a `(stroke ...)` node into
/// `stroke`, which keeps the values the node doesn't set.
pub(crate) fn parse_stroke(
    args: &[Node],
    stroke: &mut Stroke,
    section: &str,
) -> Result<(), ReadError> {
    for child in args {
        let (head, a) = child_list(child, section)?;
        match head {
            "width" => {
                // `KiROUND( parseDouble( "stroke width" ) * m_iuPerMM )`, not clamped.
                let w = double(a.first(), section, "stroke width")?;
                stroke.width = ki_round(w * lf_geom::IU_PER_MM);
                end(a, 1, section)?;
            }
            "type" => {
                let style = match a.first() {
                    Some(Node::Symbol(s) | Node::Str(s)) => LineStyle::from_token(s),
                    _ => None,
                }
                .ok_or_else(|| {
                    bad(
                        section,
                        "expecting solid, dash, dash_dot, dash_dot_dot, dot or default",
                    )
                })?;
                stroke.style = style;
                end(a, 1, section)?;
            }
            "color" => {
                let r = int(a.first(), section, "red")?;
                let g = int(a.get(1), section, "green")?;
                let b = int(a.get(2), section, "blue")?;
                let alpha = double(a.get(3), section, "alpha")?.clamp(0.0, 1.0);
                stroke.color = Color4 {
                    r: f64::from(r) / 255.0,
                    g: f64::from(g) / 255.0,
                    b: f64::from(b) / 255.0,
                    a: alpha,
                };
                end(a, 4, section)?;
            }
            _ => return Err(bad(section, "expecting width, type, or color")),
        }
    }
    Ok(())
}

/// `parseLineEnding`: the children of a `(start_shape ...)` or `(end_shape ...)` node.
pub(crate) fn parse_line_ending(args: &[Node], section: &str) -> Result<LineEnding, ReadError> {
    let style = match args.first() {
        Some(Node::Symbol(s) | Node::Str(s)) => LineEndingStyle::from_token(s),
        _ => None,
    }
    .ok_or_else(|| {
        bad(
            section,
            "expecting arrow, circle, square, arrow_open, or none",
        )
    })?;
    let mut ending = LineEnding {
        style,
        ..LineEnding::default()
    };
    for child in &args[1..] {
        let (head, a) = child_list(child, section)?;
        match head {
            "length" => {
                ending.length = units(a.first(), section, "length")?;
                end(a, 1, section)?;
            }
            "width" => {
                ending.width = units(a.first(), section, "width")?;
                end(a, 1, section)?;
            }
            "stroke" => {
                // `STROKE_PARAMS stroke;`: width 0, the default style.
                let mut stroke = Stroke::default();
                parse_stroke(a, &mut stroke, section)?;
                ending.stroke = stroke;
            }
            _ => return Err(bad(section, "expecting length, width, or stroke")),
        }
    }
    Ok(ending)
}
