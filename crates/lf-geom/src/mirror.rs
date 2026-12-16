// Ported from KiCad: include/core/mirror.h (FLIP_DIRECTION, MIRRORVAL, MIRROR, MIRROR_AXIS), libs/kimath/src/geometry/shape_line_chain.cpp (SHAPE_LINE_CHAIN::Mirror( const VECTOR2I&, FLIP_DIRECTION )), libs/kimath/src/geometry/shape_arc.cpp (SHAPE_ARC::Mirror( const VECTOR2I&, FLIP_DIRECTION )), libs/kimath/src/geometry/shape_poly_set.cpp (SHAPE_POLY_SET::Mirror( const VECTOR2I&, FLIP_DIRECTION )) @ 2608f6001b
// Deliberate differences: an arc keeps its three points and no cached centre, so `update_values` has nothing to refresh, and a polygon set keeps no triangulation to cache again.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Mirroring about an axis-aligned line, as flipping an item to the other side does.

use crate::angle::EdaAngle;
use crate::poly::{ShapeArc, ShapeLineChain, ShapePolySet};
use crate::vector::Vector2I;

/// `FLIP_DIRECTION`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlipDirection {
    /// Flip left to right (around the Y axis).
    LeftRight,
    /// Flip top to bottom (around the X axis).
    TopBottom,
}

/// `MIRRORVAL`: the mirror of `point` about `mirror_ref`.
pub fn mirror_val(point: i32, mirror_ref: i32) -> i32 {
    -(point - mirror_ref) + mirror_ref
}

/// `MIRROR( VECTOR2I&, const VECTOR2I&, FLIP_DIRECTION )`.
pub fn mirror_point(point: Vector2I, mirror_ref: Vector2I, direction: FlipDirection) -> Vector2I {
    match direction {
        FlipDirection::LeftRight => Vector2I::new(mirror_val(point.x, mirror_ref.x), point.y),
        FlipDirection::TopBottom => Vector2I::new(point.x, mirror_val(point.y, mirror_ref.y)),
    }
}

/// `MIRROR_AXIS( FLIP_DIRECTION )`: the angle of the axis of reflection.
pub fn mirror_axis(direction: FlipDirection) -> EdaAngle {
    match direction {
        FlipDirection::LeftRight => EdaAngle::ANGLE_90,
        FlipDirection::TopBottom => EdaAngle::ANGLE_0,
    }
}

impl ShapeArc {
    /// `SHAPE_ARC::Mirror( const VECTOR2I&, FLIP_DIRECTION )`.
    pub fn mirror(&mut self, reference: Vector2I, direction: FlipDirection) {
        match direction {
            FlipDirection::LeftRight => {
                self.start.x = -self.start.x + 2 * reference.x;
                self.end.x = -self.end.x + 2 * reference.x;
                self.mid.x = -self.mid.x + 2 * reference.x;
            }
            FlipDirection::TopBottom => {
                self.start.y = -self.start.y + 2 * reference.y;
                self.end.y = -self.end.y + 2 * reference.y;
                self.mid.y = -self.mid.y + 2 * reference.y;
            }
        }
    }
}

impl ShapeLineChain {
    /// `SHAPE_LINE_CHAIN::Mirror( const VECTOR2I&, FLIP_DIRECTION )`: every point, and every
    /// arc as an arc.
    pub fn mirror(&mut self, reference: Vector2I, direction: FlipDirection) {
        for pt in &mut self.points {
            match direction {
                FlipDirection::LeftRight => pt.x = -pt.x + 2 * reference.x,
                FlipDirection::TopBottom => pt.y = -pt.y + 2 * reference.y,
            }
        }
        for arc in &mut self.arcs {
            arc.mirror(reference, direction);
        }
    }
}

impl ShapePolySet {
    /// `SHAPE_POLY_SET::Mirror( const VECTOR2I&, FLIP_DIRECTION )`.
    pub fn mirror(&mut self, reference: Vector2I, direction: FlipDirection) {
        for poly in &mut self.polys {
            for path in poly {
                path.mirror(reference, direction);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: i32, y: i32) -> Vector2I {
        Vector2I::new(x, y)
    }

    #[test]
    fn a_point_mirrors_about_the_reference_on_one_axis() {
        assert_eq!(
            mirror_point(v(3, 5), v(1, 1), FlipDirection::TopBottom),
            v(3, -3)
        );
        assert_eq!(
            mirror_point(v(3, 5), v(1, 1), FlipDirection::LeftRight),
            v(-1, 5)
        );
        assert_eq!(mirror_axis(FlipDirection::LeftRight), EdaAngle::ANGLE_90);
    }

    #[test]
    fn a_chain_mirrors_its_points_and_its_arcs() {
        let mut chain = ShapeLineChain::from_points(vec![v(0, 1), v(2, 3)], true);
        chain.append_arc(ShapeArc {
            start: v(2, 3),
            mid: v(3, 4),
            end: v(4, 3),
            width: 0,
        });
        let mut set = ShapePolySet::new();
        set.add_outline(chain);
        set.mirror(v(0, 0), FlipDirection::TopBottom);
        let chain = set.outline(0);
        assert_eq!(chain.points[0], v(0, -1));
        assert_eq!(chain.arcs[0].mid, v(3, -4));
        assert_eq!(chain.arcs[0].start, v(2, -3));
    }
}
