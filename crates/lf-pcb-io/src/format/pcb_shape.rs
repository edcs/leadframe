// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (format( const PCB_SHAPE* )), common/stroke_params.cpp (STROKE_PARAMS::Format), common/line_ending.cpp (LINE_ENDING::Format) @ 2608f6001b
// Deliberate differences: KiCad prints to the output formatter; this builds the node and the board writer prettifies the whole tree. A shape writes the values it holds, which are the library-frame values inside a footprint, so no inverse transform is applied here; the footprint family converts to and from the board frame. A shape that writes nothing, a polygon with fewer than three points, gives `None`.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `gr_line`, `gr_rect`, `gr_arc`, `gr_circle`, `gr_poly`, `gr_curve`, `gr_ellipse` and
//! `gr_ellipse_arc`, and their `fp_` forms.

use lf_board::{
    Board, FillMode, LayerSet, LineEnding, LineEndingStyle, PcbLayerId, Shape, ShapeKind, Stroke,
};
use lf_geom::{Vector2I, format_angle, ki_round};
use lf_sexpr::Node;

use super::eda_text::{
    format_custom_properties, format_layer, format_layers, format_poly_pts, format_uuid,
};
use super::header::{boolean, list, num, sym, text};
use crate::parse::pcb_shape::Parent;

fn point(name: &str, p: Vector2I) -> Node {
    list(name, vec![num(p.x), num(p.y)])
}

/// `PCB_SHAPE::GetStroke`: the stored stroke with a negative width clamped to zero, which is
/// what a shape or a text box writes.
pub(super) fn shape_stroke(stroke: &Stroke) -> Stroke {
    Stroke {
        width: stroke.width.max(0),
        ..*stroke
    }
}

/// `STROKE_PARAMS::Format`: the width as given. A shape's stroke comes through
/// [`shape_stroke`] first; a table's border and separator strokes are written as stored.
pub(super) fn format_stroke(stroke: &Stroke) -> Node {
    let mut items = vec![
        list("width", vec![num(stroke.width)]),
        list("type", vec![sym(stroke.style.token())]),
    ];
    if !stroke.color.is_unspecified() {
        let c = &stroke.color;
        items.push(list(
            "color",
            vec![
                Node::Number(ki_round(c.r * 255.0).to_string()),
                Node::Number(ki_round(c.g * 255.0).to_string()),
                Node::Number(ki_round(c.b * 255.0).to_string()),
                Node::Number(lf_geom::format_double(c.a)),
            ],
        ));
    }
    list("stroke", items)
}

/// `LINE_ENDING::Format`: nothing for the `none` style.
fn format_line_ending(ending: &LineEnding, token: &str) -> Option<Node> {
    if ending.style == LineEndingStyle::None {
        return None;
    }
    let mut items = vec![sym(ending.style.token())];
    if ending.length > 0 {
        items.push(list("length", vec![num(ending.length)]));
    }
    if ending.width > 0 {
        items.push(list("width", vec![num(ending.width)]));
    }
    if ending.stroke.width > 0 {
        items.push(list(
            "stroke",
            vec![
                list("width", vec![num(ending.stroke.width)]),
                list("type", vec![sym(ending.stroke.style.token())]),
            ],
        ));
    }
    Some(list(token, items))
}

/// `format( const PCB_SHAPE* )`.
pub(crate) fn format_pcb_shape(
    shape: &Shape,
    board: Option<&Board>,
    parent: Parent,
) -> Option<Node> {
    let prefix = if parent == Parent::Footprint {
        "fp"
    } else {
        "gr"
    };
    let mut items: Vec<Node> = Vec::new();

    let head = match shape.kind {
        ShapeKind::Segment => {
            items.push(point("start", shape.start));
            items.push(point("end", shape.end));
            "line"
        }
        ShapeKind::Rectangle => {
            items.push(point("start", shape.start));
            items.push(point("end", shape.end));
            if shape.corner_radius > 0 {
                items.push(list("radius", vec![num(shape.corner_radius)]));
            }
            "rect"
        }
        ShapeKind::Circle => {
            items.push(point("center", shape.start));
            items.push(point("end", shape.end));
            "circle"
        }
        ShapeKind::Arc => {
            items.push(point("start", shape.start));
            items.push(point("mid", shape.arc_mid));
            items.push(point("end", shape.end));
            "arc"
        }
        ShapeKind::Poly => {
            if !shape.is_poly_shape_valid() {
                return None;
            }
            items.push(format_poly_pts(shape.poly.outline(0)));
            "poly"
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
            "curve"
        }
        ShapeKind::Ellipse | ShapeKind::EllipseArc => {
            let e = &shape.ellipse;
            items.push(point("center", e.center));
            items.push(list("major_radius", vec![num(e.major_radius)]));
            items.push(list("minor_radius", vec![num(e.minor_radius)]));
            items.push(list(
                "rotation_angle",
                vec![Node::Number(format_angle(e.rotation.0))],
            ));
            if shape.kind == ShapeKind::EllipseArc {
                items.push(list(
                    "start_angle",
                    vec![Node::Number(format_angle(e.start_angle.0))],
                ));
                items.push(list(
                    "end_angle",
                    vec![Node::Number(format_angle(e.end_angle.0))],
                ));
            }
            if shape.kind == ShapeKind::Ellipse {
                "ellipse"
            } else {
                "ellipse_arc"
            }
        }
    };

    items.push(format_stroke(&shape_stroke(&shape.stroke)));

    // A closed shape has no ends to put a line ending on.
    if !shape.is_closed() {
        items.extend(format_line_ending(&shape.start_ending, "start_shape"));
        items.extend(format_line_ending(&shape.end_ending, "end_shape"));
    }

    // The filled flag represents if a solid fill is present on circles, rectangles and
    // polygons.
    if matches!(
        shape.kind,
        ShapeKind::Poly | ShapeKind::Rectangle | ShapeKind::Circle | ShapeKind::Ellipse
    ) {
        items.push(match shape.fill {
            FillMode::Hatch => list("fill", vec![sym("hatch")]),
            FillMode::ReverseHatch => list("fill", vec![sym("reverse_hatch")]),
            FillMode::CrossHatch => list("fill", vec![sym("cross_hatch")]),
            FillMode::FilledShape => boolean("fill", true),
            FillMode::NoFill => boolean("fill", false),
        });
    }

    if shape.locked {
        items.push(boolean("locked", true));
    }

    // `GetLayerSet()`: the layer, and the mask layer beside a copper one when the shape is
    // open on the mask.
    let mut layers = LayerSet::from_layers(&[shape.layer]);
    if shape.has_solder_mask {
        if shape.layer == PcbLayerId::F_CU {
            layers.set(PcbLayerId::F_MASK);
        }
        if shape.layer == PcbLayerId::B_CU {
            layers.set(PcbLayerId::B_MASK);
        }
    }
    if layers.0.count_ones() > 1 {
        items.push(format_layers(layers, board));
    } else {
        items.push(format_layer(shape.layer, false));
    }

    let external_copper = shape.layer == PcbLayerId::F_CU || shape.layer == PcbLayerId::B_CU;
    if shape.has_solder_mask
        && external_copper
        && let Some(margin) = shape.solder_mask_margin
    {
        items.push(list("solder_mask_margin", vec![num(margin)]));
    }

    if let Some(net) = &shape.net {
        items.push(list("net", vec![text(net)]));
    }

    if let Some(uuid) = &shape.uuid {
        items.push(format_uuid(uuid));
    }
    format_custom_properties(&shape.custom_properties, &mut items);

    let mut node = vec![sym(&format!("{prefix}_{head}"))];
    node.extend(items);
    Some(Node::List(node))
}
