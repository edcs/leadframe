// Ported from KiCad: libs/kimath/include/geometry/circle.h, libs/kimath/src/geometry/circle.cpp (Contains, Intersect( const SEG& ), IntersectLine, NearestPoint, FurthestPoint, Intersect( const CIRCLE& )), libs/kimath/include/geometry/shape_circle.h (Collide( SEG )), libs/kimath/include/geometry/shape.h (MIN_PRECISION_IU) @ 2608f6001b
// Deliberate differences: only the queries a dimension's leader needs. `Contains` is the non-const overload, which compares the rounded distance from the centre with the radius. `Collide( SEG )` is the clearance-0 test, and `Intersect( CIRCLE )` works its sums in 128 bits.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `CIRCLE`: a centre and a radius.

use crate::arc::vec_angle;
use crate::seg::{Seg, int_sq, narrow};
use crate::units::{ki_round, rounded_hypot};
use crate::vector::{Vector2I, diff_i64, pt_dist_sq};

/// `SHAPE::MIN_PRECISION_IU`.
const MIN_PRECISION_IU: i64 = 4;

/// `CIRCLE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Circle {
    pub center: Vector2I,
    pub radius: i32,
}

impl Circle {
    pub const fn new(center: Vector2I, radius: i32) -> Circle {
        Circle { center, radius }
    }

    /// `Contains`: whether `p` is strictly inside the circle.
    pub fn contains(&self, p: Vector2I) -> bool {
        (p - self.center).euclidean_norm() < self.radius
    }

    /// `Intersect( const SEG& )`: where the circle crosses the segment.
    pub fn intersect(&self, seg: &Seg) -> Vec<Vector2I> {
        self.intersect_line(seg)
            .into_iter()
            .filter(|p| seg.contains(*p))
            .collect()
    }

    /// `IntersectLine`: where the circle crosses the line through `line`. A line within
    /// `MIN_PRECISION_IU` of touching it touches it once.
    pub fn intersect_line(&self, line: &Seg) -> Vec<Vector2I> {
        let m = line.line_project(self.center);
        let om_dist = rounded_hypot(
            i64::from(m.x) - i64::from(self.center.x),
            i64::from(m.y) - i64::from(self.center.y),
        )
        .min(i64::MAX as u64) as i64;
        let radius = i64::from(self.radius);
        if om_dist > radius + MIN_PRECISION_IU {
            return Vec::new();
        }
        if om_dist >= radius - MIN_PRECISION_IU {
            return vec![m];
        }
        let m_to_1 = ((radius * radius - om_dist * om_dist) as f64).sqrt() as i32;
        let v = (line.b - line.a).resize(m_to_1);
        vec![v + m, -v + m]
    }
}

impl Circle {
    /// `NearestPoint( VECTOR2I )`: the point of the circle nearest to `p`.
    pub fn nearest_point(&self, p: Vector2I) -> Vector2I {
        let mut v = p - self.center;
        if v.x == 0 && v.y == 0 {
            v.x = 1;
        }
        v.resize(self.radius) + self.center
    }

    /// `FurthestPoint( VECTOR2I )`: the point of the circle furthest from `p`.
    pub fn furthest_point(&self, p: Vector2I) -> Vector2I {
        let mut v = self.center - p;
        if v.x == 0 && v.y == 0 {
            v.x = 1;
        }
        v.resize(self.radius) + self.center
    }

    /// `Intersect( const CIRCLE& )`: where the two circles cross. Circles with one centre
    /// have no crossing.
    pub fn intersect_circle(&self, other: &Circle) -> Vec<Vector2I> {
        let v = diff_i64(other.center, self.center);
        let d = i128::from(rounded_hypot(v.0, v.1));
        let (r1, r2) = (i128::from(self.radius), i128::from(other.radius));
        if d > r1 + r2 || d < (r1 - r2).abs() || d == 0 {
            return Vec::new();
        }
        let x = (d * d + r1 * r1 - r2 * r2) / (2 * d);
        let r1_sq_minus_x_sq = r1 * r1 - x * x;
        if r1_sq_minus_x_sq < 0 {
            return Vec::new();
        }
        let y = i128::from(ki_round((r1_sq_minus_x_sq as f64).sqrt()));
        let rot = vec_angle(v);
        let at = |x: i128, y: i128| {
            let clamp =
                |v: i128| narrow(v.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64);
            Vector2I::new(clamp(x), clamp(y)).rotate(-rot) + self.center
        };
        let mut out = vec![at(x, y)];
        if y != 0 {
            out.push(at(x, -y));
        }
        out
    }

    /// `SHAPE_CIRCLE::Collide( SEG, aClearance )`: whether the segment comes closer to the
    /// centre than `radius + clearance`, or reaches it.
    pub fn collides_seg(&self, seg: &Seg, clearance: i32) -> bool {
        let min_dist = clearance.wrapping_add(self.radius);
        let dist_sq = pt_dist_sq(seg.nearest_point(self.center), self.center);
        dist_sq == 0 || dist_sq < int_sq(min_dist)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_through_the_centre_crosses_twice() {
        let c = Circle::new(Vector2I::new(0, 0), 100);
        let seg = Seg::new(Vector2I::new(-200, 0), Vector2I::new(50, 0));
        assert_eq!(
            c.intersect_line(&seg),
            vec![Vector2I::new(100, 0), Vector2I::new(-100, 0)]
        );
        assert_eq!(c.intersect(&seg), vec![Vector2I::new(-100, 0)]);
        assert!(c.contains(Vector2I::new(99, 0)));
        assert!(!c.contains(Vector2I::new(100, 0)));
    }

    #[test]
    fn two_circles_cross_at_the_two_points_between_them() {
        let a = Circle::new(Vector2I::new(0, 0), 5);
        let b = Circle::new(Vector2I::new(8, 0), 5);
        assert_eq!(
            a.intersect_circle(&b),
            vec![Vector2I::new(4, 3), Vector2I::new(4, -3)]
        );
        let up = Circle::new(Vector2I::new(0, 8), 5);
        let mut points = a.intersect_circle(&up);
        points.sort_by_key(|p| p.x);
        assert_eq!(points, vec![Vector2I::new(-3, 4), Vector2I::new(3, 4)]);
        // Circles that do not meet, or share a centre, cross nowhere.
        assert!(
            a.intersect_circle(&Circle::new(Vector2I::new(20, 0), 5))
                .is_empty()
        );
        assert!(
            a.intersect_circle(&Circle::new(Vector2I::new(0, 0), 3))
                .is_empty()
        );
    }

    #[test]
    fn circles_whose_squares_pass_64_bits_still_cross() {
        // Centres 4e9 apart, radii i32::MAX: the squares add up past i64. Halfway between them
        // the chord is sqrt( r^2 - 2e9^2 ) = 782103583 either side of the axis.
        let r = i32::MAX;
        let a = Circle::new(Vector2I::new(-2_000_000_000, 0), r);
        let b = Circle::new(Vector2I::new(2_000_000_000, 0), r);
        assert_eq!(
            a.intersect_circle(&b),
            vec![
                Vector2I::new(0, 782_103_583),
                Vector2I::new(0, -782_103_583)
            ]
        );
    }
}
