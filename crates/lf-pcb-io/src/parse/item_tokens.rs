// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parseOutlinePoints, parseXY, parseMaybeAbsentBool, parseNet, parseCustomProperty, parseBoardItemLayer, parseBoardItemLayersAsMask, lookUpLayer, lookUpLayerSet, init (the layer masks), parseMargins) @ 2608f6001b
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". A net named by an item is recorded in the read context and the reader adds it to the board, where KiCad adds it to the board it holds while parsing. A polygon's arc is stored as the three points it was written with, not as the polyline `SHAPE_LINE_CHAIN::Append( SHAPE_ARC )` makes of it.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The tokens items share: points, layers, nets, custom properties and flags.

use std::collections::BTreeMap;

use lf_board::{Kiid, LayerSet, PcbLayerId};
use lf_geom::{ShapeArc, ShapeLineChain, Vector2I};
use lf_sexpr::Node;

use super::ReadContext;
use super::header::{atom, bad, child_list, convert_to_new_overbar_notation, end, int, units};
use crate::reader::ReadError;

/// `parseMaybeAbsentBool`: a flag written bare (`hide`) or as a list (`(hide yes)`, `(hide)`).
pub(crate) fn maybe_absent_bool(
    node: &Node,
    default: bool,
    section: &str,
) -> Result<bool, ReadError> {
    match node {
        Node::List(_) => match node.children() {
            [] => Ok(default),
            [Node::Symbol(s)] if s == "yes" || s == "true" => Ok(true),
            [Node::Symbol(s)] if s == "no" || s == "false" => Ok(false),
            [_] => Err(bad(section, "expecting yes or no")),
            _ => Err(bad(section, "expecting )")),
        },
        _ => Ok(default),
    }
}

/// `parseBool`: `yes` or `no`, then the end of the list.
pub(crate) fn parse_bool(args: &[Node], section: &str) -> Result<bool, ReadError> {
    let value = match args.first() {
        Some(Node::Symbol(s)) if s == "yes" => true,
        Some(Node::Symbol(s)) if s == "no" => false,
        _ => return Err(bad(section, "expecting yes or no")),
    };
    end(args, 1, section)?;
    Ok(value)
}

/// The two coordinates of `(name x y)`, then the end of the list.
pub(crate) fn parse_point(args: &[Node], section: &str) -> Result<Vector2I, ReadError> {
    let x = units(args.first(), section, "X coordinate")?;
    let y = units(args.get(1), section, "Y coordinate")?;
    end(args, 2, section)?;
    Ok(Vector2I::new(x, y))
}

/// `parseXY`: an `(xy x y)` node.
pub(crate) fn parse_xy(node: Option<&Node>, section: &str) -> Result<Vector2I, ReadError> {
    match node {
        Some(n) if n.head() == Some("xy") => parse_point(n.children(), section),
        _ => Err(bad(section, "expecting (xy")),
    }
}

/// `parseOutlinePoints`: one `(xy x y)` or `(arc (start ..) (mid ..) (end ..))` of a polygon.
pub(crate) fn parse_outline_points(
    node: &Node,
    chain: &mut ShapeLineChain,
    section: &str,
) -> Result<(), ReadError> {
    let (head, args) = child_list(node, section)?;
    match head {
        "xy" => {
            chain.append(parse_point(args, section)?);
            Ok(())
        }
        "arc" => {
            let (mut start, mut mid, mut end_pt) = (None, None, None);
            for child in args {
                let (name, a) = child_list(child, section)?;
                let slot = match name {
                    "start" => &mut start,
                    "mid" => &mut mid,
                    "end" => &mut end_pt,
                    _ => return Err(bad(section, "expecting start, mid or end")),
                };
                *slot = Some(parse_point(a, section)?);
            }
            let start = start.ok_or_else(|| bad(section, "expecting start"))?;
            let mid = mid.ok_or_else(|| bad(section, "expecting mid"))?;
            let end_pt = end_pt.ok_or_else(|| bad(section, "expecting end"))?;
            chain.append_arc(ShapeArc {
                start,
                mid,
                end: end_pt,
                width: 0,
            });
            Ok(())
        }
        _ => Err(bad(section, "expecting xy or arc")),
    }
}

/// `parseMargins`: left, top, right and bottom.
pub(crate) fn parse_margins(args: &[Node], section: &str) -> Result<[i32; 4], ReadError> {
    let left = units(args.first(), section, "left margin")?;
    let top = units(args.get(1), section, "top margin")?;
    let right = units(args.get(2), section, "right margin")?;
    let bottom = units(args.get(3), section, "bottom margin")?;
    Ok([left, top, right, bottom])
}

/// `parseBoardItemLayer`: one layer name, then the end of the list. A name no layer has is
/// the Rescue layer.
pub(crate) fn parse_board_item_layer(
    args: &[Node],
    ctx: &ReadContext,
    section: &str,
) -> Result<PcbLayerId, ReadError> {
    let name = args
        .first()
        .and_then(atom)
        .ok_or_else(|| bad(section, "expecting a layer name"))?;
    end(args, 1, section)?;
    Ok(ctx.look_up_layer(name))
}

/// `lookUpLayerSet( m_layerMasks )`: a layer name or one of the wildcard masks.
fn look_up_layer_set(name: &str) -> LayerSet {
    let both = |a: PcbLayerId, b: PcbLayerId| LayerSet::from_layers(&[a, b]);
    match name {
        "*.Cu" => LayerSet::all_cu_mask(),
        // `LSET::InternalCuMask`: every copper layer but the two outer ones.
        "*In.Cu" => LayerSet(
            LayerSet::all_cu_mask().0
                & !LayerSet::from_layers(&[PcbLayerId::F_CU, PcbLayerId::B_CU]).0,
        ),
        "F&B.Cu" => both(PcbLayerId::F_CU, PcbLayerId::B_CU),
        "*.Adhes" => both(PcbLayerId::B_ADHES, PcbLayerId::F_ADHES),
        "*.Paste" => both(PcbLayerId::B_PASTE, PcbLayerId::F_PASTE),
        "*.Mask" => both(PcbLayerId::B_MASK, PcbLayerId::F_MASK),
        "*.SilkS" => both(PcbLayerId::B_SILKS, PcbLayerId::F_SILKS),
        "*.Fab" => both(PcbLayerId::B_FAB, PcbLayerId::F_FAB),
        "*.CrtYd" => both(PcbLayerId::B_CRTYD, PcbLayerId::F_CRTYD),
        _ => {
            // The first file format named the inner layers Inner1.Cu to Inner14.Cu, counting
            // from the other side.
            if let Some(n) = name
                .strip_prefix("Inner")
                .and_then(|r| r.strip_suffix(".Cu"))
                .and_then(|n| n.parse::<i32>().ok())
                .filter(|n| (1..=14).contains(n))
            {
                // `In15_Cu - 2 * i`.
                return LayerSet::from_layers(&[PcbLayerId(PcbLayerId::IN1_CU.0 + 28 - 2 * n)]);
            }
            match PcbLayerId::from_name(name) {
                Some(id) => LayerSet::from_layers(&[id]),
                None => {
                    crate::reader::note_drop(crate::reader::DROP_UNKNOWN_LAYER);
                    LayerSet::from_layers(&[PcbLayerId::RESCUE])
                }
            }
        }
    }
}

/// `parseBoardItemLayersAsMask`.
pub(crate) fn parse_board_item_layers_as_mask(
    args: &[Node],
    section: &str,
) -> Result<LayerSet, ReadError> {
    let mut mask = LayerSet::new();
    for arg in args {
        let name = atom(arg).ok_or_else(|| bad(section, "expecting a layer name"))?;
        mask.0 |= look_up_layer_set(name).0;
    }
    Ok(mask)
}

/// `parseNet`: the name of the net, or for a legacy file the name its number stands for.
/// The name goes into the context's net list so the reader can add the net to the board.
/// `None` for the unconnected net.
pub(crate) fn parse_net(
    args: &[Node],
    ctx: &mut ReadContext,
    section: &str,
) -> Result<Option<String>, ReadError> {
    // Legacy files (pre-10.0) have a net code in place of the name.
    if let Some(Node::Number(_)) = args.first() {
        let code = int(args.first(), section, "net number")?;
        end(args, 1, section)?;
        return Ok(ctx
            .net_codes
            .get(&code.max(0))
            .filter(|n| !n.is_empty())
            .cloned());
    }
    let name = match args.first() {
        Some(Node::Symbol(s) | Node::Str(s)) => s.clone(),
        _ => return Err(bad(section, "expecting net name")),
    };
    end(args, 1, section)?;
    // Convert overbar syntax from `~...~` to `~{...}`.
    let name = if ctx.version < 20210606 {
        convert_to_new_overbar_notation(&name)
    } else {
        name
    };
    if name.is_empty() {
        return Ok(None);
    }
    ctx.net_refs.push(name.clone());
    Ok(Some(name))
}

/// `parseCustomProperty`: a key and a value. `SetCustomProperty` keeps the first value a key
/// gets.
pub(crate) fn parse_custom_property(
    args: &[Node],
    props: &mut BTreeMap<String, String>,
    section: &str,
) -> Result<(), ReadError> {
    let key = match args.first() {
        Some(Node::Symbol(s) | Node::Str(s)) => s.clone(),
        _ => return Err(bad(section, "expecting a property name")),
    };
    let value = match args.get(1) {
        Some(Node::Symbol(s) | Node::Str(s)) => s.clone(),
        _ => return Err(bad(section, "expecting a property value")),
    };
    end(args, 2, section)?;
    props.entry(key).or_insert(value);
    Ok(())
}

/// `CurStrToKIID` of a `(uuid ..)` or `(tstamp ..)` value, then the end of the list. A value
/// that isn't a UUID reads as none.
pub(crate) fn parse_uuid(args: &[Node], section: &str) -> Result<Option<Kiid>, ReadError> {
    let uuid = match args.first() {
        Some(n) => atom(n).and_then(Kiid::parse),
        None => return Err(bad(section, "expecting a UUID")),
    };
    end(args, 1, section)?;
    Ok(uuid)
}
