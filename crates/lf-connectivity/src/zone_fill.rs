// Ported from KiCad: pcbnew/connectivity/connectivity_items.h (CN_ZONE_LAYER: BuildIndexes, ContainsPoint, Collide), libs/kimath/include/geometry/shape_poly_tri_index.h (AnyTriangleHit) @ 2608f6001b
// Deliberate differences: A zone island is tested against its fill outline, with the edges in bands along X or Y, where KiCad tests the triangles it cuts the outline into. A point in the fill or on its edge is inside both ways, the two sides of a slit that joins a hole cancel out, and a line out and back on itself is dropped, as is an outline with nothing inside it, since neither gets a triangle. What is left: before it cuts triangles KiCad drops points within 50 nm of each other and bends of up to 50 nm (`TriangulateSimplificationLevel`), so a contact that close to the edge of a fill can differ; an inner triangle edge can round a distance the other way by a nanometre; a bridge of no width between two parts of one outline counts as copper here and has no triangle in KiCad; and an outline that crosses itself is filled by the even-odd rule here.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The copper of one island of a zone's fill, and what it touches.

use lf_geom::units::rescale;
use lf_geom::{Seg, Shape, ShapeArc, ShapeLineChain, Vector2I, arc_is_effective_line, polyline_of};

use crate::rtree::Bounds;

/// The copper of one zone island: `CN_ZONE_LAYER`'s outline and index.
#[derive(Debug)]
pub(crate) struct ZoneFill {
    /// The points of the outline, as the file gave them, when they aren't the first ring of the
    /// bands' points.
    outline: Option<Vec<Vector2I>>,
    pub bounds: Bounds,
    area: FillArea,
}

#[derive(Debug)]
enum FillArea {
    /// A teardrop is tested as the outline it is, with no triangles in KiCad either.
    Teardrop(Shape),
    Edges(Bands),
}

/// The axis bands follow one another along.
#[derive(Debug, Clone, Copy)]
enum Axis {
    X,
    Y,
}

/// The edges of an outline and its holes, in bands of equal height along one axis. An edge is in
/// every band it passes through.
#[derive(Debug)]
struct Bands {
    cut: Cut,
    /// Where each band starts in `held`, with the end of the last.
    starts: Vec<u32>,
    /// The edges of each band, in turn. An edge is named by the place of its first point.
    held: Vec<u32>,
    /// The points of each ring in turn, each ring with its first point again at the end.
    points: Vec<Vector2I>,
    /// How many points the first ring has.
    first_ring: usize,
}

impl ZoneFill {
    pub fn new(polygon: &[ShapeLineChain], teardrop: bool) -> ZoneFill {
        let outline = polygon.first().map(ring_points).unwrap_or_default();
        let mut bounds = outline
            .iter()
            .copied()
            .map(Bounds::of_point)
            .reduce(Bounds::merge)
            .unwrap_or(Bounds::of_point(Vector2I::new(0, 0)));
        // The arcs can reach past the points.
        for arc in polygon.first().iter().flat_map(|ring| &ring.arcs) {
            let shape = Shape::Arc {
                arc: *arc,
                width: arc.width,
            };
            if let Some(b) = shape.bbox() {
                bounds = bounds.merge(Bounds::of_box(&b));
            }
        }
        let area = if teardrop {
            let mut chain = polygon.first().cloned().unwrap_or_default();
            chain.set_closed(true);
            FillArea::Teardrop(Shape::chain(chain, 0))
        } else {
            let mut rings = Vec::new();
            for (i, ring) in polygon.iter().enumerate() {
                let points = if i == 0 {
                    without_spikes(&outline)
                } else {
                    without_spikes(&ring_points(ring))
                };
                // No area means no triangles, whatever the holes.
                if i == 0 && points.is_empty() {
                    break;
                }
                rings.push(points);
            }
            FillArea::Edges(Bands::new(&rings))
        };
        // Most outlines have nothing to drop, so the bands hold their points.
        let shared = matches!(&area, FillArea::Edges(b) if b.points[..b.first_ring] == outline[..]);
        ZoneFill {
            outline: (!shared).then_some(outline),
            bounds,
            area,
        }
    }

    /// The points of the outline, as the file gave them.
    pub fn outline(&self) -> &[Vector2I] {
        match (&self.outline, &self.area) {
            (Some(outline), _) => outline,
            (None, FillArea::Edges(bands)) => &bands.points[..bands.first_ring],
            (None, FillArea::Teardrop(_)) => &[],
        }
    }

    /// `CN_ZONE_LAYER::ContainsPoint`: a point on the edge is inside.
    pub fn contains_point(&self, p: Vector2I) -> bool {
        match &self.area {
            FillArea::Teardrop(shape) => shape.collides_point(p),
            FillArea::Edges(bands) => self.bounds.contains(p) && bands.contains_point(p),
        }
    }

    /// `CN_ZONE_LAYER::Collide`.
    pub fn collides(&self, shape: &Shape) -> bool {
        match &self.area {
            FillArea::Teardrop(outline) => shape.collides(outline),
            FillArea::Edges(bands) => match shape {
                Shape::Compound(parts) => parts.iter().any(|s| bands.collides(s)),
                single => bands.collides(single),
            },
        }
    }
}

/// A ring's points, with its arcs cut into lines and no repeat of the first at the end.
fn ring_points(ring: &ShapeLineChain) -> Vec<Vector2I> {
    let mut points = if ring.arcs.is_empty() {
        ring.points.clone()
    } else {
        polyline_of(ring).points
    };
    if points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    points
}

/// Whether the ring goes from `a` to `b` and straight back towards where it came from.
fn folds_back(a: Vector2I, b: Vector2I, c: Vector2I) -> bool {
    let wide = |p: Vector2I, q: Vector2I| {
        (
            i128::from(q.x) - i128::from(p.x),
            i128::from(q.y) - i128::from(p.y),
        )
    };
    let (u, w) = (wide(a, b), wide(b, c));
    u.0 * w.1 == u.1 * w.0 && u.0 * w.0 + u.1 * w.1 < 0
}

/// The ring without repeated points and without the lines that run out and back, which hold no
/// area. Empty when nothing is left.
fn without_spikes(points: &[Vector2I]) -> Vec<Vector2I> {
    let mut out: Vec<Vector2I> = Vec::with_capacity(points.len());
    for p in points {
        while let [.., a, b] = out[..]
            && folds_back(a, b, *p)
        {
            out.pop();
        }
        if out.last() != Some(p) {
            out.push(*p);
        }
    }
    // The ends meet too.
    let mut first = 0;
    while out.len() - first >= 3 {
        let (a, b) = (out[out.len() - 2], out[out.len() - 1]);
        let (c, d) = (out[first], out[first + 1]);
        if b == c || folds_back(a, b, c) {
            out.pop();
        } else if folds_back(b, c, d) {
            first += 1;
        } else {
            break;
        }
    }
    out.drain(..first);
    if out.len() < 3 {
        out.clear();
    }
    out
}

/// How one axis is cut into bands.
#[derive(Debug)]
struct Cut {
    axis: Axis,
    first: i64,
    height: i64,
    count: i64,
    /// How many edges the bands hold in all, one in several bands counted in each.
    held: i64,
}

impl Axis {
    /// A point's place along the axis, then across it.
    fn split(self, p: Vector2I) -> (i32, i32) {
        match self {
            Axis::X => (p.x, p.y),
            Axis::Y => (p.y, p.x),
        }
    }
}

impl Cut {
    /// About two edges start in each band, unless long edges would then be in too many.
    fn fit(axis: Axis, edges: &[Seg]) -> Cut {
        // The edges form rings, so their first ends are all the points there are.
        let places = || edges.iter().map(|e| i64::from(axis.split(e.a).0));
        let (first, last) = (places().min().unwrap_or(0), places().max().unwrap_or(0));
        let mut count = (edges.len() / 2).clamp(1, 1 << 14) as i64;
        loop {
            let mut cut = Cut {
                axis,
                first,
                height: (last - first) / count + 1,
                count,
                held: 0,
            };
            cut.held = edges
                .iter()
                .map(|e| {
                    let (a, b) = cut.rows(e);
                    (b - a + 1) as i64
                })
                .sum();
            if count == 1 || cut.held <= 6 * edges.len() as i64 {
                return cut;
            }
            count /= 2;
        }
    }

    /// The band a place along the axis is in, which is below 0 or past the last for one
    /// outside.
    fn row(&self, place: i32) -> i64 {
        (i64::from(place) - self.first).div_euclid(self.height)
    }

    /// The first and last bands of an edge.
    fn rows(&self, e: &Seg) -> (usize, usize) {
        let row = |p: Vector2I| self.row(self.axis.split(p).0);
        let (a, b) = (row(e.a), row(e.b));
        (a.min(b) as usize, a.max(b) as usize)
    }
}

/// The rings' points one after another, each ring closed by its first point again, with each
/// edge and the place of its first point.
fn flatten(rings: &[Vec<Vector2I>]) -> (Vec<Vector2I>, Vec<Seg>, Vec<u32>) {
    let mut points = Vec::with_capacity(rings.iter().map(|r| r.len() + 1).sum());
    let (mut edges, mut at) = (Vec::new(), Vec::new());
    for ring in rings.iter().filter(|r| !r.is_empty()) {
        let first = points.len();
        points.extend_from_slice(ring);
        points.push(ring[0]);
        for i in first..points.len() - 1 {
            edges.push(Seg::new(points[i], points[i + 1]));
            at.push(u32::try_from(i).expect("a fill has fewer than 2^32 points"));
        }
    }
    (points, edges, at)
}

impl Bands {
    /// Cut along the axis that leaves fewer edges in a band, or Y when they are level.
    fn new(rings: &[Vec<Vector2I>]) -> Bands {
        let (points, edges, at) = flatten(rings);
        let (x, y) = (Cut::fit(Axis::X, &edges), Cut::fit(Axis::Y, &edges));
        let better = if x.held * y.count < y.held * x.count {
            x
        } else {
            y
        };
        let first_ring = rings.first().map_or(0, Vec::len);
        Bands::cut(better, &edges, &at, points, first_ring)
    }

    fn cut(
        cut: Cut,
        edges: &[Seg],
        at_point: &[u32],
        points: Vec<Vector2I>,
        first_ring: usize,
    ) -> Bands {
        let mut starts = vec![0_u32; cut.count as usize + 1];
        for edge in edges {
            let (a, b) = cut.rows(edge);
            for row in a..=b {
                starts[row + 1] += 1;
            }
        }
        for i in 1..starts.len() {
            starts[i] += starts[i - 1];
        }
        let mut at = starts.clone();
        let mut held = vec![0; cut.held as usize];
        for (edge, first) in edges.iter().zip(at_point) {
            let (a, b) = cut.rows(edge);
            for row in &mut at[a..=b] {
                held[*row as usize] = *first;
                *row += 1;
            }
        }
        Bands {
            cut,
            starts,
            held,
            points,
            first_ring,
        }
    }

    fn band(&self, row: usize) -> impl Iterator<Item = Seg> {
        let held = &self.held[self.starts[row] as usize..self.starts[row + 1] as usize];
        let points = &self.points;
        held.iter()
            .map(|i| Seg::new(points[*i as usize], points[*i as usize + 1]))
    }

    /// Whether `p` is inside (`PointInside`) or on an edge (`SEG::NearestPoint` gives `p`).
    ///
    /// Counts the edges that cross the band past `p`. The place where one crosses is rounded,
    /// which could only change the count within half a unit of the edge. There `p` is on it, so
    /// bands along either axis give the same answer.
    fn contains_point(&self, p: Vector2I) -> bool {
        let (along, across) = self.cut.axis.split(p);
        let row = self.cut.row(along);
        if row < 0 || row >= self.cut.count {
            return false;
        }
        let mut inside = false;
        for e in self.band(row as usize) {
            let ((a, a_across), (b, b_across)) =
                (self.cut.axis.split(e.a), self.cut.axis.split(e.b));
            if across > a_across.max(b_across) {
                continue;
            }
            let crosses = (a >= along) != (b >= along);
            if across < a_across.min(b_across) {
                inside ^= crosses;
                continue;
            }
            if along >= a.min(b) && along <= a.max(b) && e.nearest_point(p) == p {
                return true;
            }
            if crosses {
                let wide = |v: i32| i64::from(v);
                let d = rescale(
                    wide(b_across) - wide(a_across),
                    wide(along) - wide(a),
                    wide(b) - wide(a),
                );
                inside ^= wide(across) - wide(a_across) < d;
            }
        }
        inside
    }

    /// `AnyTriangleHit( shape )` for a shape that isn't a compound: some of it is inside, or an
    /// edge of the fill touches it.
    fn collides(&self, shape: &Shape) -> bool {
        let (Some(bbox), Some(within)) = (shape.bbox(), a_point_of(shape)) else {
            return false;
        };
        if self.held.is_empty() {
            return false;
        }
        if self.contains_point(within) {
            return true;
        }
        let b = Bounds::of_box(&bbox);
        let row = |p: Vector2I| self.cut.row(self.cut.axis.split(p).0);
        let from = row(Vector2I::new(b.x0, b.y0)).max(0);
        let to = row(Vector2I::new(b.x1, b.y1)).min(self.cut.count - 1);
        (from..=to).any(|at| {
            self.band(at as usize).any(|e| {
                let near = Bounds::of_point(e.a).merge(Bounds::of_point(e.b));
                // An edge in several of these bands is tested in the first.
                let first = row(Vector2I::new(near.x0, near.y0)).max(from);
                near.intersects(&b) && first == at && edge_touches(&e, shape)
            })
        })
    }
}

/// The point of a shape KiCad asks `PointInside` about when it tests it against a triangle.
fn a_point_of(shape: &Shape) -> Option<Vector2I> {
    match shape {
        Shape::Circle(c) => Some(c.center),
        Shape::Segment { seg, .. } => Some(seg.a),
        Shape::Rect(r) => {
            let mut r = *r;
            r.normalize();
            Some(r.center())
        }
        Shape::Arc { arc, .. } => Some(arc.start),
        Shape::Simple(outline) | Shape::Chain { chain: outline, .. } => {
            outline.points().first().copied()
        }
        Shape::Compound(_) => None,
    }
}

/// Whether an edge of the fill touches a shape, as an edge of a triangle would.
fn edge_touches(e: &Seg, shape: &Shape) -> bool {
    // The same test as an outline's, without building one. The edge is measured against a
    // track as an outline measures it, which halves an odd width downwards.
    let line = |seg: &Seg, width: i32| {
        let d = e.squared_distance_to(seg);
        let reach = i64::from(width / 2);
        d == 0 || d < reach * reach
    };
    match shape {
        Shape::Segment { seg, width } => line(seg, *width),
        Shape::Arc { arc, width }
            if arc_is_effective_line(&ShapeArc {
                width: *width,
                ..*arc
            }) =>
        {
            line(&Seg::new(arc.start, arc.end), *width)
        }
        Shape::Simple(_) | Shape::Chain { .. } => {
            Shape::simple(ShapeLineChain::from_points(vec![e.a, e.b], true)).collides(shape)
        }
        _ => Shape::Segment { seg: *e, width: 0 }.collides(shape),
    }
}

#[cfg(test)]
mod tests {
    use lf_geom::{Box2I, Circle, ki_round, maths};

    use super::*;

    fn v(x: i32, y: i32) -> Vector2I {
        Vector2I::new(x, y)
    }

    /// A repeatable run of numbers from `-reach` to `reach`.
    fn numbers() -> impl FnMut(i32) -> i32 {
        let mut state = 99_u64;
        move |reach| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((state >> 33) % (2 * reach as u64 + 1)) as i32 - reach
        }
    }

    /// A ring of `n` points round the origin that doesn't cross itself.
    fn star(n: usize, next: &mut impl FnMut(i32) -> i32) -> Vec<Vector2I> {
        (0..n)
            .map(|i| {
                let a = std::f64::consts::TAU * i as f64 / n as f64;
                let r = f64::from(700 + next(300));
                v((r * maths::cos(a)) as i32, (r * maths::sin(a)) as i32)
            })
            .collect()
    }

    fn fill(points: &[Vector2I]) -> ZoneFill {
        ZoneFill::new(&[ShapeLineChain::from_points(points.to_vec(), true)], false)
    }

    #[test]
    fn a_fill_answers_as_its_outline_does() {
        let mut next = numbers();
        let (mut hits, mut misses) = (0, 0);
        for n in [3, 4, 7, 40, 400] {
            let ring = star(n, &mut next);
            let fill = fill(&ring);
            let outline = Shape::simple(ShapeLineChain::from_points(ring.clone(), true));
            for p in &ring {
                assert!(fill.contains_point(*p), "corner {p:?} of {n}");
            }
            for _ in 0..2000 {
                let p = v(next(1100), next(1100));
                let inside = outline.collides_point(p);
                assert_eq!(fill.contains_point(p), inside, "{p:?} in {ring:?}");

                let q = p + v(next(200), next(200));
                let r = p + v(next(200), next(200));
                let width = 10 + next(9);
                for shape in [
                    Shape::Circle(Circle::new(p, width)),
                    Shape::Segment {
                        seg: Seg::new(p, q),
                        width,
                    },
                    Shape::Segment {
                        seg: Seg::new(p, p),
                        width,
                    },
                    Shape::Rect(Box2I::new(p, v(width, 2 * width))),
                    Shape::simple(ShapeLineChain::from_points(vec![p, q, r], true)),
                    Shape::Arc {
                        arc: ShapeArc {
                            start: p,
                            mid: q,
                            end: r,
                            width,
                        },
                        width,
                    },
                ] {
                    let touches = outline.collides(&shape);
                    assert_eq!(fill.collides(&shape), touches, "{shape:?} and {ring:?}");
                    if touches {
                        hits += 1;
                    } else {
                        misses += 1;
                    }
                }
            }
        }
        assert!(hits > 10_000 && misses > 10_000, "{hits} and {misses}");
    }

    /// Rings cut along an axis, whichever is better.
    fn cut_along(axis: Axis, rings: &[Vec<Vector2I>]) -> Bands {
        let (points, edges, at) = flatten(rings);
        let first_ring = rings.first().map_or(0, Vec::len);
        Bands::cut(Cut::fit(axis, &edges), &edges, &at, points, first_ring)
    }

    fn edges_of(rings: &[Vec<Vector2I>]) -> Vec<Seg> {
        let mut edges = Vec::new();
        for ring in rings {
            for i in 0..ring.len() {
                edges.push(Seg::new(ring[i], ring[(i + 1) % ring.len()]));
            }
        }
        edges
    }

    /// The answer without an index: on an edge, or an odd number of edges to the right of `p`,
    /// worked out without rounding.
    fn scan(edges: &[Seg], p: Vector2I) -> bool {
        let on_edge = edges.iter().any(|e| {
            let near = Bounds::of_point(e.a).merge(Bounds::of_point(e.b));
            near.contains(p) && e.nearest_point(p) == p
        });
        let to_the_right = edges.iter().filter(|e| {
            let (a, b) = if e.a.y < e.b.y {
                (e.a, e.b)
            } else {
                (e.b, e.a)
            };
            let wide = |v: i32| i128::from(v);
            let side = (wide(b.x) - wide(a.x)) * (wide(p.y) - wide(a.y))
                - (wide(p.x) - wide(a.x)) * (wide(b.y) - wide(a.y));
            a.y < p.y && p.y <= b.y && side > 0
        });
        on_edge || to_the_right.count() % 2 == 1
    }

    #[test]
    fn bands_along_either_axis_answer_as_a_scan_does() {
        let mut next = numbers();
        let (mut inside, mut outside) = (0, 0);
        for round in 0..60 {
            // A star with a hole, or a ring that crosses itself at will, from tiny to nearly the
            // whole range.
            let n = [3, 5, 12, 60, 300][round % 5];
            let scale = [1, 40, 1_000_000][round % 3];
            let mut rings = if round % 4 == 3 {
                vec![(0..n).map(|_| v(next(1000), next(1000))).collect()]
            } else {
                let hole = star(n, &mut next);
                let hole = hole.iter().map(|p| v(p.x / 3, p.y / 3)).collect();
                vec![star(n, &mut next), hole]
            };
            for p in rings.iter_mut().flatten() {
                *p = v(p.x * scale, p.y * scale);
            }
            let edges = edges_of(&rings);
            let bands = [cut_along(Axis::X, &rings), cut_along(Axis::Y, &rings)];
            if n == 300 && round % 4 != 3 {
                assert!(bands.iter().all(|b| b.cut.count > 4));
            }

            let mut points: Vec<Vector2I> = rings.iter().flatten().copied().collect();
            for e in &edges {
                // Along the edge, and a step off it and off its ends.
                let t = f64::from(next(500) + 500) / 1000.0;
                let at =
                    |a: i32, b: i32| ki_round(f64::from(a) + t * (f64::from(b) - f64::from(a)));
                let on = v(at(e.a.x, e.b.x), at(e.a.y, e.b.y));
                points.extend([on, on + v(next(1), next(1)), e.a + v(next(1), next(1))]);
                // Level with a vertex.
                points.extend([v(next(1100) * scale, e.a.y), v(e.a.x, next(1100) * scale)]);
            }
            points.extend((0..1000).map(|_| v(next(1100) * scale, next(1100) * scale)));
            for p in points {
                let expected = scan(&edges, p);
                for b in &bands {
                    let axis = b.cut.axis;
                    assert_eq!(
                        b.contains_point(p),
                        expected,
                        "{p:?} by {axis:?}, round {round}"
                    );
                }
                if expected {
                    inside += 1;
                } else {
                    outside += 1;
                }
            }
        }
        assert!(
            inside > 10_000 && outside > 10_000,
            "{inside} and {outside}"
        );
    }

    #[test]
    fn shapes_touch_the_same_fill_by_either_axis() {
        let mut next = numbers();
        let (mut hits, mut misses) = (0, 0);
        for n in [3, 12, 60, 300] {
            let hole = star(n, &mut next);
            let hole = hole.iter().map(|p| v(p.x / 2, p.y / 2)).collect();
            let rings = [star(n, &mut next), hole];
            let edges = edges_of(&rings);
            let bands = [cut_along(Axis::X, &rings), cut_along(Axis::Y, &rings)];
            for _ in 0..3000 {
                let p = v(next(1100), next(1100));
                let q = p + v(next(200), next(200));
                let width = 10 + next(9);
                let seg = Seg::new(p, q);
                for shape in [
                    Shape::Circle(Circle::new(p, width)),
                    Shape::Segment { seg, width },
                    Shape::Rect(Box2I::new(p, v(width, 2 * width))),
                ] {
                    let within = a_point_of(&shape).expect("a point");
                    let expected =
                        scan(&edges, within) || edges.iter().any(|e| edge_touches(e, &shape));
                    for b in &bands {
                        let axis = b.cut.axis;
                        assert_eq!(b.collides(&shape), expected, "{shape:?} by {axis:?}");
                    }
                    if expected {
                        hits += 1;
                    } else {
                        misses += 1;
                    }
                }
            }
        }
        assert!(hits > 5000 && misses > 5000, "{hits} and {misses}");
    }

    #[test]
    fn tall_edges_are_cut_by_x_and_wide_ones_by_y() {
        let teeth = |turn: fn(i32, i32) -> Vector2I| {
            let mut ring = vec![turn(4000, -10), turn(0, -10)];
            for x in (0..4000).step_by(4) {
                ring.extend([turn(x, 0), turn(x, 4000), turn(x + 2, 4000), turn(x + 2, 0)]);
            }
            Bands::new(&[ring])
        };
        let (tall, wide) = (teeth(v), teeth(|x, y| v(y, x)));
        assert!(matches!(tall.cut.axis, Axis::X));
        assert!(matches!(wide.cut.axis, Axis::Y));
        assert!(tall.cut.count > 500 && wide.cut.count > 500);
    }

    #[test]
    fn a_shape_round_the_whole_fill_touches_it() {
        let fill = fill(&[v(0, 0), v(10, 0), v(10, 10), v(0, 10)]);
        let around = [v(-90, -90), v(90, -90), v(90, 90), v(-90, 90)];
        assert!(fill.collides(&Shape::Circle(Circle::new(v(40, 40), 100))));
        assert!(fill.collides(&Shape::Rect(Box2I::new(v(-90, -90), v(180, 180)))));
        assert!(fill.collides(&Shape::simple(ShapeLineChain::from_points(
            around.to_vec(),
            true
        ))));
    }

    #[test]
    fn a_hole_is_outside() {
        let ring = |r: i32| {
            ShapeLineChain::from_points(vec![v(-r, -r), v(r, -r), v(r, r), v(-r, r)], true)
        };
        let fill = ZoneFill::new(&[ring(100), ring(50)], false);
        assert!(!fill.contains_point(v(0, 0)));
        assert!(fill.contains_point(v(50, 0)));
        assert!(fill.contains_point(v(75, 0)));
        assert!(!fill.collides(&Shape::Circle(Circle::new(v(0, 0), 50))));
        assert!(fill.collides(&Shape::Circle(Circle::new(v(0, 0), 51))));
    }

    #[test]
    fn spikes_and_repeats_are_dropped() {
        let square = [v(0, 0), v(10, 0), v(10, 10), v(0, 10)];
        assert_eq!(without_spikes(&square), square);
        // In the middle, twice over, and across the ends.
        let mid = [
            v(0, 0),
            v(10, 0),
            v(20, 0),
            v(30, 0),
            v(20, 0),
            v(10, 0),
            v(10, 10),
            v(0, 10),
        ];
        assert_eq!(without_spikes(&mid), square);
        let ends = [v(-5, 0), v(0, 0), v(10, 0), v(10, 10), v(0, 10), v(0, 0)];
        assert_eq!(
            without_spikes(&ends),
            [v(0, 0), v(10, 0), v(10, 10), v(0, 10)]
        );
        let last = [v(0, 0), v(10, 0), v(10, 10), v(0, 10), v(0, -5)];
        assert_eq!(without_spikes(&last), square);
        assert!(without_spikes(&[v(0, 0), v(10, 0), v(5, 0)]).is_empty());
        assert!(without_spikes(&[v(3, 3); 5]).is_empty());
        assert!(without_spikes(&[]).is_empty());
    }
}
