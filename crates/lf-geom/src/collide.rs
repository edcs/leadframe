// Ported from KiCad: libs/kimath/src/geometry/shape_collisions.cpp (collideShapes, collideSingleShapes and the Collide overloads for rect, circle, segment, arc and line chain), libs/kimath/include/geometry/shape_segment.h, shape_rect.h (Collide), libs/kimath/src/geometry/shape_rect.cpp (SHAPE_RECT::Collide( SEG )), libs/kimath/include/geometry/shape_simple.h (SHAPE_SIMPLE), libs/kimath/src/geometry/shape_line_chain.cpp (Collide( VECTOR2I ), Collide( SEG ), Append( SHAPE_ARC )) @ 2608f6001b
// Deliberate differences: only the clearance-0 path, with no actual distance, location or push-out vector, and none of the index shortcuts for large chains, which do not change the answer. Touching is not colliding for a pair that compares with `<` (two circles, a circle or segment against a segment, a stroked segment), as in KiCad; an arc compares with `<=`, and a rectangle or a point on a rectangle's edge counts. Segment against segment adds `(width + 1) / 2` for the first and `width / 2` for the second, as KiCad does, so two segments of odd width can answer differently in the two orders. A circle is measured against an arc, a circle against a circle and a rectangle against an arc on its outline, as in KiCad, so a circle that holds a whole arc does not collide with it. A shape inside a compound is never a compound (KiCad does not support that and returns false). A rectangle is normalised first, so a negative size is read as the box it spans. A `Chain` with a width is a compound of stroked segments and arcs, with no interior, where KiCad's `SHAPE_LINE_CHAIN` ignores its width in a collision; a `Chain` with no width takes the line-chain paths, and a `Simple` takes the base-chain paths, apart from `Collide( SEG )`, which counts its arcs as KiCad's does. An outline is made by `Shape::simple` or `Shape::chain`, which cut each arc into the polyline `Append( SHAPE_ARC )` makes and keep the arc, so the work is done once; a `Simple` is closed. Products that can pass 64 bits are worked in 128. No box test rejects a pair: a caller filters by box, as KiCad's do.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Whether two shapes share a point: `SHAPE::Collide` with no clearance.

use crate::box2::Box2I;
use crate::circle::Circle;
use crate::poly::{ShapeArc, ShapeLineChain};
use crate::seg::{Seg, int_sq, narrow};
use crate::shape_arc::{ArcShape, Edges};
use crate::vector::{Vector2I, pt_dist_sq};

/// `SHAPE_ARC::DefaultAccuracyForPCB() / 5`: the error an arc in a chain is cut to.
const ARC_POLYGONIZATION_MAX_ERROR: i32 = 1000;

/// An outline as `SHAPE_LINE_CHAIN` holds it: the points, with each arc cut into a fine
/// polyline, and the arcs themselves. Made by [`Shape::simple`] and [`Shape::chain`].
#[derive(Debug, Clone, PartialEq)]
pub struct Outline {
    chain: ShapeLineChain,
    arcs: Vec<ArcShape>,
    /// The segments and arcs of a stroked chain, each with the chain's width.
    strokes: Vec<Shape>,
}

/// A shape that can be tested against another.
#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    Circle(Circle),
    Segment {
        seg: Seg,
        width: i32,
    },
    Rect(Box2I),
    /// A closed outline, filled. Make it with [`Shape::simple`].
    Simple(Outline),
    Arc {
        arc: ShapeArc,
        width: i32,
    },
    /// An open or closed outline stroked with `width`. Make it with [`Shape::chain`].
    Chain {
        chain: Outline,
        width: i32,
    },
    Compound(Vec<Shape>),
}

impl Outline {
    /// The outline's points, each arc cut into its polyline.
    pub fn points(&self) -> &[Vector2I] {
        &self.chain.points
    }

    /// What `SHAPE_LINE_CHAIN::Append( SHAPE_ARC )` makes of each arc of `chain`: a polyline
    /// of its points, with the arc kept beside it.
    fn new(chain: &ShapeLineChain, close: bool) -> Outline {
        let mut out = if chain.arcs.is_empty() {
            chain.clone()
        } else {
            let mut out = ShapeLineChain::new();
            let n = chain.points.len();
            let mut i = 0;
            while i < n {
                let shape = chain.shapes[i];
                if shape == (-1, -1) {
                    append_point(&mut out, chain.points[i]);
                    i += 1;
                    continue;
                }
                // A point shared by two arcs starts the second.
                let k = usize::try_from(if shape.1 != -1 { shape.1 } else { shape.0 }).unwrap_or(0);
                if let Some(arc) = chain.arcs.get(k) {
                    append_arc(&mut out, *arc);
                }
                // The arc's end is the next point but one; a shared one starts the next arc.
                i += 2;
                let shared = chain.shapes.get(i).is_some_and(|s| s.0 != -1 && s.1 != -1);
                if !shared {
                    i += 1;
                }
            }
            out.width = chain.width;
            out.closed = chain.closed;
            out.set_closed(chain.closed);
            out
        };
        if close {
            out.set_closed(true);
        }
        let arcs = out.arcs.iter().map(|a| ArcShape::new(a, a.width)).collect();
        Outline {
            chain: out,
            arcs,
            strokes: Vec::new(),
        }
    }

    fn poly(&self, is_chain: bool) -> Poly<'_> {
        Poly {
            chain: &self.chain,
            arcs: &self.arcs,
            is_chain,
        }
    }
}

/// The points of a chain once each arc is cut into the polyline `Append( SHAPE_ARC )` makes,
/// as a chain of plain points with no arcs attached. A caller that strokes a chain's points, or
/// reads its ends, takes them from here. It is a plain chain, so it cannot be cut again: fill
/// the original chain, not this one.
pub fn polyline_of(chain: &ShapeLineChain) -> ShapeLineChain {
    let cut = Outline::new(chain, false).chain;
    ShapeLineChain {
        shapes: vec![(-1, -1); cut.points.len()],
        points: cut.points,
        arcs: Vec::new(),
        closed: cut.closed,
        width: cut.width,
    }
}

/// `SHAPE_LINE_CHAIN::Append( VECTOR2I )`: a point that repeats the last is dropped.
fn append_point(chain: &mut ShapeLineChain, p: Vector2I) {
    if chain.points.last() != Some(&p) {
        chain.points.push(p);
        chain.shapes.push((-1, -1));
    }
}

/// `SHAPE_LINE_CHAIN::Append( SHAPE_ARC, aMaxError )`.
fn append_arc(chain: &mut ShapeLineChain, arc: ShapeArc) {
    let points = ArcShape::new(&arc, arc.width).convert_to_polyline(ARC_POLYGONIZATION_MAX_ERROR);
    if points.len() <= 2 {
        for p in points {
            append_point(chain, p);
        }
        return;
    }
    let index = chain.arcs.len() as isize;
    chain.arcs.push(ShapeArc { width: 0, ..arc });
    for (j, p) in points.into_iter().enumerate() {
        if j == 0 && chain.points.last() == Some(&p) {
            let last = chain.shapes.last_mut().expect("one shape per point");
            if *last == (-1, -1) {
                last.0 = index;
            } else {
                last.1 = index;
            }
        } else {
            chain.points.push(p);
            chain.shapes.push((index, -1));
        }
    }
}

impl Shape {
    /// A `SHAPE_SIMPLE`: `chain`, closed, with each of its arcs cut into a polyline.
    pub fn simple(chain: ShapeLineChain) -> Shape {
        Shape::Simple(Outline::new(&chain, true))
    }

    /// A `SHAPE_LINE_CHAIN`, with each of its arcs cut into a polyline. With a `width` above
    /// zero it is the stroke of its segments and arcs, with no inside; with none it is the
    /// chain itself, filled when it is closed.
    pub fn chain(chain: ShapeLineChain, width: i32) -> Shape {
        let mut outline = Outline::new(&chain, false);
        if width > 0 {
            let poly = outline.poly(true);
            let mut strokes: Vec<Shape> = poly
                .straight_segments()
                .map(|seg| Shape::Segment { seg, width })
                .collect();
            strokes.extend(
                outline
                    .chain
                    .arcs
                    .iter()
                    .map(|arc| Shape::Arc { arc: *arc, width }),
            );
            outline.strokes = strokes;
        }
        Shape::Chain {
            chain: outline,
            width,
        }
    }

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
            Shape::Circle(c) => c.collides_seg(&Seg::new(p, p), 0),
            Shape::Segment { seg, width } => segment_collides_point(seg, *width, 0, p),
            Shape::Rect(r) => normalized(r).contains(p),
            Shape::Simple(o) => simple_collides_point(&o.chain, p),
            Shape::Arc { arc, width } => ArcShape::new(arc, *width).collide_point(p, 0),
            Shape::Chain { chain, width } if *width > 0 => {
                chain.strokes.iter().any(|s| s.collides_point(p))
            }
            Shape::Chain { chain, .. } => chain_collides_point(chain, p),
            Shape::Compound(shapes) => shapes.iter().any(|s| s.collides_point(p)),
        }
    }

    /// `SHAPE::BBox( 0 )`: the box the shape lies in, or `None` for a shape with no points.
    /// A box wider than the `int` range keeps its origin and saturates its size, so its
    /// `right()` and `bottom()` fall short of the shape: a caller that filters by this box
    /// must treat a box of `i32::MAX` in a size as unbounded on that side.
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
            Shape::Simple(o) => points_edges(o.chain.points.iter().copied()),
            Shape::Arc { arc, width } => Some(ArcShape::new(arc, *width).bbox(0)),
            Shape::Chain { chain, width } => {
                let mut e = points_edges(chain.chain.points.iter().copied());
                for arc in &chain.arcs {
                    e = union(e, Some(arc.bbox(0)));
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

// ---------------------------------------------------------------------------------------
// Circles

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

/// An outline as `SHAPE_LINE_CHAIN` (with its arcs) or as `SHAPE_SIMPLE` (points only).
#[derive(Clone, Copy)]
struct Poly<'a> {
    chain: &'a ShapeLineChain,
    arcs: &'a [ArcShape],
    is_chain: bool,
}

impl<'a> Poly<'a> {
    fn is_arc_segment(&self, i: usize) -> bool {
        self.is_chain && self.chain.is_arc_segment(i)
    }

    /// The same outline, with its arcs counted.
    fn with_arcs(self) -> Poly<'a> {
        Poly {
            is_chain: true,
            ..self
        }
    }

    fn arcs(&self) -> &'a [ArcShape] {
        if self.is_chain { self.arcs } else { &[] }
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
    poly.chain.point_inside(c.center) || poly.segments().any(|s| c.collides_seg(&s, 0))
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
        if poly.arcs().iter().any(|arc| arc_poly(arc, other)) {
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
        .any(|arc| arc.collide_seg(seg, clearance))
}

/// `Collide( SHAPE_LINE_CHAIN_BASE, SHAPE_SEGMENT )`: the outline's own `Collide( SEG )`, which
/// counts the arcs of a `SHAPE_SIMPLE` too.
fn poly_segment(poly: &Poly, seg: &Seg, width: i32) -> bool {
    poly_collides_seg(&poly.with_arcs(), seg, width / 2)
}

/// `SHAPE_LINE_CHAIN::Collide( VECTOR2I )`.
fn chain_collides_point(outline: &Outline, p: Vector2I) -> bool {
    if outline.chain.point_inside(p) {
        return true;
    }
    if outline
        .poly(true)
        .straight_segments()
        .any(|s| pt_dist_sq(s.nearest_point(p), p) == 0)
    {
        return true;
    }
    outline.arcs.iter().any(|arc| arc.collide_point(p, 0))
}

/// `SHAPE_LINE_CHAIN_BASE::Collide( VECTOR2I )`, which is what `SHAPE_SIMPLE` uses.
fn simple_collides_point(chain: &ShapeLineChain, p: Vector2I) -> bool {
    if chain.point_inside(p) {
        return true;
    }
    (0..chain.segment_count()).any(|i| pt_dist_sq(chain.segment(i).nearest_point(p), p) == 0)
}

// ---------------------------------------------------------------------------------------
// Arcs

/// `Collide( SHAPE_ARC, SHAPE_CIRCLE )`.
fn arc_circle(arc: &ArcShape, c: &Circle) -> bool {
    if arc.is_effective_line() {
        return c.collides_seg(&Seg::new(arc.start, arc.end), arc.width / 2);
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
    poly.arcs().iter().any(|other| arc_arc(arc, other))
}

fn arc_simple(arc: &ArcShape, poly: &Poly) -> bool {
    if arc.is_effective_line() {
        return poly_segment(poly, &Seg::new(arc.start, arc.end), arc.width);
    }
    if poly.chain.point_inside(arc.start) {
        return true;
    }
    let bbox = arc.bbox(0);
    let (left, top, right, bottom) = bbox;
    let near_full_circle = arc.collision_uses_full_circle(0);
    poly.segments().any(|s| {
        let outside = i64::from(s.a.x.max(s.b.x)) < left
            || i64::from(s.a.x.min(s.b.x)) > right
            || i64::from(s.a.y.max(s.b.y)) < top
            || i64::from(s.a.y.min(s.b.y)) > bottom;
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
        return chain.strokes.iter().any(|s| collide_single(s, b));
    }
    if let Shape::Chain { chain, width } = b
        && *width > 0
    {
        return chain.strokes.iter().any(|s| collide_single(a, s));
    }

    use Shape::*;
    match (a, b) {
        (Compound(_), _) | (_, Compound(_)) => false,
        (Rect(x), Rect(y)) => normalized(x).intersects(&normalized(y)),
        (Rect(r), Circle(c)) | (Circle(c), Rect(r)) => rect_circle(r, c),
        (Rect(r), Simple(o)) | (Simple(o), Rect(r)) => rect_poly(r, &o.poly(false)),
        (Rect(r), Chain { chain, .. }) | (Chain { chain, .. }, Rect(r)) => {
            rect_poly(r, &chain.poly(true))
        }
        (Rect(r), Segment { seg, width }) | (Segment { seg, width }, Rect(r)) => {
            rect_collides_seg(r, seg, width / 2)
        }
        (Rect(r), Arc { arc, width }) | (Arc { arc, width }, Rect(r)) => {
            arc_rect(&ArcShape::new(arc, *width), r)
        }
        (Circle(x), Circle(y)) => circle_circle(x, y),
        (Circle(c), Simple(o)) | (Simple(o), Circle(c)) => circle_poly(c, &o.poly(false)),
        (Circle(c), Chain { chain, .. }) | (Chain { chain, .. }, Circle(c)) => {
            circle_poly(c, &chain.poly(true))
        }
        (Circle(c), Segment { seg, width }) | (Segment { seg, width }, Circle(c)) => {
            c.collides_seg(seg, width / 2)
        }
        (Circle(c), Arc { arc, width }) | (Arc { arc, width }, Circle(c)) => {
            arc_circle(&ArcShape::new(arc, *width), c)
        }
        (Simple(x), Simple(y)) => poly_poly(&x.poly(false), &y.poly(false)),
        (Chain { chain: x, .. }, Chain { chain: y, .. }) => poly_poly(&x.poly(true), &y.poly(true)),
        (Simple(x), Chain { chain: y, .. }) | (Chain { chain: y, .. }, Simple(x)) => {
            poly_poly(&y.poly(true), &x.poly(false))
        }
        (Simple(o), Segment { seg, width }) | (Segment { seg, width }, Simple(o)) => {
            poly_segment(&o.poly(false), seg, *width)
        }
        (Chain { chain, .. }, Segment { seg, width })
        | (Segment { seg, width }, Chain { chain, .. }) => {
            poly_segment(&chain.poly(true), seg, *width)
        }
        (Simple(o), Arc { arc, width }) | (Arc { arc, width }, Simple(o)) => {
            arc_poly(&ArcShape::new(arc, *width), &o.poly(false))
        }
        (Chain { chain, .. }, Arc { arc, width }) | (Arc { arc, width }, Chain { chain, .. }) => {
            arc_poly(&ArcShape::new(arc, *width), &chain.poly(true))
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
