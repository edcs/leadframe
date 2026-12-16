// Ported from KiCad: libs/kimath/include/geometry/circle.h, libs/kimath/src/geometry/circle.cpp (Contains, Intersect( const SEG& ), IntersectLine), libs/kimath/include/geometry/shape.h (MIN_PRECISION_IU) @ 2608f6001b
// Deliberate differences: only the queries a dimension's leader needs. `Contains` is the non-const overload, which compares the rounded distance from the centre with the radius.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `CIRCLE`: a centre and a radius.

use crate::seg::Seg;
use crate::units::rounded_hypot;
use crate::vector::Vector2I;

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
}
