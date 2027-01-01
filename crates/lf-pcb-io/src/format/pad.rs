// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (format( const PAD* ), unbakeSize, unbakeSizeUniform) @ 97647cd
// Deliberate differences: KiCad prints to the output formatter; this builds the node and the board writer prettifies the whole tree. The pad's footprint is passed as its transform (`None` for a pad on its own), as the pad doesn't point at its footprint. Pad nets are always written, as the board writer does (`CTL_OMIT_PAD_NETS` is for footprint libraries). A polygon primitive with fewer than three points is left out: KiCad prints its width and fill with no opening `(gr_poly`, which unbalances the file. Text for a replica (`write_board_transport`) adds `(transport_lib_at x y angle)`, the library position and angle as held, and `(transport_zone_layers ...)`, every zone-layer override, in place of `zone_layer_connections`: neither is KiCad's, and a save writes neither. It also writes `remove_unused_layers` and `keep_end_layers` for a pad that isn't a plated hole when it holds a mode that removes layers, where a save writes them for a plated hole only.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `pad`.

use lf_board::padstack::{
    CustomShapeZoneMode, DrillShape, PadShape, PadstackMode, RECT_CHAMFER_BOTTOM_LEFT,
    RECT_CHAMFER_BOTTOM_RIGHT, RECT_CHAMFER_TOP_LEFT, RECT_CHAMFER_TOP_RIGHT,
    ZONE_CONNECTION_INHERITED,
};
use lf_board::{
    Board, Pad, PadAttrib, PadProp, PadSimElectricalType, Padstack, PcbLayerId, ShapeKind,
    ZoneLayerOverride,
};
use lf_geom::{EdaAngle, TransformTrs, Vector2I, format_angle, format_double, ki_round};
use lf_sexpr::Node;

use super::eda_text::{format_custom_properties, format_layers, format_poly_pts, format_uuid};
use super::header::{boolean, list, num, sym, text};
use super::pcb_track::{
    cu_stack, format_post_machining, format_secondary_drill, format_teardrop_parameters,
    is_default_teardrop_parameters, opt_bool,
};

fn point(name: &str, p: Vector2I) -> Node {
    list(name, vec![num(p.x), num(p.y)])
}

fn angle(name: &str, a: EdaAngle) -> Node {
    list(name, vec![Node::Number(format_angle(a.0))])
}

fn ratio(name: &str, v: f64) -> Node {
    list(name, vec![Node::Number(format_double(v))])
}

/// The `shapeName` lambda.
fn shape_name(shape: PadShape) -> &'static str {
    match shape {
        PadShape::Circle => "circle",
        PadShape::Rectangle => "rect",
        PadShape::Oval => "oval",
        PadShape::Trapezoid => "trapezoid",
        PadShape::ChamferedRect | PadShape::RoundRect => "roundrect",
        PadShape::Custom => "custom",
    }
}

/// `unbakeSize` and `unbakeSizeUniform`: a board-frame size taken back by the footprint's
/// scale, by its mean for a round drill.
fn unbake_size(size: Vector2I, fp: Option<&TransformTrs>, uniform: bool) -> Vector2I {
    let Some(t) = fp else {
        return size;
    };
    let (sx, sy) = if uniform {
        let avg = (t.scale_x + t.scale_y) * 0.5;
        (avg, avg)
    } else {
        (t.scale_x, t.scale_y)
    };
    Vector2I::new(
        ki_round(f64::from(size.x) / sx),
        ki_round(f64::from(size.y) / sy),
    )
}

/// The `formatCornerProperties` lambda.
fn format_corner_properties(pad: &Pad, layer: PcbLayerId, items: &mut Vec<Node>) {
    let shape = pad.shape(layer);
    // The radius ratio of rounded and chamfered rectangles.
    if matches!(shape, PadShape::RoundRect | PadShape::ChamferedRect) {
        items.push(ratio(
            "roundrect_rratio",
            pad.padstack.round_rect_radius_ratio(layer),
        ));
    }
    // The chamfered corners of a chamfered rectangle.
    if shape == PadShape::ChamferedRect {
        items.push(ratio("chamfer_ratio", pad.padstack.chamfer_ratio(layer)));
        let positions = pad.padstack.chamfer_positions(layer);
        let mut chamfer = Vec::new();
        for (bit, name) in [
            (RECT_CHAMFER_TOP_LEFT, "top_left"),
            (RECT_CHAMFER_TOP_RIGHT, "top_right"),
            (RECT_CHAMFER_BOTTOM_LEFT, "bottom_left"),
            (RECT_CHAMFER_BOTTOM_RIGHT, "bottom_right"),
        ] {
            if positions & bit != 0 {
                chamfer.push(sym(name));
            }
        }
        items.push(list("chamfer", chamfer));
    }
}

/// The `formatPrimitives` lambda.
fn format_primitives(pad: &Pad, layer: PcbLayerId) -> Node {
    let mut prims = vec![sym("primitives")];
    for primitive in pad.padstack.primitives(layer) {
        let shape = &primitive.shape;
        let proxy = primitive.is_proxy_item;
        let mut items: Vec<Node> = Vec::new();
        let head = match shape.kind {
            ShapeKind::Segment => {
                items.push(point("start", shape.start));
                items.push(point("end", shape.end));
                if proxy { "gr_vector" } else { "gr_line" }
            }
            ShapeKind::Rectangle => {
                items.push(point("start", shape.start));
                items.push(point("end", shape.end));
                if !proxy && shape.corner_radius > 0 {
                    items.push(list("radius", vec![num(shape.corner_radius)]));
                }
                if proxy { "gr_bbox" } else { "gr_rect" }
            }
            ShapeKind::Arc => {
                items.push(point("start", shape.start));
                items.push(point("mid", shape.arc_mid));
                items.push(point("end", shape.end));
                "gr_arc"
            }
            ShapeKind::Circle => {
                items.push(point("center", shape.start));
                items.push(point("end", shape.end));
                "gr_circle"
            }
            ShapeKind::Bezier => {
                items.push(list(
                    "pts",
                    vec![
                        point("xy", shape.start),
                        point("xy", shape.bezier_c1),
                        point("xy", shape.bezier_c2),
                        point("xy", shape.end),
                    ],
                ));
                "gr_curve"
            }
            ShapeKind::Poly => {
                if shape.is_poly_shape_valid() {
                    items.push(format_poly_pts(shape.poly.outline(0)));
                    "gr_poly"
                } else {
                    ""
                }
            }
            // A pad primitive is never an ellipse.
            ShapeKind::Ellipse | ShapeKind::EllipseArc => "",
        };
        if !proxy {
            items.push(list("width", vec![num(shape.stroke.width)]));
        }
        // The filled flag says whether circles, rectangles and polygons have a solid fill.
        if matches!(
            shape.kind,
            ShapeKind::Poly | ShapeKind::Rectangle | ShapeKind::Circle
        ) {
            items.push(boolean(
                "fill",
                shape.fill == lf_board::FillMode::FilledShape,
            ));
        }
        if !head.is_empty() {
            prims.push(list(head, items));
        }
    }
    Node::List(prims)
}

/// The custom shape's `(options ...)`.
fn format_options(pad: &Pad, layer: PcbLayerId) -> Node {
    let clearance = match pad.padstack.custom_shape_in_zone_mode {
        CustomShapeZoneMode::Convexhull => "convexhull",
        CustomShapeZoneMode::Outline => "outline",
    };
    let anchor = match pad.padstack.anchor_shape(layer) {
        PadShape::Rectangle => "rect",
        _ => "circle",
    };
    list(
        "options",
        vec![
            list("clearance", vec![sym(clearance)]),
            list("anchor", vec![sym(anchor)]),
        ],
    )
}

/// The `formatPadLayer` lambda: one layer of a padstack that isn't normal.
fn format_pad_layer(
    pad: &Pad,
    layer: PcbLayerId,
    fp: Option<&TransformTrs>,
    items: &mut Vec<Node>,
) {
    let padstack = &pad.padstack;
    items.push(list("shape", vec![sym(shape_name(pad.shape(layer)))]));
    items.push(point("size", padstack.size(layer)));
    let delta = padstack.trapezoid_delta_size(layer);
    if delta != Vector2I::default() {
        items.push(point("rect_delta", delta));
    }
    if pad.offset(layer, fp) != Vector2I::default() {
        items.push(point("offset", padstack.offset(layer)));
    }
    format_corner_properties(pad, layer, items);
    if pad.shape(layer) == PadShape::Custom {
        items.push(format_options(pad, layer));
        items.push(format_primitives(pad, layer));
    }
    let default_angle = if pad.shape(layer) == PadShape::Circle
        || (pad.shape(layer) == PadShape::Custom
            && padstack.anchor_shape(layer) == PadShape::Circle)
    {
        EdaAngle::ANGLE_45
    } else {
        EdaAngle::ANGLE_90
    };
    let spoke_angle = padstack.thermal_spoke_angle(layer);
    if spoke_angle != default_angle {
        items.push(angle("thermal_bridge_angle", spoke_angle));
    }
    if let Some(gap) = padstack.thermal_gap(layer) {
        items.push(list("thermal_gap", vec![num(gap)]));
    }
    if let Some(width) = padstack.thermal_spoke_width(layer) {
        items.push(list("thermal_bridge_width", vec![num(width)]));
    }
    if let Some(clearance) = padstack.clearance(layer) {
        items.push(list("clearance", vec![num(clearance)]));
    }
    if let Some(zc) = padstack.zone_connection(layer) {
        items.push(list("zone_connect", vec![Node::Number(zc.to_string())]));
    }
}

/// `format( const PAD* )`: a pad of a footprint placed by `fp`.
pub(crate) fn format_pad(pad: &Pad, fp: Option<&TransformTrs>, board: Option<&Board>) -> Node {
    let padstack = &pad.padstack;
    let pad_type = match pad.attribute() {
        PadAttrib::Pth => "thru_hole",
        PadAttrib::Smd => "smd",
        PadAttrib::Conn => "connect",
        PadAttrib::NonComponent => "non_component",
        PadAttrib::Npth => "np_thru_hole",
    };
    let property = match pad.property {
        PadProp::None => None,
        PadProp::Bga => Some("pad_prop_bga"),
        PadProp::FiducialGlbl => Some("pad_prop_fiducial_glob"),
        PadProp::FiducialLocal => Some("pad_prop_fiducial_loc"),
        PadProp::Testpoint => Some("pad_prop_testpoint"),
        PadProp::Heatsink => Some("pad_prop_heatsink"),
        PadProp::Castellated => Some("pad_prop_castellated"),
        PadProp::Mechanical => Some("pad_prop_mechanical"),
        PadProp::Pressfit => Some("pad_prop_pressfit"),
    };
    let sim_type = match pad.sim_electrical_type {
        PadSimElectricalType::Source => Some("source"),
        PadSimElectricalType::Sink => Some("sink"),
        PadSimElectricalType::None => None,
    };

    let mut items = vec![
        sym("pad"),
        text(&pad.number),
        sym(pad_type),
        sym(shape_name(pad.shape(PcbLayerId::F_CU))),
    ];

    let pos = pad.fp_relative_position(fp);
    let orientation = pad.orientation(fp);
    let mut at = vec![num(pos.x), num(pos.y)];
    if orientation.0 != 0.0 {
        at.push(Node::Number(format_angle(orientation.0)));
    }
    items.push(list("at", at));
    // Text for transport carries the library position and angle as they are held: read back
    // through the footprint's frame, the position above can land a nanometre away after a turn
    // that isn't a right angle.
    if crate::writer::replica_text() {
        items.push(list(
            "transport_lib_at",
            vec![
                num(pad.lib_pos.x),
                num(pad.lib_pos.y),
                Node::Number(format!("{}", pad.lib_orientation.0)),
            ],
        ));
    }

    // The stored library size: the footprint-frame value the parser reads back.
    items.push(point("size", padstack.size(PcbLayerId::F_CU)));

    let delta = padstack.trapezoid_delta_size(PcbLayerId::F_CU);
    if delta != Vector2I::default() {
        items.push(point("rect_delta", delta));
    }

    let drill = unbake_size(
        pad.drill_size(fp),
        fp,
        padstack.drill.shape == DrillShape::Circle,
    );
    let shape_offset = pad.offset(PcbLayerId::F_CU, fp);
    let force_offset = padstack
        .unique_layers()
        .into_iter()
        .any(|layer| pad.offset(layer, fp) != shape_offset);
    let has_offset = shape_offset != Vector2I::default() || force_offset;
    if drill.x > 0 || drill.y > 0 || has_offset {
        let mut d = Vec::new();
        if padstack.drill.shape == DrillShape::Oblong {
            d.push(sym("oval"));
        }
        if drill.x > 0 {
            d.push(num(drill.x));
        }
        if drill.y > 0 && drill.x != drill.y {
            d.push(num(drill.y));
        }
        // The shape offset belongs to the copper shape, but the file format puts it here.
        if has_offset {
            d.push(point("offset", padstack.offset(PcbLayerId::F_CU)));
        }
        items.push(list("drill", d));
    }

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

    if let Some(p) = property {
        items.push(list("property", vec![sym(p)]));
    }
    if let Some(s) = sim_type {
        items.push(list("sim_electrical_type", vec![sym(s)]));
    }

    items.push(format_layers(pad.layer_set(), board));

    let pth = pad.attribute() == PadAttrib::Pth;
    // Text for a replica keeps the mode a pad of another type holds, which its Copper Layers
    // property can set; a save writes it only for a plated hole.
    let held = !pth && pad.remove_unconnected() && crate::writer::replica_text();
    if pth || held {
        items.push(boolean("remove_unused_layers", pad.remove_unconnected()));
        if pad.remove_unconnected() {
            items.push(boolean("keep_end_layers", pad.keep_top_bottom()));
            // Without a board (a footprint library) there are no layers to list.
            if board.is_some() && !crate::writer::replica_text() {
                let flashed = cu_stack(board)
                    .into_iter()
                    .filter(|l| pad.zone_layer_override(*l) == ZoneLayerOverride::ForceFlashed)
                    .map(|l| text(&l.name()))
                    .collect();
                items.push(list("zone_layer_connections", flashed));
            }
        }
    }
    if crate::writer::replica_text() {
        let saved_lists_them = pth && pad.remove_unconnected() && board.is_some();
        items.extend(super::pcb_track::transport_zone_layers_held(
            pad.zone_layer_overrides(),
            saved_lists_them,
        ));
    }

    // For a normal padstack these are the only properties; for a complex one they are the
    // front layer's, and the other layers follow below.
    format_corner_properties(pad, PcbLayerId::F_CU, &mut items);

    // The unconnected net is the default, so it isn't written.
    if let Some(net) = &pad.net {
        items.push(list("net", vec![text(net)]));
    }
    if !pad.pin_function.is_empty() {
        items.push(list("pinfunction", vec![text(&pad.pin_function)]));
    }
    if !pad.pin_type.is_empty() {
        items.push(list("pintype", vec![text(&pad.pin_type)]));
    }
    if pad.length_pad_to_die != 0 {
        items.push(list("die_length", vec![num(pad.length_pad_to_die)]));
    }
    if pad.delay_pad_to_die != 0 {
        items.push(list("die_delay", vec![num(pad.delay_pad_to_die)]));
    }
    if let Some(v) = padstack.solder_mask_margin(PcbLayerId::F_CU) {
        items.push(list("solder_mask_margin", vec![num(v)]));
    }
    if let Some(v) = padstack.solder_paste_margin(PcbLayerId::F_CU) {
        items.push(list("solder_paste_margin", vec![num(v)]));
    }
    if let Some(v) = padstack.solder_paste_margin_ratio(PcbLayerId::F_CU) {
        items.push(ratio("solder_paste_margin_ratio", v));
    }
    if let Some(v) = padstack.clearance(PcbLayerId::F_CU) {
        items.push(list("clearance", vec![num(v)]));
    }
    let zone_connection = padstack
        .zone_connection(PcbLayerId::F_CU)
        .unwrap_or(ZONE_CONNECTION_INHERITED);
    if zone_connection != ZONE_CONNECTION_INHERITED {
        items.push(list(
            "zone_connect",
            vec![Node::Number(zone_connection.to_string())],
        ));
    }
    if let Some(width) = padstack.thermal_spoke_width(PcbLayerId::F_CU) {
        items.push(list("thermal_bridge_width", vec![num(width)]));
    }
    let spoke_angle = padstack.thermal_spoke_angle(PcbLayerId::F_CU);
    if spoke_angle != padstack.default_thermal_spoke_angle_for_shape(PcbLayerId::F_CU) {
        items.push(angle("thermal_bridge_angle", spoke_angle));
    }
    if let Some(gap) = padstack.thermal_gap(PcbLayerId::F_CU) {
        items.push(list("thermal_gap", vec![num(gap)]));
    }

    if pad.shape(PcbLayerId::F_CU) == PadShape::Custom {
        items.push(format_options(pad, PcbLayerId::F_CU));
        items.push(format_primitives(pad, PcbLayerId::F_CU));
    }

    if !is_default_teardrop_parameters(&pad.teardrop) {
        items.push(format_teardrop_parameters(&pad.teardrop));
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

    if let Some(uuid) = &pad.uuid {
        items.push(format_uuid(uuid));
    }

    match padstack.mode() {
        PadstackMode::Normal => {}
        PadstackMode::FrontInnerBack => {
            let mut stack = vec![sym("padstack"), list("mode", vec![sym("front_inner_back")])];
            for (name, layer) in [
                ("Inner", Padstack::INNER_LAYERS),
                ("B.Cu", PcbLayerId::B_CU),
            ] {
                let mut l = vec![sym("layer"), text(name)];
                format_pad_layer(pad, layer, fp, &mut l);
                stack.push(Node::List(l));
            }
            items.push(Node::List(stack));
        }
        PadstackMode::Custom => {
            let mut stack = vec![sym("padstack"), list("mode", vec![sym("custom")])];
            let count = board.map_or(32, |b| b.layers.copper_layer_count());
            // `LAYER_RANGE( F_Cu, B_Cu, count )`: front to back, but not F.Cu itself.
            let inner = (0..count.saturating_sub(2) as i32)
                .map(|n| PcbLayerId(PcbLayerId::IN1_CU.0 + 2 * n));
            for layer in inner.chain(std::iter::once(PcbLayerId::B_CU)) {
                // Without a board there is no layer count, so only the layers the pad
                // defines are listed.
                if board.is_none() && !padstack.has_explicit_definition_for_layer(layer) {
                    continue;
                }
                let mut l = vec![sym("layer"), text(&layer.name())];
                format_pad_layer(pad, layer, fp, &mut l);
                stack.push(Node::List(l));
            }
            items.push(Node::List(stack));
        }
    }

    format_custom_properties(&pad.custom_properties, &mut items);
    Node::List(items)
}
