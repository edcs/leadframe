// Ported from KiCad: libs/kimath/include/math/vector2d.h, libs/kimath/src/trigo.cpp (RotatePoint) @ 2608f6001b
// Deliberate differences: Only VECTOR2I, with the operators needed by board code; i32 arithmetic wraps explicitly where C++ ints would overflow.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `VECTOR2I` and `RotatePoint`.

use crate::angle::EdaAngle;
use crate::units::ki_round;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Vector2I {
    pub x: i32,
    pub y: i32,
}

impl Vector2I {
    pub const fn new(x: i32, y: i32) -> Self {
        Vector2I { x, y }
    }

    /// Port of `RotatePoint( int*, int*, const EDA_ANGLE& )`: rotates about the origin,
    /// counter-clockwise on screen with Y pointing down.
    pub fn rotate(&self, angle: EdaAngle) -> Vector2I {
        let angle = angle.normalized();

        // Cheap and dirty optimisations for 0, 90, 180 and 270 degrees.
        if angle == EdaAngle::ANGLE_0 {
            *self
        } else if angle == EdaAngle::ANGLE_90 {
            Vector2I::new(self.y, self.x.wrapping_neg())
        } else if angle == EdaAngle::ANGLE_180 {
            Vector2I::new(self.x.wrapping_neg(), self.y.wrapping_neg())
        } else if angle == EdaAngle::ANGLE_270 {
            Vector2I::new(self.y.wrapping_neg(), self.x)
        } else {
            let sinus = angle.sin();
            let cosinus = angle.cos();
            let (x, y) = (f64::from(self.x), f64::from(self.y));
            Vector2I::new(
                ki_round(y * sinus + x * cosinus),
                ki_round(y * cosinus - x * sinus),
            )
        }
    }

    /// Port of `RotatePoint( int*, int*, int cx, int cy, angle )`.
    pub fn rotate_about(&self, center: Vector2I, angle: EdaAngle) -> Vector2I {
        let rel = Vector2I::new(self.x.wrapping_sub(center.x), self.y.wrapping_sub(center.y))
            .rotate(angle);
        Vector2I::new(rel.x.wrapping_add(center.x), rel.y.wrapping_add(center.y))
    }
}

impl std::ops::Add for Vector2I {
    type Output = Vector2I;
    fn add(self, rhs: Vector2I) -> Vector2I {
        Vector2I::new(self.x.wrapping_add(rhs.x), self.y.wrapping_add(rhs.y))
    }
}

impl std::ops::Sub for Vector2I {
    type Output = Vector2I;
    fn sub(self, rhs: Vector2I) -> Vector2I {
        Vector2I::new(self.x.wrapping_sub(rhs.x), self.y.wrapping_sub(rhs.y))
    }
}

impl std::ops::Neg for Vector2I {
    type Output = Vector2I;
    fn neg(self) -> Vector2I {
        Vector2I::new(self.x.wrapping_neg(), self.y.wrapping_neg())
    }
}
