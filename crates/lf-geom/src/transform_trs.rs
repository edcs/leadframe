// Ported from KiCad: libs/kimath/src/geometry/transform_trs.cpp, libs/kimath/include/geometry/transform_trs.h, libs/kimath/src/trigo.cpp (RotatePoint( double*, double*, const EDA_ANGLE& )) @ 2608f6001b
// Deliberate differences: `RescaleAround` is left out; nothing in a board file needs it. A point in doubles is a plain `(f64, f64)` pair, as Leadframe has no VECTOR2D.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `TRANSFORM_TRS`: the translate, rotate and scale that places a footprint's library-frame
//! children on the board.

use crate::angle::EdaAngle;
use crate::units::ki_round;
use crate::vector::Vector2I;

/// `RotatePoint( double*, double*, const EDA_ANGLE& )`: rotates about the origin, with the
/// exact cases for 0, 90, 180 and 270 degrees.
pub fn rotate_point_f64(x: f64, y: f64, angle: EdaAngle) -> (f64, f64) {
    let angle = angle.normalized();

    // Cheap and dirty optimizations for 0, 90, 180, and 270 degrees.
    if angle == EdaAngle::ANGLE_0 {
        (x, y)
    } else if angle == EdaAngle::ANGLE_90 {
        (y, -x)
    } else if angle == EdaAngle::ANGLE_180 {
        (-x, -y)
    } else if angle == EdaAngle::ANGLE_270 {
        (-y, x)
    } else {
        let sinus = angle.sin();
        let cosinus = angle.cos();
        (y * sinus + x * cosinus, y * cosinus - x * sinus)
    }
}

/// Composing and decomposing a rotation can leave a scale one unit in the last place off.
fn same_scale(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * a.abs().max(b.abs())
}

/// `TRANSFORM_TRS`: scale, then rotate, then translate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TransformTrs {
    pub translate: Vector2I,
    pub rotate: EdaAngle,
    pub scale_x: f64,
    pub scale_y: f64,
}

impl Default for TransformTrs {
    /// The identity.
    fn default() -> Self {
        TransformTrs {
            translate: Vector2I::default(),
            rotate: EdaAngle::ANGLE_0,
            scale_x: 1.0,
            scale_y: 1.0,
        }
    }
}

impl TransformTrs {
    /// `Apply( const VECTOR2D& )`.
    pub fn apply_f64(&self, x: f64, y: f64) -> (f64, f64) {
        let (rx, ry) = rotate_point_f64(x * self.scale_x, y * self.scale_y, self.rotate);
        (
            rx + f64::from(self.translate.x),
            ry + f64::from(self.translate.y),
        )
    }

    /// `Apply( const VECTOR2I& )`: library frame to board frame.
    pub fn apply(&self, p: Vector2I) -> Vector2I {
        let (x, y) = self.apply_f64(f64::from(p.x), f64::from(p.y));
        Vector2I::new(ki_round(x), ki_round(y))
    }

    /// `InverseApply( const VECTOR2D& )`.
    pub fn inverse_apply_f64(&self, x: f64, y: f64) -> (f64, f64) {
        let (sx, sy) = (
            x - f64::from(self.translate.x),
            y - f64::from(self.translate.y),
        );
        let (rx, ry) = rotate_point_f64(sx, sy, -self.rotate);
        (rx / self.scale_x, ry / self.scale_y)
    }

    /// `InverseApply( const VECTOR2I& )`: board frame to library frame.
    pub fn inverse_apply(&self, p: Vector2I) -> Vector2I {
        let (x, y) = self.inverse_apply_f64(f64::from(p.x), f64::from(p.y));
        Vector2I::new(ki_round(x), ki_round(y))
    }

    /// `IsIdentity`.
    pub fn is_identity(&self) -> bool {
        self.translate == Vector2I::default() && self.rotate.0 == 0.0 && self.has_unit_scale()
    }

    /// `IsUniformScale`.
    pub fn is_uniform_scale(&self) -> bool {
        same_scale(self.scale_x, self.scale_y)
    }

    /// `HasUnitScale`.
    pub fn has_unit_scale(&self) -> bool {
        same_scale(self.scale_x, 1.0) && same_scale(self.scale_y, 1.0)
    }

    fn linear_scale(&self) -> f64 {
        if self.is_uniform_scale() {
            self.scale_x
        } else {
            (self.scale_x + self.scale_y) / 2.0
        }
    }

    /// `ApplyLinearScale`.
    pub fn apply_linear_scale(&self, length: f64) -> f64 {
        length * self.linear_scale()
    }

    /// `InverseApplyLinearScale`.
    pub fn inverse_apply_linear_scale(&self, length: f64) -> f64 {
        length / self.linear_scale()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trs(x: i32, y: i32, deg: f64) -> TransformTrs {
        TransformTrs {
            translate: Vector2I::new(x, y),
            rotate: EdaAngle(deg),
            ..TransformTrs::default()
        }
    }

    #[test]
    fn default_is_identity() {
        assert!(TransformTrs::default().is_identity());
        let p = Vector2I::new(123, -456);
        assert_eq!(TransformTrs::default().apply(p), p);
        assert_eq!(TransformTrs::default().inverse_apply(p), p);
    }

    #[test]
    fn cardinal_rotations_are_exact() {
        // A quarter turn takes +x to -y on screen, as `RotatePoint` does.
        let t = trs(1000, 2000, 90.0);
        assert_eq!(t.apply(Vector2I::new(10, 0)), Vector2I::new(1000, 1990));
        assert_eq!(
            t.inverse_apply(Vector2I::new(1000, 1990)),
            Vector2I::new(10, 0)
        );
        let t = trs(0, 0, -90.0);
        assert_eq!(t.apply(Vector2I::new(10, 0)), Vector2I::new(0, 10));
        let t = trs(0, 0, 180.0);
        assert_eq!(t.apply(Vector2I::new(10, 5)), Vector2I::new(-10, -5));
    }

    #[test]
    fn scale_comes_before_rotation() {
        let t = TransformTrs {
            translate: Vector2I::new(5, 5),
            rotate: EdaAngle(90.0),
            scale_x: 2.0,
            scale_y: 3.0,
        };
        // (10, 10) scales to (20, 30), turns to (30, -20), then moves.
        assert_eq!(t.apply(Vector2I::new(10, 10)), Vector2I::new(35, -15));
        assert_eq!(
            t.inverse_apply(Vector2I::new(35, -15)),
            Vector2I::new(10, 10)
        );
        assert!(!t.is_uniform_scale());
        assert_eq!(t.apply_linear_scale(10.0), 25.0);
        assert_eq!(t.inverse_apply_linear_scale(25.0), 10.0);
    }

    #[test]
    fn a_round_trip_at_an_odd_angle_can_drift() {
        // Rounding to whole units on the way out and back can move a point by one unit; the
        // file writer keeps KiCad's drift rather than hiding it.
        let t = trs(0, 0, 33.0);
        let p = Vector2I::new(1_234_567, -7_654_321);
        let back = t.inverse_apply(t.apply(p));
        assert!((back.x - p.x).abs() <= 1 && (back.y - p.y).abs() <= 1);
    }
}
