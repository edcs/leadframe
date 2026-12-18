// Ported from KiCad: thirdparty/delaunator/delaunator.cpp, delaunator.hpp (Delaunator::Delaunator, legalize, hash_key, add_triangle, link, Point) @ 2608f6001b
// Deliberate differences: (1) Points as far from the centre as each other are added in the order given, where KiCad's `std::sort` breaks the tie as the C++ library happens to. It can turn an edge round, or cut four points on one circle the other way. (2) Points with no triangle give an empty answer instead of an exception. (3) The areas, the hull's size and the unused helpers aren't here. Kept from KiCad: a point that sees no edge of the hull, which can happen when the points are nearly on one line, is left out of every triangle.
// SPDX-License-Identifier: GPL-3.0-or-later
//
// KiCad's copy is that of https://github.com/abellgithub/delaunator-cpp, under the MIT licence:
//
// Permission is hereby granted, free of charge, to any person obtaining a copy of this software
// and associated documentation files (the "Software"), to deal in the Software without
// restriction, including without limitation the rights to use, copy, modify, merge, publish,
// distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the
// Software is furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all copies or
// substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING
// BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND
// NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM,
// DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

//! Delaunay triangulation, with the rounding and the edge order of KiCad's copy of Delaunator,
//! which decide between lines of one length and which end of a line comes first.

/// `INVALID_INDEX`: no half-edge, or no point.
pub(crate) const INVALID_INDEX: usize = usize::MAX;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    /// `vector`: from `self` to `to`.
    fn to(self, to: Point) -> Point {
        Point {
            x: to.x - self.x,
            y: to.y - self.y,
        }
    }

    fn magnitude2(self) -> f64 {
        self.x * self.x + self.y * self.y
    }

    fn determinant(self, other: Point) -> f64 {
        self.x * other.y - self.y * other.x
    }

    fn dist2(self, other: Point) -> f64 {
        self.to(other).magnitude2()
    }

    /// `equal`: too near for a determinant to tell them apart, on points that span `span`
    /// squared.
    fn equal(self, other: Point, span: f64) -> bool {
        self.dist2(other) / span < 1e-20
    }
}

/// `check_pts_equal`.
fn same_place(a: Point, b: Point) -> bool {
    (a.x - b.x).abs() <= f64::EPSILON && (a.y - b.y).abs() <= f64::EPSILON
}

/// The squared radius of the circle through three points, or `f64::MAX` when there is none.
fn circumradius(p1: Point, p2: Point, p3: Point) -> f64 {
    let (d, e) = (p1.to(p2), p1.to(p3));
    let (bl, cl) = (d.magnitude2(), e.magnitude2());
    let det = d.determinant(e);
    let radius = Point {
        x: (e.y * bl - d.y * cl) * 0.5 / det,
        y: (d.x * cl - e.x * bl) * 0.5 / det,
    };
    if bl != 0.0 && cl != 0.0 && det != 0.0 {
        radius.magnitude2()
    } else {
        f64::MAX
    }
}

fn circumcenter(a: Point, b: Point, c: Point) -> Point {
    let (d, e) = (a.to(b), a.to(c));
    let (bl, cl) = (d.magnitude2(), e.magnitude2());
    let det = d.determinant(e);
    Point {
        x: a.x + (e.y * bl - d.y * cl) * 0.5 / det,
        y: a.y + (d.x * cl - e.x * bl) * 0.5 / det,
    }
}

/// False where the three are so nearly on a line that the determinant can't be trusted.
fn counterclockwise(p0: Point, p1: Point, p2: Point) -> bool {
    let (v0, v1) = (p0.to(p1), p0.to(p2));
    let det = v0.determinant(v1);
    let dist = v0.magnitude2() + v1.magnitude2();
    det != 0.0 && (dist / det).abs() <= 1e14 && det > 0.0
}

fn in_circle(a: Point, b: Point, c: Point, p: Point) -> bool {
    let (d, e, f) = (p.to(a), p.to(b), p.to(c));
    let (ap, bp, cp) = (d.magnitude2(), e.magnitude2(), f.magnitude2());
    (d.x * (e.y * cp - bp * f.y) - d.y * (e.x * cp - bp * f.x) + ap * (e.x * f.y - e.y * f.x)) < 0.0
}

/// Grows with the angle, without trigonometry: from 0 to 1.
fn pseudo_angle(d: Point) -> f64 {
    let p = d.x / (d.x.abs() + d.y.abs());
    (if d.y > 0.0 { 3.0 - p } else { 1.0 + p }) / 4.0
}

/// The triangles of a set of points.
#[derive(Debug, Default)]
pub(crate) struct Triangulation {
    /// The points of each triangle, three at a time.
    pub triangles: Vec<usize>,
    /// Half-edge `e` runs from `triangles[e]` to the next of its triangle. This is the one that
    /// runs the other way in the triangle beside it, or `INVALID_INDEX` on the hull.
    pub halfedges: Vec<usize>,
}

/// `Delaunator::Delaunator`. Nothing when no three of the points make a triangle.
pub(crate) fn triangulate(points: &[Point]) -> Triangulation {
    let Some((i0, i1, i2)) = seed(points) else {
        return Triangulation::default();
    };
    let mut d = Delaunator::new(points, i0, i1, i2);
    let dists: Vec<f64> = points.iter().map(|p| p.dist2(d.center)).collect();
    let mut ids: Vec<usize> = (0..points.len()).collect();
    ids.sort_unstable_by(|a, b| dists[*a].total_cmp(&dists[*b]).then(a.cmp(b)));

    let mut previous: Option<Point> = None;
    for i in ids {
        let p = points[i];
        if previous.replace(p).is_some_and(|q| same_place(p, q)) {
            continue;
        }
        if [i0, i1, i2].iter().any(|s| same_place(p, points[*s])) {
            continue;
        }
        d.add_point(i);
    }
    d.out
}

/// The first triangle: the point nearest the middle, the one nearest it, and the one that makes
/// the smallest circle with them, turning the way every triangle does.
fn seed(points: &[Point]) -> Option<(usize, usize, usize)> {
    /// The first point with the least of `measure`, where that is below `f64::MAX`.
    fn least(points: &[Point], measure: impl Fn(usize, Point) -> f64) -> Option<usize> {
        let mut best = (None, f64::MAX);
        for (i, p) in points.iter().enumerate() {
            let m = measure(i, *p);
            if m < best.1 {
                best = (Some(i), m);
            }
        }
        best.0
    }

    let (min, max) = corners(points);
    let center = Point {
        x: (min.x + max.x) / 2.0,
        y: (min.y + max.y) / 2.0,
    };
    let i0 = least(points, |_, p| center.dist2(p))?;
    let p0 = points[i0];
    let i1 = least(points, |_, p| match p0.dist2(p) {
        0.0 => f64::MAX,
        d => d,
    })?;
    let p1 = points[i1];
    let i2 = least(points, |_, p| circumradius(p0, p1, p))?;
    if counterclockwise(p0, p1, points[i2]) {
        Some((i0, i2, i1))
    } else {
        Some((i0, i1, i2))
    }
}

/// The corners of the box round the points.
fn corners(points: &[Point]) -> (Point, Point) {
    let mut min = Point {
        x: f64::MAX,
        y: f64::MAX,
    };
    let mut max = Point {
        x: f64::MIN,
        y: f64::MIN,
    };
    for p in points {
        min.x = min.x.min(p.x);
        min.y = min.y.min(p.y);
        max.x = max.x.max(p.x);
        max.y = max.y.max(p.y);
    }
    (min, max)
}

/// The triangles so far, and the hull round them, which each new point lies outside.
struct Delaunator<'a> {
    points: &'a [Point],
    out: Triangulation,
    /// The squared diagonal of the box round the points.
    span: f64,
    center: Point,
    hull_prev: Vec<usize>,
    hull_next: Vec<usize>,
    /// The half-edge that starts at each point of the hull.
    hull_tri: Vec<usize>,
    hull_start: usize,
    /// Points of the hull by their angle round the centre.
    hash: Vec<usize>,
    edge_stack: Vec<usize>,
}

impl<'a> Delaunator<'a> {
    fn new(points: &'a [Point], i0: usize, i1: usize, i2: usize) -> Delaunator<'a> {
        let n = points.len();
        let (min, max) = corners(points);
        let most = 3 * (2 * n).saturating_sub(5);
        let mut d = Delaunator {
            points,
            out: Triangulation {
                triangles: Vec::with_capacity(most),
                halfedges: Vec::with_capacity(most),
            },
            span: min.dist2(max),
            center: circumcenter(points[i0], points[i1], points[i2]),
            hull_prev: vec![0; n],
            hull_next: vec![0; n],
            hull_tri: vec![0; n],
            hull_start: i0,
            hash: vec![INVALID_INDEX; (n as f64).sqrt().ceil() as usize],
            edge_stack: Vec::new(),
        };
        for (at, (a, b)) in [(i0, i1), (i1, i2), (i2, i0)].into_iter().enumerate() {
            d.hull_next[a] = b;
            d.hull_prev[b] = a;
            d.hull_tri[a] = at;
            d.hash_point(a);
        }
        d.add_triangle([i0, i1, i2], [INVALID_INDEX; 3]);
        d
    }

    /// Joins a point outside the hull to the edges of the hull it can see.
    fn add_point(&mut self, i: usize) {
        let p = self.points[i];
        let sees = |d: &Self, a: usize, b: usize| counterclockwise(p, d.points[a], d.points[b]);

        // Near the point's angle there is an edge it can see.
        let key = self.hash_key(p);
        let size = self.hash.len();
        let near = (0..size)
            .map(|j| self.hash[(key + j) % size])
            .find(|s| *s != INVALID_INDEX && self.hull_next[*s] != *s)
            .unwrap_or(self.hull_start);
        let start = self.hull_prev[near];
        let mut e = start;
        loop {
            let q = self.hull_next[e];
            if p.equal(self.points[e], self.span) || p.equal(self.points[q], self.span) {
                return;
            }
            if sees(self, e, q) {
                break;
            }
            e = q;
            if e == start {
                // It sees no edge, so it is left out.
                return;
            }
        }

        let mut next = self.hull_next[e];
        let t = self.add_triangle(
            [e, i, next],
            [INVALID_INDEX, INVALID_INDEX, self.hull_tri[e]],
        );
        self.hull_tri[i] = self.legalize(t + 2);
        self.hull_tri[e] = t;

        // Forward along the hull. A point that leaves it is its own next.
        loop {
            let q = self.hull_next[next];
            if !sees(self, next, q) {
                break;
            }
            let t = self.add_triangle(
                [next, i, q],
                [self.hull_tri[i], INVALID_INDEX, self.hull_tri[next]],
            );
            self.hull_tri[i] = self.legalize(t + 2);
            self.hull_next[next] = next;
            next = q;
        }

        // And back, when the search may have started past the first edge.
        if e == start {
            loop {
                let q = self.hull_prev[e];
                if !sees(self, q, e) {
                    break;
                }
                let t = self.add_triangle(
                    [q, i, e],
                    [INVALID_INDEX, self.hull_tri[e], self.hull_tri[q]],
                );
                self.legalize(t + 2);
                self.hull_tri[q] = t;
                self.hull_next[e] = e;
                e = q;
            }
        }

        self.hull_prev[i] = e;
        self.hull_start = e;
        self.hull_prev[next] = i;
        self.hull_next[e] = i;
        self.hull_next[i] = next;
        self.hash_point(i);
        self.hash_point(e);
    }

    /// Turns the edge opposite the new point, and then those the turn exposes, until each
    /// triangle's circle is empty. Gives the half-edge before `a`.
    fn legalize(&mut self, mut a: usize) -> usize {
        self.edge_stack.clear();
        loop {
            let b = self.out.halfedges[a];
            let a0 = a - a % 3;
            let ar = a0 + (a + 2) % 3;
            if b != INVALID_INDEX {
                let b0 = b - b % 3;
                let al = a0 + (a + 1) % 3;
                let bl = b0 + (b + 2) % 3;
                let t = &mut self.out.triangles;
                let (p0, pr, pl, p1) = (t[ar], t[a], t[al], t[bl]);
                let at = |i: usize| self.points[i];
                if in_circle(at(p0), at(pr), at(pl), at(p1)) {
                    t[a] = p1;
                    t[b] = p0;
                    let hbl = self.out.halfedges[bl];
                    // An edge turned on the other side of the hull, which is rare.
                    if hbl == INVALID_INDEX {
                        self.move_hull_edge(bl, a);
                    }
                    self.link(a, hbl);
                    self.link(b, self.out.halfedges[ar]);
                    self.link(ar, bl);
                    self.edge_stack.push(b0 + (b + 1) % 3);
                    continue;
                }
            }
            match self.edge_stack.pop() {
                Some(next) => a = next,
                None => return ar,
            }
        }
    }

    /// The point of the hull that starts half-edge `from` now starts `to`.
    fn move_hull_edge(&mut self, from: usize, to: usize) {
        let mut e = self.hull_start;
        loop {
            if self.hull_tri[e] == from {
                self.hull_tri[e] = to;
                return;
            }
            e = self.hull_prev[e];
            if e == self.hull_start {
                return;
            }
        }
    }

    fn hash_key(&self, p: Point) -> usize {
        let size = self.hash.len();
        (pseudo_angle(self.center.to(p)) * size as f64).floor() as usize % size
    }

    fn hash_point(&mut self, i: usize) {
        let key = self.hash_key(self.points[i]);
        self.hash[key] = i;
    }

    /// Adds a triangle beside the half-edges given, and gives its first half-edge.
    fn add_triangle(&mut self, points: [usize; 3], beside: [usize; 3]) -> usize {
        let t = self.out.triangles.len();
        self.out.triangles.extend(points);
        self.out.halfedges.extend([INVALID_INDEX; 3]);
        for (i, b) in beside.into_iter().enumerate() {
            self.link(t + i, b);
        }
        t
    }

    fn link(&mut self, a: usize, b: usize) {
        self.out.halfedges[a] = b;
        if b != INVALID_INDEX {
            self.out.halfedges[b] = a;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const X: usize = INVALID_INDEX;

    /// The answers are those of KiCad's `delaunator.cpp`.
    fn check(points: &[(i32, i32)], triangles: &[usize], halfedges: &[usize]) {
        let points: Vec<Point> = points
            .iter()
            .map(|(x, y)| Point {
                x: f64::from(*x),
                y: f64::from(*y),
            })
            .collect();
        let found = triangulate(&points);
        assert_eq!(found.triangles, triangles);
        assert_eq!(found.halfedges, halfedges);
    }

    #[test]
    fn scattered_points_are_cut_as_kicad_cuts_them() {
        check(
            &[(0, 0), (0, 10), (4, 5), (10, 0), (10, 10)],
            &[2, 3, 0, 0, 1, 2, 2, 4, 3, 1, 4, 2],
            &[8, X, 5, X, 11, 2, 10, X, 0, X, 6, 4],
        );
        check(
            &[
                (-91_000_000, 4_000_000),
                (-60_000_000, -70_000_000),
                (-52_000_001, 33_000_000),
                (-20_000_000, -20_000_000),
                (-3_000_000, 81_000_000),
                (0, -5),
                (7_000_000, 12_000_000),
                (15_000_000, -64_000_000),
                (33_000_000, 33_000_001),
                (48_000_000, -9_000_000),
                (70_000_000, 70_000_000),
                (99_000_000, -80_000_000),
            ],
            &[
                5, 6, 9, 6, 8, 9, 7, 3, 5, 5, 2, 6, 9, 7, 5, 3, 2, 5, 6, 4, 8, 4, 10, 8, 8, 10, 9,
                2, 4, 6, 7, 1, 3, 3, 0, 2, 10, 11, 9, 9, 11, 7, 7, 11, 1, 1, 0, 3, 2, 0, 4,
            ],
            &[
                11, 5, 14, 20, 26, 1, 32, 17, 13, 16, 29, 0, 41, 8, 2, 35, 9, 7, 28, 23, 3, X, 24,
                19, 22, 38, 4, 50, 18, 10, 44, 47, 6, 46, 48, 15, X, 39, 25, 37, 42, 12, 40, X, 30,
                X, 33, 31, 34, X, 27,
            ],
        );
    }

    #[test]
    fn edges_of_the_hull_are_turned_as_kicad_turns_them() {
        check(
            &[(1, 0), (1, 5), (4, 1), (4, 2), (4, 5), (10, 11)],
            &[4, 3, 1, 3, 0, 1, 2, 0, 3, 3, 5, 2, 4, 5, 3, 1, 5, 4],
            &[14, 5, 17, 7, X, 1, X, 3, 11, 13, X, 8, 16, 9, 0, X, 12, 2],
        );
        check(
            &[
                (10, 180),
                (11, 170),
                (69, 119),
                (83, 6),
                (108, 89),
                (124, 117),
                (151, 149),
            ],
            &[
                4, 2, 5, 2, 6, 5, 5, 6, 4, 2, 0, 6, 1, 0, 2, 6, 3, 4, 4, 3, 2, 2, 3, 1,
            ],
            &[
                20, 5, 8, 11, 6, 1, 4, 17, 2, 13, X, 3, X, 9, 23, X, 18, 7, 16, 21, 0, 19, X, 14,
            ],
        );
    }

    #[test]
    fn nearly_level_points_are_cut_as_kicad_cuts_them() {
        check(
            &[
                (0, 0),
                (1_000_000, 1),
                (2_000_000, 2),
                (3_000_000, 4),
                (4_000_000, 4),
                (5_000_000, 5),
            ],
            &[2, 1, 3, 1, 0, 3, 3, 4, 2, 3, 5, 4],
            &[X, 5, 8, X, X, 1, 11, X, 2, X, X, 6],
        );
    }

    #[test]
    fn a_point_that_sees_no_edge_of_the_hull_is_left_out() {
        // The second one.
        check(
            &[
                (-76_399_331, 79_829_505),
                (-71_681_856, 74_900_225),
                (-56_633_220, 59_175_936),
                (-44_669_869, 46_675_455),
                (-4_160_346, 4_347_137),
            ],
            &[3, 4, 2, 4, 0, 2, 2, 0, 3],
            &[X, 5, 8, X, 6, 1, 4, X, 2],
        );
    }

    #[test]
    fn a_turn_too_slight_to_trust_is_none() {
        // Without the limit on the determinant there is a third triangle.
        check(
            &[
                (-358_225_746, -254_583_236),
                (-265_609_877, -188_763_155),
                (-251_592_245, -178_801_130),
                (327_523_203, 232_763_607),
            ],
            &[2, 0, 1, 1, 3, 2],
            &[X, X, 5, X, X, 2],
        );
    }

    #[test]
    fn far_points_are_cut_as_kicad_cuts_them() {
        check(
            &[
                (0, 0),
                (2_000_000_000, 1),
                (2_147_000_000, 2_147_000_000),
                (-2_147_000_000, 2_147_000_000),
            ],
            &[0, 2, 1, 0, 3, 2],
            &[5, X, X, X, X, 0],
        );
    }

    #[test]
    fn points_with_no_triangle_give_none() {
        for points in [
            &[][..],
            &[(1, 1)],
            &[(1, 1), (2, 2)],
            &[(0, 0), (1, 1), (2, 2)],
            &[(4, 4), (4, 4), (4, 4)],
        ] {
            check(points, &[], &[]);
        }
    }

    #[test]
    fn a_grid_is_cut_into_whole_squares() {
        const SIDE: i32 = 40;
        let points: Vec<Point> = (0..SIDE * SIDE)
            .map(|i| Point {
                x: f64::from(i / SIDE) * 1e6,
                y: f64::from(i % SIDE) * 1e6,
            })
            .collect();
        let found = triangulate(&points);
        let squares = (SIDE as usize - 1).pow(2);
        assert_eq!(found.triangles.len(), squares * 2 * 3);
        for (e, opposite) in found.halfedges.iter().enumerate() {
            assert!(*opposite == X || found.halfedges[*opposite] == e);
        }
        for t in found.triangles.chunks(3) {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| points[i]);
            let det = (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
            assert_eq!(det.abs(), 1e12);
        }
    }
}
