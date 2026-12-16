// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parsePCB_TEXT, parsePCB_TEXT_effects) @ 2608f6001b
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". A text holds the values the file gave, which are relative to the footprint inside one: what the footprint family does with them (the move into the board frame for files older than 20260616, `SetLibTextSize`, and turning a hidden `fp_text` into a field) isn't done here. The type word of an `fp_text` is returned beside the text.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `gr_text` and `fp_text`.

use lf_board::Text;
use lf_geom::{EdaAngle, Vector2I};
use lf_sexpr::Node;

use super::ReadContext;
use super::eda_text::{parse_eda_text, parse_render_cache, text_angle};
use super::header::{atom, bad, child_list, double, end, units};
use super::item_tokens::{
    maybe_absent_bool, parse_board_item_layer, parse_bool, parse_custom_property, parse_uuid,
};
use super::pcb_shape::Parent;
use crate::reader::ReadError;

/// The type word of an `fp_text`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(dead_code)] // The footprint family reads `fp_text`.
pub(crate) enum FpTextKind {
    Reference,
    Value,
    User,
}

/// A parsed text, and for `fp_text` its type word.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedText {
    pub text: Text,
    #[allow(dead_code)] // The footprint family reads `fp_text`.
    pub fp_kind: Option<FpTextKind>,
}

/// `parsePCB_TEXT`.
pub(crate) fn parse_pcb_text(
    node: &Node,
    ctx: &mut ReadContext,
    parent: Parent,
) -> Result<ParsedText, ReadError> {
    let section = node.head().unwrap_or("gr_text");
    let children = node.children();
    let mut at = 0;
    let mut text = Text::default();

    let mut fp_kind = None;
    if parent == Parent::Footprint {
        fp_kind = Some(match children.first() {
            Some(Node::Symbol(s)) if s == "reference" => FpTextKind::Reference,
            Some(Node::Symbol(s)) if s == "value" => FpTextKind::Value,
            Some(Node::Symbol(s)) if s == "user" => FpTextKind::User,
            other => {
                return Err(bad(
                    section,
                    format!(
                        "Cannot handle footprint text type {}",
                        other.and_then(atom).unwrap_or("")
                    ),
                ));
            }
        });
        at = 1;
        text.text.attributes.keep_upright = true;
    }

    // Legacy bare locked token.
    if matches!(children.get(at), Some(Node::Symbol(s)) if s == "locked") {
        text.locked = true;
        at += 1;
    }

    let value = children
        .get(at)
        .and_then(atom)
        .ok_or_else(|| bad(section, "expecting text value"))?;
    text.text.text = value
        .replace("%V", "${VALUE}")
        .replace("%R", "${REFERENCE}");
    at += 1;

    // `NeedLEFT`.
    if !matches!(children.get(at), Some(Node::List(_))) {
        return Err(bad(section, "expecting ("));
    }

    let mut has_angle = false;
    let mut angle = EdaAngle::ANGLE_0;
    for child in &children[at..] {
        // A bare `hide`, as older files write it.
        if matches!(child, Node::Symbol(s) if s == "hide") {
            set_hidden(&mut text, true, parent, section)?;
            continue;
        }
        let (head, a) = child_list(child, section)?;
        match head {
            "at" => {
                let x = units(a.first(), section, "X coordinate")?;
                let y = units(a.get(1), section, "Y coordinate")?;
                text.text.pos = Vector2I::new(x, y);
                let mut used = 2;
                if let Some(Node::Number(_)) = a.get(used) {
                    angle = text_angle(double(a.get(used), section, "angle")?);
                    has_angle = true;
                    used += 1;
                }
                // Legacy location of this token; presence implies true.
                if parent == Parent::Footprint
                    && matches!(a.get(used), Some(Node::Symbol(s)) if s == "unlocked")
                {
                    text.text.attributes.keep_upright = false;
                    used += 1;
                }
                end(a, used, section)?;
            }
            "layer" => {
                // `(layer "name" knockout)`.
                let (name, knockout) = match a {
                    [name, Node::Symbol(k)] if k == "knockout" => {
                        (std::slice::from_ref(name), true)
                    }
                    _ => (a, false),
                };
                text.layer = parse_board_item_layer(name, ctx, section)?;
                text.knockout = knockout;
            }
            "tstamp" | "uuid" => text.uuid = parse_uuid(a, section)?,
            "hide" => {
                // In older files the hide token appears bare; in newer ones it is `(hide yes)`.
                let hide = maybe_absent_bool(child, true, section)?;
                set_hidden(&mut text, hide, parent, section)?;
            }
            // Newer list-enclosed locked.
            "locked" => text.locked = parse_bool(a, section)?,
            // Confusingly, "unlocked" is not the opposite of "locked", but refers to
            // "keep upright".
            "unlocked" => {
                if parent == Parent::Footprint {
                    text.text.attributes.keep_upright = !parse_bool(a, section)?;
                } else {
                    return Err(bad(
                        section,
                        "expecting layer, effects, locked, render_cache or tstamp",
                    ));
                }
            }
            "effects" => parse_eda_text(a, &mut text.text, ctx.version, section)?,
            "render_cache" => text.text.render_cache = Some(parse_render_cache(a, section)?),
            "custom_property" => parse_custom_property(a, &mut text.custom_properties, section)?,
            _ => {
                return Err(bad(
                    section,
                    if parent == Parent::Footprint {
                        "expecting layer, hide, effects, locked, render_cache, tstamp, uuid, or custom_property"
                    } else {
                        "expecting layer, effects, locked, render_cache, tstamp, uuid, or custom_property"
                    },
                ));
            }
        }
    }

    // If there is no orientation defined, then it is the default value of 0 degrees.
    text.text.attributes.angle = if has_angle { angle } else { EdaAngle::ANGLE_0 };

    // Hidden PCB text is no longer supported.
    if parent == Parent::Board {
        text.text.visible = true;
    }
    Ok(ParsedText { text, fp_kind })
}

/// `hide` in a text: only a footprint's text can be hidden.
fn set_hidden(text: &mut Text, hide: bool, parent: Parent, section: &str) -> Result<(), ReadError> {
    if parent == Parent::Footprint {
        text.text.visible = !hide;
        Ok(())
    } else {
        Err(bad(
            section,
            "expecting layer, effects, locked, render_cache, uuid or tstamp",
        ))
    }
}
