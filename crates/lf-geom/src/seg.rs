// Ported from KiCad: libs/kimath/include/geometry/seg.h, libs/kimath/src/geometry/seg.cpp (Intersect, intersects, checkCollinearOverlap, Contains, SquaredDistance, LineProject) @ 2608f6001b
// Deliberate differences: only the queries a dimension's knockout needs, and `Intersect` only for segments, not lines, with their end points counted. Cross and dot products are worked in 128 bits, where the C++ works in 64 and could overflow on coordinates near the ends of the `int` range; the sum in the middle of a collinear overlap is worked in 64 bits for the same reason. A point past the `int` range is clamped back into it.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `SEG`: a line segment between two points.

use crate::units::{rescale, rescale_int};
use crate::vector::Vector2I;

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

/// A 64-bit coordinate narrowed to an `int`.
fn narrow(v: i64) -> i32 {
    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// `rescale` on 128-bit values that fit in 64.
fn rescale_wide(n: i128, v: i128, d: i128) -> i128 {
    let clamp = |x: i128| x.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
    i128::from(rescale(clamp(n), clamp(v), clamp(d)))
}

impl Seg {
    pub const fn new(a: Vector2I, b: Vector2I) -> Seg {
        Seg { a, b }
    }

    /// `Intersect( aSeg, false, false )`: where this segment crosses `other`, if it does.
    pub fn intersect(&self, other: &Seg) -> Option<Vector2I> {
        self.intersects(other)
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
            let use_x_axis = dir1.0.abs() >= dir1.1.abs();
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

        let start = wide(other.a);
        let x = start.0 + rescale_wide(param1_num, dir2.0, determinant);
        let y = start.1 + rescale_wide(param1_num, dir2.1, determinant);
        let range = i128::from(i32::MIN)..=i128::from(i32::MAX);
        if !range.contains(&x) || !range.contains(&y) {
            return None;
        }
        Some(Vector2I::new(x as i32, y as i32))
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
        let ab = (
            i64::from(self.b.x) - i64::from(self.a.x),
            i64::from(self.b.y) - i64::from(self.a.y),
        );
        let ap = (
            i64::from(p.x) - i64::from(self.a.x),
            i64::from(p.y) - i64::from(self.a.y),
        );
        let e = i128::from(ap.0) * i128::from(ab.0) + i128::from(ap.1) * i128::from(ab.1);
        let sq = |v: (i64, i64)| {
            (i128::from(v.0) * i128::from(v.0) + i128::from(v.1) * i128::from(v.1))
                .min(i128::from(i64::MAX)) as i64
        };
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

    #[test]
    fn a_point_near_the_segment_is_contained() {
        let s = Seg::new(v(0, 0), v(10, 0));
        assert!(s.contains(v(5, 1)));
        assert!(!s.contains(v(5, 2)));
        assert_eq!(s.line_project(v(3, 7)), v(3, 0));
    }
}
