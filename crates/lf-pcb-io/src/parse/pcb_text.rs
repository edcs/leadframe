// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parsePCB_TEXT, parsePCB_TEXT_effects) @ 2608f6001b
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". Inside a footprint the `at` values are returned as written, because placing them needs the footprint's transform; the footprint parser does that, and turns a hidden `fp_text` into a field. The type word of an `fp_text` is returned beside the text.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `gr_text` and `fp_text`.

use lf_board::Text;
use lf_geom::Vector2I;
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
pub(crate) enum FpTextKind {
    Reference,
    Value,
    User,
}

/// A parsed text, and for `fp_text` its type word.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedText {
    pub text: Text,
    pub fp_kind: Option<FpTextKind>,
    pub effects: TextEffects,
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

    let effects = parse_pcb_text_effects(&children[at..], &mut text, ctx, parent, section)?;
    if parent == Parent::Board {
        if let Some(pos) = effects.pos {
            text.text.pos = pos;
        }
        // If there is no orientation defined, then it is the default value of 0 degrees.
        text.text.attributes.angle = text_angle(effects.angle.unwrap_or(0.0));
        // Hidden PCB text is no longer supported.
        text.text.visible = true;
    }
    Ok(ParsedText {
        text,
        fp_kind,
        effects,
    })
}

/// What `parsePCB_TEXT_effects` read that its caller places: the `at` values as the file
/// wrote them, which a footprint turns into library-frame values, and whether there was an
/// `(effects ...)` node.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(crate) struct TextEffects {
    pub pos: Option<Vector2I>,
    /// The angle in degrees, as written.
    pub angle: Option<f64>,
    pub saw_effects: bool,
}

/// `parsePCB_TEXT_effects`: the children after a text's value (or a field's name and value),
/// read into `text`. The position and angle are returned for the caller to place, because
/// inside a footprint they depend on the footprint's transform.
pub(crate) fn parse_pcb_text_effects(
    children: &[Node],
    text: &mut Text,
    ctx: &mut ReadContext,
    parent: Parent,
    section: &str,
) -> Result<TextEffects, ReadError> {
    let mut effects = TextEffects::default();

    // By default, texts in footprints have a locked rotation (i.e. rot = -90 ... 90 deg).
    if parent == Parent::Footprint {
        text.text.attributes.keep_upright = true;
    }

    for child in children {
        // A bare `hide`, as older files write it.
        if matches!(child, Node::Symbol(s) if s == "hide") {
            set_hidden(text, true, parent, section)?;
            continue;
        }
        let (head, a) = child_list(child, section)?;
        match head {
            "at" => {
                let x = units(a.first(), section, "X coordinate")?;
                let y = units(a.get(1), section, "Y coordinate")?;
                effects.pos = Some(Vector2I::new(x, y));
                let mut used = 2;
                if let Some(Node::Number(_)) = a.get(used) {
                    effects.angle = Some(double(a.get(used), section, "angle")?);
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
                if knockout {
                    text.knockout = true;
                }
            }
            "tstamp" | "uuid" => text.uuid = parse_uuid(a, section)?,
            "hide" => {
                // In older files the hide token appears bare; in newer ones it is `(hide yes)`.
                let hide = maybe_absent_bool(child, true, section)?;
                set_hidden(text, hide, parent, section)?;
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
            "effects" => {
                effects.saw_effects = true;
                parse_eda_text(a, &mut text.text, ctx.version, section)?;
            }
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
    Ok(effects)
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
