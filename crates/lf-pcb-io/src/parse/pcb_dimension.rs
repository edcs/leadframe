// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parseDIMENSION, parsePCB_TEXT as it reads a dimension's `gr_text`) @ 2608f6001b
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". A dimension in the file format before 6.0 (the `width`, `feature1`, `feature2`, `crossbar` and `arrow` tokens, which give the geometry another way) isn't read; it is left as it was written, and `None` says so. The `gr_text` of a dimension isn't updated until the whole dimension is read, and `Update` runs once at the end rather than as each setter clears the text's render cache: the end state is the same, since `Update` works out the same values from the same inputs. A `type` that names no dimension class is an error where KiCad's check fails and carries on with no dimension.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `dimension`.

use lf_board::{ArrowDirection, DimOrientation, Dimension, DimensionKind};
use lf_geom::TransformTrs;
use lf_sexpr::Node;

use super::ReadContext;
use super::eda_text::text_angle;
use super::footprint::FIRST_FP_AFFINE_TRANSFORM;
use super::header::{atom, bad, child_list, end, int, symbol_or_number, units};
use super::item_tokens::{
    maybe_absent_bool, parse_board_item_layer, parse_custom_property, parse_point, parse_uuid,
};
use super::pcb_shape::Parent;
use super::pcb_text::parse_pcb_text_effects;
use crate::reader::ReadError;

/// The tokens of the format before dimension types.
const LEGACY: [&str; 7] = [
    "feature1", "feature2", "crossbar", "arrow1a", "arrow1b", "arrow2a", "arrow2b",
];

/// `parseDIMENSION`. `fp` places a dimension that is in a footprint. `None` for a dimension
/// in the old format.
pub(crate) fn parse_pcb_dimension(
    node: &Node,
    ctx: &mut ReadContext,
    fp: Option<&TransformTrs>,
) -> Result<Option<Dimension>, ReadError> {
    let section = "dimension";
    let children = node.children();
    let mut at = 0;
    let mut locked = false;

    // Free `locked` token from the 6.0 and 7.0 formats.
    if matches!(children.first(), Some(Node::Symbol(s)) if s == "locked") {
        locked = true;
        at = 1;
    }
    // Skip the value that used to be saved.
    if children
        .get(at)
        .is_some_and(|c| !matches!(c, Node::List(_)))
    {
        at += 1;
    }
    if children.iter().skip(at).any(|c| {
        c.head()
            .is_some_and(|h| h == "width" || LEGACY.contains(&h))
    }) {
        return Ok(None);
    }

    let Some(type_node) = children.get(at).filter(|c| c.head() == Some("type")) else {
        return Err(bad(section, "expecting (type"));
    };
    let kind = match type_node.children().first() {
        Some(Node::Symbol(s)) => match s.as_str() {
            "aligned" => DimensionKind::Aligned,
            "orthogonal" => DimensionKind::Orthogonal,
            "leader" => DimensionKind::Leader,
            "center" => DimensionKind::Center,
            "radial" => DimensionKind::Radial,
            other => {
                return Err(bad(
                    section,
                    format!("Cannot parse unknown dimension type {other}"),
                ));
            }
        },
        _ => return Err(bad(section, "expecting a dimension type")),
    };
    end(type_node.children(), 1, section)?;
    at += 1;

    // The defaults for the properties old file versions didn't have.
    let mut dim = Dimension::new(kind);
    dim.arrow_direction = ArrowDirection::Outward;
    let aligned = matches!(kind, DimensionKind::Aligned | DimensionKind::Orthogonal);
    let text_parent = if fp.is_some() {
        Parent::Footprint
    } else {
        Parent::Board
    };

    for child in &children[at..] {
        let (head, a) = child_list(child, section)?;
        match head {
            "layer" => dim.text.layer = parse_board_item_layer(a, ctx, section)?,
            "tstamp" | "uuid" => dim.text.uuid = parse_uuid(a, section)?,
            "gr_text" => parse_dimension_text(a, &mut dim, ctx, fp, text_parent)?,
            // New format: feature points.
            "pts" => {
                let (Some(first), Some(second)) = (a.first(), a.get(1)) else {
                    return Err(bad(section, "expecting two points"));
                };
                for (point, is_start) in [(first, true), (second, false)] {
                    if point.head() != Some("xy") {
                        return Err(bad(section, "expecting (xy"));
                    }
                    let p = parse_point(point.children(), section)?;
                    if is_start {
                        dim.set_board_start(fp, p);
                    } else {
                        dim.set_board_end(fp, p);
                    }
                }
                end(a, 2, section)?;
            }
            "height" => {
                let height = units(a.first(), section, "dimension height value")?;
                end(a, 1, section)?;
                if aligned {
                    dim.height = height;
                }
            }
            "leader_length" => {
                let length = units(a.first(), section, "leader length value")?;
                end(a, 1, section)?;
                if kind == DimensionKind::Radial {
                    dim.leader_length = length;
                }
            }
            "orientation" => {
                let orientation = int(a.first(), section, "orthogonal dimension orientation")?;
                end(a, 1, section)?;
                if kind == DimensionKind::Orthogonal {
                    dim.orientation = if orientation.clamp(0, 1) == 1 {
                        DimOrientation::Vertical
                    } else {
                        DimOrientation::Horizontal
                    };
                }
            }
            "format" => parse_format(a, &mut dim, section)?,
            "style" => parse_style(a, &mut dim, section)?,
            // Handle (locked yes) from modern times.
            "locked" => dim.text.locked = maybe_absent_bool(child, true, section)?,
            "custom_property" => {
                parse_custom_property(a, &mut dim.text.custom_properties, section)?;
            }
            _ => {
                return Err(bad(
                    section,
                    "expecting layer, tstamp, uuid, gr_text, feature1, feature2, crossbar, arrow1a, arrow1b, arrow2a, arrow2b, locked, or custom_property",
                ));
            }
        }
    }

    if locked {
        dim.text.locked = true;
    }
    dim.update(fp);
    Ok(Some(dim))
}

/// `parsePCB_TEXT` for the `gr_text` of a dimension, which is the dimension itself.
fn parse_dimension_text(
    children: &[Node],
    dim: &mut Dimension,
    ctx: &mut ReadContext,
    fp: Option<&TransformTrs>,
    parent: Parent,
) -> Result<(), ReadError> {
    let section = "gr_text";
    let mut at = 0;
    // Legacy bare locked token.
    if matches!(children.first(), Some(Node::Symbol(s)) if s == "locked") {
        dim.text.locked = true;
        at = 1;
    }
    let value = children
        .get(at)
        .and_then(atom)
        .ok_or_else(|| bad(section, "expecting text value"))?;
    dim.text.text.text = value
        .replace("%V", "${VALUE}")
        .replace("%R", "${REFERENCE}");
    at += 1;
    if !matches!(children.get(at), Some(Node::List(_))) {
        return Err(bad(section, "expecting ("));
    }

    let effects = parse_pcb_text_effects(&children[at..], &mut dim.text, ctx, parent, section)?;
    if let Some(pos) = effects.pos {
        // The text's parent is the footprint, so a file of the affine format holds a library
        // position, and an older one a board position.
        if fp.is_some() && ctx.version >= FIRST_FP_AFFINE_TRANSFORM {
            dim.text.text.pos = pos;
        } else {
            dim.set_text_pos(fp, pos);
        }
    }
    // If there is no orientation defined, then it is the default value of 0 degrees.
    dim.set_text_angle(fp, text_angle(effects.angle.unwrap_or(0.0)));
    // A dimension's text is always shown.
    dim.text.text.visible = true;
    Ok(())
}

/// A token of the `format` and `style` lists, which can be bare: `keep_text_aligned` and
/// `suppress_zeroes` are flags that older files write without a list.
fn token<'a>(child: &'a Node, section: &str) -> Result<(&'a str, &'a [Node]), ReadError> {
    match child {
        Node::Symbol(s) => Ok((s.as_str(), &[])),
        _ => child_list(child, section),
    }
}

/// The `format` sub-list.
fn parse_format(args: &[Node], dim: &mut Dimension, section: &str) -> Result<(), ReadError> {
    for child in args {
        let (head, a) = token(child, section)?;
        match head {
            "prefix" => {
                dim.prefix = symbol_or_number(a.first(), section, "prefix")?;
                end(a, 1, section)?;
            }
            "suffix" => {
                dim.suffix = symbol_or_number(a.first(), section, "suffix")?;
                end(a, 1, section)?;
            }
            "units" => {
                let mode = int(a.first(), section, "dimension units mode")?;
                end(a, 1, section)?;
                dim.set_units_mode(mode.clamp(0, 4));
            }
            "units_format" => {
                let format = int(a.first(), section, "dimension units format")?;
                end(a, 1, section)?;
                dim.units_format = format.clamp(0, 3);
            }
            "precision" => {
                dim.precision = int(a.first(), section, "dimension precision")?;
                end(a, 1, section)?;
            }
            "override_value" => {
                dim.override_text_enabled = true;
                dim.override_text = symbol_or_number(a.first(), section, "override value")?;
                end(a, 1, section)?;
            }
            "suppress_zeroes" => dim.suppress_zeroes = maybe_absent_bool(child, true, section)?,
            _ => {
                return Err(bad(
                    section,
                    "expecting prefix, suffix, units, units_format, precision, override_value, suppress_zeroes",
                ));
            }
        }
    }
    Ok(())
}

/// The `style` sub-list.
fn parse_style(args: &[Node], dim: &mut Dimension, section: &str) -> Result<(), ReadError> {
    // New format: keep the text aligned only if the token is there.
    dim.keep_text_aligned = false;
    let aligned = matches!(dim.kind, DimensionKind::Aligned | DimensionKind::Orthogonal);
    for child in args {
        let (head, a) = token(child, section)?;
        match head {
            "thickness" => {
                dim.line_thickness = units(a.first(), section, "extension line thickness value")?;
                end(a, 1, section)?;
            }
            "arrow_direction" => {
                dim.arrow_direction = match a.first() {
                    Some(Node::Symbol(s)) if s == "inward" => ArrowDirection::Inward,
                    Some(Node::Symbol(s)) if s == "outward" => ArrowDirection::Outward,
                    _ => return Err(bad(section, "expecting inward or outward")),
                };
                end(a, 1, section)?;
            }
            "arrow_length" => {
                dim.arrow_length = units(a.first(), section, "arrow length value")?;
                end(a, 1, section)?;
            }
            "text_position_mode" => {
                let mode = int(a.first(), section, "text position mode")?;
                end(a, 1, section)?;
                dim.text_position = mode.clamp(0, 3);
            }
            "extension_height" => {
                if !aligned {
                    return Err(bad(section, "Invalid extension_height token"));
                }
                dim.extension_height = units(a.first(), section, "extension height value")?;
                end(a, 1, section)?;
            }
            "extension_offset" => {
                dim.extension_offset = units(a.first(), section, "extension offset value")?;
                end(a, 1, section)?;
            }
            "keep_text_aligned" => dim.keep_text_aligned = maybe_absent_bool(child, true, section)?,
            "text_frame" => {
                if dim.kind != DimensionKind::Leader {
                    return Err(bad(section, "Invalid text_frame token"));
                }
                let frame = int(a.first(), section, "text frame mode")?;
                end(a, 1, section)?;
                dim.text_border = frame.clamp(0, 3);
            }
            _ => {
                return Err(bad(
                    section,
                    "expecting thickness, arrow_length, arrow_direction, text_position_mode, extension_height, extension_offset",
                ));
            }
        }
    }
    Ok(())
}
