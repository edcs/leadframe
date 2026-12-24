// Ported from KiCad: libs/kimath/src/geometry/shape_arc.cpp (update_values, IsEffectiveLine, CollisionUsesFullCircle, Collide( SEG ), Collide( VECTOR2I ), NearestPoints for a circle, a segment, a rectangle and an arc, BBox, GetCentralAngle, GetStartAngle, GetEndAngle, sliceContainsPoint, ConvertToPolyline, SHAPE_ARC( center, start, angle, width )), libs/kimath/src/geometry/shape_rect.cpp (SHAPE_RECT::Outline, TransformToPolygon) @ 717864d
// Deliberate differences: the arc's centre, radius and box are worked out when it is made, as `update_values` does, but nothing is cached between calls. A `double` cast to `int`, which the C++ leaves undefined past the `int` range, saturates. A rectangle's outline is its four corners with repeated points dropped, as `SHAPE_LINE_CHAIN::Append` does, so a rectangle with no width is a line of two sides. `ConvertToPolyline` returns the points alone.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `SHAPE_ARC` as the contact tests use it.

use crate::angle::EdaAngle;
use crate::arc::{calc_arc_center, resize, vec_angle};
use crate::box2::Box2I;
use crate::circle::Circle;
use crate::poly::ShapeArc;
use crate::seg::{Seg, int_sq};
use crate::shape_polygon::{circle_to_end_segment_delta_radius, get_arc_to_segment_count};
use crate::transform_trs::rotate_point_f64;
use crate::units::{isqrt, ki_round};
use crate::vector::{Vector2I, diff_i64, pt_dist_sq};

/// A box as left, top, right and bottom.
pub(crate) type Edges = (i64, i64, i64, i64);

/// A `double` cast to `int`, truncating; a value past the range saturates, as on ARM.
pub(crate) fn c_int(v: f64) -> i32 {
    v as i32
}

/// `SHAPE_RECT::Outline()`'s sides for a rectangle with square corners.
pub(crate) fn rect_outline_sides(b: &Box2I) -> Vec<Seg> {
    let mut b = *b;
    b.normalize();
    let (x0, y0) = (b.origin.x, b.origin.y);
    let (x1, y1) = (b.right(), b.bottom());
    let mut points: Vec<Vector2I> = Vec::with_capacity(4);
    for p in [
        Vector2I::new(x0, y0),
        Vector2I::new(x1, y0),
        Vector2I::new(x1, y1),
        Vector2I::new(x0, y1),
    ] {
        if points.last() != Some(&p) {
            points.push(p);
        }
    }
    // Closing the outline merges a last point that repeats the first.
    if points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    let n = points.len();
    (0..n)
        .map(|i| Seg::new(points[i], points[(i + 1) % n]))
        .collect()
}

/// A `SHAPE_ARC` with the values `update_values` works out.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ArcShape {
    pub(crate) start: Vector2I,
    pub(crate) mid: Vector2I,
    pub(crate) end: Vector2I,
    pub(crate) width: i32,
    pub(crate) center: Vector2I,
    pub(crate) radius: f64,
}

impl ArcShape {
    pub(crate) fn new(arc: &ShapeArc, width: i32) -> ArcShape {
        let center = calc_arc_center(arc.start, arc.mid, arc.end);
        let dx = f64::from(arc.start.x) - f64::from(center.x);
        let dy = f64::from(arc.start.y) - f64::from(center.y);
        ArcShape {
            start: arc.start,
            mid: arc.mid,
            end: arc.end,
            width,
            center,
            radius: (dx * dx + dy * dy).sqrt(),
        }
    }

    /// `IsEffectiveLine`.
    pub(crate) fn is_effective_line(&self) -> bool {
        let v1 = Seg::new(self.start, self.mid);
        let v2 = Seg::new(self.mid, self.end);
        let d1 = diff_i64(self.mid, self.start);
        let d2 = diff_i64(self.end, self.mid);
        let dot = i128::from(d1.0) * i128::from(d2.0) + i128::from(d1.1) * i128::from(d2.1);
        v1.approx_collinear(&v2, 1) && dot > 0
    }

    /// `IsCCW`.
    pub(crate) fn is_ccw(&self) -> bool {
        let v1 = diff_i64(self.end, self.mid);
        let v2 = diff_i64(self.start, self.mid);
        i128::from(v1.0) * i128::from(v2.1) - i128::from(v1.1) * i128::from(v2.0) > 0
    }

    /// `GetCentralAngle`, in degrees.
    pub(crate) fn central_angle(&self) -> f64 {
        if self.start == self.end {
            return 360.0;
        }
        if self.is_effective_line() {
            return 0.0;
        }
        let mut angle = vec_angle(diff_i64(self.end, self.center)).0
            - vec_angle(diff_i64(self.start, self.center)).0;
        if self.is_ccw() {
            if angle < 0.0 {
                angle += 360.0;
            }
        } else if angle > 0.0 {
            angle -= 360.0;
        }
        angle
    }

    pub(crate) fn start_angle(&self) -> EdaAngle {
        vec_angle(diff_i64(self.start, self.center)).normalized()
    }

    pub(crate) fn end_angle(&self) -> EdaAngle {
        vec_angle(diff_i64(self.end, self.center)).normalized()
    }

    /// `sliceContainsPoint`.
    pub(crate) fn slice_contains_point(&self, p: Vector2I) -> bool {
        let sa = self.start_angle().normalized().0;
        let ca = self.central_angle();
        let ea = sa + ca;
        let mut phi = vec_angle(diff_i64(p, self.center)).normalized().0;
        if ca >= 0.0 {
            while phi < sa {
                phi += 360.0;
            }
            phi >= sa && phi <= ea
        } else {
            while phi > sa {
                phi -= 360.0;
            }
            phi <= sa && phi >= ea
        }
    }

    /// `m_bbox` from `update_values`: the three points and the quadrant points the arc covers.
    pub(crate) fn raw_bbox(&self) -> Edges {
        let mut points = vec![self.start, self.mid, self.end];
        let mut start_angle = self.start_angle().0;
        let mut end_angle = start_angle + self.central_angle();
        if start_angle > end_angle {
            std::mem::swap(&mut start_angle, &mut end_angle);
        }
        let quad_start = c_int((start_angle / 90.0).ceil());
        let quad_end = c_int((end_angle / 90.0).floor());
        if self.radius < f64::from(i32::MAX) / 2.0 {
            let radius = ki_round(self.radius);
            for quad in quad_start..=quad_end {
                let offset = match quad % 4 {
                    0 => Vector2I::new(radius, 0),
                    1 | -3 => Vector2I::new(0, radius),
                    2 | -2 => Vector2I::new(-radius, 0),
                    _ => Vector2I::new(0, -radius),
                };
                points.push(self.center + offset);
            }
        }
        let (mut x0, mut y0, mut x1, mut y1) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
        for p in points {
            let (x, y) = (i64::from(p.x), i64::from(p.y));
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
        (x0, y0, x1, y1)
    }

    /// `BBox( aClearance )`, as left, top, right and bottom. KiCad's box holds a size wider
    /// than the `int` range, which `Box2I` cannot.
    pub(crate) fn bbox(&self, clearance: i32) -> Edges {
        let (mut x0, mut y0, mut x1, mut y1) = self.raw_bbox();
        let mut inflate = |d: i64| {
            (x0, y0, x1, y1) = (x0 - d, y0 - d, x1 + d, y1 + d);
        };
        if self.width != 0 {
            inflate(i64::from(ki_round(f64::from(self.width) / 2.0)) + 1);
        }
        if clearance != 0 {
            inflate(i64::from(clearance));
        }
        (x0, y0, x1, y1)
    }

    /// `CollisionUsesFullCircle`.
    pub(crate) fn collision_uses_full_circle(&self, clearance: i32) -> bool {
        self.width == 0
            && self.central_angle() > 180.0
            && pt_dist_sq(self.start, self.end) < int_sq(clearance)
    }

    /// `Collide( VECTOR2I, aClearance )`.
    pub(crate) fn collide_point(&self, p: Vector2I, clearance: i32) -> bool {
        let min_dist = clearance.wrapping_add(self.width / 2);
        let (x0, y0, x1, y1) = self.bbox(min_dist);
        let (x, y) = (i64::from(p.x), i64::from(p.y));
        if x < x0 || x > x1 || y < y0 || y > y1 {
            return false;
        }
        let to_start = diff_i64(self.center, self.start);
        let radius = ((to_start.0 as f64).powi(2) + (to_start.1 as f64).powi(2)).sqrt();

        if radius >= f64::from(i32::MAX) / 2.0 {
            let dist1 = isqrt(Seg::new(self.start, self.mid).squared_distance(p));
            let dist2 = isqrt(Seg::new(self.mid, self.end).squared_distance(p));
            return dist1.min(dist2) <= i64::from(min_dist);
        }

        let full = Circle::new(self.center, c_int(radius));
        let mut v = (
            f64::from(p.x) - f64::from(self.center.x),
            f64::from(p.y) - f64::from(self.center.y),
        );
        if v.0 == 0.0 && v.1 == 0.0 {
            v.0 = 1.0;
        }
        let r = resize(v, f64::from(full.radius));
        let nearest = (
            r.0 + f64::from(self.center.x),
            r.1 + f64::from(self.center.y),
        );
        let (dx, dy) = (nearest.0 - f64::from(p.x), nearest.1 - f64::from(p.y));
        let mut dist = ki_round((dx * dx + dy * dy).sqrt());
        let angle_to_pt = vec_angle(diff_i64(p, full.center));

        if dist == 0 {
            let d = diff_i64(p, self.center);
            dist = ki_round(radius - ((d.0 as f64).powi(2) + (d.1 as f64).powi(2)).sqrt());
        }

        if self.start != self.end {
            let ccw = self.central_angle() > 0.0;
            let start = self.start_angle().0;
            let rotated_pt = EdaAngle(angle_to_pt.normalized().0 - start).normalized().0;
            let rotated_end = EdaAngle(self.end_angle().0 - start).normalized().0;
            if (ccw && rotated_pt > rotated_end) || (!ccw && rotated_pt < rotated_end) {
                let dist_start = (p - self.start).euclidean_norm();
                let dist_end = (p - self.end).euclidean_norm();
                dist = if dist_start < dist_end {
                    dist_start
                } else {
                    dist_end
                };
            }
        }
        dist <= min_dist
    }

    /// `Collide( SEG, aClearance )`.
    pub(crate) fn collide_seg(&self, seg: &Seg, clearance: i32) -> bool {
        let to_start = diff_i64(self.center, self.start);
        let radius = ((to_start.0 as f64).powi(2) + (to_start.1 as f64).powi(2)).sqrt();

        // CIRCLE stores the radius as an int. When the radius exceeds the representable range
        // the arc stands in as its two chords, which makes this a segment to segment question.
        if radius >= f64::from(i32::MAX) / 2.0 {
            let chords = [Seg::new(self.start, self.mid), Seg::new(self.mid, self.end)];
            let mut closest_sq = i64::MAX;
            let mut longest_chord_sq: i64 = 0;
            for chord in &chords {
                // Measures each candidate against the other segment.
                let (dist_sq, _, _) = chord.nearest_points(seg);
                closest_sq = closest_sq.min(dist_sq);
                longest_chord_sq =
                    longest_chord_sq.max((chord.b - chord.a).squared_euclidean_norm());
            }
            let half_chord_sq = longest_chord_sq as f64 / 4.0;
            let sagitta =
                half_chord_sq / (radius + (radius * radius - half_chord_sq).max(0.0).sqrt());
            let allowance = sagitta.ceil() as i32 + self.width / 2;
            let limit = i64::from(clearance) + i64::from(allowance);
            return closest_sq <= limit.saturating_mul(limit);
        }

        let circle = Circle::new(self.center, c_int(radius));
        if self.collision_uses_full_circle(clearance) {
            let a_dist_sq = pt_dist_sq(seg.a, self.center);
            let b_dist_sq = pt_dist_sq(seg.b, self.center);
            let radius_sq = int_sq(c_int(radius - f64::from(clearance)));
            if a_dist_sq < radius_sq && b_dist_sq < radius_sq {
                return false;
            }
            return circle.collides_seg(seg, clearance);
        }

        let mut candidates = circle.intersect(seg);
        candidates.extend([
            seg.nearest_point(self.center),
            seg.nearest_point(self.start),
            seg.nearest_point(self.end),
            seg.a,
            seg.b,
        ]);
        candidates.iter().any(|c| self.collide_point(*c, clearance))
    }

    /// `NearestPoints( SHAPE_CIRCLE )`: the squared distance, with the arc's width taken off.
    pub(crate) fn nearest_points_circle(&self, circle: &Circle) -> i64 {
        let own = Circle::new(self.center, c_int(self.radius));
        if self.center == circle.center && self.radius == f64::from(circle.radius) {
            return 0;
        }
        if own
            .intersect_circle(circle)
            .iter()
            .any(|p| self.slice_contains_point(*p))
        {
            return 0;
        }
        let mut dist_sq = i64::MAX;
        let (mut pa, mut pb) = (Vector2I::default(), Vector2I::default());
        for pt in [self.start, self.end, own.nearest_point(circle.center)] {
            if self.slice_contains_point(pt) {
                let nearest = circle.nearest_point(pt);
                let d = pt_dist_sq(pt, nearest);
                if d < dist_sq {
                    dist_sq = d;
                    pa = pt;
                    pb = nearest;
                }
            }
        }
        pa = pa + (pb - pa).resize(self.width / 2);
        if dist_sq < int_sq(self.width / 2) {
            0
        } else {
            pt_dist_sq(pa, pb)
        }
    }

    /// `NearestPoints( SEG )`: the squared distance, with the arc's width taken off, and the
    /// two points.
    pub(crate) fn nearest_points_seg(&self, seg: &Seg) -> (Vector2I, Vector2I, i64) {
        let circle = Circle::new(self.center, c_int(self.radius));
        for pt in circle.intersect(seg) {
            if self.slice_contains_point(pt) {
                return (pt, pt, 0);
            }
        }
        let mut dist_sq = i64::MAX;
        let (mut pa, mut pb) = (Vector2I::default(), Vector2I::default());
        for pt in [seg.a, seg.b] {
            if self.slice_contains_point(pt) {
                let on_arc = circle.nearest_point(pt);
                let d = pt_dist_sq(pt, on_arc);
                if d < dist_sq {
                    dist_sq = d;
                    pa = on_arc;
                    pb = pt;
                }
            }
        }
        for pt in [self.start, self.end] {
            let on_seg = seg.nearest_point(pt);
            let d = pt_dist_sq(pt, on_seg);
            if d < dist_sq {
                dist_sq = d;
                pa = pt;
                pb = on_seg;
            }
        }
        let on_seg = seg.nearest_point(self.center);
        if self.slice_contains_point(on_seg) {
            let on_arc = circle.nearest_point(on_seg);
            let d = pt_dist_sq(on_seg, on_arc);
            if d < dist_sq {
                dist_sq = d;
                pa = on_arc;
                pb = on_seg;
            }
        }
        if dist_sq < int_sq(self.width / 2) {
            (pb, pb, 0)
        } else {
            pa = pa + (pb - pa).resize(self.width / 2);
            (pa, pb, pt_dist_sq(pa, pb))
        }
    }

    /// `NearestPoints( SHAPE_RECT )` for a rectangle without rounded corners: the squared
    /// distance between the points of the nearest side of the rectangle's outline and of the
    /// arc.
    pub(crate) fn nearest_points_rect(&self, rect: &Box2I) -> i64 {
        let mut best: Option<(Vector2I, Vector2I, i64)> = None;
        for side in rect_outline_sides(rect) {
            let (arc_pt, side_pt, d) = self.nearest_points_seg(&side);
            if best.is_none_or(|(_, _, b)| d < b) {
                best = Some((side_pt, arc_pt, d));
            }
        }
        best.map_or(i64::MAX, |(pa, pb, _)| pt_dist_sq(pa, pb))
    }

    /// `NearestPoints( SHAPE_ARC )`: the squared distance.
    pub(crate) fn nearest_points_arc(&self, other: &ArcShape) -> i64 {
        let mut pa = Vector2I::default();
        let mut pb = Vector2I::default();
        let mut dist_sq = i64::MAX;

        let adjust = |pa: &mut Vector2I, pb: &mut Vector2I, dist_sq: &mut i64| {
            *pa = *pa + (*pb - *pa).resize(self.width / 2);
            *pb = *pb + (*pa - *pb).resize(other.width / 2);
            let widths = self.width / 2 + other.width / 2;
            *dist_sq = if *dist_sq < int_sq(widths) {
                0
            } else {
                pt_dist_sq(*pa, *pb)
            };
        };

        let center1 = self.center;
        let center2 = other.center;
        let center_dist_sq = pt_dist_sq(center1, center2);
        let center_epsilon = i64::from(ki_round(self.radius.min(other.radius) / 1000.0));
        let colocated = center_dist_sq < center_epsilon * center_epsilon;

        let pts1 = [self.start, self.end];
        let pts2 = [other.start, other.end];

        for pt1 in pts1 {
            for pt2 in pts2 {
                let d = pt_dist_sq(pt1, pt2);
                if d < dist_sq {
                    dist_sq = d;
                    pa = pt1;
                    pb = pt2;
                    if dist_sq == 0 {
                        return 0;
                    }
                }
            }
        }

        for pt in pts1 {
            if other.slice_contains_point(pt) {
                let circle = Circle::new(center2, c_int(other.radius));
                pa = pt;
                pb = circle.nearest_point(pt);
                dist_sq = pt_dist_sq(pa, pb);
                if colocated || dist_sq == 0 {
                    if dist_sq != 0 {
                        adjust(&mut pa, &mut pb, &mut dist_sq);
                    }
                    return dist_sq;
                }
            }
        }

        for pt in pts2 {
            if self.slice_contains_point(pt) {
                let circle = Circle::new(center1, c_int(self.radius));
                pa = circle.nearest_point(pt);
                pb = pt;
                dist_sq = pt_dist_sq(pa, pb);
                if colocated || dist_sq == 0 {
                    if dist_sq != 0 {
                        adjust(&mut pa, &mut pb, &mut dist_sq);
                    }
                    return dist_sq;
                }
            }
        }

        if colocated {
            return dist_sq;
        }

        let circle1 = Circle::new(center1, c_int(self.radius));
        let circle2 = Circle::new(center2, c_int(other.radius));
        for pt in circle1.intersect_circle(&circle2) {
            if self.slice_contains_point(pt) && other.slice_contains_point(pt) {
                return 0;
            }
        }

        let (r1, r2) = (self.radius, other.radius);
        let contained = (center_dist_sq as f64) < (r1 - r2) * (r1 - r2);
        let (pt1, pt2) = if contained && r1 > r2 {
            (
                circle1.nearest_point(center2),
                circle2.furthest_point(center1),
            )
        } else if contained {
            (
                circle1.furthest_point(center2),
                circle2.nearest_point(center1),
            )
        } else {
            (
                circle1.nearest_point(center2),
                circle2.nearest_point(center1),
            )
        };

        let pt1_in_slice = self.slice_contains_point(pt1);
        let pt2_in_slice = other.slice_contains_point(pt2);

        if pt1_in_slice && pt2_in_slice {
            let d = pt_dist_sq(pt1, pt2);
            if d < dist_sq {
                dist_sq = d;
                pa = pt1;
                pb = pt2;
            }
            adjust(&mut pa, &mut pb, &mut dist_sq);
            return dist_sq;
        }

        if pt2_in_slice {
            for pt in pts1 {
                let d = pt_dist_sq(pt, pt2);
                if d < dist_sq {
                    dist_sq = d;
                    pa = pt;
                    pb = pt2;
                }
            }
        }
        if pt1_in_slice {
            for pt in pts2 {
                let d = pt_dist_sq(pt, pt1);
                if d < dist_sq {
                    dist_sq = d;
                    pa = pt1;
                    pb = pt;
                }
            }
        }
        adjust(&mut pa, &mut pb, &mut dist_sq);
        dist_sq
    }
}

impl ArcShape {
    /// `ConvertToPolyline( aMaxError )`: the points of the arc, its ends exactly the arc's.
    pub(crate) fn convert_to_polyline(&self, max_error: i32) -> Vec<Vector2I> {
        let ca = self.central_angle();
        let start_to_end = Seg::new(self.start, self.end);
        let half_max_error = (f64::from(max_error) / 2.0).max(1.0);
        let external_radius = self.radius + f64::from(self.width) / 2.0;
        let mid_dist = isqrt(start_to_end.squared_distance(self.mid)) as f64;

        let (mut n, effective_error);
        if external_radius < half_max_error || ca == 0.0 || mid_dist < half_max_error {
            n = 0;
            effective_error = external_radius;
        } else {
            n = get_arc_to_segment_count(c_int(external_radius), max_error, ca);
            let seg360 = c_int(f64::from(n) * 360.0 / ca.abs());
            effective_error = f64::from(circle_to_end_segment_delta_radius(
                c_int(external_radius),
                seg360,
            ));
        }

        let r = self.radius + effective_error / 2.0;
        n *= 2;
        let sa = self.start_angle().0;
        let mut points = vec![self.start];
        let mut push = |p: Vector2I| {
            if points.last() != Some(&p) {
                points.push(p);
            }
        };
        let mut i = 1;
        while i < n {
            let mut a = sa;
            if n != 0 {
                a += ca * f64::from(i) / f64::from(n);
            }
            let a = EdaAngle(a);
            push(Vector2I::new(
                ki_round(f64::from(self.center.x) + r * a.cos()),
                ki_round(f64::from(self.center.y) + r * a.sin()),
            ));
            i += 2;
        }
        push(self.end);
        points
    }
}

/// `SHAPE_ARC::IsEffectiveLine`: whether the three points are so nearly in a line that the
/// arc is a segment.
pub fn arc_is_effective_line(arc: &ShapeArc) -> bool {
    ArcShape::new(arc, arc.width).is_effective_line()
}

/// `SHAPE_ARC::GetCentralAngle`, a signed angle.
pub fn arc_central_angle(arc: &ShapeArc) -> EdaAngle {
    EdaAngle(ArcShape::new(arc, arc.width).central_angle())
}

/// `SHAPE_ARC::GetStartAngle`, in `[0, 360)`.
pub fn arc_start_angle(arc: &ShapeArc) -> EdaAngle {
    ArcShape::new(arc, arc.width).start_angle()
}

/// `SHAPE_ARC::GetEndAngle`, in `[0, 360)`.
pub fn arc_end_angle(arc: &ShapeArc) -> EdaAngle {
    ArcShape::new(arc, arc.width).end_angle()
}

/// `SHAPE_ARC( center, start, angle, width )`: the middle and end come from turning the start
/// about the centre by half the angle and the whole angle, rounded.
pub fn arc_from_center(center: Vector2I, start: Vector2I, angle: EdaAngle, width: i32) -> ShapeArc {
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

#[cfg(test)]
mod tests {
    use super::*;

    /// An arc too large for an int radius collides as its two chords, allowing for the sagitta
    /// (here about 834,000) and half its width.
    #[test]
    fn a_huge_arc_collides_as_its_chords() {
        let arc = ShapeArc {
            start: Vector2I::new(-100_000_000, -3_337_045),
            mid: Vector2I::new(0, 0),
            end: Vector2I::new(100_000_000, -3_337_045),
            width: 0,
        };
        let shape = ArcShape::new(&arc, 0);
        assert!(shape.radius >= f64::from(i32::MAX) / 2.0);
        let near = Seg::new(Vector2I::new(0, 800_000), Vector2I::new(0, 2_000_000));
        let far = Seg::new(Vector2I::new(0, 900_000), Vector2I::new(0, 2_000_000));
        assert!(shape.collide_seg(&near, 0));
        assert!(!shape.collide_seg(&far, 0));
        assert!(shape.collide_seg(&far, 70_000));
        assert!(ArcShape::new(&arc, 140_000).collide_seg(&far, 0));
    }
}
