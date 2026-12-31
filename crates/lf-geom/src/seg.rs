// Ported from KiCad: libs/kimath/include/geometry/seg.h, libs/kimath/src/geometry/seg.cpp (Intersect, IntersectLines, Side, intersects, checkCollinearOverlap, Contains, SquaredDistance, LineProject, NearestPoint, NearestPoints, Collide, ApproxCollinear, mutualDistanceSquared), libs/kimath/src/trigo.cpp (TestSegmentHit) @ 97647cd
// Deliberate differences: only the queries the ports here need, with the end points of segments counted. Cross and dot products are worked in 128 bits, where the C++ works in 64 and could overflow on coordinates near the ends of the `int` range; the sum in the middle of a collinear overlap is worked in 64 bits for the same reason. A point past the `int` range is clamped back into it. `NearestPoint`, `NearestPoints`, `TestSegmentHit` and the mutual distances are worked in 64 or 128 bits too, so a segment spanning the `int` range keeps its answer where the C++ wraps; `Collide` leaves out the distance it reports.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `SEG`: a line segment between two points.

use crate::units::{rescale, rescale_int};
use crate::vector::{Vector2I, pt_dist_sq};

/// `SEG`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seg {
    pub a: Vector2I,
    pub b: Vector2I,
}

fn wide(v: Vector2I) -> (i128, i128) {
    (i128::from(v.x), i128::from(v.y))
}

fn cross(a: (i128, i128), b: (i128, i128)) -> i128 {
    a.0 * b.1 - a.1 * b.0
}

/// `SEG::Square( int )`.
pub(crate) fn int_sq(a: i32) -> i64 {
    i64::from(a) * i64::from(a)
}

/// `TestSegmentHit`: whether `p` is within `dist` of the segment from `start` to `end`.
pub fn test_segment_hit(p: Vector2I, start: Vector2I, end: Vector2I, dist: i32) -> bool {
    let wide = |v: Vector2I| (i64::from(v.x), i64::from(v.y));
    let (p0, a, b, reach) = (wide(p), wide(start), wide(end), i64::from(dist));
    let (xmin, xmax) = (a.0.min(b.0), a.0.max(b.0));
    let (ymin, ymax) = (a.1.min(b.1), a.1.max(b.1));
    if ymin - p0.1 > reach || p0.1 - ymax > reach || xmin - p0.0 > reach || p0.0 - xmax > reach {
        return false;
    }
    if a.0 == b.0 && p0.1 > ymin && p0.1 < ymax {
        return (a.0 - p0.0).abs() <= reach;
    }
    if a.1 == b.1 && p0.0 > xmin && p0.0 < xmax {
        return (a.1 - p0.1).abs() <= reach;
    }
    Seg::new(start, end).squared_distance(p) < (reach + 1) * (reach + 1)
}

/// A 64-bit coordinate narrowed to an `int`.
pub(crate) fn narrow(v: i64) -> i32 {
    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// `rescale` on 128-bit values, rounded half away from zero and exact whatever the size of
/// the product (it is worked in 256 bits when it passes 128). The quotient is held at the top
/// of the 128-bit range.
fn rescale_exact(n: i128, v: i128, d: i128) -> i128 {
    if d == 0 {
        return 0;
    }
    if let Some(product) = n.checked_mul(v) {
        // Half away from zero, without adding to a product that may sit at the limit.
        let q = product / d;
        let r = product % d;
        let up = r.unsigned_abs() >= d.unsigned_abs() - d.unsigned_abs() / 2;
        return match (up, (product < 0) ^ (d < 0)) {
            (false, _) => q,
            (true, false) => q + 1,
            (true, true) => q - 1,
        };
    }
    rescale_wide_product(n, v, d)
}

/// The 256-bit path of [`rescale_exact`].
fn rescale_wide_product(n: i128, v: i128, d: i128) -> i128 {
    let negative = (n < 0) ^ (v < 0) ^ (d < 0);
    let (a, b, c) = (n.unsigned_abs(), v.unsigned_abs(), d.unsigned_abs());
    let (hi, lo) = mul_wide(a, b);
    let (lo, carry) = lo.overflowing_add(c / 2);
    let hi = hi + u128::from(carry);
    let q = i128::try_from(div_wide(hi, lo, c)).unwrap_or(i128::MAX);
    if negative { -q } else { q }
}

/// The 256-bit product of two 128-bit values, as high and low halves.
fn mul_wide(a: u128, b: u128) -> (u128, u128) {
    let mask = u128::from(u64::MAX);
    let (a0, a1) = (a & mask, a >> 64);
    let (b0, b1) = (b & mask, b >> 64);
    let (p00, p01, p10, p11) = (a0 * b0, a0 * b1, a1 * b0, a1 * b1);
    let mid = (p00 >> 64) + (p01 & mask) + (p10 & mask);
    let lo = (p00 & mask) | (mid << 64);
    let hi = p11 + (p01 >> 64) + (p10 >> 64) + (mid >> 64);
    (hi, lo)
}

/// A 256-bit value over a 128-bit divisor, held at `u128::MAX` when the quotient is wider.
fn div_wide(hi: u128, lo: u128, d: u128) -> u128 {
    let mut rem: u128 = 0;
    let mut quotient: u128 = 0;
    for bit in (0..256).rev() {
        let next = if bit >= 128 {
            (hi >> (bit - 128)) & 1
        } else {
            (lo >> bit) & 1
        };
        // `rem < d` always, so the shift only passes 128 bits when `d` does.
        let top = rem >> 127;
        rem = (rem << 1) | next;
        let fits = top == 0;
        if !fits || rem >= d {
            rem = rem.wrapping_sub(d);
            if bit >= 128 {
                return u128::MAX;
            }
            quotient |= 1 << bit;
        }
    }
    quotient
}

/// `rescale` on 128-bit values that fit in 64.
fn rescale_wide(n: i128, v: i128, d: i128) -> i128 {
    let clamp = |x: i128| x.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
    i128::from(rescale(clamp(n), clamp(v), clamp(d)))
}

/// The point `param / determinant` of the way along `dir` from `start`, when it fits.
fn crossing_point(
    start: Vector2I,
    dir: (i128, i128),
    param: i128,
    determinant: i128,
) -> Option<Vector2I> {
    let start = wide(start);
    let x = start.0 + rescale_wide(param, dir.0, determinant);
    let y = start.1 + rescale_wide(param, dir.1, determinant);
    let range = i128::from(i32::MIN)..=i128::from(i32::MAX);
    if !range.contains(&x) || !range.contains(&y) {
        return None;
    }
    Some(Vector2I::new(x as i32, y as i32))
}

impl Seg {
    pub const fn new(a: Vector2I, b: Vector2I) -> Seg {
        Seg { a, b }
    }

    /// `Intersect( aSeg, false, false )`: where this segment crosses `other`, if it does.
    pub fn intersect(&self, other: &Seg) -> Option<Vector2I> {
        self.intersects(other)
    }

    /// `IntersectLines`: where the line through this segment crosses the one through `other`.
    pub fn intersect_lines(&self, other: &Seg) -> Option<Vector2I> {
        let sub = |p: Vector2I, q: Vector2I| {
            let (p, q) = (wide(p), wide(q));
            (p.0 - q.0, p.1 - q.1)
        };
        let dir1 = sub(self.b, self.a);
        let dir2 = sub(other.b, other.a);
        let offset = sub(other.a, self.a);
        let determinant = cross(dir2, dir1);
        if determinant == 0 {
            if cross(dir1, offset) != 0 {
                return None;
            }
            // Any point of the line will do; KiCad takes one between the two starts.
            return Some(if other.a == other.b {
                other.a
            } else if self.a == self.b {
                self.a
            } else {
                (self.a + other.a).div_round(2.0)
            });
        }
        crossing_point(other.a, dir2, cross(dir1, offset), determinant)
    }

    /// `Side`: 1 to the right of the line as y points down, -1 to the left, 0 on it.
    pub fn side(&self, p: Vector2I) -> i32 {
        let ((ax, ay), (bx, by), (px, py)) = (wide(self.a), wide(self.b), wide(p));
        cross((bx - ax, by - ay), (px - ax, py - ay)).signum() as i32
    }

    /// `intersects( aSeg, false, false )`: where this segment meets `other`.
    fn intersects(&self, other: &Seg) -> Option<Vector2I> {
        let (a, b) = (self.a, self.b);
        if a.x.max(b.x) < other.a.x.min(other.b.x)
            || other.a.x.max(other.b.x) < a.x.min(b.x)
            || a.y.max(b.y) < other.a.y.min(other.b.y)
            || other.a.y.max(other.b.y) < a.y.min(b.y)
        {
            return None;
        }
        if other.a == other.b && a == b && a != other.a {
            return None;
        }
        if other.a == other.b && !self.contains(other.a) {
            return None;
        }
        if a == b && !other.contains(a) {
            return None;
        }

        let sub = |p: Vector2I, q: Vector2I| {
            let (p, q) = (wide(p), wide(q));
            (p.0 - q.0, p.1 - q.1)
        };
        let dir1 = sub(b, a);
        let dir2 = sub(other.b, other.a);
        let offset = sub(other.a, a);
        let determinant = cross(dir2, dir1);

        if determinant == 0 {
            if cross(dir1, offset) != 0 {
                return None;
            }
            // A zero-length segment has no direction, so use the other one.
            let dir = if a == b { dir2 } else { dir1 };
            let use_x_axis = dir.0.abs() >= dir.1.abs();
            return self.check_collinear_overlap(other, use_x_axis);
        }

        let param2_num = cross(dir2, offset);
        let param1_num = cross(dir1, offset);

        if determinant > 0 {
            if param1_num < 0
                || param1_num > determinant
                || param2_num < 0
                || param2_num > determinant
            {
                return None;
            }
        } else if param1_num > 0
            || param1_num < determinant
            || param2_num > 0
            || param2_num < determinant
        {
            return None;
        }

        crossing_point(other.a, dir2, param1_num, determinant)
    }

    /// `checkCollinearOverlap( aSeg, useXAxis, false, ... )`.
    fn check_collinear_overlap(&self, other: &Seg, use_x_axis: bool) -> Option<Vector2I> {
        let (s1s, s1e, s2s, s2e, c1s, c1e) = if use_x_axis {
            (self.a.x, self.b.x, other.a.x, other.b.x, self.a.y, self.b.y)
        } else {
            (self.a.y, self.b.y, other.a.y, other.b.y, self.a.x, self.b.x)
        };
        let (seg1_min, seg1_max) = (s1s.min(s1e), s1s.max(s1e));
        let (seg2_min, seg2_max) = (s2s.min(s2e), s2s.max(s2e));
        if !(seg1_max >= seg2_min && seg2_max >= seg1_min) {
            return None;
        }
        let overlap_start = seg1_min.max(seg2_min);
        let overlap_end = seg1_max.min(seg2_max);
        let proj = narrow((i64::from(overlap_start) + i64::from(overlap_end)) / 2);
        let other_coord = if s1e != s1s {
            c1s.wrapping_add(rescale_int(
                proj.wrapping_sub(s1s),
                c1e.wrapping_sub(c1s),
                s1e.wrapping_sub(s1s),
            ))
        } else {
            c1s
        };
        Some(if use_x_axis {
            Vector2I::new(proj, other_coord)
        } else {
            Vector2I::new(other_coord, proj)
        })
    }

    /// `SquaredDistance( const VECTOR2I& )`: the squared distance from `p` to the nearest
    /// point of the segment.
    pub fn squared_distance(&self, p: Vector2I) -> i64 {
        if p == self.a || p == self.b {
            return 0;
        }
        let ab = (
            i64::from(self.b.x) - i64::from(self.a.x),
            i64::from(self.b.y) - i64::from(self.a.y),
        );
        let ap = (
            i64::from(p.x) - i64::from(self.a.x),
            i64::from(p.y) - i64::from(self.a.y),
        );
        let sq = |v: (i64, i64)| {
            (i128::from(v.0) * i128::from(v.0) + i128::from(v.1) * i128::from(v.1))
                .min(i128::from(i64::MAX)) as i64
        };
        // An axis-aligned segment needs only one coordinate for the projection.
        let (a, b) = (self.a, self.b);
        let beyond = |p: i32, a: i32, b: i32, ap: i64| {
            if p <= a.min(b) {
                if a <= b {
                    ap
                } else {
                    i64::from(p) - i64::from(b)
                }
            } else if p >= a.max(b) {
                if a >= b {
                    ap
                } else {
                    i64::from(p) - i64::from(b)
                }
            } else {
                0
            }
        };
        if ab.1 == 0 {
            return sq((beyond(p.x, a.x, b.x, ap.0), ap.1));
        }
        if ab.0 == 0 {
            return sq((ap.0, beyond(p.y, a.y, b.y, ap.1)));
        }
        let e = i128::from(ap.0) * i128::from(ab.0) + i128::from(ap.1) * i128::from(ab.1);
        if e <= 0 {
            return sq(ap);
        }
        let f = i128::from(ab.0) * i128::from(ab.0) + i128::from(ab.1) * i128::from(ab.1);
        if e >= f {
            let bp = (
                i64::from(p.x) - i64::from(self.b.x),
                i64::from(p.y) - i64::from(self.b.y),
            );
            return sq(bp);
        }
        // The Lagrange identity keeps the small result free of cancellation.
        let c = (i128::from(ab.0) * i128::from(ap.1) - i128::from(ab.1) * i128::from(ap.0)) as f64;
        let g = c * c / f as f64;
        if g.is_nan() || g < 0.0 || g > i64::MAX as f64 {
            return 0;
        }
        g.round() as i64
    }

    /// `SquaredLength`.
    fn squared_length(&self) -> i128 {
        let d = (
            wide(self.b).0 - wide(self.a).0,
            wide(self.b).1 - wide(self.a).1,
        );
        d.0 * d.0 + d.1 * d.1
    }

    /// `NearestPoint( const VECTOR2I& )`: the point of the segment nearest to `p`.
    pub fn nearest_point(&self, p: Vector2I) -> Vector2I {
        let d = (
            wide(self.b).0 - wide(self.a).0,
            wide(self.b).1 - wide(self.a).1,
        );
        let l_squared = d.0 * d.0 + d.1 * d.1;
        if l_squared == 0 {
            return self.a;
        }
        let pa = (wide(p).0 - wide(self.a).0, wide(p).1 - wide(self.a).1);
        let t = d.0 * pa.0 + d.1 * pa.1;
        if t < 0 {
            self.a
        } else if t > l_squared {
            self.b
        } else {
            let xp = rescale_exact(t, d.0, l_squared);
            let yp = rescale_exact(t, d.1, l_squared);
            Vector2I::new(
                narrow(
                    (i128::from(self.a.x) + xp).clamp(i128::from(i64::MIN), i128::from(i64::MAX))
                        as i64,
                ),
                narrow(
                    (i128::from(self.a.y) + yp).clamp(i128::from(i64::MIN), i128::from(i64::MAX))
                        as i64,
                ),
            )
        }
    }

    /// `SquaredDistance( const SEG& )`: the squared distance between the two segments, as the
    /// nearest of the four end-point pairs. A pair that crosses is 0.
    pub fn squared_distance_to(&self, other: &Seg) -> i64 {
        if self.a == self.b {
            return other.squared_distance(self.a);
        }
        if other.a == other.b {
            return self.squared_distance(other.a);
        }
        if self.intersect(other).is_some() {
            return 0;
        }
        let gap = |p: Vector2I, q: Vector2I| {
            let (p, q) = (wide(p), wide(q));
            let (dx, dy) = (p.0 - q.0, p.1 - q.1);
            (dx * dx + dy * dy).min(i128::from(i64::MAX)) as i64
        };
        [
            gap(other.nearest_point(self.a), self.a),
            gap(other.nearest_point(self.b), self.b),
            gap(self.nearest_point(other.a), other.a),
            gap(self.nearest_point(other.b), other.b),
        ]
        .into_iter()
        .min()
        .unwrap_or(i64::MAX)
    }

    /// `NearestPoints`: the squared distance between the two segments, the point of this one
    /// that is nearest the other, and the point of the other.
    pub fn nearest_points(&self, other: &Seg) -> (i64, Vector2I, Vector2I) {
        if let Some(p) = self.intersect(other) {
            return (0, p, p);
        }
        let first = (self.a, other.nearest_point(self.a));
        let mut best = (pt_dist_sq(first.0, first.1), first.0, first.1);
        for (p, q) in [
            (self.b, other.nearest_point(self.b)),
            (self.nearest_point(other.a), other.a),
            (self.nearest_point(other.b), other.b),
        ] {
            let d = pt_dist_sq(p, q);
            if d < best.0 {
                best = (d, p, q);
            }
        }
        best
    }

    /// `Collide( aSeg, aClearance )`: whether the segments touch or lie closer than
    /// `clearance`. A negative clearance never collides.
    pub fn collide(&self, other: &Seg, clearance: i32) -> bool {
        if clearance < 0 {
            return false;
        }
        let clearance_sq = i64::from(clearance) * i64::from(clearance);
        if self.a == self.b {
            let d = other.squared_distance(self.a);
            return d == 0 || d < clearance_sq;
        }
        if other.a == other.b {
            let d = self.squared_distance(other.a);
            return d == 0 || d < clearance_sq;
        }
        if self.intersect(other).is_some() {
            return true;
        }
        let dists = [
            self.squared_distance(other.a),
            self.squared_distance(other.b),
            other.squared_distance(self.a),
            other.squared_distance(self.b),
        ];
        dists.contains(&0) || dists.into_iter().min().is_some_and(|d| d < clearance_sq)
    }

    /// `mutualDistanceSquared`: the signed squared distances of the shorter segment's end
    /// points from the line through the longer one. `None` when the longer one is a point.
    fn mutual_distance_squared(&self, other: &Seg) -> Option<(i128, i128)> {
        let (a, b) = if self.squared_length() < other.squared_length() {
            (other, self)
        } else {
            (self, other)
        };
        let (aa, ab) = (wide(a.a), wide(a.b));
        let p = aa.1 - ab.1;
        let q = ab.0 - aa.0;
        let r = -p * aa.0 - q * aa.1;
        let l = p * p + q * q;
        if l == 0 {
            return None;
        }
        let det1 = p * wide(b.a).0 + q * wide(b.a).1 + r;
        let det2 = p * wide(b.b).0 + q * wide(b.b).1 + r;
        Some((
            det1.signum() * rescale_exact(det1, det1, l),
            det2.signum() * rescale_exact(det2, det2, l),
        ))
    }

    /// `ApproxCollinear( aSeg, aDistanceThreshold )`.
    pub fn approx_collinear(&self, other: &Seg, threshold: i32) -> bool {
        let threshold_sq = i128::from(threshold) * i128::from(threshold);
        self.mutual_distance_squared(other)
            .is_some_and(|(d1, d2)| d1.abs() <= threshold_sq && d2.abs() <= threshold_sq)
    }

    /// `Contains( aP, 3 )`: whether `p` is within the square root of 3 of the segment.
    pub fn contains(&self, p: Vector2I) -> bool {
        self.squared_distance(p) <= 3
    }

    /// `LineProject`: `p` projected onto the line through the segment.
    pub fn line_project(&self, p: Vector2I) -> Vector2I {
        let d = (
            i64::from(self.b.x) - i64::from(self.a.x),
            i64::from(self.b.y) - i64::from(self.a.y),
        );
        let l_squared = d.0 * d.0 + d.1 * d.1;
        if l_squared == 0 {
            return self.a;
        }
        let t = d.0 * (i64::from(p.x) - i64::from(self.a.x))
            + d.1 * (i64::from(p.y) - i64::from(self.a.y));
        let xp = rescale(t, d.0, l_squared);
        let yp = rescale(t, d.1, l_squared);
        Vector2I::new(
            narrow(i64::from(self.a.x) + xp),
            narrow(i64::from(self.a.y) + yp),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: i32, y: i32) -> Vector2I {
        Vector2I::new(x, y)
    }

    #[test]
    fn crossing_segments_meet_where_they_cross() {
        let a = Seg::new(v(0, 0), v(10, 10));
        let b = Seg::new(v(0, 10), v(10, 0));
        assert_eq!(a.intersect(&b), Some(v(5, 5)));
        assert_eq!(a.intersect(&Seg::new(v(20, 0), v(30, 0))), None);
    }

    #[test]
    fn collinear_segments_meet_in_the_middle_of_their_overlap() {
        let a = Seg::new(v(0, 0), v(10, 0));
        assert_eq!(a.intersect(&Seg::new(v(4, 0), v(20, 0))), Some(v(7, 0)));
        assert_eq!(a.intersect(&Seg::new(v(0, 1), v(10, 1))), None);
    }

    /// KiCad's `IntersectZeroLengthSegments`, the case from Alex's list: a point beside a
    /// diagonal segment doesn't meet it, in either order.
    #[test]
    fn a_point_beside_a_segment_does_not_meet_it() {
        let point = Seg::new(v(56_800_000, 84_576_000), v(56_800_000, 84_576_000));
        let seg = Seg::new(v(57_985_600, 84_350_400), v(56_800_000, 85_536_000));
        assert_eq!(point.intersect(&seg), None);
        assert_eq!(seg.intersect(&point), None);
        // A point on the segment still meets it.
        let on = Seg::new(v(5, 5), v(5, 5));
        assert_eq!(on.intersect(&Seg::new(v(5, 0), v(5, 10))), Some(v(5, 5)));
    }

    /// `SquaredDistance` works an axis-aligned segment out exactly, where the projection in
    /// doubles loses the low digits at large coordinates.
    #[test]
    fn an_axis_aligned_segment_gives_the_exact_squared_distance() {
        let across = Seg::new(v(-1_234_567_891, 0), v(1_987_654_321, 0));
        assert_eq!(
            across.squared_distance(v(7, 1_234_567_897)),
            1_524_157_892_303_002_609
        );
        let down = Seg::new(v(0, -1_234_567_891), v(0, 1_987_654_321));
        assert_eq!(
            down.squared_distance(v(1_234_567_897, 7)),
            1_524_157_892_303_002_609
        );
        // Past an end, the distance is to that end.
        assert_eq!(across.squared_distance(v(1_987_654_331, 0)), 100);
    }

    #[test]
    fn the_wide_rescale_agrees_with_the_narrow_one() {
        // Products just under the 128-bit limit take the narrow path; both paths agree.
        let big = i128::MAX / 3;
        for (n, vv, d) in [
            (big, 3, 7),
            (-big, 3, 7),
            (big, -3, -11),
            (1 << 60, 1 << 66, 12_345_678_901),
            (-(1 << 62), (1 << 64) + 5, 987_654_321_987),
            (999, 1001, 2),
            (-5, 1, 2),
        ] {
            assert_eq!(
                rescale_exact(n, vv, d),
                rescale_wide_product(n, vv, d),
                "{n} {vv} {d}"
            );
        }
        assert_eq!(rescale_exact(7, 3, 2), 11);
        assert_eq!(rescale_exact(-7, 3, 2), -11);
    }

    #[test]
    fn a_product_past_128_bits_is_worked_exactly() {
        // 2^100 * 2^100 / 2^100 = 2^100; a product of 2^200 does not fit in 128 bits.
        assert_eq!(rescale_exact(1 << 100, 1 << 100, 1 << 100), 1 << 100);
        // (2^127 - 1)^2 / (2^127 - 1) = 2^127 - 1.
        assert_eq!(rescale_exact(i128::MAX, i128::MAX, i128::MAX), i128::MAX);
        // 10^30 * 10^30 / 10^25, rounded: exactly 10^35.
        let e30: i128 = 10_i128.pow(30);
        assert_eq!(rescale_exact(e30, e30, 10_i128.pow(25)), 10_i128.pow(35));
        // (2^100 + 1)^2 = 2^200 + 2^101 + 1; over 2^101 that is 2^99 + 1 + a half, rounded up.
        assert_eq!(
            rescale_exact((1 << 100) + 1, (1 << 100) + 1, 1 << 101),
            (1 << 99) + 1
        );
        assert_eq!(
            rescale_exact(-((1 << 100) + 1), (1 << 100) + 1, 1 << 101),
            -((1 << 99) + 1)
        );
        // A quotient past 128 bits is held at the top.
        assert_eq!(rescale_exact(i128::MAX, i128::MAX, 3), i128::MAX);
    }

    #[test]
    fn the_closest_points_of_two_segments() {
        let seg = |a, b| Seg::new(a, b);
        // Level pieces: the first end that is closest wins.
        let (a, b) = (seg(v(0, 0), v(10, 0)), seg(v(4, 3), v(20, 3)));
        assert_eq!(a.nearest_points(&b), (9, v(10, 0), v(10, 3)));
        assert_eq!(b.nearest_points(&a), (9, v(4, 3), v(4, 0)));
        // Crossing.
        let b = seg(v(5, -5), v(5, 5));
        assert_eq!(a.nearest_points(&b), (0, v(5, 0), v(5, 0)));
        // Points.
        let (a, b) = (seg(v(1, 1), v(1, 1)), seg(v(4, 5), v(4, 5)));
        assert_eq!(a.nearest_points(&b), (25, v(1, 1), v(4, 5)));
    }

    #[test]
    fn a_segment_is_hit_up_to_the_distance() {
        // Level, upright, at a slant, and past an end.
        assert!(test_segment_hit(v(5, 3), v(0, 0), v(10, 0), 3));
        assert!(!test_segment_hit(v(5, 4), v(0, 0), v(10, 0), 3));
        assert!(test_segment_hit(v(-3, 5), v(0, 10), v(0, 0), 3));
        assert!(!test_segment_hit(v(-4, 5), v(0, 10), v(0, 0), 3));
        // Anything nearer than one more than the distance counts where no axis decides it.
        assert!(test_segment_hit(v(12, 3), v(0, 0), v(10, 0), 3));
        assert!(!test_segment_hit(v(13, 3), v(0, 0), v(10, 0), 3));
        assert!(test_segment_hit(v(2, 7), v(0, 0), v(10, 10), 3));
        assert!(!test_segment_hit(v(2, 8), v(0, 0), v(10, 10), 3));
        // Across the whole range.
        let far = i32::MAX;
        assert!(test_segment_hit(v(0, 0), v(-far, -far), v(far, far), 0));
        assert!(!test_segment_hit(
            v(far, -far),
            v(-far, -far),
            v(-far, far),
            far
        ));
    }

    #[test]
    fn a_point_near_the_segment_is_contained() {
        let s = Seg::new(v(0, 0), v(10, 0));
        assert!(s.contains(v(5, 1)));
        assert!(!s.contains(v(5, 2)));
        assert_eq!(s.line_project(v(3, 7)), v(3, 0));
    }
}
