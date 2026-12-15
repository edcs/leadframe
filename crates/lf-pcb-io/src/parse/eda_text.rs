// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parseEDA_TEXT, parseRenderCache) @ 2608f6001b
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". A face name is kept as the file wrote it, where KiCad resolves it to a font when the board finishes loading. The glyph polygons of a render cache are kept as read.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `(effects ...)` and `(render_cache ...)`.

use lf_board::eda_text::orientation;
use lf_board::{EdaText, HorizAlign, RenderCache, VertAlign};
use lf_geom::{EdaAngle, ShapeLineChain, ShapePolySet, Vector2I};
use lf_sexpr::Node;

use super::header::{atom, bad, child_list, convert_to_new_overbar_notation, double, end, units};
use super::item_tokens::{maybe_absent_bool, parse_outline_points};
use crate::reader::ReadError;

/// The size a text gets when its `effects` give none: 60 mils.
const LEGACY_DEFAULT_TEXT_SIZE: f64 = 1.524;

/// `parseEDA_TEXT`: the children of an `(effects ...)` node, read into `text`.
pub(crate) fn parse_eda_text(
    args: &[Node],
    text: &mut EdaText,
    version: u32,
    section: &str,
) -> Result<(), ReadError> {
    // These are not written out if center/center and/or no mirror, so start that way.
    text.attributes.h_align = HorizAlign::Center;
    text.attributes.v_align = VertAlign::Center;
    text.attributes.mirrored = false;

    // In version 20210606 the notation for overbars was changed from `~...~` to `~{...}`.
    if version < 20210606 {
        text.text = convert_to_new_overbar_notation(&text.text);
    }

    // Prior to v5.0 text size was omitted from the file if equal to 60 mils.
    let mut found_text_size = false;

    for child in args {
        match child {
            // In older files the hide token appears bare.
            Node::Symbol(s) if s == "hide" => text.visible = false,
            Node::List(_) => {
                let (head, a) = child_list(child, section)?;
                match head {
                    "font" => parse_font(a, text, &mut found_text_size, section)?,
                    "justify" => parse_justify(a, text, section)?,
                    "hide" => text.visible = !maybe_absent_bool(child, true, section)?,
                    _ => return Err(bad(section, "expecting font, justify, or hide")),
                }
            }
            _ => return Err(bad(section, "expecting font, justify, or hide")),
        }
    }

    // Text size was not specified in file, force legacy default units.
    if !found_text_size {
        let size = (LEGACY_DEFAULT_TEXT_SIZE * lf_geom::IU_PER_MM) as i32;
        text.set_text_size(Vector2I::new(size, size));
    }

    if version < 20260826 {
        text.migrate_legacy_bold_stroke_width();
    }
    Ok(())
}

fn parse_font(
    args: &[Node],
    text: &mut EdaText,
    found_text_size: &mut bool,
    section: &str,
) -> Result<(), ReadError> {
    const EXPECTING: &str = "expecting face, size, line_spacing, thickness, bold, or italic";
    for child in args {
        match child {
            Node::Symbol(s) if s == "bold" => text.attributes.bold = true,
            Node::Symbol(s) if s == "italic" => text.attributes.italic = true,
            Node::List(_) => {
                let (head, a) = child_list(child, section)?;
                match head {
                    "face" => {
                        text.attributes.font_name = match a.first() {
                            Some(Node::Symbol(s) | Node::Str(s)) => s.clone(),
                            _ => return Err(bad(section, "expecting a font face")),
                        };
                        end(a, 1, section)?;
                    }
                    "size" => {
                        let y = units(a.first(), section, "text height")?;
                        let x = units(a.get(1), section, "text width")?;
                        end(a, 2, section)?;
                        text.set_text_size(Vector2I::new(x, y));
                        *found_text_size = true;
                    }
                    "line_spacing" => {
                        text.attributes.line_spacing = double(a.first(), section, "line spacing")?;
                        end(a, 1, section)?;
                    }
                    "thickness" => {
                        text.attributes.stroke_width = units(a.first(), section, "text thickness")?;
                        end(a, 1, section)?;
                    }
                    "bold" => text.attributes.bold = maybe_absent_bool(child, true, section)?,
                    "italic" => text.attributes.italic = maybe_absent_bool(child, true, section)?,
                    _ => return Err(bad(section, EXPECTING)),
                }
            }
            _ => return Err(bad(section, EXPECTING)),
        }
    }
    Ok(())
}

fn parse_justify(args: &[Node], text: &mut EdaText, section: &str) -> Result<(), ReadError> {
    for child in args {
        match child {
            Node::Symbol(s) => match s.as_str() {
                "left" => text.attributes.h_align = HorizAlign::Left,
                "right" => text.attributes.h_align = HorizAlign::Right,
                "top" => text.attributes.v_align = VertAlign::Top,
                "bottom" => text.attributes.v_align = VertAlign::Bottom,
                "mirror" => text.attributes.mirrored = true,
                _ => {
                    return Err(bad(
                        section,
                        "expecting left, right, top, bottom, or mirror",
                    ));
                }
            },
            _ => {
                return Err(bad(
                    section,
                    "expecting left, right, top, bottom, or mirror",
                ));
            }
        }
    }
    Ok(())
}

/// `parseRenderCache`: the children of a `(render_cache ...)` node.
pub(crate) fn parse_render_cache(args: &[Node], section: &str) -> Result<RenderCache, ReadError> {
    let cache_text = args
        .first()
        .and_then(atom)
        .ok_or_else(|| bad(section, "expecting a symbol or number"))?
        .to_string();
    let angle = EdaAngle(double(args.get(1), section, "render cache angle")?);

    let mut glyphs = Vec::new();
    for child in &args[2..] {
        let (head, polygon_args) = child_list(child, section)?;
        if head != "polygon" {
            return Err(bad(section, "expecting polygon"));
        }
        let mut poly = ShapePolySet::new();
        for pts in polygon_args {
            let (head, points) = child_list(pts, section)?;
            if head != "pts" {
                return Err(bad(section, "expecting pts"));
            }
            let mut chain = ShapeLineChain::new();
            for point in points {
                parse_outline_points(point, &mut chain, section)?;
            }
            chain.set_closed(true);
            if poly.outline_count() == 0 {
                poly.add_outline(chain);
            } else {
                poly.add_hole(chain, 0);
            }
        }
        glyphs.push(poly);
    }
    Ok(RenderCache {
        text: cache_text,
        angle,
        glyphs,
    })
}

/// `EDA_TEXT::SetTextAngle` of a number of degrees: the angle is an `EDA_ORIENTATION`, so it
/// is stored in `[0, 360)`.
pub(crate) fn text_angle(degrees: f64) -> EdaAngle {
    orientation(EdaAngle(degrees))
}
