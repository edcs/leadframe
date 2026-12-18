// Ported from KiCad: common/eda_shape.cpp (EDA_SHAPE::MakeEffectiveShapesWithLineEndings, makeShortenedBodyShapes, MakeLineEndingEffectiveShapes, GetLineEndingsBoundingBox, addLineEndingEffectiveShapes, lineEndingClosedChain, GetEndingTangents, GetLineEndingEndpoints, ShortenSegmentForEndings, ShortenArcForEndings, ShortenedBezierCurve, ShortenedBezierPolyline, ShortenPolyForEndings, ShortenBodyPolyPoints, GetShortenedBodyPolyPoints, bezierSpeedAt, bezierLength, findBezierTAtLength, recalcEllipseArcEndpoints), pcbnew/pcb_shape.cpp (PCB_SHAPE::GetEffectiveShape) @ 2608f6001b
// Deliberate differences: The arc centre is worked out from the three points, where KiCad keeps the one it computed at load. The proxy-item test is dropped, since a board shape is never a proxy item. An ellipse arc's ends are worked out as `recalcEllipseArcEndpoints` does, since the model keeps none. A `VECTOR2D` made into a `VECTOR2I` truncates and saturates, as the C++ conversion does, with NaN as 0.
// SPDX-License-Identifier: GPL-3.0-or-later

//! A board shape's body cut back for its line endings, and the endings themselves, as the
//! shapes connectivity tests for contact.

use lf_geom::arc::{angle_of_vector, calc_arc_center};
use lf_geom::maths;
use lf_geom::{
    Bezier, BezierPoly, Box2I, EdaAngle, Seg, Shape, ShapeArc, ShapeEllipse, ShapeLineChain,
    Vector2I, arc_central_angle, arc_end_angle, arc_from_center, arc_start_angle, ki_round,
    polyline_of,
};

use crate::Shape as PcbShape;
use crate::ShapeKind;
use crate::effective_shape::{Part, calc_arc_angles, radius, shape_parts};
use crate::pcb_shape::FillMode;
use crate::stroke_params::{LineEnding, LineEndingStyle};

/// `MakeEffectiveShapesWithLineEndings( width )`: the body, cut short where an ending sits on
/// it, then the endings. Only the endings, and how far they cut the body back, take `width`.
/// The body keeps the shape's own, so a wider mask opening doesn't widen it.
pub(crate) fn shapes_with_line_endings(s: &PcbShape, width: i32, max_error: i32) -> Vec<Shape> {
    let mut out: Vec<Shape> = shortened_body_shapes(s, width, max_error)
        .into_iter()
        .map(Part::into_shape)
        .collect();
    out.extend(line_ending_shapes(s, width, max_error));
    out
}

/// A `VECTOR2D` as a `VECTOR2I`: truncated, and clamped to the range.
fn trunc(p: (f64, f64)) -> Vector2I {
    Vector2I::new(p.0 as i32, p.1 as i32)
}

fn dbl(p: Vector2I) -> (f64, f64) {
    (f64::from(p.x), f64::from(p.y))
}

/// `EDA_ANGLE( VECTOR2D )`.
fn angle_of(v: (f64, f64)) -> EdaAngle {
    angle_of_vector(v.0, v.1)
}

fn norm(v: (f64, f64)) -> f64 {
    (v.0 * v.0 + v.1 * v.1).sqrt()
}

/// `makeShortenedBodyShapes( lineWidth, false )`.
fn shortened_body_shapes(s: &PcbShape, line_width: i32, max_error: i32) -> Vec<Part> {
    let shorten =
        s.start_ending.shorten_depth(line_width) > 0 || s.end_ending.shorten_depth(line_width) > 0;
    if !shorten {
        return shape_parts(s, max_error);
    }
    // `GetEffectiveWidth()`.
    let width = s.width(None);
    let mut out = Vec::new();

    match s.kind {
        ShapeKind::Segment => {
            let (mut start, mut end) = (s.start, s.end);
            if shorten_segment(
                &mut start,
                &mut end,
                &s.start_ending,
                &s.end_ending,
                line_width,
            ) {
                out.push(Part::Segment(Seg::new(start, end), width));
            }
        }
        ShapeKind::Arc => {
            let center = calc_arc_center(s.start, s.arc_mid, s.end);
            let (mut start_angle, end_angle) = calc_arc_angles(s);
            let original_start_angle = start_angle;
            let mut angle = end_angle - start_angle;
            if shorten_arc(
                &mut start_angle,
                &mut angle,
                f64::from(radius(s)),
                s,
                line_width,
            ) {
                let start_point = s
                    .start
                    .rotate_about(center, -(start_angle - original_start_angle));
                out.push(Part::Arc(
                    arc_from_center(center, start_point, angle, width),
                    width,
                ));
            }
        }
        ShapeKind::Bezier => {
            let pts = shortened_bezier_polyline(s, line_width, max_error);
            for pair in pts.windows(2) {
                out.push(Part::Segment(
                    Seg::new(trunc(pair[0]), trunc(pair[1])),
                    width,
                ));
            }
        }
        ShapeKind::Poly => {
            let filled = s.fill != FillMode::NoFill;
            if filled || s.poly.outline_count() == 0 {
                return shape_parts(s, max_error);
            }
            for i in 0..s.poly.outline_count() {
                let outline = polyline_of(s.poly.outline(i));
                if outline.point_count() < 2 {
                    continue;
                }
                let mut pts = outline.points.clone();
                if shorten_body_poly_points(s, &mut pts, i, line_width) {
                    for pair in pts.windows(2) {
                        out.push(Part::Segment(Seg::new(pair[0], pair[1]), width));
                    }
                    if outline.is_closed() {
                        out.push(Part::Segment(Seg::new(pts[pts.len() - 1], pts[0]), width));
                    }
                }
            }
        }
        ShapeKind::EllipseArc => {
            let e = &s.ellipse;
            let chain = ShapeEllipse::new_arc(
                e.center,
                e.major_radius,
                e.minor_radius,
                e.rotation,
                e.start_angle,
                e.end_angle,
            )
            .convert_to_polyline(max_error);
            // KiCad cuts this one back by the shape's own width too.
            if chain.point_count() >= 2 {
                let mut pts = chain.points.clone();
                if shorten_body_poly_points(s, &mut pts, 0, width) {
                    for pair in pts.windows(2) {
                        out.push(Part::Segment(Seg::new(pair[0], pair[1]), width));
                    }
                }
            }
        }
        _ => return shape_parts(s, max_error),
    }
    out
}

/// `ShortenSegmentForEndings`: false when the endings leave no body.
fn shorten_segment(
    start: &mut Vector2I,
    end: &mut Vector2I,
    start_ending: &LineEnding,
    end_ending: &LineEnding,
    line_width: i32,
) -> bool {
    let delta = *end - *start;
    let len = f64::from(delta.euclidean_norm());
    if len == 0.0 {
        return true;
    }
    let start_depth = start_ending.shorten_depth(line_width);
    let end_depth = end_ending.shorten_depth(line_width);
    let total_depth = start_depth.max(0).wrapping_add(end_depth.max(0));
    if total_depth <= 0 {
        return true;
    }
    if f64::from(total_depth) >= len {
        *end = *start;
        return false;
    }
    let dir = (f64::from(delta.x) / len, f64::from(delta.y) / len);
    if start_depth > 0 {
        start.x = start
            .x
            .wrapping_add(ki_round(dir.0 * f64::from(start_depth)));
        start.y = start
            .y
            .wrapping_add(ki_round(dir.1 * f64::from(start_depth)));
    }
    if end_depth > 0 {
        end.x = end.x.wrapping_sub(ki_round(dir.0 * f64::from(end_depth)));
        end.y = end.y.wrapping_sub(ki_round(dir.1 * f64::from(end_depth)));
    }
    true
}

/// `ShortenArcForEndings`: false when the endings leave no body.
fn shorten_arc(
    start_angle: &mut EdaAngle,
    arc_angle: &mut EdaAngle,
    radius: f64,
    s: &PcbShape,
    line_width: i32,
) -> bool {
    if radius <= 0.0 {
        return true;
    }
    let start_depth = s.start_ending.shorten_depth(line_width);
    let end_depth = s.end_ending.shorten_depth(line_width);
    let total_depth = start_depth.max(0).wrapping_add(end_depth.max(0));
    if total_depth <= 0 {
        return true;
    }
    let arc_length = (radius * arc_angle.as_radians()).abs();
    if f64::from(total_depth) >= arc_length {
        *arc_angle = EdaAngle::ANGLE_0;
        return false;
    }
    let rad2deg = |rad: f64| rad * 180.0 / std::f64::consts::PI;
    let start_offset = EdaAngle(rad2deg(f64::from(start_depth.max(0)) / radius));
    let total_offset = EdaAngle(rad2deg(f64::from(total_depth) / radius));
    if *arc_angle > EdaAngle::ANGLE_0 {
        *start_angle = *start_angle + start_offset;
        *arc_angle = *arc_angle - total_offset;
    } else {
        *start_angle = *start_angle - start_offset;
        *arc_angle = *arc_angle + total_offset;
    }
    true
}

fn source_curve(s: &PcbShape) -> Bezier {
    Bezier {
        start: dbl(s.start),
        c1: dbl(s.bezier_c1),
        c2: dbl(s.bezier_c2),
        end: dbl(s.end),
    }
}

/// `m_bezierPoints`: the curve cut at the board's error.
fn bezier_points(s: &PcbShape, max_error: i32) -> Vec<Vector2I> {
    BezierPoly::cubic(s.start, s.bezier_c1, s.bezier_c2, s.end).get_poly(max_error)
}

/// `EDA_SHAPE::IsClosed` for a bezier: its points start and end together.
fn bezier_is_closed(s: &PcbShape, max_error: i32) -> bool {
    let pts = bezier_points(s, max_error);
    pts.len() >= 3 && pts.first() == pts.last()
}

/// `ShortenedBezierCurve`: the curve without the ends the endings sit on, `None` when
/// nothing is left.
fn shortened_bezier_curve(s: &PcbShape, line_width: i32, max_error: i32) -> Option<Bezier> {
    if s.kind != ShapeKind::Bezier {
        return None;
    }
    let curve = source_curve(s);
    if bezier_is_closed(s, max_error) {
        return Some(curve);
    }
    let start_depth = s.start_ending.shorten_depth(line_width);
    let end_depth = s.end_ending.shorten_depth(line_width);
    if start_depth <= 0 && end_depth <= 0 {
        return Some(curve);
    }
    let total_length = bezier_length(&curve, 0.0, 1.0);
    if total_length <= 0.0 || f64::from(start_depth) + f64::from(end_depth) >= total_length {
        return None;
    }
    let t0 = find_bezier_t_at_length(&curve, f64::from(start_depth), total_length);
    let t1 = find_bezier_t_at_length(&curve, total_length - f64::from(end_depth), total_length);
    if t1 <= t0 {
        return None;
    }
    Some(curve.sub_curve(t0, t1))
}

/// `ShortenedBezierPolyline`.
fn shortened_bezier_polyline(s: &PcbShape, line_width: i32, max_error: i32) -> Vec<(f64, f64)> {
    match shortened_bezier_curve(s, line_width, max_error) {
        None => Vec::new(),
        Some(c) => BezierPoly::from_doubles(vec![c.start, c.c1, c.c2, c.end])
            .get_poly_f64(f64::from(max_error.max(1))),
    }
}

/// `ShortenPolyForEndings`: false when the endings leave no body.
fn shorten_poly_for_endings(
    first: &mut (f64, f64),
    last: &mut (f64, f64),
    second: (f64, f64),
    penultimate: (f64, f64),
    s: &PcbShape,
    line_width: i32,
) -> bool {
    let start_depth = s.start_ending.shorten_depth(line_width);
    let end_depth = s.end_ending.shorten_depth(line_width);
    let total_depth = start_depth.max(0).wrapping_add(end_depth.max(0));
    if total_depth <= 0 {
        return true;
    }
    let sub = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0, a.1 - b.1);
    let start_seg_len = norm(sub(second, *first));
    let end_seg_len = norm(sub(*last, penultimate));
    let two_point_poly = second == *last && penultimate == *first;

    if two_point_poly && start_seg_len <= f64::from(total_depth) {
        *last = *first;
        return false;
    }
    if start_depth > 0 {
        let dir = sub(second, *first);
        if start_seg_len > f64::from(start_depth) {
            let k = f64::from(start_depth) / start_seg_len;
            *first = (first.0 + dir.0 * k, first.1 + dir.1 * k);
        } else {
            *first = second;
        }
    }
    if end_depth > 0 {
        let dir = sub(*last, penultimate);
        if end_seg_len > f64::from(end_depth) {
            let k = f64::from(end_depth) / end_seg_len;
            *last = (last.0 - dir.0 * k, last.1 - dir.1 * k);
        } else {
            *last = penultimate;
        }
    }
    true
}

/// `ShortenBodyPolyPoints`: false, with the points cleared, when the endings leave no body.
fn shorten_body_poly_points(
    s: &PcbShape,
    points: &mut Vec<Vector2I>,
    outline_index: usize,
    line_width: i32,
) -> bool {
    if points.len() < 2 {
        return false;
    }
    if s.is_closed() || outline_index != 0 {
        return true;
    }
    let mut first = dbl(points[0]);
    let mut last = dbl(points[points.len() - 1]);
    let second = dbl(points[1]);
    let penultimate = dbl(points[points.len() - 2]);
    if !shorten_poly_for_endings(&mut first, &mut last, second, penultimate, s, line_width) {
        points.clear();
        return false;
    }
    let n = points.len();
    points[0] = trunc(first);
    points[n - 1] = trunc(last);
    true
}

/// `bezierSpeedAt`.
fn bezier_speed_at(b: &Bezier, t: f64) -> f64 {
    let t_inv = 1.0 - t;
    let k0 = 3.0 * t_inv * t_inv;
    let k1 = 6.0 * t_inv * t;
    let k2 = 3.0 * t * t;
    let d = (
        k0 * (b.c1.0 - b.start.0) + k1 * (b.c2.0 - b.c1.0) + k2 * (b.end.0 - b.c2.0),
        k0 * (b.c1.1 - b.start.1) + k1 * (b.c2.1 - b.c1.1) + k2 * (b.end.1 - b.c2.1),
    );
    norm(d)
}

/// `bezierLength`: 16-point Gauss-Legendre integration.
fn bezier_length(b: &Bezier, t0: f64, t1: f64) -> f64 {
    if t1 <= t0 {
        return 0.0;
    }
    const NODES: [f64; 8] = [
        0.0950125098376374,
        0.281603550779259,
        0.4580167776572274,
        0.6178762444026438,
        0.755404408355003,
        0.8656312023878318,
        0.9445750230732326,
        0.9894009349916499,
    ];
    const WEIGHTS: [f64; 8] = [
        0.1894506104550685,
        0.1826034150449236,
        0.1691565193950025,
        0.1495959888165767,
        0.1246289712555339,
        0.0951585116824928,
        0.0622535239386479,
        0.0271524594117541,
    ];
    let half_width = (t1 - t0) / 2.0;
    let center = (t0 + t1) / 2.0;
    let mut length = 0.0;
    for (node, weight) in NODES.iter().zip(WEIGHTS) {
        let offset = half_width * node;
        length +=
            weight * (bezier_speed_at(b, center - offset) + bezier_speed_at(b, center + offset));
    }
    half_width * length
}

/// `findBezierTAtLength`.
fn find_bezier_t_at_length(b: &Bezier, target: f64, total: f64) -> f64 {
    if target <= 0.0 {
        return 0.0;
    }
    if target >= total {
        return 1.0;
    }
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..24 {
        let mid = (low + high) / 2.0;
        let len = bezier_length(b, 0.0, mid);
        if len < target {
            low = mid;
        } else {
            high = mid;
        }
    }
    (low + high) / 2.0
}

/// `GetLineEndingEndpoints`.
fn line_ending_endpoints(s: &PcbShape, max_error: i32) -> Option<(Vector2I, Vector2I)> {
    match s.kind {
        ShapeKind::Segment | ShapeKind::Arc => Some((s.start, s.end)),
        ShapeKind::EllipseArc => Some(ellipse_arc_ends(s)),
        ShapeKind::Poly => {
            if s.poly.outline_count() == 0 {
                return None;
            }
            let outline = polyline_of(s.poly.outline(0));
            if outline.point_count() < 2 {
                return None;
            }
            Some((outline.points[0], outline.points[outline.points.len() - 1]))
        }
        ShapeKind::Bezier => {
            let pts = bezier_points(s, max_error);
            if pts.len() < 2 {
                return None;
            }
            Some((pts[0], pts[pts.len() - 1]))
        }
        _ => None,
    }
}

/// `recalcEllipseArcEndpoints`: where an elliptical arc starts and ends.
fn ellipse_arc_ends(s: &PcbShape) -> (Vector2I, Vector2I) {
    let e = &s.ellipse;
    let a = f64::from(e.major_radius);
    let b = f64::from(e.minor_radius);
    let phi = e.rotation.as_radians();
    let (cos_phi, sin_phi) = (maths::cos(phi), maths::sin(phi));
    let eval = |theta: f64| {
        let lx = a * maths::cos(theta);
        let ly = b * maths::sin(theta);
        e.center
            + Vector2I::new(
                ki_round(lx * cos_phi - ly * sin_phi),
                ki_round(lx * sin_phi + ly * cos_phi),
            )
    };
    (
        eval(e.start_angle.as_radians()),
        eval(e.end_angle.as_radians()),
    )
}

/// `GetEndingTangents`: the directions the start and end endings point.
fn ending_tangents(s: &PcbShape, line_width: i32, max_error: i32) -> (EdaAngle, EdaAngle) {
    let zero = EdaAngle::ANGLE_0;
    match s.kind {
        ShapeKind::Segment => {
            let line_angle = angle_of(dbl(s.end - s.start));
            (EdaAngle(line_angle.0 + 180.0), line_angle)
        }
        ShapeKind::EllipseArc => {
            let e = &s.ellipse;
            let cos_rot = maths::cos(e.rotation.as_radians());
            let sin_rot = maths::sin(e.rotation.as_radians());
            let outward = |theta: EdaAngle, sign: f64| {
                let dx = -f64::from(e.major_radius) * maths::sin(theta.as_radians()) * sign;
                let dy = f64::from(e.minor_radius) * maths::cos(theta.as_radians()) * sign;
                angle_of((dx * cos_rot - dy * sin_rot, dx * sin_rot + dy * cos_rot))
            };
            (outward(e.start_angle, -1.0), outward(e.end_angle, 1.0))
        }
        ShapeKind::Arc => {
            let arc = ShapeArc {
                start: s.start,
                mid: s.arc_mid,
                end: s.end,
                width: 0,
            };
            if arc_central_angle(&arc) < zero {
                (
                    EdaAngle(arc_start_angle(&arc).0 + 90.0),
                    EdaAngle(arc_end_angle(&arc).0 - 90.0),
                )
            } else {
                (
                    EdaAngle(arc_start_angle(&arc).0 - 90.0),
                    EdaAngle(arc_end_angle(&arc).0 + 90.0),
                )
            }
        }
        ShapeKind::Bezier => bezier_tangents(s, line_width, max_error),
        ShapeKind::Poly => {
            if s.poly.outline_count() > 0 {
                let outline = polyline_of(s.poly.outline(0));
                let n = outline.points.len();
                if n >= 2 {
                    return (
                        angle_of(dbl(outline.points[0] - outline.points[1])),
                        angle_of(dbl(outline.points[n - 1] - outline.points[n - 2])),
                    );
                }
            }
            (zero, zero)
        }
        _ => (zero, zero),
    }
}

/// The bezier case of `GetEndingTangents`.
fn bezier_tangents(s: &PcbShape, line_width: i32, max_error: i32) -> (EdaAngle, EdaAngle) {
    let source = source_curve(s);
    let shortened = shortened_bezier_curve(s, line_width, max_error);
    let bpts = bezier_points(s, max_error);

    let fallback_start = || {
        if s.start != s.bezier_c1 {
            angle_of(dbl(s.start - s.bezier_c1))
        } else if bpts.len() >= 2 {
            angle_of(dbl(bpts[0] - bpts[1]))
        } else {
            EdaAngle::ANGLE_0
        }
    };
    let fallback_end = || {
        if s.end != s.bezier_c2 {
            angle_of(dbl(s.end - s.bezier_c2))
        } else if bpts.len() >= 2 {
            angle_of(dbl(bpts[bpts.len() - 1] - bpts[bpts.len() - 2]))
        } else {
            EdaAngle::ANGLE_0
        }
    };

    let mut total_length: Option<f64> = None;
    let mut open_arrow_flex = |ending: &LineEnding, at_start: bool| -> Option<EdaAngle> {
        if ending.style != LineEndingStyle::ArrowOpen {
            return None;
        }
        let depth = ending.curve_orientation_depth(line_width);
        if depth <= 0 {
            return None;
        }
        let total = *total_length.get_or_insert_with(|| bezier_length(&source, 0.0, 1.0));
        if total <= 0.0 {
            return None;
        }
        let mut distance_from_start = f64::from(depth).min(total);
        if !at_start {
            distance_from_start = total - distance_from_start;
        }
        let t = find_bezier_t_at_length(&source, distance_from_start, total);
        let sample = source.point_at(t);
        let endpoint = if at_start { dbl(s.start) } else { dbl(s.end) };
        let delta = (endpoint.0 - sample.0, endpoint.1 - sample.1);
        if norm(delta) <= 0.0 {
            return None;
        }
        Some(angle_of(delta))
    };

    let (mut start_tangent, mut end_tangent);
    if let Some(shortened) = shortened {
        let start_delta = (
            f64::from(s.start.x) - shortened.start.0,
            f64::from(s.start.y) - shortened.start.1,
        );
        start_tangent = if norm(start_delta) > 0.0 {
            angle_of(start_delta)
        } else {
            fallback_start()
        };
        let end_delta = (
            f64::from(s.end.x) - shortened.end.0,
            f64::from(s.end.y) - shortened.end.1,
        );
        end_tangent = if norm(end_delta) > 0.0 {
            angle_of(end_delta)
        } else {
            fallback_end()
        };
    } else {
        start_tangent = fallback_start();
        end_tangent = fallback_end();
    }

    if let Some(flex) = open_arrow_flex(&s.start_ending, true) {
        start_tangent = flex;
    }
    if let Some(flex) = open_arrow_flex(&s.end_ending, false) {
        end_tangent = flex;
    }
    (start_tangent, end_tangent)
}

/// `lineEndingClosedChain`: the polygon as a closed chain, its last point dropped when it
/// repeats the first.
fn closed_chain(polygon: &[Vector2I]) -> ShapeLineChain {
    let mut chain = ShapeLineChain::new();
    for (i, p) in polygon.iter().enumerate() {
        if i == polygon.len() - 1 && *p == polygon[0] {
            continue;
        }
        chain.append(*p);
    }
    chain.set_closed(true);
    chain
}

/// `addLineEndingEffectiveShapes`.
fn add_line_ending_shapes(
    out: &mut Vec<Shape>,
    ending: &LineEnding,
    point: Vector2I,
    tangent: EdaAngle,
    line_width: i32,
) {
    if ending.style == LineEndingStyle::None {
        return;
    }
    let polygon = ending.shapes(point, tangent, line_width);
    if polygon.is_empty() {
        return;
    }
    if ending.style == LineEndingStyle::ArrowOpen {
        let width = if ending.stroke.width > 0 {
            ending.stroke.width
        } else {
            line_width
        };
        if polygon.len() >= 3 {
            out.push(Shape::Segment {
                seg: Seg::new(polygon[0], polygon[1]),
                width: width.max(0),
            });
            out.push(Shape::Segment {
                seg: Seg::new(polygon[1], polygon[2]),
                width: width.max(0),
            });
        }
        return;
    }
    if polygon.len() < 3 {
        return;
    }
    let outline = closed_chain(&polygon);
    if outline.point_count() >= 3 {
        out.push(Shape::simple(outline.clone()));
    }
    if ending.stroke.width > 0 {
        for i in 0..outline.segment_count() {
            out.push(Shape::Segment {
                seg: outline.segment(i),
                width: ending.stroke.width,
            });
        }
    }
}

/// `GetLineEndingsBoundingBox`: the box of the endings' points and half their strokes.
pub(crate) fn line_endings_bounding_box(
    s: &PcbShape,
    line_width: i32,
    max_error: i32,
) -> Option<Box2I> {
    if s.start_ending.style == LineEndingStyle::None && s.end_ending.style == LineEndingStyle::None
    {
        return None;
    }
    let (start, end) = line_ending_endpoints(s, max_error)?;
    let (start_tangent, end_tangent) = ending_tangents(s, line_width, max_error);
    let mut points = Vec::new();
    for (ending, point, tangent) in [
        (&s.start_ending, start, start_tangent),
        (&s.end_ending, end, end_tangent),
    ] {
        if ending.style == LineEndingStyle::None {
            continue;
        }
        let polygon = ending.shapes(point, tangent, line_width);
        if polygon.is_empty() {
            continue;
        }
        let mut stroke = ending.stroke.width;
        if ending.style == LineEndingStyle::ArrowOpen && stroke <= 0 {
            stroke = line_width;
        }
        let mut b = Shape::simple(closed_chain(&polygon)).bbox()?;
        b.inflate(stroke.max(0) / 2, stroke.max(0) / 2);
        points.extend([b.origin, b.end()]);
    }
    Shape::simple(ShapeLineChain::from_points(points, false)).bbox()
}

/// `MakeLineEndingEffectiveShapes`.
fn line_ending_shapes(s: &PcbShape, line_width: i32, max_error: i32) -> Vec<Shape> {
    let mut out = Vec::new();
    if s.start_ending.style == LineEndingStyle::None && s.end_ending.style == LineEndingStyle::None
    {
        return out;
    }
    let Some((start_point, end_point)) = line_ending_endpoints(s, max_error) else {
        return out;
    };
    let (start_tangent, end_tangent) = ending_tangents(s, line_width, max_error);
    add_line_ending_shapes(
        &mut out,
        &s.start_ending,
        start_point,
        start_tangent,
        line_width,
    );
    add_line_ending_shapes(&mut out, &s.end_ending, end_point, end_tangent, line_width);
    out
}
