// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parsePCB_TRACK, parseARC, parsePCB_VIA, parseViastack, parseFrontBackOptBool, parseOptBool, parseDrillSpanBody, parsePostMachining, parseTEARDROP_PARAMETERS, parseLayersForCuItemWithSoldermask, lookUpLayer) @ 2608f6001b
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". A track or arc on a layer that isn't copper is dropped (the parser returns null, and the board never gets it), which is `Parsed::Dropped` here. A via's zone-layer overrides are set from the board's copper layer count in the read context, which stands for `BoardCopperLayerCount()`. A bare flag symbol such as `free` reads as `parseMaybeAbsentBool( true )` does. It also reads a via's `transport_zone_layers`, which only text for a replica holds and KiCad doesn't know.
// SPDX-License-Identifier: GPL-3.0-or-later

use lf_board::padstack::DrillSpan;
use lf_board::pcb_track::is_copper_layer;
use lf_board::{
    Arc, LayerSet, PadstackMode, PcbLayerId, PostMachiningMode, PostMachiningProps,
    TeardropParameters, Track, UnconnectedLayerMode, Via, ViaType, ZoneLayerOverride,
};
use lf_geom::{Vector2I, ki_round};
use lf_sexpr::Node;

use super::ReadContext;
use super::header::{atom, bad, child_list, double, end, int, symbol_or_number, units};
use super::item_tokens::{
    maybe_absent_bool, parse_board_item_layer, parse_board_item_layers_as_mask,
    parse_custom_property, parse_net, parse_point, parse_uuid,
};
use crate::reader::ReadError;

/// What a track-like parser makes of a node.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ParsedTrack {
    Track(Track),
    Arc(Arc),
    /// A track on a layer that isn't copper, which the board never gets.
    Dropped,
}

/// The end of the tracks' `(layers ...)` mask rules: `parseLayersForCuItemWithSoldermask`.
fn parse_layers_for_cu_item_with_soldermask(
    args: &[Node],
    section: &str,
) -> Result<LayerSet, ReadError> {
    let mask = parse_board_item_layers_as_mask(args, section)?;
    let both = |a: PcbLayerId, b: PcbLayerId| LayerSet::from_layers(&[a, b]);
    let count = |s: LayerSet| s.0.count_ones();
    let inter = |a: LayerSet, b: LayerSet| LayerSet(a.0 & b.0);
    let masks = both(PcbLayerId::F_MASK, PcbLayerId::B_MASK);

    if count(inter(mask, LayerSet::all_cu_mask())) != 1 {
        return Err(bad(section, "expecting single copper layer"));
    }
    if count(inter(mask, masks)) > 1 {
        return Err(bad(section, "expecting max one soldermask layer"));
    }
    // `LSET::InternalCuMask()`: every copper layer but the outer two.
    let internal =
        LayerSet(LayerSet::all_cu_mask().0 & !both(PcbLayerId::F_CU, PcbLayerId::B_CU).0);
    if inter(mask, internal).0 != 0 && inter(mask, masks).0 != 0 {
        return Err(bad(
            section,
            "expecting no mask layer when track is on internal layer",
        ));
    }
    if count(inter(mask, both(PcbLayerId::F_CU, PcbLayerId::B_MASK))) > 1
        || count(inter(mask, both(PcbLayerId::B_CU, PcbLayerId::F_MASK))) > 1
    {
        return Err(bad(section, "expecting copper and mask on the same side"));
    }
    Ok(mask)
}

/// `PCB_TRACK::SetLayerSet`: the copper layer the track is on, and whether it is open on the
/// solder mask.
fn set_layer_set(track: &mut Track, mask: LayerSet) {
    for id in 0..PcbLayerId::COUNT {
        let layer = PcbLayerId(id);
        if !mask.contains(layer) {
            continue;
        }
        if is_copper_layer(layer) {
            track.layer = layer;
        } else if layer == PcbLayerId::F_MASK || layer == PcbLayerId::B_MASK {
            track.has_solder_mask = true;
        }
    }
}

/// What the children of a `segment` and of an `arc` share: everything but the middle point.
/// Returns `true` when `head` was one of them.
fn parse_track_child(
    track: &mut Track,
    child: &Node,
    head: &str,
    args: &[Node],
    ctx: &mut ReadContext,
    section: &str,
) -> Result<bool, ReadError> {
    match head {
        "start" => track.start = parse_point(args, section)?,
        "end" => track.end = parse_point(args, section)?,
        "width" => {
            track.width = units(args.first(), section, "width")?;
            end(args, 1, section)?;
        }
        "layer" => track.layer = parse_board_item_layer(args, ctx, section)?,
        "layers" => {
            let mask = parse_layers_for_cu_item_with_soldermask(args, section)?;
            set_layer_set(track, mask);
        }
        "solder_mask_margin" => {
            track.solder_mask_margin = Some(units(
                args.first(),
                section,
                "local solder mask margin value",
            )?);
            end(args, 1, section)?;
        }
        "net" => track.net = parse_net(args, ctx, section)?,
        "tstamp" | "uuid" => track.uuid = parse_uuid(args, section)?,
        // We continue to parse the status field but it is no longer written.
        "status" => {
            match args.first() {
                Some(Node::Number(_) | Node::Symbol(_)) => {}
                _ => return Err(bad(section, "expecting a number")),
            }
            end(args, 1, section)?;
        }
        "locked" => track.locked = maybe_absent_bool(child, true, section)?,
        "custom_property" => parse_custom_property(args, &mut track.custom_properties, section)?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `parsePCB_TRACK`.
pub(crate) fn parse_pcb_track(
    node: &Node,
    ctx: &mut ReadContext,
) -> Result<ParsedTrack, ReadError> {
    const S: &str = "segment";
    let mut track = Track::default();
    for child in node.children() {
        // Legacy locked flag.
        if matches!(child, Node::Symbol(s) if s == "locked") {
            track.locked = true;
            continue;
        }
        let (head, args) = child_list(child, S)?;
        if !parse_track_child(&mut track, child, head, args, ctx, S)? {
            return Err(bad(
                S,
                "expecting start, end, width, layer, solder_mask_margin, net, tstamp, uuid or locked",
            ));
        }
    }
    if !is_copper_layer(track.layer) {
        // No point in asserting; these usually come from hand-edited boards.
        crate::reader::note_drop(crate::reader::DROP_TRACK_OFF_COPPER);
        return Ok(ParsedTrack::Dropped);
    }
    Ok(ParsedTrack::Track(track))
}

/// `parseARC`.
pub(crate) fn parse_arc(node: &Node, ctx: &mut ReadContext) -> Result<ParsedTrack, ReadError> {
    const S: &str = "arc";
    let mut arc = Arc::default();
    for child in node.children() {
        // Legacy locked.
        if matches!(child, Node::Symbol(s) if s == "locked") {
            arc.track.locked = true;
            continue;
        }
        let (head, args) = child_list(child, S)?;
        if head == "mid" {
            arc.mid = parse_point(args, S)?;
        } else if !parse_track_child(&mut arc.track, child, head, args, ctx, S)? {
            return Err(bad(
                S,
                "expecting start, mid, end, width, layer, solder_mask_margin, net, tstamp, uuid or status",
            ));
        }
    }
    if !is_copper_layer(arc.track.layer) {
        crate::reader::note_drop(crate::reader::DROP_ARC_OFF_COPPER);
        return Ok(ParsedTrack::Dropped);
    }
    // Collinear points have no arc centre, so load them as the straight track they describe.
    if lf_geom::arc::is_straight_arc(arc.track.start, arc.mid, arc.track.end) {
        crate::reader::note_drop(crate::reader::DROP_STRAIGHT_ARC);
        return Ok(ParsedTrack::Track(arc.track));
    }
    Ok(ParsedTrack::Arc(arc))
}

/// `parseOptBool`: `yes`, `no` or `none`.
pub(crate) fn parse_opt_bool(args: &[Node], section: &str) -> Result<Option<bool>, ReadError> {
    match args.first() {
        Some(Node::Symbol(s)) if s == "yes" => Ok(Some(true)),
        Some(Node::Symbol(s)) if s == "no" => Ok(Some(false)),
        Some(Node::Symbol(s)) if s == "none" => Ok(None),
        _ => Err(bad(section, "expecting yes, no or none")),
    }
}

/// `parseFrontBackOptBool`: the front and back values of `(tenting ...)`, `(covering ...)` and
/// `(plugging ...)`. `allow_legacy` also takes the old `(tenting front back)` form.
pub(crate) fn parse_front_back_opt_bool(
    args: &[Node],
    allow_legacy: bool,
    section: &str,
) -> Result<(Option<bool>, Option<bool>), ReadError> {
    let (mut front, mut back) = (None, None);
    // The legacy form is chosen by the first token not opening a list.
    if allow_legacy && !matches!(args.first(), Some(Node::List(_))) {
        for arg in args {
            match arg {
                Node::Symbol(s) if s == "front" => front = Some(true),
                Node::Symbol(s) if s == "back" => back = Some(true),
                Node::Symbol(s) if s == "none" => {
                    front = None;
                    back = None;
                }
                _ => return Err(bad(section, "expecting front, back or none")),
            }
        }
        return Ok((front, back));
    }
    for arg in args {
        if !matches!(arg, Node::List(_)) {
            return Err(bad(section, "expecting ("));
        }
        let (head, a) = child_list(arg, section)?;
        match head {
            "front" => front = parse_opt_bool(a, section)?,
            "back" => back = parse_opt_bool(a, section)?,
            _ => return Err(bad(section, "expecting front or back")),
        }
        end(a, 1, section)?;
    }
    Ok((front, back))
}

/// `parseTEARDROP_PARAMETERS`.
pub(crate) fn parse_teardrop_parameters(
    args: &[Node],
    params: &mut TeardropParameters,
    section: &str,
) -> Result<(), ReadError> {
    params.enabled = false;
    params.allow_use_two_tracks = false;
    params.td_on_pads_in_zones = true;

    for child in args {
        // A flag may be written bare.
        let head = match child {
            Node::List(_) => child.head().unwrap_or(""),
            other => atom(other).unwrap_or(""),
        };
        let a = child.children();
        match head {
            "enabled" => params.enabled = maybe_absent_bool(child, true, section)?,
            "allow_two_segments" => {
                params.allow_use_two_tracks = maybe_absent_bool(child, true, section)?;
            }
            "prefer_zone_connections" => {
                params.td_on_pads_in_zones = !maybe_absent_bool(child, false, section)?;
            }
            "best_length_ratio" => {
                params.best_length_ratio =
                    double(a.first(), section, "teardrop best length ratio")?;
                end(a, 1, section)?;
            }
            "max_length" => {
                params.td_max_len = units(a.first(), section, "teardrop max length")?;
                end(a, 1, section)?;
            }
            "best_width_ratio" => {
                params.best_width_ratio = double(a.first(), section, "teardrop best width ratio")?;
                end(a, 1, section)?;
            }
            "max_width" => {
                params.td_max_width = units(a.first(), section, "teardrop max width")?;
                end(a, 1, section)?;
            }
            // Legacy token.
            "curve_points" => {
                params.curved_edges = int(a.first(), section, "teardrop curve points count")? > 0;
                end(a, 1, section)?;
            }
            "curved_edges" => params.curved_edges = maybe_absent_bool(child, true, section)?,
            "filter_ratio" => {
                params.width_to_size_filter_ratio =
                    double(a.first(), section, "teardrop filter ratio")?;
                end(a, 1, section)?;
            }
            _ => {
                return Err(bad(
                    section,
                    "expecting enabled, allow_two_segments, prefer_zone_connections, best_length_ratio, max_length, best_width_ratio, max_width, curve_points or filter_ratio",
                ));
            }
        }
    }
    Ok(())
}

/// `parsePostMachining`: `counterbore` or `countersink`, then `(size ..)`, `(depth ..)` and
/// `(angle ..)`.
pub(crate) fn parse_post_machining(
    args: &[Node],
    props: &mut PostMachiningProps,
    section: &str,
) -> Result<(), ReadError> {
    props.mode = Some(match args.first() {
        Some(Node::Symbol(s)) if s == "counterbore" => PostMachiningMode::Counterbore,
        Some(Node::Symbol(s)) if s == "countersink" => PostMachiningMode::Countersink,
        _ => return Err(bad(section, "expecting counterbore or countersink")),
    });
    for child in &args[1..] {
        let (head, a) = child_list(child, section)?;
        match head {
            "size" => {
                props.size = units(a.first(), section, "post machining size")?;
                end(a, 1, section)?;
            }
            "depth" => {
                props.depth = units(a.first(), section, "post machining depth")?;
                end(a, 1, section)?;
            }
            "angle" => {
                props.angle = ki_round(double(a.first(), section, "post machining angle")? * 10.0);
                end(a, 1, section)?;
            }
            _ => return Err(bad(section, "expecting size, depth, or angle")),
        }
    }
    Ok(())
}

/// `(transport_zone_layers (flashed N ...) (no_connection N ...))`, which only text for
/// transport holds: the item's zone-layer overrides exactly, by layer number. Every layer not
/// listed has none.
pub(crate) fn parse_transport_zone_layers(
    args: &[Node],
    mut set: impl FnMut(PcbLayerId, ZoneLayerOverride),
    section: &str,
) -> Result<(), ReadError> {
    for id in 0..PcbLayerId::COUNT {
        set(PcbLayerId(id), ZoneLayerOverride::None);
    }
    for child in args {
        let (head, layers) = child_list(child, section)?;
        let value = match head {
            "flashed" => ZoneLayerOverride::ForceFlashed,
            "no_connection" => ZoneLayerOverride::ForceNoZoneConnection,
            _ => return Err(bad(section, format!("unexpected `{head}` in zone layers"))),
        };
        for layer in layers {
            let id = int(Some(layer), section, "a layer number")?;
            let layer = PcbLayerId(id);
            if !(0..PcbLayerId::COUNT).contains(&id) || !is_copper_layer(layer) {
                return Err(bad(section, format!("{id} is not a copper layer")));
            }
            set(layer, value);
        }
    }
    Ok(())
}

/// `lookUpLayer( m_layerIndices, true )`: "UNDEFINED" is allowed.
fn look_up_layer_allow_undefined(ctx: &ReadContext, name: &str) -> PcbLayerId {
    match ctx.look_up_fixed_layer(name) {
        Some(layer) => layer,
        None if name == "UNDEFINED" => PcbLayerId::UNDEFINED,
        None => {
            crate::reader::note_drop(crate::reader::DROP_UNKNOWN_LAYER);
            PcbLayerId::RESCUE
        }
    }
}

/// The body of `(backdrill ...)` and `(tertiary_drill ...)`: `(size ..)` and `(layers ..)`.
pub(crate) fn parse_secondary_drill(
    args: &[Node],
    drill: &mut lf_board::DrillProps,
    ctx: &ReadContext,
    section: &str,
    size_what: &str,
) -> Result<(), ReadError> {
    for child in args {
        let (head, a) = child_list(child, section)?;
        match head {
            "size" => {
                let size = units(a.first(), section, size_what)?;
                drill.size = Vector2I::new(size, size);
                end(a, 1, section)?;
            }
            "layers" => {
                let name = |n: Option<&Node>| symbol_or_number(n, section, "layer name");
                drill.start = look_up_layer_allow_undefined(ctx, &name(a.first())?);
                drill.end = look_up_layer_allow_undefined(ctx, &name(a.get(1))?);
                end(a, 2, section)?;
            }
            _ => return Err(bad(section, "expecting size or layers")),
        }
    }
    if drill.start == PcbLayerId::UNDEFINED {
        drill.size = Vector2I::default();
    }
    Ok(())
}

/// `parseViastack`: the padstack mode and the size of the layers that have their own.
fn parse_viastack(args: &[Node], via: &mut Via, ctx: &ReadContext) -> Result<(), ReadError> {
    const S: &str = "padstack";
    for child in args {
        let (head, a) = child_list(child, S)?;
        match head {
            "mode" => {
                let mode = match a.first() {
                    Some(Node::Symbol(s)) if s == "front_inner_back" => {
                        PadstackMode::FrontInnerBack
                    }
                    Some(Node::Symbol(s)) if s == "custom" => PadstackMode::Custom,
                    _ => return Err(bad(S, "expecting front_inner_back or custom")),
                };
                via.padstack.set_mode(mode);
                end(a, 1, S)?;
            }
            "layer" => {
                let name = symbol_or_number(a.first(), S, "layer name")?;
                let cur_layer = if name == "Inner" {
                    if via.padstack.mode() != PadstackMode::FrontInnerBack {
                        return Err(bad(S, "invalid padstack layer"));
                    }
                    lf_board::Padstack::INNER_LAYERS
                } else {
                    ctx.look_up_layer(&name)
                };
                if !is_copper_layer(cur_layer) {
                    return Err(bad(S, format!("invalid padstack layer '{name}'")));
                }
                for prop in &a[1..] {
                    let (prop_head, p) = child_list(prop, S)?;
                    if prop_head != "size" {
                        return Err(bad(S, "expecting size"));
                    }
                    let diameter = units(p.first(), S, "via width")?;
                    via.padstack
                        .set_size(Vector2I::new(diameter, diameter), cur_layer);
                    end(p, 1, S)?;
                }
            }
            _ => return Err(bad(S, "expecting mode or layer")),
        }
    }
    Ok(())
}

/// `parsePCB_VIA`.
pub(crate) fn parse_pcb_via(node: &Node, ctx: &mut ReadContext) -> Result<Via, ReadError> {
    const S: &str = "via";
    let mut via = Via::default();

    // File format default is no-token == no-feature.
    via.padstack.unconnected_layer_mode = UnconnectedLayerMode::KeepAll;

    // Versions before 10.0 had no protection features other than tenting, so those features
    // must be interpreted as OFF in legacy boards, not as unspecified (inherit from the board).
    if ctx.version < 20250228 {
        via.padstack.front_outer.has_covering = Some(false);
        via.padstack.back_outer.has_covering = Some(false);
        via.padstack.front_outer.has_plugging = Some(false);
        via.padstack.back_outer.has_plugging = Some(false);
        via.padstack.drill.is_filled = Some(false);
        via.padstack.drill.is_capped = Some(false);
    }

    for child in node.children() {
        let (head, args) = match child {
            Node::List(_) => child_list(child, S)?,
            Node::Symbol(s) => (s.as_str(), &[][..]),
            _ => return Err(bad(S, "expecting a via token")),
        };
        match head {
            "blind" => via.via_type = ViaType::Blind,
            "buried" => via.via_type = ViaType::Buried,
            "micro" => via.via_type = ViaType::Microvia,
            "at" => {
                let pt = parse_point(args, S)?;
                via.position = pt;
            }
            "size" => {
                let width = units(args.first(), S, "via width")?;
                via.set_width(PcbLayerId::F_CU, width);
                end(args, 1, S)?;
            }
            "drill" => {
                let drill = units(args.first(), S, "drill diameter")?;
                via.set_drill(drill);
                end(args, 1, S)?;
            }
            "layers" => {
                let name = |n: Option<&Node>| symbol_or_number(n, S, "layer name");
                let layer1 = ctx.look_up_layer(&name(args.first())?);
                let layer2 = ctx.look_up_layer(&name(args.get(1))?);
                via.set_layer_pair_in(layer1, layer2, ctx.copper_layer_count);
                end(args, 2, S)?;
            }
            "net" => via.net = parse_net(args, ctx, S)?,
            "remove_unused_layers" => {
                if maybe_absent_bool(child, true, S)? {
                    via.set_remove_unconnected(true);
                }
            }
            "keep_end_layers" => {
                if maybe_absent_bool(child, true, S)? {
                    via.set_keep_start_end(true);
                }
            }
            "start_end_only" => {
                if maybe_absent_bool(child, true, S)? {
                    via.padstack.unconnected_layer_mode = UnconnectedLayerMode::StartEndOnly;
                }
            }
            "zone_layer_connections" => {
                // Ensure only copper layers are stored in the override array.
                for layer in via.copper_layers(ctx.copper_layer_count) {
                    via.set_zone_layer_override(layer, ZoneLayerOverride::ForceNoZoneConnection);
                }
                for arg in args {
                    let name = atom(arg).ok_or_else(|| bad(S, "expecting copper layer name"))?;
                    let layer = ctx.look_up_layer(name);
                    if !is_copper_layer(layer) {
                        return Err(bad(S, "expecting copper layer name"));
                    }
                    via.set_zone_layer_override(layer, ZoneLayerOverride::ForceFlashed);
                }
            }
            "transport_zone_layers" => {
                parse_transport_zone_layers(args, |l, v| via.set_zone_layer_override(l, v), S)?
            }
            "padstack" => parse_viastack(args, &mut via, ctx)?,
            "teardrops" => parse_teardrop_parameters(args, &mut via.teardrop, S)?,
            "tenting" => {
                let (front, back) = parse_front_back_opt_bool(args, true, S)?;
                via.padstack.front_outer.has_solder_mask = front;
                via.padstack.back_outer.has_solder_mask = back;
            }
            "covering" => {
                let (front, back) = parse_front_back_opt_bool(args, false, S)?;
                via.padstack.front_outer.has_covering = front;
                via.padstack.back_outer.has_covering = back;
            }
            "plugging" => {
                let (front, back) = parse_front_back_opt_bool(args, false, S)?;
                via.padstack.front_outer.has_plugging = front;
                via.padstack.back_outer.has_plugging = back;
            }
            "filling" => {
                via.padstack.drill.is_filled = parse_opt_bool(args, S)?;
                end(args, 1, S)?;
            }
            "capping" => {
                via.padstack.drill.is_capped = parse_opt_bool(args, S)?;
                end(args, 1, S)?;
            }
            "tstamp" | "uuid" => via.uuid = parse_uuid(args, S)?,
            // We continue to parse the status field but it is no longer written.
            "status" => {
                match args.first() {
                    Some(Node::Number(_) | Node::Symbol(_)) => {}
                    _ => return Err(bad(S, "expecting a number")),
                }
                end(args, 1, S)?;
            }
            "locked" => via.locked = maybe_absent_bool(child, true, S)?,
            "free" => via.is_free = maybe_absent_bool(child, true, S)?,
            "backdrill" => {
                parse_secondary_drill(
                    args,
                    &mut via.padstack.secondary_drill,
                    ctx,
                    S,
                    "backdrill size",
                )?;
            }
            "tertiary_drill" => {
                parse_secondary_drill(
                    args,
                    &mut via.padstack.tertiary_drill,
                    ctx,
                    S,
                    "tertiary drill size",
                )?;
            }
            "front_post_machining" => {
                parse_post_machining(args, &mut via.padstack.front_post_machining, S)?;
            }
            "back_post_machining" => {
                parse_post_machining(args, &mut via.padstack.back_post_machining, S)?;
            }
            "custom_property" => parse_custom_property(args, &mut via.custom_properties, S)?,
            _ => {
                return Err(bad(
                    S,
                    "expecting blind, micro, at, size, drill, layers, net, free, tstamp, uuid, status, teardrops, backdrill, tertiary_drill, front_post_machining, or back_post_machining",
                ));
            }
        }
    }
    Ok(via)
}

/// `parseDrillSpanBody`: the two layer names of a drill map's `(span ..)`, then the `backdrill`
/// and `npth` flags in any order. `args` start at the first layer name.
pub(crate) fn parse_drill_span_body(args: &[Node], section: &str) -> Result<DrillSpan, ReadError> {
    let layer = |n: Option<&Node>| -> Result<PcbLayerId, ReadError> {
        let name = symbol_or_number(n, section, "layer name")?;
        Ok(PcbLayerId(PcbLayerId::name_to_layer(&name)))
    };
    let start_layer = layer(args.first())?;
    let end_layer = layer(args.get(1))?;
    let (mut backdrill, mut non_plated) = (false, false);
    for arg in args.iter().skip(2) {
        match arg {
            Node::Symbol(s) if s == "backdrill" => backdrill = true,
            Node::Symbol(s) if s == "npth" => non_plated = true,
            _ => {}
        }
    }
    Ok(DrillSpan {
        start_layer,
        end_layer,
        is_backdrill: backdrill,
        is_non_plated_file: non_plated,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Node {
        lf_sexpr::parse(text).unwrap()
    }

    #[test]
    fn a_span_reads_its_layers_and_flags() {
        let node = parse("(span \"F.Cu\" \"In2.Cu\" backdrill npth)");
        let span = parse_drill_span_body(node.children(), "span").unwrap();
        assert_eq!(span.start_layer, PcbLayerId::F_CU);
        assert_eq!(
            span.end_layer,
            PcbLayerId(PcbLayerId::name_to_layer("In2.Cu"))
        );
        assert!(span.is_backdrill && span.is_non_plated_file);
        let plain = parse("(span \"F.Cu\" \"B.Cu\")");
        let span = parse_drill_span_body(plain.children(), "span").unwrap();
        assert!(!span.is_backdrill && !span.is_non_plated_file);
    }
}
