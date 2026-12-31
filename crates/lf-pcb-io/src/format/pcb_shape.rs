// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (format( const PCB_SHAPE* ), unbakeLinear), pcbnew/pcb_shape.cpp (GetWidth, GetStroke, SetWidth), common/stroke_params.cpp (STROKE_PARAMS::Format), common/line_ending.cpp (LINE_ENDING::Format) @ 97647cd
// Deliberate differences: KiCad prints to the output formatter; this builds the node and the board writer prettifies the whole tree. A shape writes the values it holds, which are the library-frame values inside a footprint, so no inverse transform is applied to the geometry here; the footprint family converts to and from the board frame. The stroke width is the exception: it goes through the footprint's scale and back, as KiCad's writer does. A shape that writes nothing, a polygon with fewer than three points, gives `None`. Text for a replica (`write_board_transport`) writes a line ending of style `none` that holds a length, width or stroke width, so the replica keeps them; KiCad writes no `none` ending.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `gr_line`, `gr_rect`, `gr_arc`, `gr_circle`, `gr_poly`, `gr_curve`, `gr_ellipse` and
//! `gr_ellipse_arc`, and their `fp_` forms.

use lf_board::pcb_shape::{fp_scale_linear, scaled_width};
use lf_board::{
    Board, FillMode, LayerSet, LineEnding, LineEndingStyle, PcbLayerId, Shape, ShapeKind, Stroke,
};
use lf_geom::{TransformTrs, Vector2I, format_angle, ki_round};
use lf_sexpr::Node;

use super::eda_text::{
    format_custom_properties, format_layer, format_layers, format_poly_pts, format_uuid,
};
use super::header::{boolean, list, num, sym, text};
use crate::parse::pcb_shape::Parent;

fn point(name: &str, p: Vector2I) -> Node {
    list(name, vec![num(p.x), num(p.y)])
}

/// The stroke width a shape writes: `PCB_SHAPE::GetWidth`, which clamps the stored width to
/// zero and scales it by the footprint (`fp`) that holds the shape, then `unbakeLinear`, which
/// divides it by the same scale. Each step rounds, so a footprint scale can change the width.
pub(crate) fn written_shape_width(shape: &Shape, fp: Option<&TransformTrs>) -> i32 {
    let width = shape.width(fp);
    match fp {
        Some(_) => ki_round(f64::from(width) / fp_scale_linear(fp)),
        None => width,
    }
}

/// The border width a text box writes. The text box holds the width its file gave. KiCad's
/// reader stores that through `PCB_SHAPE::SetWidth`, which divides it by the mean of the
/// footprint's scales, and the writer takes `GetStroke`, which clamps it to zero and multiplies
/// it back, rounding each time; unlike a shape's, it isn't unbaked.
pub(crate) fn written_textbox_width(shape: &Shape, fp: Option<&TransformTrs>) -> i32 {
    let s = fp_scale_linear(fp);
    let stored = if s == 1.0 {
        shape.stroke.width
    } else {
        ki_round(f64::from(shape.stroke.width) / s)
    };
    scaled_width(stored, fp)
}

/// `STROKE_PARAMS::Format`: the width as given. A shape's width comes from
/// [`written_shape_width`] and a text box's from [`written_textbox_width`]; a table's border
/// and separator strokes are written as stored.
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

/// `LINE_ENDING::Format`: nothing for the `none` style. Text for a replica writes a `none`
/// ending that holds sizes of its own, which the Properties panel can set before a style.
fn format_line_ending(ending: &LineEnding, token: &str) -> Option<Node> {
    let sized = ending.length > 0 || ending.width > 0 || ending.stroke.width > 0;
    if ending.style == LineEndingStyle::None && !(sized && crate::writer::replica_text()) {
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

/// `format( const PCB_SHAPE* )`. `fp` is the transform of the footprint that holds the shape,
/// when one does.
pub(crate) fn format_pcb_shape(
    shape: &Shape,
    board: Option<&Board>,
    parent: Parent,
    fp: Option<&TransformTrs>,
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

    items.push(format_stroke(&Stroke {
        width: written_shape_width(shape, fp),
        ..shape.stroke
    }));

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
