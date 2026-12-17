// Ported from KiCad: pcbnew/pad.cpp (PAD::GetEffectiveShape, PAD::BuildEffectiveShapes, PAD::buildEffectiveShape), pcbnew/pcb_track.cpp (PCB_TRACK::GetEffectiveShape, PCB_VIA::GetEffectiveShape, PCB_ARC::GetEffectiveShape), pcbnew/pcb_shape.cpp (PCB_SHAPE::GetEffectiveShape), common/eda_shape.cpp (EDA_SHAPE::makeEffectiveShapes), libs/kimath/src/geometry/roundrect.cpp (ROUNDRECT::TransformToPolygon), libs/kimath/src/geometry/shape_arc.cpp (SHAPE_ARC( center, start, angle )) @ 2608f6001b
// Deliberate differences: only copper layers are built. A solder mask layer would need the mask expansion, and a pad on `Edge_Cuts` gives its hole, which the connectivity engine never asks for; both answer `None`, as does `UNDEFINED_LAYER`, whose via diameter needs the board's copper count. `Flash::Default` is not ported: a caller asks `pad_flashes` or `via_flashes` and passes `Always` or `Never`. A pad is given the layer it is asked about, where KiCad builds one shape per unique layer of the padstack and maps the layer to it; `PADSTACK::CopperLayer` does the same mapping inside every accessor. A via with no drill of its own takes the built-in class drill, since the board's default net class isn't an argument. A pad's size and `IsRound` read the board frame through the footprint's transform, and its corner radius the library frame, as `PAD::GetSize` and `PADSTACK::RoundRectRadius` do. A shape's width isn't scaled by a footprint (`fpScaleLinear`), a custom pad's primitives included, and its line endings aren't built: a copper shape has none. A polygon with arcs is stroked along the polyline `flatten::chain_points` cuts, where KiCad strokes the polyline `Append( SHAPE_ARC )` makes. A bezier and an ellipse are cut by `lf_geom::flatten`, not by `BEZIER_POLY` and `SHAPE_ELLIPSE::ConvertToPolyline`. An arc shape keeps the three points the model keeps, where KiCad rebuilds the middle and end from the centre and the angle, which can move them by a nanometre.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The copper of a pad, track, arc, via or copper shape, as the shapes KiCad's connectivity
//! tests for contact.

use lf_geom::flatten::{bezier_points, chain_points};
use lf_geom::{
    Box2I, Circle, EdaAngle, Seg, Shape, ShapeArc, ShapeLineChain, TransformTrs, Vector2I,
    ki_round, mm_to_iu, rotate_point_f64,
};

use crate::Shape as PcbShape;
use crate::pad_shape::{effective_hole_segment, is_round, round_rect_radius, shape_pos};
use crate::padstack::PadShape;
use crate::pcb_shape::FillMode;
use crate::pcb_track::is_copper_layer;
use crate::{BoardItem, Footprint, Pad, PadAttrib, PcbLayerId, ShapeKind, Via};

/// `FLASHING`, without the `DEFAULT` that asks `FlashLayer`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flash {
    Always,
    Never,
}

/// The copper of a pad, track, arc, via or copper shape on `layer`; `None` for anything else.
/// `fp` is a pad's footprint. With `Flash::Never`, a plated pad or a via gives its hole.
pub fn effective_shape(
    item: &BoardItem,
    fp: Option<&Footprint>,
    layer: PcbLayerId,
    flash: Flash,
    max_error: i32,
) -> Option<Shape> {
    if !is_copper_layer(layer) {
        return None;
    }
    match item {
        BoardItem::Pad(pad) => Some(pad_effective_shape(
            pad,
            fp.map(|f| &f.transform),
            layer,
            flash,
            max_error,
        )),
        BoardItem::Track(t) => Some(Shape::Segment {
            seg: Seg::new(t.start, t.end),
            width: t.width,
        }),
        BoardItem::Arc(a) => Some(arc_effective_shape(
            a.track.start,
            a.mid,
            a.track.end,
            a.track.width,
        )),
        BoardItem::Via(via) => Some(via_effective_shape(via, layer, flash)),
        BoardItem::Shape(s) if is_copper_layer(s.layer) => Some(Shape::Compound(
            shape_parts(s, max_error)
                .into_iter()
                .map(Part::into_shape)
                .collect(),
        )),
        _ => None,
    }
}

/// `PCB_ARC::GetEffectiveShape`.
fn arc_effective_shape(start: Vector2I, mid: Vector2I, end: Vector2I, width: i32) -> Shape {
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

/// `SHAPE_ARC::IsEffectiveLine`.
fn arc_is_effective_line(arc: &ShapeArc) -> bool {
    let v1 = Seg::new(arc.start, arc.mid);
    let v2 = Seg::new(arc.mid, arc.end);
    // `(v1.B - v1.A).Dot( v2.B - v2.A )`.
    let d1 = (
        i64::from(arc.mid.x) - i64::from(arc.start.x),
        i64::from(arc.mid.y) - i64::from(arc.start.y),
    );
    let d2 = (
        i64::from(arc.end.x) - i64::from(arc.mid.x),
        i64::from(arc.end.y) - i64::from(arc.mid.y),
    );
    let product = i128::from(d1.0) * i128::from(d2.0) + i128::from(d1.1) * i128::from(d2.1);
    v1.approx_collinear(&v2, 1) && product > 0
}

/// `PCB_VIA::GetEffectiveShape` on a copper layer: the ring's circle, or the hole's.
fn via_effective_shape(via: &Via, layer: PcbLayerId, flash: Flash) -> Shape {
    let diameter = match flash {
        Flash::Always => via.width(layer),
        // As `GetDrillValue` reads it, with the built-in default class.
        Flash::Never => via.drill_value((None, None)),
    };
    Shape::Circle(Circle::new(via.position, diameter / 2))
}

/// `PAD::GetEffectiveShape` on a copper layer.
fn pad_effective_shape(
    pad: &Pad,
    fp: Option<&TransformTrs>,
    layer: PcbLayerId,
    flash: Flash,
    max_error: i32,
) -> Shape {
    if pad.attribute() == PadAttrib::Pth && flash == Flash::Never {
        let (a, b, width) = effective_hole_segment(pad, fp);
        return Shape::Compound(vec![Shape::Segment {
            seg: Seg::new(a, b),
            width,
        }]);
    }
    Shape::Compound(build_effective_shape(pad, fp, layer, max_error))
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
                let half_size = Vector2I::new(size.x / 2, size.y / 2);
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
        trap_delta = Vector2I::new(delta.x / 2, delta.y / 2);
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
        for i in 0..4 {
            if corners.points.len() < 4 {
                break;
            }
            out.push(Shape::Segment {
                seg: Seg::new(corners.points[i], corners.points[(i + 1) % 4]),
                width,
            });
        }
    }
}

/// A piece of a shape before it is moved: the geometry types `makeEffectiveShapes` makes,
/// which can still be turned and shifted (`SHAPE::Rotate` and `SHAPE::Move`).
enum Part {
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

    fn into_shape(self) -> Shape {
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

/// `SHAPE_ARC( center, start, angle, width )`: the middle and end come from turning the start
/// about the centre, rounded.
fn arc_from_center(center: Vector2I, start: Vector2I, angle: EdaAngle, width: i32) -> ShapeArc {
    let turn = |by: EdaAngle| {
        let (x, y) = rotate_point_f64(
            f64::from(start.x) - f64::from(center.x),
            f64::from(start.y) - f64::from(center.y),
            by,
        );
        Vector2I::new(
            ki_round(x + f64::from(center.x)),
            ki_round(y + f64::from(center.y)),
        )
    };
    ShapeArc {
        start,
        mid: turn(EdaAngle(-angle.0 / 2.0)),
        end: turn(EdaAngle(-angle.0)),
        width,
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

/// `EDA_SHAPE::makeEffectiveShapes( false )` for a shape's stroke width and fill.
fn shape_parts(s: &PcbShape, max_error: i32) -> Vec<Part> {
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
        ShapeKind::Arc => out.push(Part::Arc(
            ShapeArc {
                start: s.start,
                mid: s.arc_mid,
                end: s.end,
                width,
            },
            width,
        )),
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
                out.push(Part::Circle(center, (s.end - center).euclidean_norm()));
            }
            if stroke {
                out.push(Part::Arc(
                    arc_from_center(center, s.end, EdaAngle::ANGLE_360, width),
                    width,
                ));
            }
        }
        ShapeKind::Bezier => {
            let pts = bezier_points(
                [
                    point(s.start),
                    point(s.bezier_c1),
                    point(s.bezier_c2),
                    point(s.end),
                ],
                max_error,
            );
            let pts: Vec<Vector2I> = pts.into_iter().map(round_point).collect();
            for pair in pts.windows(2) {
                out.push(Part::Segment(Seg::new(pair[0], pair[1]), width));
            }
        }
        ShapeKind::Poly => {
            for i in 0..s.poly.outline_count() {
                let outline = s.poly.outline(i);
                if solid_fill {
                    out.push(Part::Simple(outline.clone()));
                }
                // `width > 0 || !IsSolidFill()`.
                if width > 0 || !is_solid {
                    let polyline = if outline.arcs.is_empty() {
                        outline.clone()
                    } else {
                        let pts: Vec<Vector2I> = chain_points(outline, max_error)
                            .into_iter()
                            .map(round_point)
                            .collect();
                        ShapeLineChain::from_points(pts, outline.closed)
                    };
                    for j in 0..polyline.segment_count() {
                        out.push(Part::Segment(polyline.segment(j), width));
                    }
                }
            }
        }
        ShapeKind::Ellipse | ShapeKind::EllipseArc => {
            let is_arc = s.kind == ShapeKind::EllipseArc;
            let pts: Vec<Vector2I> = s
                .ellipse
                .points(is_arc, max_error)
                .into_iter()
                .map(round_point)
                .collect();
            if solid_fill && !is_arc {
                out.push(Part::Simple(chain_of(&pts)));
            }
            if stroke {
                let chain = ShapeLineChain::from_points(pts, !is_arc);
                for j in 0..chain.segment_count() {
                    out.push(Part::Segment(chain.segment(j), width));
                }
            }
        }
    }
    out
}

fn point(p: Vector2I) -> (f64, f64) {
    (f64::from(p.x), f64::from(p.y))
}

fn round_point(p: (f64, f64)) -> Vector2I {
    Vector2I::new(ki_round(p.0), ki_round(p.1))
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
    // Degenerate sizes give no outline.
    if x_edge < 0 || y_edge < 0 || w <= 0 || h <= 0 {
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
