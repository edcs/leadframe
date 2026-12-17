// Ported from KiCad: libs/kimath/include/math/vector2d.h (with operator/( double ), Resize, EuclideanNorm, SquaredEuclideanNorm, SquaredDistance), libs/kimath/src/trigo.cpp (RotatePoint) @ 2608f6001b
// Deliberate differences: Only VECTOR2I, with the operators needed by board code; i32 arithmetic wraps explicitly where C++ ints would overflow.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `VECTOR2I` and `RotatePoint`.

use crate::angle::EdaAngle;
use crate::units::{ki_round, rescale, rounded_hypot};

/// `VECTOR2I::SquaredDistance`, held at the top of the 64-bit range.
pub(crate) fn pt_dist_sq(a: Vector2I, b: Vector2I) -> i64 {
    let dx = i128::from(a.x) - i128::from(b.x);
    let dy = i128::from(a.y) - i128::from(b.y);
    (dx * dx + dy * dy).min(i128::from(i64::MAX)) as i64
}

/// `a - b` in 64 bits, where the `int` subtraction could wrap.
pub(crate) fn diff_i64(a: Vector2I, b: Vector2I) -> (i64, i64) {
    (
        i64::from(a.x) - i64::from(b.x),
        i64::from(a.y) - i64::from(b.y),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Vector2I {
    pub x: i32,
    pub y: i32,
}

impl Vector2I {
    pub const fn new(x: i32, y: i32) -> Self {
        Vector2I { x, y }
    }

    /// `VECTOR2I::operator/( double )`: each axis divided and rounded by `KiROUND`, so
    /// `size / 2` of an odd size rounds away from zero.
    pub fn div_round(&self, factor: f64) -> Vector2I {
        Vector2I::new(
            ki_round(f64::from(self.x) / factor),
            ki_round(f64::from(self.y) / factor),
        )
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

    /// `VECTOR2I::EuclideanNorm`: the length, rounded to the nearest integer and capped at
    /// `i32::MAX`.
    pub fn euclidean_norm(&self) -> i32 {
        rounded_hypot(i64::from(self.x), i64::from(self.y)).min(i32::MAX as u64) as i32
    }

    /// `VECTOR2I::SquaredEuclideanNorm`, in the extended type.
    pub fn squared_euclidean_norm(&self) -> i64 {
        let (x, y) = (i64::from(self.x), i64::from(self.y));
        x * x + y * y
    }

    /// `VECTOR2I::Resize`: the vector in the same direction with length `new_length`; a
    /// negative length turns it round. The zero vector stays zero.
    pub fn resize(&self, new_length: i32) -> Vector2I {
        if self.x == 0 && self.y == 0 {
            return Vector2I::default();
        }
        let (new_x, new_y) = if self.x.abs() == self.y.abs() {
            let n = f64::from(new_length.abs()) * std::f64::consts::FRAC_1_SQRT_2;
            (n, n)
        } else {
            let x_sq = i64::from(self.x) * i64::from(self.x);
            let y_sq = i64::from(self.y) * i64::from(self.y);
            let l_sq = x_sq + y_sq;
            let len_sq = i64::from(new_length) * i64::from(new_length);
            (
                (rescale(len_sq, x_sq, l_sq) as f64).sqrt(),
                (rescale(len_sq, y_sq, l_sq) as f64).sqrt(),
            )
        };
        let s = i32::from(new_length > 0) - i32::from(new_length < 0);
        let signed = |neg: bool, v: f64| if neg { -ki_round(v) } else { ki_round(v) };
        Vector2I::new(
            signed(self.x < 0, new_x).wrapping_mul(s),
            signed(self.y < 0, new_y).wrapping_mul(s),
        )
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
