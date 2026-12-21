// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (format( const PCB_TRACK* ), isDefaultTeardropParameters, formatTeardropParameters), common/io/kicad/kicad_io_utils.cpp (FormatBool, FormatOptBool) @ 2608f6001b
// Deliberate differences: KiCad prints to the output formatter; this builds the node and the board writer prettifies the whole tree. Without a board (an item on its own, as on the clipboard) a via is written as if the board had the full 32 copper layers, where KiCad refuses a via with no parent. The via's drill from the net class reads the board's default class. Text for a replica (`write_board_transport`) writes a via with no drill of its own without one, and its zone-layer overrides as `(transport_zone_layers ...)` in place of `zone_layer_connections`; a save writes neither.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `segment`, `arc` and `via`.

use lf_board::pcb_track::UNDEFINED_DRILL_DIAMETER;
use lf_board::{
    Arc, Board, DrillProps, LayerSet, PadstackMode, PcbLayerId, PostMachiningMode,
    PostMachiningProps, TeardropParameters, Track, UnconnectedLayerMode, Via, ViaType,
    ZoneLayerOverride,
};
use lf_geom::{Vector2I, format_double};
use lf_sexpr::Node;

use super::eda_text::{format_custom_properties, format_layer, format_layers, format_uuid};
use super::header::{boolean, list, num, sym, text};

fn point(name: &str, p: Vector2I) -> Node {
    list(name, vec![num(p.x), num(p.y)])
}

/// `FormatOptBool`: `(key yes)`, `(key no)` or `(key none)`.
pub(crate) fn opt_bool(key: &str, value: Option<bool>) -> Node {
    match value {
        Some(v) => boolean(key, v),
        None => list(key, vec![sym("none")]),
    }
}

/// The net, UUID and custom properties every track writes last.
fn format_tail(
    net: Option<&String>,
    uuid: Option<&lf_board::Kiid>,
    props: &std::collections::BTreeMap<String, String>,
    items: &mut Vec<Node>,
) {
    items.push(list("net", vec![text(net.map_or("", String::as_str))]));
    if let Some(uuid) = uuid {
        items.push(format_uuid(uuid));
    }
    format_custom_properties(props, items);
}

/// The part of `format( const PCB_TRACK* )` a segment and an arc share: the width is already
/// in `items`.
fn format_track_body(track: &Track, board: Option<&Board>, items: &mut Vec<Node>) {
    if track.locked {
        items.push(boolean("locked", true));
    }
    // `GetLayerSet()`: the layer, and the mask layer beside an outer copper layer.
    let mut layers = LayerSet::from_layers(&[track.layer]);
    if track.has_solder_mask {
        if track.layer == PcbLayerId::F_CU {
            layers.set(PcbLayerId::F_MASK);
        } else if track.layer == PcbLayerId::B_CU {
            layers.set(PcbLayerId::B_MASK);
        }
    }
    if layers.0.count_ones() > 1 {
        items.push(format_layers(layers, board));
    } else {
        items.push(format_layer(track.layer, false));
    }
    let external = track.layer == PcbLayerId::F_CU || track.layer == PcbLayerId::B_CU;
    if track.has_solder_mask
        && external
        && let Some(margin) = track.solder_mask_margin
    {
        items.push(list("solder_mask_margin", vec![num(margin)]));
    }
    format_tail(
        track.net.as_ref(),
        track.uuid.as_ref(),
        &track.custom_properties,
        items,
    );
}

/// `format( const PCB_TRACK* )` for a segment.
pub(crate) fn format_track(track: &Track, board: Option<&Board>) -> Node {
    let mut items = vec![
        sym("segment"),
        point("start", track.start),
        point("end", track.end),
        list("width", vec![num(track.width)]),
    ];
    format_track_body(track, board, &mut items);
    Node::List(items)
}

/// `format( const PCB_TRACK* )` for an arc.
pub(crate) fn format_arc(arc: &Arc, board: Option<&Board>) -> Node {
    let mut items = vec![
        sym("arc"),
        point("start", arc.track.start),
        point("mid", arc.mid),
        point("end", arc.track.end),
        list("width", vec![num(arc.track.width)]),
    ];
    format_track_body(&arc.track, board, &mut items);
    Node::List(items)
}

/// `isDefaultTeardropParameters`.
pub(crate) fn is_default_teardrop_parameters(params: &TeardropParameters) -> bool {
    *params == TeardropParameters::default()
}

/// `formatTeardropParameters`.
pub(crate) fn format_teardrop_parameters(params: &TeardropParameters) -> Node {
    list(
        "teardrops",
        vec![
            list(
                "best_length_ratio",
                vec![Node::Number(format_double(params.best_length_ratio))],
            ),
            list("max_length", vec![num(params.td_max_len)]),
            list(
                "best_width_ratio",
                vec![Node::Number(format_double(params.best_width_ratio))],
            ),
            list("max_width", vec![num(params.td_max_width)]),
            boolean("curved_edges", params.curved_edges),
            list(
                "filter_ratio",
                vec![Node::Number(format_double(
                    params.width_to_size_filter_ratio,
                ))],
            ),
            boolean("enabled", params.enabled),
            boolean("allow_two_segments", params.allow_use_two_tracks),
            boolean("prefer_zone_connections", !params.td_on_pads_in_zones),
        ],
    )
}

/// The `(backdrill ..)` and `(tertiary_drill ..)` forms.
pub(crate) fn format_secondary_drill(key: &str, drill: &DrillProps) -> Option<Node> {
    if drill.size.x > 0 && drill.start != PcbLayerId::UNDEFINED {
        Some(list(
            key,
            vec![
                list("size", vec![num(drill.size.x)]),
                list(
                    "layers",
                    vec![text(&drill.start.name()), text(&drill.end.name())],
                ),
            ],
        ))
    } else {
        None
    }
}

/// The `formatPostMachining` lambda.
pub(crate) fn format_post_machining(key: &str, props: &PostMachiningProps) -> Option<Node> {
    let mode = match props.mode {
        None | Some(PostMachiningMode::NotPostMachined) => return None,
        Some(PostMachiningMode::Counterbore) => "counterbore",
        // The writer names every other mode a countersink, as KiCad does.
        Some(_) => "countersink",
    };
    let mut items = vec![sym(mode)];
    if props.size > 0 {
        items.push(list("size", vec![num(props.size)]));
    }
    if props.depth > 0 {
        items.push(list("depth", vec![num(props.depth)]));
    }
    if props.angle > 0 {
        items.push(list(
            "angle",
            vec![Node::Number(format_double(f64::from(props.angle) / 10.0))],
        ));
    }
    Some(list(key, items))
}

/// The copper layers of the board from front to back, as `GetEnabledLayers().CuStack()`; an
/// item with no board sees all thirty-two.
pub(crate) fn cu_stack(board: Option<&Board>) -> Vec<PcbLayerId> {
    match board {
        Some(b) => b.layers.cu_stack(),
        None => {
            let mut stack = vec![PcbLayerId::F_CU];
            stack.extend((0..30).map(|n| PcbLayerId(PcbLayerId::IN1_CU.0 + 2 * n)));
            stack.push(PcbLayerId::B_CU);
            stack
        }
    }
}

/// Text for transport only: every zone-layer override an item holds, as
/// `(transport_zone_layers (flashed N ...) (no_connection N ...))` with layer numbers.
/// `zone_layer_connections` lists only the layers forced flashed, and its reader forces every
/// other copper layer to no connection, so it can't give a reader the item's own overrides.
/// `None` when the item holds none and a save would write no `zone_layer_connections`.
pub(crate) fn transport_zone_layers(
    get: impl Fn(PcbLayerId) -> ZoneLayerOverride,
    saved_lists_them: bool,
) -> Option<Node> {
    let held: Vec<(PcbLayerId, ZoneLayerOverride)> = (0..PcbLayerId::COUNT)
        .map(PcbLayerId)
        .map(|l| (l, get(l)))
        .collect();
    transport_zone_layers_held(held, saved_lists_them)
}

/// [`transport_zone_layers`] from the overrides an item holds, by layer, so the layers it
/// holds none on needn't be asked about one by one.
pub(crate) fn transport_zone_layers_held(
    held: impl IntoIterator<Item = (PcbLayerId, ZoneLayerOverride)>,
    saved_lists_them: bool,
) -> Option<Node> {
    let mut flashed = Vec::new();
    let mut none = Vec::new();
    for (l, value) in held {
        if !(0..PcbLayerId::COUNT).contains(&l.0) {
            continue;
        }
        match value {
            ZoneLayerOverride::ForceFlashed => flashed.push(Node::Number(l.0.to_string())),
            ZoneLayerOverride::ForceNoZoneConnection => none.push(Node::Number(l.0.to_string())),
            ZoneLayerOverride::None => {}
        }
    }
    if flashed.is_empty() && none.is_empty() && !saved_lists_them {
        return None;
    }
    let mut items = vec![sym("transport_zone_layers")];
    if !flashed.is_empty() {
        items.push(list("flashed", flashed));
    }
    if !none.is_empty() {
        items.push(list("no_connection", none));
    }
    Some(Node::List(items))
}

/// `format( const PCB_TRACK* )` for a via.
pub(crate) fn format_via(via: &Via, board: Option<&Board>) -> Node {
    let mut items = vec![sym("via")];
    match via.via_type {
        // The default shape isn't written.
        ViaType::Through => {}
        ViaType::Blind => items.push(sym("blind")),
        ViaType::Buried => items.push(sym("buried")),
        ViaType::Microvia => items.push(sym("micro")),
    }
    let (layer1, layer2) = via.layer_pair();

    items.push(point("at", via.position));
    items.push(list("size", vec![num(via.width(PcbLayerId::F_CU))]));

    // Old boards were using UNDEFINED_DRILL_DIAMETER for the via drill when it was the net
    // class value; recent boards always set it, and the value is always stored. Text for
    // transport leaves such a via without a drill, so a reader takes its net class's, as the
    // board it was written from does.
    if !(crate::writer::replica_text() && via.drill() == UNDEFINED_DRILL_DIAMETER) {
        let drill = if via.drill() != UNDEFINED_DRILL_DIAMETER {
            via.drill()
        } else {
            let class = board.map(|b| &b.design_settings.net_settings.default_netclass);
            via.drill_value((
                class.and_then(|c| c.via_drill),
                class.and_then(|c| c.microvia_drill),
            ))
        };
        items.push(list("drill", vec![num(drill)]));
    }

    let padstack = &via.padstack;
    items.extend(format_secondary_drill(
        "backdrill",
        &padstack.secondary_drill,
    ));
    items.extend(format_secondary_drill(
        "tertiary_drill",
        &padstack.tertiary_drill,
    ));
    items.extend(format_post_machining(
        "front_post_machining",
        &padstack.front_post_machining,
    ));
    items.extend(format_post_machining(
        "back_post_machining",
        &padstack.back_post_machining,
    ));

    items.push(list(
        "layers",
        vec![text(&layer1.name()), text(&layer2.name())],
    ));

    match padstack.unconnected_layer_mode {
        UnconnectedLayerMode::RemoveAll => {
            items.push(boolean("remove_unused_layers", true));
            items.push(boolean("keep_end_layers", false));
        }
        UnconnectedLayerMode::RemoveExceptStartAndEnd => {
            items.push(boolean("remove_unused_layers", true));
            items.push(boolean("keep_end_layers", true));
        }
        UnconnectedLayerMode::StartEndOnly => items.push(boolean("start_end_only", true)),
        UnconnectedLayerMode::KeepAll => {}
    }

    if via.locked {
        items.push(boolean("locked", true));
    }
    if via.is_free {
        items.push(boolean("free", true));
    }

    if crate::writer::replica_text() {
        items.extend(transport_zone_layers(
            |l| via.zone_layer_override(l),
            via.remove_unconnected(),
        ));
    } else if via.remove_unconnected() {
        let flashed = cu_stack(board)
            .into_iter()
            .filter(|l| via.zone_layer_override(*l) == ZoneLayerOverride::ForceFlashed)
            .map(|l| text(&l.name()))
            .collect();
        items.push(list("zone_layer_connections", flashed));
    }

    let (front, back) = (&padstack.front_outer, &padstack.back_outer);
    if front.has_solder_mask.is_some() || back.has_solder_mask.is_some() {
        items.push(list(
            "tenting",
            vec![
                opt_bool("front", front.has_solder_mask),
                opt_bool("back", back.has_solder_mask),
            ],
        ));
    }
    if padstack.drill.is_capped.is_some() {
        items.push(opt_bool("capping", padstack.drill.is_capped));
    }
    if front.has_covering.is_some() || back.has_covering.is_some() {
        items.push(list(
            "covering",
            vec![
                opt_bool("front", front.has_covering),
                opt_bool("back", back.has_covering),
            ],
        ));
    }
    if front.has_plugging.is_some() || back.has_plugging.is_some() {
        items.push(list(
            "plugging",
            vec![
                opt_bool("front", front.has_plugging),
                opt_bool("back", back.has_plugging),
            ],
        ));
    }
    if padstack.drill.is_filled.is_some() {
        items.push(opt_bool("filling", padstack.drill.is_filled));
    }

    if padstack.mode() != PadstackMode::Normal {
        let mut stack = vec![sym("padstack")];
        let sized = |name: &str, layer: PcbLayerId| {
            list(
                "layer",
                vec![text(name), list("size", vec![num(padstack.size(layer).x)])],
            )
        };
        if padstack.mode() == PadstackMode::FrontInnerBack {
            stack.push(list("mode", vec![sym("front_inner_back")]));
            stack.push(sized("Inner", lf_board::Padstack::INNER_LAYERS));
            stack.push(sized("B.Cu", PcbLayerId::B_CU));
        } else {
            stack.push(list("mode", vec![sym("custom")]));
            let count = board.map_or(32, |b| b.layers.copper_layer_count());
            // `LAYER_RANGE( F_Cu, B_Cu, count )`: front to back, but not F.Cu itself.
            let inner = (0..count.saturating_sub(2) as i32)
                .map(|n| PcbLayerId(PcbLayerId::IN1_CU.0 + 2 * n));
            for layer in inner.chain(std::iter::once(PcbLayerId::B_CU)) {
                stack.push(sized(&layer.name(), layer));
            }
        }
        items.push(Node::List(stack));
    }

    if !is_default_teardrop_parameters(&via.teardrop) {
        items.push(format_teardrop_parameters(&via.teardrop));
    }

    format_tail(
        via.net.as_ref(),
        via.uuid.as_ref(),
        &via.custom_properties,
        &mut items,
    );
    Node::List(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf_board::Pad;

    /// A pad's overrides written from those it holds are those asked about layer by layer.
    #[test]
    fn held_zone_layers_are_written_as_those_asked_about() {
        let mut pads = vec![Pad::default()];
        let mut pad = Pad::default();
        for (layer, value) in [
            (0, ZoneLayerOverride::ForceFlashed),
            (2, ZoneLayerOverride::ForceNoZoneConnection),
            (31, ZoneLayerOverride::ForceFlashed),
            (40, ZoneLayerOverride::ForceNoZoneConnection),
            (127, ZoneLayerOverride::ForceFlashed),
            (128, ZoneLayerOverride::ForceFlashed),
            (-1, ZoneLayerOverride::ForceNoZoneConnection),
            (5, ZoneLayerOverride::None),
        ] {
            pad.set_zone_layer_override(PcbLayerId(layer), value);
            pads.push(pad.clone());
        }
        for pad in &pads {
            for saved in [false, true] {
                assert_eq!(
                    transport_zone_layers_held(pad.zone_layer_overrides(), saved),
                    transport_zone_layers(|l| pad.zone_layer_override(l), saved),
                );
            }
        }
    }
}
