// Ported from KiCad: none (Leadframe's triangle meshes; KiCad's OpenGL GAL draws segments, circles and arcs with shaders, and triangulates polygons with its own code)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Triangle meshes in board units, and the primitives the painter draws with.
//!
//! Curves are cut into straight pieces with KiCad's own rule, `GetArcToSegmentCount` at the
//! board's maximum error, so every vertex lies on the true curve and the error stays inside.
//! Round caps and circles use a multiple of four pieces, so their extreme points are vertices
//! and a mesh's bounds match the true shape's. Polygons with holes are filled with `lyon`,
//! even-odd; convex outlines are fanned.

use lyon_tessellation::geom::point;
use lyon_tessellation::path::Path;
use lyon_tessellation::{
    BuffersBuilder, FillOptions, FillRule, FillTessellator, FillVertex, VertexBuffers,
};

use crate::convert_basic_shapes_to_polygon::get_arc_to_segment_count;
use lf_geom::ki_round;

/// A point in board units, as `f64`.
pub type Point = (f64, f64);

/// Triangles in board units: vertex positions and the indices of each triangle's corners.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Mesh {
    pub vertices: Vec<[f32; 2]>,
    pub indices: Vec<u32>,
}

/// A finite number above zero.
fn positive(v: f64) -> bool {
    v > 0.0 && v.is_finite()
}

fn finite(p: Point) -> bool {
    p.0.is_finite() && p.1.is_finite()
}

/// How many straight pieces a full circle of `radius` gets: KiCad's count at `max_error`,
/// rounded up to a multiple of four.
fn circle_segments(radius: f64, max_error: i32) -> usize {
    let n = get_arc_to_segment_count(ki_round(radius), max_error, 360.0).max(8);
    (n as usize).div_ceil(4) * 4
}

impl Mesh {
    /// The bounds of the vertices that triangles use, as `[x_min, y_min, x_max, y_max]`.
    pub fn bounds(&self) -> Option<[f64; 4]> {
        bounds_of(&self.vertices, &self.indices)
    }

    /// The total area of the triangles, in square board units.
    pub fn area(&self) -> f64 {
        self.indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let p = |i: u32| {
                    let v = self.vertices[i as usize];
                    (f64::from(v[0]), f64::from(v[1]))
                };
                let (a, b, c) = (p(t[0]), p(t[1]), p(t[2]));
                ((b.0 - a.0) * (c.1 - a.1) - (c.0 - a.0) * (b.1 - a.1)).abs() / 2.0
            })
            .sum()
    }

    fn push_vertex(&mut self, p: Point) -> u32 {
        let index = self.vertices.len() as u32;
        self.vertices.push([p.0 as f32, p.1 as f32]);
        index
    }

    /// A convex polygon, as a fan from its first vertex. Fewer than three points, or a point
    /// that isn't finite, draws nothing.
    pub fn add_convex(&mut self, points: &[Point]) {
        if points.len() < 3 || !points.iter().all(|p| finite(*p)) {
            return;
        }
        let first = self.push_vertex(points[0]);
        for p in &points[1..] {
            self.push_vertex(*p);
        }
        for k in 1..points.len() as u32 - 1 {
            self.indices.extend([first, first + k, first + k + 1]);
        }
    }

    /// A filled circle.
    pub fn add_circle(&mut self, center: Point, radius: f64, max_error: i32) {
        if !positive(radius) || !finite(center) {
            return;
        }
        let n = circle_segments(radius, max_error);
        let points: Vec<Point> = (0..n)
            .map(|k| {
                let t = std::f64::consts::TAU * k as f64 / n as f64;
                (center.0 + radius * t.cos(), center.1 + radius * t.sin())
            })
            .collect();
        self.add_convex(&points);
    }

    /// A ring between two radii; an inner radius of zero or less is a filled circle.
    pub fn add_ring(&mut self, center: Point, inner: f64, outer: f64, max_error: i32) {
        if !positive(outer) || !finite(center) {
            return;
        }
        if !positive(inner) {
            self.add_circle(center, outer, max_error);
            return;
        }
        if inner >= outer {
            return;
        }
        let n = circle_segments(outer, max_error);
        let base = self.vertices.len() as u32;
        for k in 0..n {
            let t = std::f64::consts::TAU * k as f64 / n as f64;
            let (c, s) = (t.cos(), t.sin());
            self.push_vertex((center.0 + outer * c, center.1 + outer * s));
            self.push_vertex((center.0 + inner * c, center.1 + inner * s));
        }
        let n = n as u32;
        for k in 0..n {
            let (o0, i0) = (base + 2 * k, base + 2 * k + 1);
            let next = (k + 1) % n;
            let (o1, i1) = (base + 2 * next, base + 2 * next + 1);
            self.indices.extend([o0, o1, i0, i0, o1, i1]);
        }
    }

    /// A segment of `width` with round caps, as `DrawSegment` and `DrawTrack` draw it. A
    /// zero-length segment is a dot; a width of zero or less draws nothing.
    pub fn add_segment(&mut self, a: Point, b: Point, width: f64, max_error: i32) {
        if !positive(width) || !finite(a) || !finite(b) {
            return;
        }
        let r = width / 2.0;
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = dx.hypot(dy);
        if len == 0.0 {
            self.add_circle(a, r, max_error);
            return;
        }
        let u = (dx / len, dy / len);
        let n = (-u.1, u.0);
        let half = circle_segments(r, max_error) / 2;
        let mut points = Vec::with_capacity(2 * half + 2);
        // The cap at `b` runs from -90 to +90 degrees about the direction; the cap at `a` from
        // +90 to +270. Both include their tip.
        for (c, start) in [(b, -90.0f64), (a, 90.0)] {
            for k in 0..=half {
                let t = (start + 180.0 * k as f64 / half as f64).to_radians();
                let (ct, st) = (t.cos(), t.sin());
                points.push((
                    c.0 + r * (ct * u.0 + st * n.0),
                    c.1 + r * (ct * u.1 + st * n.1),
                ));
            }
        }
        self.add_convex(&points);
    }

    /// Each segment of a polyline with round caps, as `DrawSegmentChain` draws it. A closed
    /// polyline also joins its last point to its first.
    pub fn add_polyline(&mut self, points: &[Point], closed: bool, width: f64, max_error: i32) {
        match points {
            [] => {}
            [p] => self.add_segment(*p, *p, width, max_error),
            _ => {
                for w in points.windows(2) {
                    self.add_segment(w[0], w[1], width, max_error);
                }
                if closed && points.len() > 2 {
                    self.add_segment(points[points.len() - 1], points[0], width, max_error);
                }
            }
        }
    }

    /// A thick arc with round caps, as `DrawArcSegment` draws it. `start` and `sweep` are in
    /// radians, measured as `atan2` measures them in board coordinates.
    pub fn add_arc(&mut self, arc: &ArcGeom, width: f64, max_error: i32) {
        if !positive(width) || !finite(arc.center) || !arc.radius.is_finite() {
            return;
        }
        let hw = width / 2.0;
        let outer = arc.radius + hw;
        let inner = (arc.radius - hw).max(0.0);
        let segs = get_arc_to_segment_count(ki_round(outer), max_error, arc.sweep.to_degrees())
            .max(2) as usize;
        let base = self.vertices.len() as u32;
        for k in 0..=segs {
            let t = arc.start + arc.sweep * k as f64 / segs as f64;
            let (c, s) = (t.cos(), t.sin());
            self.push_vertex((arc.center.0 + outer * c, arc.center.1 + outer * s));
            self.push_vertex((arc.center.0 + inner * c, arc.center.1 + inner * s));
        }
        for k in 0..segs as u32 {
            let (o0, i0, o1, i1) = (
                base + 2 * k,
                base + 2 * k + 1,
                base + 2 * k + 2,
                base + 2 * k + 3,
            );
            self.indices.extend([o0, o1, i0, i0, o1, i1]);
        }
        self.add_circle(arc.point_at(0.0), hw, max_error);
        self.add_circle(arc.point_at(1.0), hw, max_error);
    }

    /// Polygons with holes, filled even-odd. Contours of fewer than three points are dropped.
    pub fn add_polygons(&mut self, contours: &[Vec<Point>]) {
        let contours: Vec<&Vec<Point>> = contours
            .iter()
            .filter(|c| c.len() >= 3 && c.iter().all(|p| finite(*p)))
            .collect();
        if contours.is_empty() {
            return;
        }
        // Tessellate in millimetres from the polygons' corner, where `f32` keeps its
        // precision.
        let (mut x0, mut y0) = (f64::INFINITY, f64::INFINITY);
        for p in contours.iter().flat_map(|c| c.iter()) {
            x0 = x0.min(p.0);
            y0 = y0.min(p.1);
        }
        const SCALE: f64 = 1e-6;
        let mut builder = Path::builder();
        for contour in &contours {
            let to = |p: &Point| point(((p.0 - x0) * SCALE) as f32, ((p.1 - y0) * SCALE) as f32);
            builder.begin(to(&contour[0]));
            for p in &contour[1..] {
                builder.line_to(to(p));
            }
            builder.end(true);
        }
        let path = builder.build();
        let mut buffers: VertexBuffers<[f32; 2], u32> = VertexBuffers::new();
        let options = FillOptions::tolerance(1e-4).with_fill_rule(FillRule::EvenOdd);
        let result = FillTessellator::new().tessellate_path(
            &path,
            &options,
            &mut BuffersBuilder::new(&mut buffers, |v: FillVertex| v.position().to_array()),
        );
        if result.is_err() {
            return;
        }
        let base = self.vertices.len() as u32;
        self.vertices.extend(buffers.vertices.iter().map(|v| {
            [
                (f64::from(v[0]) / SCALE + x0) as f32,
                (f64::from(v[1]) / SCALE + y0) as f32,
            ]
        }));
        self.indices
            .extend(buffers.indices.iter().map(|i| base + *i));
    }
}

/// The bounds of the vertices `indices` uses.
pub(crate) fn bounds_of(vertices: &[[f32; 2]], indices: &[u32]) -> Option<[f64; 4]> {
    let mut b: Option<[f64; 4]> = None;
    for i in indices {
        let Some(v) = vertices.get(*i as usize) else {
            continue;
        };
        let (x, y) = (f64::from(v[0]), f64::from(v[1]));
        b = Some(match b {
            None => [x, y, x, y],
            Some([x0, y0, x1, y1]) => [x0.min(x), y0.min(y), x1.max(x), y1.max(y)],
        });
    }
    b
}

/// An arc as a centre, a radius, a start angle and a signed sweep, in radians.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArcGeom {
    pub center: Point,
    pub radius: f64,
    pub start: f64,
    pub sweep: f64,
}

impl ArcGeom {
    /// The point a fraction `t` of the way along the arc.
    pub fn point_at(&self, t: f64) -> Point {
        let a = self.start + self.sweep * t;
        (
            self.center.0 + self.radius * a.cos(),
            self.center.1 + self.radius * a.sin(),
        )
    }

    /// The arc through `start`, `mid` and `end`, or `None` when the points are in a line (or
    /// the same), which draws as straight segments instead.
    pub fn through(start: Point, mid: Point, end: Point) -> Option<ArcGeom> {
        if !(finite(start) && finite(mid) && finite(end)) {
            return None;
        }
        let d = 2.0
            * (start.0 * (mid.1 - end.1) + mid.0 * (end.1 - start.1) + end.0 * (start.1 - mid.1));
        let span = [start, mid, end]
            .iter()
            .flat_map(|p| [p.0.abs(), p.1.abs()])
            .fold(1.0f64, f64::max);
        // Nearly collinear points put the centre far away: treat them as straight.
        if d.abs() < 1e-9 * span * span.max(1.0) {
            return None;
        }
        let sq = |p: Point| p.0 * p.0 + p.1 * p.1;
        let cx = (sq(start) * (mid.1 - end.1)
            + sq(mid) * (end.1 - start.1)
            + sq(end) * (start.1 - mid.1))
            / d;
        let cy = (sq(start) * (end.0 - mid.0)
            + sq(mid) * (start.0 - end.0)
            + sq(end) * (mid.0 - start.0))
            / d;
        ArcGeom::around((cx, cy), start, mid, end)
    }

    /// The arc about a known `center` from `start` through `mid` to `end`. Equal ends make a
    /// full circle.
    pub fn around(center: Point, start: Point, mid: Point, end: Point) -> Option<ArcGeom> {
        let radius = (start.0 - center.0).hypot(start.1 - center.1);
        if !positive(radius) || !radius.is_finite() {
            return None;
        }
        let tau = std::f64::consts::TAU;
        let angle = |p: Point| (p.1 - center.1).atan2(p.0 - center.0);
        let a0 = angle(start);
        let span = (angle(end) - a0).rem_euclid(tau);
        let to_mid = (angle(mid) - a0).rem_euclid(tau);
        let sweep = if start == end {
            tau
        } else if to_mid <= span {
            span
        } else {
            span - tau
        };
        Some(ArcGeom {
            center,
            radius,
            start: a0,
            sweep,
        })
    }

    /// The arc as points `max_error` from the true curve at most, ends included.
    pub fn flatten(&self, max_error: i32) -> Vec<Point> {
        let segs =
            get_arc_to_segment_count(ki_round(self.radius), max_error, self.sweep.to_degrees())
                .max(2) as usize;
        (0..=segs)
            .map(|k| self.point_at(k as f64 / segs as f64))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dot_is_a_circle() {
        let mut m = Mesh::default();
        m.add_segment((5.0, 5.0), (5.0, 5.0), 2.0, 1);
        assert_eq!(m.bounds(), Some([4.0, 4.0, 6.0, 6.0]));
    }

    #[test]
    fn a_ring_leaves_its_hole_empty() {
        let mut m = Mesh::default();
        m.add_ring((0.0, 0.0), 1_000.0, 2_000.0, 1);
        let ring = std::f64::consts::PI * (4e6 - 1e6);
        assert!((m.area() - ring).abs() / ring < 1e-3);
    }

    #[test]
    fn arcs_run_through_their_middle_point() {
        let arc = ArcGeom::through((1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)).unwrap();
        assert!((arc.sweep - std::f64::consts::PI).abs() < 1e-12);
        let other = ArcGeom::through((1.0, 0.0), (0.0, -1.0), (-1.0, 0.0)).unwrap();
        assert!((other.sweep + std::f64::consts::PI).abs() < 1e-12);
        assert!(ArcGeom::through((0.0, 0.0), (1.0, 0.0), (2.0, 0.0)).is_none());
        assert!(ArcGeom::through((1.0, 1.0), (1.0, 1.0), (1.0, 1.0)).is_none());
    }

    #[test]
    fn bad_input_draws_nothing() {
        let mut m = Mesh::default();
        m.add_convex(&[(0.0, 0.0), (f64::NAN, 1.0), (1.0, 1.0)]);
        m.add_polygons(&[vec![(0.0, 0.0), (1.0, 1.0)]]);
        m.add_segment((0.0, 0.0), (1.0, 0.0), 0.0, 1);
        m.add_circle((0.0, 0.0), -1.0, 1);
        assert!(m.indices.is_empty());
    }
}
