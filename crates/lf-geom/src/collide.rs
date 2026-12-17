// Ported from KiCad: libs/kimath/src/geometry/shape_collisions.cpp (collideShapes, collideSingleShapes and the Collide overloads for rect, circle, segment, arc and line chain), libs/kimath/include/geometry/shape_segment.h, shape_circle.h, shape_rect.h (Collide), libs/kimath/src/geometry/shape_rect.cpp (SHAPE_RECT::Collide( SEG )), libs/kimath/src/geometry/shape_line_chain.cpp (Collide( VECTOR2I ), Collide( SEG )), libs/kimath/src/geometry/shape_arc.cpp (SHAPE_ARC::Collide, NearestPoints, update_values, GetCentralAngle, sliceContainsPoint, IsEffectiveLine, CollisionUsesFullCircle, BBox), libs/kimath/src/geometry/shape_nearest_points.cpp (arc and rect), libs/kimath/src/geometry/circle.cpp (NearestPoint, FurthestPoint, Intersect( CIRCLE )) @ 2608f6001b
// Deliberate differences: only the clearance-0 path, with no actual distance, location or push-out vector, and none of the index shortcuts for large chains, which do not change the answer. Touching is not colliding for a pair that compares with `<` (two circles, a circle or segment against a segment, a stroked segment), as in KiCad; an arc compares with `<=`, and a rectangle or a point on a rectangle's edge counts. Segment against segment adds `(width + 1) / 2` for the first and `width / 2` for the second, as KiCad does, so two segments of odd width can answer differently in the two orders. A circle is measured against an arc, a circle against a circle and a rectangle against an arc on its outline, as in KiCad, so a circle that holds a whole arc does not collide with it. A shape inside a compound is never a compound (KiCad does not support that and returns false). A rectangle is normalised first, so a negative size is read as the box it spans. A `Chain` with a width is a compound of stroked segments and arcs, with no interior, where KiCad's `SHAPE_LINE_CHAIN` ignores its width in a collision; a `Chain` with no width, and a `Simple`, take the line-chain paths, and a `Simple` has no arcs. Products that can pass 64 bits are worked in 128. A pair of shapes whose boxes are farther apart than a few nanometres is rejected without testing it. The circle helpers `NearestPoint`, `FurthestPoint` and `Intersect( CIRCLE )` live here, private.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Whether two shapes share a point: `SHAPE::Collide` with no clearance.

use crate::angle::EdaAngle;
use crate::arc::{angle_of_vector, calc_arc_center, resize};
use crate::box2::Box2I;
use crate::circle::Circle;
use crate::poly::{ShapeArc, ShapeLineChain};
use crate::seg::Seg;
use crate::units::{ki_round, rounded_hypot};
use crate::vector::Vector2I;

/// A shape that can be tested against another.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Circle(Circle),
    Segment {
        seg: Seg,
        width: i32,
    },
    Rect(Box2I),
    /// A closed outline, filled.
    Simple(ShapeLineChain),
    Arc {
        arc: ShapeArc,
        width: i32,
    },
    /// An open or closed outline stroked with `width`.
    Chain {
        chain: ShapeLineChain,
        width: i32,
    },
    Compound(Vec<Shape>),
}

/// How far apart two boxes may be before a pair is rejected without being tested.
const BOX_MARGIN: i32 = 8;

impl Shape {
    /// `SHAPE::Collide( const SHAPE* )` with no clearance: whether the two share a point.
    pub fn collides(&self, other: &Shape) -> bool {
        match (self, other) {
            (Shape::Compound(a), Shape::Compound(b)) => {
                a.iter().any(|x| b.iter().any(|y| collide_single(x, y)))
            }
            (Shape::Compound(a), _) => a.iter().any(|x| collide_single(x, other)),
            (_, Shape::Compound(b)) => b.iter().any(|y| collide_single(self, y)),
            _ => collide_single(self, other),
        }
    }

    /// `SHAPE::Collide( const VECTOR2I& )` with no clearance: whether `p` lies on the shape.
    pub fn collides_point(&self, p: Vector2I) -> bool {
        match self {
            Shape::Circle(c) => circle_collides_seg(c, &Seg::new(p, p), 0),
            Shape::Segment { seg, width } => segment_collides_point(seg, *width, 0, p),
            Shape::Rect(r) => normalized(r).contains(p),
            Shape::Simple(chain) => poly_collides_seg(
                &Poly {
                    chain,
                    is_chain: false,
                },
                &Seg::new(p, p),
                0,
            ),
            Shape::Arc { arc, width } => ArcShape::new(arc, *width).collide_point(p, 0),
            Shape::Chain { chain, width } if *width > 0 => {
                stroke(chain, *width).iter().any(|s| s.collides_point(p))
            }
            Shape::Chain { chain, .. } => chain_collides_point(chain, p),
            Shape::Compound(shapes) => shapes.iter().any(|s| s.collides_point(p)),
        }
    }

    /// `SHAPE::BBox( 0 )`: the box the shape lies in, or `None` for a shape with no points.
    /// A box wider than the `int` range saturates its size.
    pub fn bbox(&self) -> Option<Box2I> {
        self.edges().map(|e| box_from(e.0, e.1, e.2, e.3))
    }

    /// The left, top, right and bottom of `bbox`, without the `int` limit.
    fn edges(&self) -> Option<Edges> {
        match self {
            Shape::Circle(c) => {
                let r = i64::from(c.radius);
                let (x, y) = (i64::from(c.center.x), i64::from(c.center.y));
                Some((x - r, y - r, x + r, y + r))
            }
            Shape::Segment { seg, width } => {
                let h = i64::from(width.saturating_add(1) / 2);
                Some((
                    i64::from(seg.a.x.min(seg.b.x)) - h,
                    i64::from(seg.a.y.min(seg.b.y)) - h,
                    i64::from(seg.a.x.max(seg.b.x)) + h,
                    i64::from(seg.a.y.max(seg.b.y)) + h,
                ))
            }
            Shape::Rect(r) => Some(box_edges(r)),
            Shape::Simple(chain) => points_edges(chain.points.iter().copied()),
            Shape::Arc { arc, width } => Some(box_edges(&ArcShape::new(arc, *width).bbox(0))),
            Shape::Chain { chain, width } => {
                let mut e = points_edges(chain.points.iter().copied());
                for arc in &chain.arcs {
                    e = union(e, Some(box_edges(&ArcShape::new(arc, arc.width).bbox(0))));
                }
                let i = if *width > 0 {
                    i64::from(width.saturating_add(1) / 2 + 1)
                } else {
                    0
                };
                e.map(|e| (e.0 - i, e.1 - i, e.2 + i, e.3 + i))
            }
            Shape::Compound(shapes) => shapes.iter().fold(None, |e, s| union(e, s.edges())),
        }
    }
}

type Edges = (i64, i64, i64, i64);

// ---------------------------------------------------------------------------------------
// Boxes and small helpers

fn box_from(x0: i64, y0: i64, x1: i64, y1: i64) -> Box2I {
    let c = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    Box2I::new(
        Vector2I::new(c(x0), c(y0)),
        Vector2I::new(c(x1 - x0), c(y1 - y0)),
    )
}

fn box_edges(b: &Box2I) -> Edges {
    let b = normalized(b);
    (
        i64::from(b.origin.x),
        i64::from(b.origin.y),
        i64::from(b.right()),
        i64::from(b.bottom()),
    )
}

fn union(a: Option<Edges>, b: Option<Edges>) -> Option<Edges> {
    match (a, b) {
        (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))),
        (a, None) => a,
        (None, b) => b,
    }
}

fn points_edges(points: impl Iterator<Item = Vector2I>) -> Option<Edges> {
    points.fold(None, |e, p| {
        let (x, y) = (i64::from(p.x), i64::from(p.y));
        Some(match e {
            None => (x, y, x, y),
            Some(e) => (e.0.min(x), e.1.min(y), e.2.max(x), e.3.max(y)),
        })
    })
}

fn normalized(b: &Box2I) -> Box2I {
    let mut b = *b;
    b.normalize();
    b
}

/// `SEG::Square( int )`.
fn int_sq(a: i32) -> i64 {
    i64::from(a) * i64::from(a)
}

/// `SquaredDistance( VECTOR2I )`, held at the top of the 64-bit range.
fn pt_dist_sq(a: Vector2I, b: Vector2I) -> i64 {
    let dx = i128::from(a.x) - i128::from(b.x);
    let dy = i128::from(a.y) - i128::from(b.y);
    (dx * dx + dy * dy).min(i128::from(i64::MAX)) as i64
}

fn diff_i64(a: Vector2I, b: Vector2I) -> (i64, i64) {
    (
        i64::from(a.x) - i64::from(b.x),
        i64::from(a.y) - i64::from(b.y),
    )
}

fn narrow(v: i64) -> i32 {
    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

fn vec_angle(d: (i64, i64)) -> EdaAngle {
    angle_of_vector(d.0 as f64, d.1 as f64)
}

/// `isqrt` for a non-negative value.
fn isqrt(v: i64) -> i64 {
    if v <= 0 {
        return 0;
    }
    let mut r = (v as f64).sqrt() as i64;
    while r > 0 && r.saturating_mul(r) > v {
        r -= 1;
    }
    while (r + 1).saturating_mul(r + 1) <= v {
        r += 1;
    }
    r
}

// ---------------------------------------------------------------------------------------
// Circles

/// `CIRCLE::NearestPoint( VECTOR2I )`.
fn circle_nearest_point(c: &Circle, p: Vector2I) -> Vector2I {
    let mut v = p - c.center;
    if v.x == 0 && v.y == 0 {
        v.x = 1;
    }
    v.resize(c.radius) + c.center
}

/// `CIRCLE::FurthestPoint( VECTOR2I )`.
fn circle_furthest_point(c: &Circle, p: Vector2I) -> Vector2I {
    let mut v = c.center - p;
    if v.x == 0 && v.y == 0 {
        v.x = 1;
    }
    v.resize(c.radius) + c.center
}

/// `CIRCLE::Intersect( const CIRCLE& )`.
fn circle_intersect_circle(a: &Circle, b: &Circle) -> Vec<Vector2I> {
    let v = diff_i64(b.center, a.center);
    let d = rounded_hypot(v.0, v.1).min(i64::MAX as u64) as i64;
    let (r1, r2) = (i64::from(a.radius), i64::from(b.radius));
    if d > r1 + r2 || d < (r1 - r2).abs() || d == 0 {
        return Vec::new();
    }
    let x = (d * d + r1 * r1 - r2 * r2) / (2 * d);
    let r1_sq_minus_x_sq = r1 * r1 - x * x;
    if r1_sq_minus_x_sq < 0 {
        return Vec::new();
    }
    let y = i64::from(ki_round((r1_sq_minus_x_sq as f64).sqrt()));
    let rot = vec_angle(v);
    let mut out = Vec::new();
    let s1 = Vector2I::new(narrow(x), narrow(y)).rotate(-rot) + a.center;
    out.push(s1);
    if y != 0 {
        out.push(Vector2I::new(narrow(x), narrow(-y)).rotate(-rot) + a.center);
    }
    out
}

/// `SHAPE_CIRCLE::Collide( SEG, aClearance )`.
fn circle_collides_seg(c: &Circle, seg: &Seg, clearance: i32) -> bool {
    let min_dist = clearance.wrapping_add(c.radius);
    let pn = seg.nearest_point(c.center);
    let dist_sq = pt_dist_sq(pn, c.center);
    dist_sq == 0 || dist_sq < int_sq(min_dist)
}

/// `Collide( SHAPE_CIRCLE, SHAPE_CIRCLE )`.
fn circle_circle(a: &Circle, b: &Circle) -> bool {
    let min_dist = i64::from(a.radius) + i64::from(b.radius);
    let dist_sq = pt_dist_sq(a.center, b.center);
    dist_sq == 0 || dist_sq < min_dist * min_dist
}

// ---------------------------------------------------------------------------------------
// Rectangles

fn rect_sides(b: &Box2I) -> [Seg; 4] {
    let (x0, y0, x1, y1) = box_edges(b);
    let v = |x: i64, y: i64| Vector2I::new(narrow(x), narrow(y));
    let corners = [v(x0, y0), v(x0, y1), v(x1, y1), v(x1, y0), v(x0, y0)];
    [
        Seg::new(corners[0], corners[1]),
        Seg::new(corners[1], corners[2]),
        Seg::new(corners[2], corners[3]),
        Seg::new(corners[3], corners[4]),
    ]
}

/// `Collide( SHAPE_RECT, SHAPE_CIRCLE )`.
fn rect_circle(r: &Box2I, c: &Circle) -> bool {
    let (x0, y0, x1, y1) = box_edges(r);
    let (cx, cy) = (i64::from(c.center.x), i64::from(c.center.y));
    if cx >= x0 && cx <= x1 && cy >= y0 && cy <= y1 {
        return true;
    }
    let min_dist_sq = int_sq(c.radius);
    let mut nearest = i64::MAX;
    for side in rect_sides(r) {
        let d = pt_dist_sq(side.nearest_point(c.center), c.center);
        if d < nearest {
            nearest = d;
            if nearest == 0 || nearest < min_dist_sq {
                break;
            }
        }
    }
    nearest == 0 || nearest < min_dist_sq
}

/// `SHAPE_RECT::Collide( SEG, aClearance )`.
fn rect_collides_seg(r: &Box2I, seg: &Seg, clearance: i32) -> bool {
    let r = normalized(r);
    if r.contains(seg.a) || r.contains(seg.b) {
        return true;
    }
    let closest = rect_sides(&r)
        .iter()
        .map(|side| side.squared_distance_to(seg))
        .min()
        .unwrap_or(i64::MAX);
    closest == 0 || closest < int_sq(clearance)
}

/// `Collide( SHAPE_RECT, SHAPE_LINE_CHAIN_BASE )`.
fn rect_poly(r: &Box2I, poly: &Poly) -> bool {
    if poly.chain.point_inside(normalized(r).center()) {
        return true;
    }
    poly.segments().any(|s| rect_collides_seg(r, &s, 0))
}

// ---------------------------------------------------------------------------------------
// Segments

/// `SHAPE_SEGMENT::Collide( VECTOR2I, aClearance )`.
fn segment_collides_point(seg: &Seg, width: i32, clearance: i32, p: Vector2I) -> bool {
    let min_dist = (width.wrapping_add(1) / 2).wrapping_add(clearance);
    let dist_sq = seg.squared_distance(p);
    dist_sq == 0 || dist_sq < int_sq(min_dist)
}

/// `SHAPE_SEGMENT::Collide( SEG, aClearance )`.
fn segment_collides_seg(seg: &Seg, width: i32, other: &Seg, clearance: i32) -> bool {
    if other.a == other.b {
        return segment_collides_point(seg, width, clearance, other.a);
    }
    let min_dist = (width.wrapping_add(1) / 2).wrapping_add(clearance);
    let dist_sq = seg.squared_distance_to(other);
    dist_sq == 0 || dist_sq < int_sq(min_dist)
}

/// `Collide( SHAPE_SEGMENT, SHAPE_SEGMENT )`.
fn segment_segment(a: &Seg, wa: i32, b: &Seg, wb: i32) -> bool {
    segment_collides_seg(a, wa, b, wb / 2)
}

// ---------------------------------------------------------------------------------------
// Line chains

/// A chain as `SHAPE_LINE_CHAIN` (with its arcs) or as `SHAPE_SIMPLE` (points only).
#[derive(Clone, Copy)]
struct Poly<'a> {
    chain: &'a ShapeLineChain,
    is_chain: bool,
}

impl<'a> Poly<'a> {
    fn is_arc_segment(&self, i: usize) -> bool {
        self.is_chain && self.chain.is_arc_segment(i)
    }

    fn arcs(&self) -> &'a [ShapeArc] {
        if self.is_chain { &self.chain.arcs } else { &[] }
    }

    /// Every segment, arc segments included.
    fn segments(&self) -> impl Iterator<Item = Seg> + 'a {
        let chain = self.chain;
        (0..chain.segment_count()).map(move |i| chain.segment(i))
    }

    /// The segments that are not part of an arc.
    fn straight_segments(&self) -> impl Iterator<Item = Seg> + 'a {
        let poly = *self;
        (0..poly.chain.segment_count())
            .filter(move |i| !poly.is_arc_segment(*i))
            .map(move |i| poly.chain.segment(i))
    }
}

/// `Collide( SHAPE_CIRCLE, SHAPE_LINE_CHAIN_BASE )`.
fn circle_poly(c: &Circle, poly: &Poly) -> bool {
    poly.chain.point_inside(c.center) || poly.segments().any(|s| circle_collides_seg(c, &s, 0))
}

/// `Collide( SHAPE_LINE_CHAIN_BASE, SHAPE_LINE_CHAIN_BASE )`.
fn poly_poly(a: &Poly, b: &Poly) -> bool {
    if a.chain
        .points
        .first()
        .is_some_and(|p| b.chain.point_inside(*p))
        || b.chain
            .points
            .first()
            .is_some_and(|p| a.chain.point_inside(*p))
    {
        return true;
    }
    for sa in a.straight_segments() {
        if b.straight_segments().any(|sb| sa.collide(&sb, 0)) {
            return true;
        }
    }
    // The arcs of a `SHAPE_LINE_CHAIN` are measured against the other chain as arcs.
    for (poly, other) in [(a, b), (b, a)] {
        if poly
            .arcs()
            .iter()
            .any(|arc| arc_poly(&ArcShape::new(arc, arc.width), other))
        {
            return true;
        }
    }
    false
}

/// `SHAPE_LINE_CHAIN::Collide( SEG, aClearance )`, which is also what `SHAPE_SIMPLE` calls.
fn poly_collides_seg(poly: &Poly, seg: &Seg, clearance: i32) -> bool {
    if poly.chain.point_inside(seg.a) {
        return true;
    }
    let clearance_sq = int_sq(clearance);
    for s in poly.straight_segments() {
        let d = s.squared_distance_to(seg);
        if d == 0 || d < clearance_sq {
            return true;
        }
    }
    poly.arcs()
        .iter()
        .any(|arc| ArcShape::new(arc, arc.width).collide_seg(seg, clearance))
}

/// `Collide( SHAPE_LINE_CHAIN_BASE, SHAPE_SEGMENT )`.
fn poly_segment(poly: &Poly, seg: &Seg, width: i32) -> bool {
    poly_collides_seg(poly, seg, width / 2)
}

/// `SHAPE_LINE_CHAIN::Collide( VECTOR2I )`.
fn chain_collides_point(chain: &ShapeLineChain, p: Vector2I) -> bool {
    if chain.point_inside(p) {
        return true;
    }
    let poly = Poly {
        chain,
        is_chain: true,
    };
    if poly
        .straight_segments()
        .any(|s| pt_dist_sq(s.nearest_point(p), p) == 0)
    {
        return true;
    }
    chain
        .arcs
        .iter()
        .any(|arc| ArcShape::new(arc, arc.width).collide_point(p, 0))
}

/// A stroked chain: its segments and arcs, each with the chain's width.
fn stroke(chain: &ShapeLineChain, width: i32) -> Vec<Shape> {
    let poly = Poly {
        chain,
        is_chain: true,
    };
    let mut out: Vec<Shape> = poly
        .straight_segments()
        .map(|seg| Shape::Segment { seg, width })
        .collect();
    out.extend(chain.arcs.iter().map(|arc| Shape::Arc { arc: *arc, width }));
    out
}

// ---------------------------------------------------------------------------------------
// Arcs

/// A `SHAPE_ARC` with the values `update_values` works out.
#[derive(Clone, Copy)]
struct ArcShape {
    start: Vector2I,
    mid: Vector2I,
    end: Vector2I,
    width: i32,
    center: Vector2I,
    radius: f64,
}

impl ArcShape {
    fn new(arc: &ShapeArc, width: i32) -> ArcShape {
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
    fn is_effective_line(&self) -> bool {
        let v1 = Seg::new(self.start, self.mid);
        let v2 = Seg::new(self.mid, self.end);
        let d1 = diff_i64(self.mid, self.start);
        let d2 = diff_i64(self.end, self.mid);
        let dot = i128::from(d1.0) * i128::from(d2.0) + i128::from(d1.1) * i128::from(d2.1);
        v1.approx_collinear(&v2, 1) && dot > 0
    }

    /// `IsCCW`.
    fn is_ccw(&self) -> bool {
        let v1 = diff_i64(self.end, self.mid);
        let v2 = diff_i64(self.start, self.mid);
        i128::from(v1.0) * i128::from(v2.1) - i128::from(v1.1) * i128::from(v2.0) > 0
    }

    /// `GetCentralAngle`, in degrees.
    fn central_angle(&self) -> f64 {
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

    fn start_angle(&self) -> EdaAngle {
        vec_angle(diff_i64(self.start, self.center)).normalized()
    }

    fn end_angle(&self) -> EdaAngle {
        vec_angle(diff_i64(self.end, self.center)).normalized()
    }

    /// `sliceContainsPoint`.
    fn slice_contains_point(&self, p: Vector2I) -> bool {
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
    fn raw_bbox(&self) -> Box2I {
        let mut points = vec![self.start, self.mid, self.end];
        let mut start_angle = self.start_angle().0;
        let mut end_angle = start_angle + self.central_angle();
        if start_angle > end_angle {
            std::mem::swap(&mut start_angle, &mut end_angle);
        }
        let quad_start = (start_angle / 90.0).ceil() as i32;
        let quad_end = (end_angle / 90.0).floor() as i32;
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
        let e = points_edges(points.into_iter()).unwrap_or_default();
        box_from(e.0, e.1, e.2, e.3)
    }

    /// `BBox( aClearance )`.
    fn bbox(&self, clearance: i32) -> Box2I {
        let mut b = self.raw_bbox();
        if self.width != 0 {
            let i = ki_round(f64::from(self.width) / 2.0).saturating_add(1);
            b.inflate(i, i);
        }
        if clearance != 0 {
            b.inflate(clearance, clearance);
        }
        b
    }

    /// `CollisionUsesFullCircle`.
    fn collision_uses_full_circle(&self, clearance: i32) -> bool {
        self.width == 0
            && self.central_angle() > 180.0
            && pt_dist_sq(self.start, self.end) < int_sq(clearance)
    }

    /// `Collide( VECTOR2I, aClearance )`.
    fn collide_point(&self, p: Vector2I, clearance: i32) -> bool {
        let min_dist = clearance.wrapping_add(self.width / 2);
        if !self.bbox(min_dist).contains(p) {
            return false;
        }
        let to_start = diff_i64(self.center, self.start);
        let radius = ((to_start.0 as f64).powi(2) + (to_start.1 as f64).powi(2)).sqrt();

        if radius >= f64::from(i32::MAX) / 2.0 {
            let dist1 = isqrt(Seg::new(self.start, self.mid).squared_distance(p));
            let dist2 = isqrt(Seg::new(self.mid, self.end).squared_distance(p));
            return dist1.min(dist2) <= i64::from(min_dist);
        }

        let full = Circle::new(self.center, radius as i32);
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
    fn collide_seg(&self, seg: &Seg, clearance: i32) -> bool {
        let to_start = diff_i64(self.center, self.start);
        let radius = ((to_start.0 as f64).powi(2) + (to_start.1 as f64).powi(2)).sqrt();

        if radius >= f64::from(i32::MAX) / 2.0 {
            let arc_seg1 = Seg::new(self.start, self.mid);
            let arc_seg2 = Seg::new(self.mid, self.end);
            let candidates = [
                seg.nearest_point(self.start),
                seg.nearest_point(self.mid),
                seg.nearest_point(self.end),
                arc_seg1.nearest_point(seg.a),
                arc_seg1.nearest_point(seg.b),
                arc_seg2.nearest_point(seg.a),
                arc_seg2.nearest_point(seg.b),
                seg.a,
                seg.b,
            ];
            return candidates.iter().any(|c| self.collide_point(*c, clearance));
        }

        let circle = Circle::new(self.center, radius as i32);
        if self.collision_uses_full_circle(clearance) {
            let a_dist_sq = pt_dist_sq(seg.a, self.center);
            let b_dist_sq = pt_dist_sq(seg.b, self.center);
            let radius_sq = int_sq((radius - f64::from(clearance)) as i32);
            if a_dist_sq < radius_sq && b_dist_sq < radius_sq {
                return false;
            }
            return circle_collides_seg(&circle, seg, clearance);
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
    fn nearest_points_circle(&self, circle: &Circle) -> i64 {
        let own = Circle::new(self.center, self.radius as i32);
        if self.center == circle.center && self.radius == f64::from(circle.radius) {
            return 0;
        }
        if circle_intersect_circle(&own, circle)
            .iter()
            .any(|p| self.slice_contains_point(*p))
        {
            return 0;
        }
        let mut dist_sq = i64::MAX;
        let (mut pa, mut pb) = (Vector2I::default(), Vector2I::default());
        for pt in [
            self.start,
            self.end,
            circle_nearest_point(&own, circle.center),
        ] {
            if self.slice_contains_point(pt) {
                let nearest = circle_nearest_point(circle, pt);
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
    fn nearest_points_seg(&self, seg: &Seg) -> (Vector2I, Vector2I, i64) {
        let circle = Circle::new(self.center, self.radius as i32);
        for pt in circle.intersect(seg) {
            if self.slice_contains_point(pt) {
                return (pt, pt, 0);
            }
        }
        let mut dist_sq = i64::MAX;
        let (mut pa, mut pb) = (Vector2I::default(), Vector2I::default());
        for pt in [seg.a, seg.b] {
            if self.slice_contains_point(pt) {
                let on_arc = circle_nearest_point(&circle, pt);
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
            let on_arc = circle_nearest_point(&circle, on_seg);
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
    /// distance between the points of the nearest side and of the arc.
    fn nearest_points_rect(&self, rect: &Box2I) -> i64 {
        let mut best: Option<(Vector2I, Vector2I, i64)> = None;
        for side in rect_sides(rect) {
            let (arc_pt, side_pt, d) = self.nearest_points_seg(&side);
            if best.is_none_or(|(_, _, b)| d < b) {
                best = Some((side_pt, arc_pt, d));
            }
        }
        best.map_or(i64::MAX, |(pa, pb, _)| pt_dist_sq(pa, pb))
    }

    /// `NearestPoints( SHAPE_ARC )`: the squared distance.
    fn nearest_points_arc(&self, other: &ArcShape) -> i64 {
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
                let circle = Circle::new(center2, other.radius as i32);
                pa = pt;
                pb = circle_nearest_point(&circle, pt);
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
                let circle = Circle::new(center1, self.radius as i32);
                pa = circle_nearest_point(&circle, pt);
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

        let circle1 = Circle::new(center1, self.radius as i32);
        let circle2 = Circle::new(center2, other.radius as i32);
        for pt in circle_intersect_circle(&circle1, &circle2) {
            if self.slice_contains_point(pt) && other.slice_contains_point(pt) {
                return 0;
            }
        }

        let (r1, r2) = (self.radius, other.radius);
        let contained = (center_dist_sq as f64) < (r1 - r2) * (r1 - r2);
        let (pt1, pt2) = if contained && r1 > r2 {
            (
                circle_nearest_point(&circle1, center2),
                circle_furthest_point(&circle2, center1),
            )
        } else if contained {
            (
                circle_furthest_point(&circle1, center2),
                circle_nearest_point(&circle2, center1),
            )
        } else {
            (
                circle_nearest_point(&circle1, center2),
                circle_nearest_point(&circle2, center1),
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

/// `Collide( SHAPE_ARC, SHAPE_CIRCLE )`.
fn arc_circle(arc: &ArcShape, c: &Circle) -> bool {
    if arc.is_effective_line() {
        return circle_collides_seg(c, &Seg::new(arc.start, arc.end), arc.width / 2);
    }
    arc.nearest_points_circle(c) == 0
}

/// `Collide( SHAPE_ARC, SHAPE_RECT )`.
fn arc_rect(arc: &ArcShape, r: &Box2I) -> bool {
    if arc.is_effective_line() {
        return rect_collides_seg(r, &Seg::new(arc.start, arc.end), arc.width / 2);
    }
    if normalized(r).contains(arc.start) {
        return true;
    }
    arc.nearest_points_rect(r) == 0
}

/// `Collide( SHAPE_ARC, SHAPE_SEGMENT )`.
fn arc_segment(arc: &ArcShape, seg: &Seg, width: i32) -> bool {
    if arc.is_effective_line() {
        return segment_segment(&Seg::new(arc.start, arc.end), arc.width, seg, width);
    }
    arc.collide_seg(seg, width / 2)
}

/// `Collide( SHAPE_ARC, SHAPE_ARC )`.
fn arc_arc(a: &ArcShape, b: &ArcShape) -> bool {
    if a.is_effective_line() {
        return arc_segment(b, &Seg::new(a.start, a.end), a.width);
    }
    if b.is_effective_line() {
        return arc_segment(a, &Seg::new(b.start, b.end), b.width);
    }
    a.nearest_points_arc(b) == 0
}

/// `Collide( SHAPE_ARC, SHAPE_LINE_CHAIN )` for a chain, `Collide( SHAPE_ARC,
/// SHAPE_LINE_CHAIN_BASE )` for a simple outline.
fn arc_poly(arc: &ArcShape, poly: &Poly) -> bool {
    if poly.is_chain {
        arc_chain(arc, poly)
    } else {
        arc_simple(arc, poly)
    }
}

fn arc_chain(arc: &ArcShape, poly: &Poly) -> bool {
    if poly.chain.point_inside(arc.start) {
        return true;
    }
    if poly.straight_segments().any(|s| arc.collide_seg(&s, 0)) {
        return true;
    }
    poly.arcs()
        .iter()
        .any(|other| arc_arc(arc, &ArcShape::new(other, other.width)))
}

fn arc_simple(arc: &ArcShape, poly: &Poly) -> bool {
    if arc.is_effective_line() {
        return poly_segment(poly, &Seg::new(arc.start, arc.end), arc.width);
    }
    if poly.chain.point_inside(arc.start) {
        return true;
    }
    let bbox = arc.bbox(0);
    let (left, top) = (bbox.origin.x, bbox.origin.y);
    let (right, bottom) = (bbox.right(), bbox.bottom());
    let near_full_circle = arc.collision_uses_full_circle(0);
    poly.segments().any(|s| {
        let outside = s.a.x.max(s.b.x) < left
            || s.a.x.min(s.b.x) > right
            || s.a.y.max(s.b.y) < top
            || s.a.y.min(s.b.y) > bottom;
        (near_full_circle || !outside) && arc.collide_seg(&s, 0)
    })
}

// ---------------------------------------------------------------------------------------
// Dispatch

/// `collideSingleShapes`, for two shapes that are not compounds.
fn collide_single(a: &Shape, b: &Shape) -> bool {
    if let Shape::Chain { chain, width } = a
        && *width > 0
    {
        return stroke(chain, *width).iter().any(|s| collide_single(s, b));
    }
    if let Shape::Chain { chain, width } = b
        && *width > 0
    {
        return stroke(chain, *width).iter().any(|s| collide_single(a, s));
    }
    if let (Some(x), Some(y)) = (a.edges(), b.edges()) {
        let m = i64::from(BOX_MARGIN);
        if x.0 - m > y.2 || y.0 - m > x.2 || x.1 - m > y.3 || y.1 - m > x.3 {
            return false;
        }
    }

    use Shape::*;
    let simple = |chain| Poly {
        chain,
        is_chain: false,
    };
    let chained = |chain| Poly {
        chain,
        is_chain: true,
    };
    match (a, b) {
        (Compound(_), _) | (_, Compound(_)) => false,
        (Rect(x), Rect(y)) => normalized(x).intersects(&normalized(y)),
        (Rect(r), Circle(c)) | (Circle(c), Rect(r)) => rect_circle(r, c),
        (Rect(r), Simple(ch)) | (Simple(ch), Rect(r)) => rect_poly(r, &simple(ch)),
        (Rect(r), Chain { chain, .. }) | (Chain { chain, .. }, Rect(r)) => {
            rect_poly(r, &chained(chain))
        }
        (Rect(r), Segment { seg, width }) | (Segment { seg, width }, Rect(r)) => {
            rect_collides_seg(r, seg, width / 2)
        }
        (Rect(r), Arc { arc, width }) | (Arc { arc, width }, Rect(r)) => {
            arc_rect(&ArcShape::new(arc, *width), r)
        }
        (Circle(x), Circle(y)) => circle_circle(x, y),
        (Circle(c), Simple(ch)) | (Simple(ch), Circle(c)) => circle_poly(c, &simple(ch)),
        (Circle(c), Chain { chain, .. }) | (Chain { chain, .. }, Circle(c)) => {
            circle_poly(c, &chained(chain))
        }
        (Circle(c), Segment { seg, width }) | (Segment { seg, width }, Circle(c)) => {
            circle_collides_seg(c, seg, width / 2)
        }
        (Circle(c), Arc { arc, width }) | (Arc { arc, width }, Circle(c)) => {
            arc_circle(&ArcShape::new(arc, *width), c)
        }
        (Simple(x), Simple(y)) => poly_poly(&simple(x), &simple(y)),
        (Chain { chain: x, .. }, Chain { chain: y, .. }) => poly_poly(&chained(x), &chained(y)),
        (Simple(x), Chain { chain: y, .. }) | (Chain { chain: y, .. }, Simple(x)) => {
            poly_poly(&chained(y), &simple(x))
        }
        (Simple(ch), Segment { seg, width }) | (Segment { seg, width }, Simple(ch)) => {
            poly_segment(&simple(ch), seg, *width)
        }
        (Chain { chain, .. }, Segment { seg, width })
        | (Segment { seg, width }, Chain { chain, .. }) => {
            poly_segment(&chained(chain), seg, *width)
        }
        (Simple(ch), Arc { arc, width }) | (Arc { arc, width }, Simple(ch)) => {
            arc_poly(&ArcShape::new(arc, *width), &simple(ch))
        }
        (Chain { chain, .. }, Arc { arc, width }) | (Arc { arc, width }, Chain { chain, .. }) => {
            arc_poly(&ArcShape::new(arc, *width), &chained(chain))
        }
        (Segment { seg: s1, width: w1 }, Segment { seg: s2, width: w2 }) => {
            segment_segment(s1, *w1, s2, *w2)
        }
        (Segment { seg, width: ws }, Arc { arc, width })
        | (Arc { arc, width }, Segment { seg, width: ws }) => {
            arc_segment(&ArcShape::new(arc, *width), seg, *ws)
        }
        (Arc { arc: x, width: wx }, Arc { arc: y, width: wy }) => {
            arc_arc(&ArcShape::new(x, *wx), &ArcShape::new(y, *wy))
        }
    }
}
