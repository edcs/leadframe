// Ported from KiCad: pcbnew/pad.cpp (PAD::GetEffectiveShape, PAD::getMaskShape, PAD::BuildEffectiveShapes, PAD::buildEffectiveShape), pcbnew/pcb_track.cpp (PCB_TRACK::GetEffectiveShape, PCB_VIA::GetEffectiveShape, PCB_ARC::GetEffectiveShape, PCB_VIA::GetDrillValue), pcbnew/pcb_shape.cpp (PCB_SHAPE::GetEffectiveShape), common/eda_shape.cpp (EDA_SHAPE::makeEffectiveShapes, GetRadius, CalcArcAngles, GetArcAngle, buildBezierToSegmentsPointsList, buildShapeEllipse), libs/kimath/src/geometry/roundrect.cpp (ROUNDRECT::TransformToPolygon) @ e3efa3e
// Deliberate differences: `UNDEFINED_LAYER` answers `None`, as no caller here needs a shape for every layer at once, and so does an item that can't be connected. A custom pad's mask opening isn't merged into one polygon, inflated and fractured, as there is no polygon clipper here: each of its shapes is widened by the expansion and the maximum error, which covers the same area to within that error, and an expansion below minus the maximum error, which KiCad shrinks the polygon by, leaves the opening as large as the copper. `Flash::Default` is not ported: a caller asks `pad_flashes` or `via_flashes` and passes `Always` or `Never`. A pad is given the layer it is asked about, where KiCad builds one shape per unique layer of the padstack and maps the layer to it; `PADSTACK::CopperLayer` does the same mapping inside every accessor. A via with no drill of its own takes the drill of its net's effective class: from the project's classes once the board is given them, else from the classes and `add_net` assignments the board file carries (an old board). The maximum error is the board's own (`legacy.max_error`). A pad's size and `IsRound` read the board frame through the footprint's transform, and its corner radius the library frame, as `PAD::GetSize` and `PADSTACK::RoundRectRadius` do. A shape's width isn't scaled by a footprint (`fpScaleLinear`), a custom pad's primitives included, and those primitives get no line endings, as `MakeEffectiveShapes` has none. The fill of a rounded rectangle shape is cut at the error a chain cuts its arcs to, where `ROUNDRECT::TransformToPolygon` cuts it at a fifth of the board's error. A shape's arc centre is worked out from its three points where KiCad keeps the one it computed at load.
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a pad, track, arc, via or copper shape covers on each of its layers, as the shapes
//! KiCad's connectivity tests for contact.

use lf_geom::arc::{angle_of_vector, calc_arc_center};
use lf_geom::shape_polygon::ArcError;
use lf_geom::{
    BezierPoly, Box2I, Circle, EdaAngle, Seg, Shape, ShapeArc, ShapeEllipse, ShapeLineChain,
    TransformTrs, Vector2I, arc_from_center, arc_is_effective_line, ki_round, mm_to_iu,
    polyline_of,
};

use crate::Shape as PcbShape;
use crate::net_settings::NetSettings as NetClassSettings;
use crate::pad_shape::{
    PadPolygon, effective_hole_segment, is_round, round_rect_radius, shape_pos,
    solder_mask_expansion, transform_shape_to_polygon,
};
use crate::padstack::PadShape;
use crate::pcb_shape::FillMode;
use crate::pcb_track::is_copper_layer;
use crate::shape_line_endings::shapes_with_line_endings;
use crate::solder_mask::is_solder_mask_layer;
use crate::{Board, BoardItem, Footprint, Pad, PadAttrib, PcbLayerId, ShapeKind, Track, Via};

/// `FLASHING`, without the `DEFAULT` that asks `FlashLayer`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flash {
    Always,
    Never,
}

/// What a pad, track, arc, via or copper shape covers on `layer`; `None` for anything else.
///
/// On a solder mask layer that is the opening: the copper widened by the item's mask expansion,
/// which `GetSolderMaskExpansion` takes from the item, then a pad's footprint, then the board.
/// A shape's own outline isn't widened, only its line endings, which is what KiCad does. On
/// `Edge.Cuts` a pad is its hole, or nothing when it has none. On any other layer an item
/// covers what it does on copper, a padstack giving the shape of the side the layer is on. No
/// layer is checked against the item's own.
///
/// `fp` is a pad's footprint, whose transform moves the pad; it is not read for any other
/// item. A footprint's own copper graphic is built from its library-frame geometry and is not
/// moved by the footprint's transform. With `Flash::Never`, a plated pad or a via gives its
/// hole, with no expansion on a mask layer. The maximum error is the board's, and a via with no
/// drill of its own takes the default net class's.
pub fn effective_shape(
    board: &Board,
    item: &BoardItem,
    fp: Option<&Footprint>,
    layer: PcbLayerId,
    flash: Flash,
) -> Option<Shape> {
    if layer.0 < 0 {
        return None;
    }
    let max_error = board.design_settings.legacy.max_error;
    let on_mask = is_solder_mask_layer(layer);
    // A track's width, or its mask opening's.
    let width = |t: &Track| {
        if on_mask {
            t.width
                .saturating_add(t.solder_mask_expansion(board).saturating_mul(2))
        } else {
            t.width
        }
    };
    match item {
        BoardItem::Pad(pad) => Some(pad_effective_shape(board, pad, fp, layer, flash)),
        BoardItem::Track(t) => Some(Shape::Segment {
            seg: Seg::new(t.start, t.end),
            width: width(t),
        }),
        BoardItem::Arc(a) => Some(arc_effective_shape(
            a.track.start,
            a.mid,
            a.track.end,
            width(&a.track),
        )),
        BoardItem::Via(via) => Some(via_effective_shape(board, via, item.net(), layer, flash)),
        BoardItem::Shape(s) if is_copper_layer(s.layer) => {
            let mut width = s.width(None);
            if on_mask && s.has_solder_mask {
                width = width.saturating_add(s.solder_mask_expansion(board).saturating_mul(2));
            }
            Some(Shape::Compound(shapes_with_line_endings(
                s, width, max_error,
            )))
        }
        _ => None,
    }
}

/// `PCB_ARC::GetEffectiveShape`.
pub(crate) fn arc_effective_shape(
    start: Vector2I,
    mid: Vector2I,
    end: Vector2I,
    width: i32,
) -> Shape {
    let arc = ShapeArc {
        start,
        mid,
        end,
        width,
    };
    if arc_is_effective_line(&arc) {
        Shape::Segment {
            seg: Seg::new(start, end),
            width,
        }
    } else {
        Shape::Arc { arc, width }
    }
}

/// `PCB_VIA::GetEffectiveShape`: the circle of the ring or the mask opening, or the hole's.
fn via_effective_shape(
    board: &Board,
    via: &Via,
    net: Option<&str>,
    layer: PcbLayerId,
    flash: Flash,
) -> Shape {
    let diameter = match flash {
        Flash::Always => {
            let width = via.width(via.padstack.effective_layer_for(layer));
            if is_solder_mask_layer(layer) {
                width.saturating_add(via.solder_mask_expansion(board).saturating_mul(2))
            } else {
                width
            }
        }
        Flash::Never => via_drill_value(board, via, net),
    };
    Shape::Circle(Circle::new(via.position, diameter / 2))
}

/// `PCB_VIA::GetDrillValue`: the via's own drill, or for a via with none its net's effective
/// class's, which is looked up only then. `net` is the via's net.
pub fn via_drill_value(board: &Board, via: &Via, net: Option<&str>) -> i32 {
    if via.drill() > 0 {
        return via.drill();
    }
    via.drill_value(net_class_drills(board, net))
}

/// The via drill and microvia drill of a net's effective class, as `GetEffectiveNetClass`
/// gives them. The classes are the project's, once the board has them
/// ([`Board::set_project_net_settings`]); an old board's own classes and `add_net`
/// assignments otherwise.
pub fn net_class_drills(board: &Board, net: Option<&str>) -> (Option<i32>, Option<i32>) {
    let net = net.unwrap_or("");
    let class = match board.project_net_settings() {
        Some(project) => project.effective_class(net),
        None => board_net_settings(board).effective_class(net),
    };
    (Some(class.via_drill), Some(class.microvia_drill))
}

/// The classes a legacy board file carries, as net settings: its default class (filled with
/// `NETCLASS`'s defaults, as the board's is), its other classes, and each `add_net` as an
/// explicit assignment.
pub fn board_net_settings(board: &Board) -> NetClassSettings {
    let nets = &board.design_settings.net_settings;
    let mut default = nets.default_netclass.clone();
    default.fill_defaults();
    let mut settings = NetClassSettings::default();
    settings.set_default_netclass(default);
    settings.set_net_classes(nets.netclasses.clone());
    let mut by_net: std::collections::BTreeMap<&str, Vec<&str>> = Default::default();
    for (net_name, class) in &nets.netclass_patterns {
        by_net.entry(net_name).or_default().push(class);
    }
    for (net_name, classes) in by_net {
        settings.set_netclass_label_assignment(net_name, classes);
    }
    settings
}

/// `PAD::GetEffectiveShape`.
fn pad_effective_shape(
    board: &Board,
    pad: &Pad,
    fp: Option<&Footprint>,
    layer: PcbLayerId,
    flash: Flash,
) -> Shape {
    let transform = fp.map(|f| &f.transform);
    let plated = pad.attribute() == PadAttrib::Pth;
    let hole = || {
        let (a, b, width) = effective_hole_segment(pad, transform);
        Shape::Compound(vec![Shape::Segment {
            seg: Seg::new(a, b),
            width,
        }])
    };
    if layer == PcbLayerId::EDGE_CUTS {
        return if plated || pad.attribute() == PadAttrib::Npth {
            hole()
        } else {
            // `SHAPE_NULL`, which touches nothing.
            Shape::Compound(Vec::new())
        };
    }
    if plated && flash == Flash::Never {
        return hole();
    }
    let max_error = board.design_settings.legacy.max_error;
    if is_solder_mask_layer(layer) {
        let expansion = solder_mask_expansion(pad, layer, fp.map(|f| (f, &f.transform)), board);
        if expansion != 0 {
            return pad_mask_shape(pad, transform, layer, expansion, max_error);
        }
    }
    let layer = pad.padstack.effective_layer_for(layer);
    pad_flashed_shape(pad, transform, layer, max_error)
}

/// The pad's shape on one of its padstack's unique layers, as `BuildEffectiveShapes` keeps it.
pub(crate) fn pad_flashed_shape(
    pad: &Pad,
    fp: Option<&TransformTrs>,
    layer: PcbLayerId,
    max_error: i32,
) -> Shape {
    Shape::Compound(build_effective_shape(pad, fp, layer, max_error))
}

/// `PAD::getMaskShape`: the polygon of the pad's shape grown by `expansion`, with its arcs cut
/// on the outside.
fn pad_mask_shape(
    pad: &Pad,
    fp: Option<&TransformTrs>,
    layer: PcbLayerId,
    expansion: i32,
    max_error: i32,
) -> Shape {
    let polygon = transform_shape_to_polygon(
        pad,
        layer,
        fp,
        pad.size(layer, fp),
        round_rect_radius(pad, layer, pad.padstack.size(layer)),
        expansion,
        ArcError::outside(max_error),
    );
    Shape::Compound(match polygon {
        PadPolygon::Convex(points) => {
            vec![Shape::simple(ShapeLineChain::from_points(points, true))]
        }
        PadPolygon::Custom { .. } => {
            let body = build_effective_shape(pad, fp, layer, max_error);
            let by = expansion.saturating_add(max_error);
            if by > 0 {
                body.into_iter().flat_map(|s| widened(s, by)).collect()
            } else {
                body
            }
        }
    })
}

/// Shapes that cover everything within `by` of a shape, with round corners.
fn widened(shape: Shape, by: i32) -> Vec<Shape> {
    let width_by = by.saturating_mul(2);
    let outlined = |points: &[Vector2I]| -> Vec<Shape> {
        (0..points.len())
            .map(|i| Shape::Segment {
                seg: Seg::new(points[i], points[(i + 1) % points.len()]),
                width: width_by,
            })
            .collect()
    };
    match shape {
        Shape::Circle(c) => vec![Shape::Circle(Circle::new(
            c.center,
            c.radius.saturating_add(by),
        ))],
        Shape::Segment { seg, width } => vec![Shape::Segment {
            seg,
            width: width.saturating_add(width_by),
        }],
        Shape::Arc { arc, width } => {
            let width = width.saturating_add(width_by);
            vec![Shape::Arc {
                arc: ShapeArc { width, ..arc },
                width,
            }]
        }
        Shape::Rect(r) => {
            let (a, b) = (r.origin, r.end());
            let corners = [a, Vector2I::new(b.x, a.y), b, Vector2I::new(a.x, b.y)];
            let mut out = outlined(&corners);
            out.push(shape);
            out
        }
        Shape::Simple(ref outline) => {
            let mut out = outlined(outline.points());
            out.push(shape);
            out
        }
        // A pad is made of neither.
        Shape::Chain { .. } | Shape::Compound(_) => vec![shape],
    }
}

/// `PAD::buildEffectiveShape`: the pad's body, then its custom primitives.
fn build_effective_shape(
    pad: &Pad,
    fp: Option<&TransformTrs>,
    layer: PcbLayerId,
    max_error: i32,
) -> Vec<Shape> {
    let mut out = Vec::new();
    let pos = shape_pos(pad, layer, fp);
    let angle = pad.orientation(fp);
    let size = pad.size(layer, fp);
    let mut effective = pad.shape(layer);
    if effective == PadShape::Custom {
        effective = pad.padstack.anchor_shape(layer);
    }

    match effective {
        PadShape::Circle | PadShape::Oval => {
            if is_round(pad, layer, size) {
                out.push(Shape::Circle(Circle::new(pos, size.x / 2)));
            } else {
                // `VECTOR2I half_size = size / 2`, which rounds.
                let half_size = size.div_round(2.0);
                let half_width = half_size.x.min(half_size.y);
                let half_len = Vector2I::new(
                    half_size.x.wrapping_sub(half_width),
                    half_size.y.wrapping_sub(half_width),
                )
                .rotate(angle);
                out.push(Shape::Segment {
                    seg: Seg::new(pos - half_len, pos + half_len),
                    width: half_width.wrapping_mul(2),
                });
            }
        }
        PadShape::Rectangle | PadShape::Trapezoid | PadShape::RoundRect => {
            rect_like_shapes(pad, layer, effective, size, pos, angle, &mut out);
        }
        PadShape::ChamferedRect => {
            let outline = lf_geom::shape_polygon::transform_round_chamfered_rect_to_polygon(
                lf_geom::shape_polygon::RectPlacement {
                    position: pos,
                    size,
                    rotation: angle,
                },
                round_rect_radius(pad, layer, pad.padstack.size(layer)),
                (
                    pad.padstack.chamfer_ratio(layer),
                    pad.padstack.chamfer_positions(layer),
                ),
                0,
                max_error,
            );
            out.push(Shape::simple(ShapeLineChain::from_points(outline, false)));
        }
        _ => {}
    }

    if pad.shape(layer) == PadShape::Custom {
        for primitive in pad.padstack.primitives(layer) {
            if primitive.is_proxy_item {
                continue;
            }
            for mut part in shape_parts(&primitive.shape, max_error) {
                part.rotate(angle);
                part.translate(pos);
                out.push(part.into_shape());
            }
        }
    }
    out
}

/// The rectangle, trapezoid and round rectangle cases of `buildEffectiveShape`.
fn rect_like_shapes(
    pad: &Pad,
    layer: PcbLayerId,
    effective: PadShape,
    size: Vector2I,
    pos: Vector2I,
    angle: EdaAngle,
    out: &mut Vec<Shape>,
) {
    let r = if effective == PadShape::RoundRect {
        round_rect_radius(pad, layer, pad.padstack.size(layer))
    } else {
        0
    };
    let mut half_size = Vector2I::new(size.x / 2, size.y / 2);
    let mut trap_delta = Vector2I::new(0, 0);

    if r != 0 {
        half_size = half_size - Vector2I::new(r, r);
        // Avoid degenerated shapes (0 length segments) that always create issues. For a
        // roundrect pad very near a circle, use only a circle.
        let min_len = mm_to_iu(0.0001);
        if half_size.x < min_len && half_size.y < min_len {
            out.push(Shape::Circle(Circle::new(pos, r)));
            return;
        }
    } else if effective == PadShape::Trapezoid {
        let delta = pad.padstack.trapezoid_delta_size(layer);
        // `TrapezoidDeltaSize( aLayer ) / 2`, which rounds.
        trap_delta = delta.div_round(2.0);
    }

    let (hx, hy) = (half_size.x, half_size.y);
    let mut corners = ShapeLineChain::new();
    corners.append(Vector2I::new(
        hx.wrapping_neg().wrapping_sub(trap_delta.y),
        hy.wrapping_add(trap_delta.x),
    ));
    corners.append(Vector2I::new(
        hx.wrapping_add(trap_delta.y),
        hy.wrapping_sub(trap_delta.x),
    ));
    corners.append(Vector2I::new(
        hx.wrapping_sub(trap_delta.y),
        hy.wrapping_neg().wrapping_add(trap_delta.x),
    ));
    corners.append(Vector2I::new(
        hx.wrapping_neg().wrapping_add(trap_delta.y),
        hy.wrapping_neg().wrapping_sub(trap_delta.x),
    ));
    corners.rotate(angle, Vector2I::new(0, 0));
    corners.move_by(pos);

    // GAL renders rectangles faster than 4-point polygons, so KiCad checks whether the body
    // is a rectangle.
    let c = &corners.points;
    let is_rect = c.len() == 4
        && ((c[0].y == c[1].y && c[1].x == c[2].x && c[2].y == c[3].y && c[3].x == c[0].x)
            || (c[0].x == c[1].x && c[1].y == c[2].y && c[2].x == c[3].x && c[3].y == c[0].y));
    if is_rect {
        let width = c[2].x.wrapping_sub(c[0].x).wrapping_abs();
        let height = c[2].y.wrapping_sub(c[0].y).wrapping_abs();
        let origin = Vector2I::new(c[2].x.min(c[0].x), c[2].y.min(c[0].y));
        out.push(Shape::Rect(Box2I::new(
            origin,
            Vector2I::new(width, height),
        )));
    } else {
        out.push(Shape::simple(corners.clone()));
    }

    if r != 0 {
        let width = r.wrapping_mul(2);
        // At the largest radius some of the corners meet, and the chain has dropped those that
        // repeat. `CPoint` starts again after the last point.
        let corner = |i: usize| corners.points[i % corners.points.len()];
        for i in 0..4 {
            out.push(Shape::Segment {
                seg: Seg::new(corner(i), corner((i + 1) % 4)),
                width,
            });
        }
    }
}

/// A piece of a shape before it is moved: the geometry types `makeEffectiveShapes` makes,
/// which can still be turned and shifted (`SHAPE::Rotate` and `SHAPE::Move`).
pub(crate) enum Part {
    Circle(Vector2I, i32),
    Segment(Seg, i32),
    Arc(ShapeArc, i32),
    Simple(ShapeLineChain),
}

impl Part {
    fn rotate(&mut self, angle: EdaAngle) {
        let origin = Vector2I::new(0, 0);
        match self {
            Part::Circle(center, _) => *center = center.rotate_about(origin, angle),
            Part::Segment(seg, _) => {
                seg.a = seg.a.rotate_about(origin, angle);
                seg.b = seg.b.rotate_about(origin, angle);
            }
            Part::Arc(arc, _) => {
                arc.start = arc.start.rotate_about(origin, angle);
                arc.mid = arc.mid.rotate_about(origin, angle);
                arc.end = arc.end.rotate_about(origin, angle);
            }
            Part::Simple(chain) => {
                chain.for_each_point_mut(&mut |p| *p = p.rotate_about(origin, angle));
            }
        }
    }

    fn translate(&mut self, by: Vector2I) {
        match self {
            Part::Circle(center, _) => *center = *center + by,
            Part::Segment(seg, _) => {
                seg.a = seg.a + by;
                seg.b = seg.b + by;
            }
            Part::Arc(arc, _) => {
                arc.start = arc.start + by;
                arc.mid = arc.mid + by;
                arc.end = arc.end + by;
            }
            Part::Simple(chain) => chain.move_by(by),
        }
    }

    pub(crate) fn into_shape(self) -> Shape {
        match self {
            Part::Circle(center, radius) => Shape::Circle(Circle::new(center, radius)),
            Part::Segment(seg, width) => Shape::Segment { seg, width },
            Part::Arc(arc, width) => Shape::Arc {
                arc: ShapeArc { width, ..arc },
                width,
            },
            Part::Simple(chain) => Shape::simple(chain),
        }
    }
}

/// A chain of the given points, as `SHAPE_SIMPLE( points )` makes it: a point that repeats the
/// last is dropped.
fn chain_of(points: &[Vector2I]) -> ShapeLineChain {
    let mut chain = ShapeLineChain::new();
    for p in points {
        chain.append(*p);
    }
    chain
}

/// `EDA_SHAPE::getCenter` of an arc: the centre of the circle through its three points.
pub(crate) fn arc_center(s: &PcbShape) -> Vector2I {
    calc_arc_center(s.start, s.arc_mid, s.end)
}

/// `EDA_SHAPE::CalcArcAngles`: the start and end angles about the centre, the end after the
/// start, a ring when they are the same.
pub(crate) fn calc_arc_angles(s: &PcbShape) -> (EdaAngle, EdaAngle) {
    let center = arc_center(s);
    let start_radial = (
        f64::from(s.start.x) - f64::from(center.x),
        f64::from(s.start.y) - f64::from(center.y),
    );
    let end_radial = (
        f64::from(s.end.x) - f64::from(center.x),
        f64::from(s.end.y) - f64::from(center.y),
    );
    let start_angle = angle_of_vector(start_radial.0, start_radial.1);
    let mut end_angle = angle_of_vector(end_radial.0, end_radial.1);
    if end_angle == start_angle {
        end_angle = start_angle + EdaAngle::ANGLE_360;
    }
    while end_angle < start_angle {
        end_angle = end_angle + EdaAngle::ANGLE_360;
    }
    (start_angle, end_angle)
}

/// `EDA_SHAPE::GetArcAngle`.
pub(crate) fn arc_angle(s: &PcbShape) -> EdaAngle {
    let (start, end) = calc_arc_angles(s);
    end - start
}

/// `EDA_SHAPE::GetRadius` of an arc or a circle: at least 1, and no more than half the `int`
/// range, so a shape is never degenerate.
pub(crate) fn radius(s: &PcbShape) -> i32 {
    // `VECTOR2::Distance`: the difference in 64 bits, then the length in doubles.
    let distance = |a: Vector2I, b: Vector2I| {
        let dx = (i64::from(b.x) - i64::from(a.x)) as f64;
        let dy = (i64::from(b.y) - i64::from(a.y)) as f64;
        (dx * dx + dy * dy).sqrt()
    };
    let mut radius = match s.kind {
        ShapeKind::Arc => distance(arc_center(s), s.start),
        ShapeKind::Circle => distance(s.start, s.end),
        _ => 0.0,
    };
    // Don't allow degenerate circles or arcs.
    if radius > f64::from(i32::MAX) / 2.0 {
        radius = f64::from(i32::MAX) / 2.0;
    }
    ki_round(radius).max(1)
}

/// `EDA_SHAPE::buildShapeEllipse`.
pub(crate) fn ellipse_of(s: &PcbShape) -> ShapeEllipse {
    let e = &s.ellipse;
    if s.kind == ShapeKind::EllipseArc {
        ShapeEllipse::new_arc(
            e.center,
            e.major_radius,
            e.minor_radius,
            e.rotation,
            e.start_angle,
            e.end_angle,
        )
    } else {
        ShapeEllipse::new(e.center, e.major_radius, e.minor_radius, e.rotation)
    }
}

/// `EDA_SHAPE::makeEffectiveShapes( false )` for a shape's stroke width and fill.
pub(crate) fn shape_parts(s: &PcbShape, max_error: i32) -> Vec<Part> {
    let width = s.width(None);
    let is_solid = s.fill == FillMode::FilledShape;
    let hatched = matches!(
        s.fill,
        FillMode::Hatch | FillMode::ReverseHatch | FillMode::CrossHatch
    );
    let solid_fill = is_solid || hatched;
    // `width > 0 || !solidFill`.
    let stroke = width > 0 || !solid_fill;
    let mut out = Vec::new();

    match s.kind {
        ShapeKind::Arc => {
            // `SHAPE_ARC( m_arcCenter, m_start, GetArcAngle(), width )`: the middle and end are
            // rebuilt from the centre, not kept from the file.
            let arc = arc_from_center(arc_center(s), s.start, arc_angle(s), width);
            out.push(Part::Arc(arc, width));
        }
        ShapeKind::Segment => out.push(Part::Segment(Seg::new(s.start, s.end), width)),
        ShapeKind::Rectangle => {
            if s.corner_radius > 0 {
                round_rect_parts(s, width, solid_fill, stroke, &mut out);
            } else {
                let (a, b) = (s.start, s.end);
                let pts = [a, Vector2I::new(b.x, a.y), b, Vector2I::new(a.x, b.y)];
                if solid_fill {
                    out.push(Part::Simple(chain_of(&pts)));
                }
                if stroke {
                    for i in 0..4 {
                        out.push(Part::Segment(Seg::new(pts[i], pts[(i + 1) % 4]), width));
                    }
                }
            }
        }
        ShapeKind::Circle => {
            let center = s.start;
            if solid_fill {
                out.push(Part::Circle(center, radius(s)));
            }
            if stroke {
                out.push(Part::Arc(
                    arc_from_center(center, s.end, EdaAngle::ANGLE_360, width),
                    width,
                ));
            }
        }
        ShapeKind::Bezier => {
            let pts =
                BezierPoly::cubic(s.start, s.bezier_c1, s.bezier_c2, s.end).get_poly(max_error);
            for pair in pts.windows(2) {
                out.push(Part::Segment(Seg::new(pair[0], pair[1]), width));
            }
        }
        ShapeKind::Poly => {
            for i in 0..s.poly.outline_count() {
                // The chain as KiCad holds it, each arc cut into the points its fill and its
                // stroke both use.
                let outline = polyline_of(s.poly.outline(i));
                if solid_fill {
                    out.push(Part::Simple(s.poly.outline(i).clone()));
                }
                // `width > 0 || !IsSolidFill()`.
                if width > 0 || !is_solid {
                    for j in 0..outline.segment_count() {
                        out.push(Part::Segment(outline.segment(j), width));
                    }
                }
            }
        }
        ShapeKind::Ellipse | ShapeKind::EllipseArc => {
            let is_arc = s.kind == ShapeKind::EllipseArc;
            let chain = ellipse_of(s).convert_to_polyline(max_error);
            if solid_fill && !is_arc {
                out.push(Part::Simple(chain_of(&chain.points)));
            }
            if stroke {
                for j in 0..chain.segment_count() {
                    out.push(Part::Segment(chain.segment(j), width));
                }
            }
        }
    }
    out
}

/// `ROUNDRECT( SHAPE_RECT( start, w, h ), r ).TransformToPolygon()` for a rectangle shape: its
/// outline, the corners kept as arcs; `None` when it gives none, where KiCad leaves the buffer
/// as it was.
pub(crate) fn round_rect_outline(s: &PcbShape) -> Option<lf_geom::ShapePolySet> {
    let mut parts = Vec::new();
    round_rect_parts(s, 0, true, false, &mut parts);
    parts.into_iter().find_map(|part| match part {
        Part::Simple(chain) => {
            let mut poly = lf_geom::ShapePolySet::new();
            poly.add_outline(chain);
            Some(poly)
        }
        _ => None,
    })
}

/// A rectangle shape with rounded corners: `ROUNDRECT( SHAPE_RECT( start, w, h ), r )` and its
/// `TransformToPolygon`, with the corners kept as arcs, filled and stroked.
fn round_rect_parts(s: &PcbShape, width: i32, solid_fill: bool, stroke: bool, out: &mut Vec<Part>) {
    enum Edge {
        Line(Vector2I, Vector2I),
        Arc(ShapeArc),
    }

    let mut origin = s.start;
    let mut w = s.end.x.wrapping_sub(s.start.x);
    let mut h = s.end.y.wrapping_sub(s.start.y);
    // `ROUNDRECT::ROUNDRECT`: the radius no more than half the minor side.
    let clamp = |radius: i32, w: i32, h: i32| radius.min(w.min(h).wrapping_abs() / 2).max(0);
    let mut r = clamp(s.corner_radius, w, h);
    // A rectangle drawn backwards is normalised first, and the radius clamped again.
    if w < 0 || h < 0 {
        if w < 0 {
            origin.x = origin.x.wrapping_add(w);
            w = w.wrapping_neg();
        }
        if h < 0 {
            origin.y = origin.y.wrapping_add(h);
            h = h.wrapping_neg();
        }
        r = clamp(r, w, h);
    }
    let x_edge = w.wrapping_sub(r.wrapping_mul(2));
    let y_edge = h.wrapping_sub(r.wrapping_mul(2));
    // Nothing to emit for a collapsed rectangle; one of no width or height still gives its
    // four corners.
    if x_edge < 0 || y_edge < 0 {
        return;
    }

    let at = |dx: i32, dy: i32| origin + Vector2I::new(dx, dy);
    let ninety = EdaAngle::ANGLE_90;
    let half_turn = EdaAngle::ANGLE_180;
    let mut edges: Vec<Edge> = Vec::new();
    if r == 0 {
        edges.push(Edge::Line(at(0, 0), at(w, 0)));
        edges.push(Edge::Line(at(w, 0), at(w, h)));
        edges.push(Edge::Line(at(w, h), at(0, h)));
        edges.push(Edge::Line(at(0, h), at(0, 0)));
    } else if x_edge == 0 && y_edge == 0 {
        edges.push(Edge::Arc(arc_from_center(
            at(r, r),
            at(0, r),
            EdaAngle::ANGLE_360,
            0,
        )));
    } else if x_edge > 0 {
        let (right, bottom) = (r + x_edge, r + y_edge);
        edges.push(Edge::Line(at(r, 0), at(right, 0)));
        if y_edge > 0 {
            // The corners' centres are the inner rectangle's corners.
            edges.push(Edge::Arc(arc_from_center(
                at(right, r),
                at(right, 0),
                ninety,
                0,
            )));
            edges.push(Edge::Line(at(w, r), at(w, bottom)));
            edges.push(Edge::Arc(arc_from_center(
                at(right, bottom),
                at(w, bottom),
                ninety,
                0,
            )));
        } else {
            edges.push(Edge::Arc(arc_from_center(
                at(right, r),
                at(right, 0),
                half_turn,
                0,
            )));
        }
        edges.push(Edge::Line(at(right, h), at(r, h)));
        if y_edge > 0 {
            edges.push(Edge::Arc(arc_from_center(
                at(r, bottom),
                at(r, h),
                ninety,
                0,
            )));
            edges.push(Edge::Line(at(0, bottom), at(0, r)));
            edges.push(Edge::Arc(arc_from_center(at(r, r), at(0, r), ninety, 0)));
        } else {
            edges.push(Edge::Arc(arc_from_center(at(r, r), at(r, h), half_turn, 0)));
        }
    } else {
        // An oval the other way up.
        let bottom = r + y_edge;
        edges.push(Edge::Arc(arc_from_center(at(r, r), at(0, r), half_turn, 0)));
        edges.push(Edge::Line(at(w, r), at(w, bottom)));
        edges.push(Edge::Arc(arc_from_center(
            at(r, bottom),
            at(w, bottom),
            half_turn,
            0,
        )));
        edges.push(Edge::Line(at(0, bottom), at(0, r)));
    }

    if solid_fill {
        let mut chain = ShapeLineChain::new();
        for edge in &edges {
            match edge {
                Edge::Line(a, b) => {
                    chain.append(*a);
                    chain.append(*b);
                }
                Edge::Arc(arc) => chain.append_arc(*arc),
            }
        }
        chain.set_closed(true);
        out.push(Part::Simple(chain));
    }
    if stroke {
        for edge in edges {
            match edge {
                Edge::Line(a, b) => out.push(Part::Segment(Seg::new(a, b), width)),
                Edge::Arc(arc) => out.push(Part::Arc(arc, width)),
            }
        }
    }
}
