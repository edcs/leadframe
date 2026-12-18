// Ported from KiCad: none (Leadframe's floating-point functions)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The floating-point functions the geometry uses, from the `libm` crate on every target.
//!
//! The standard library's `sin`, `hypot` and the like call the platform's maths library, glibc
//! or macOS's on the server and Rust's own port of musl in the browser. They may differ in the
//! last bit, and a rounded point a bit apart can be a nanometre apart. These give the same bits
//! everywhere, so the server and the browser find the same contacts and missing connections.
//! `clippy.toml` in the crates that use them bars the standard library's versions.
//!
//! Square roots, rounding and the four operations are exact in IEEE 754, so they need no
//! stand-in.

pub fn sin(x: f64) -> f64 {
    libm::sin(x)
}

pub fn cos(x: f64) -> f64 {
    libm::cos(x)
}

/// `(sin(x), cos(x))`.
pub fn sin_cos(x: f64) -> (f64, f64) {
    libm::sincos(x)
}

pub fn tan(x: f64) -> f64 {
    libm::tan(x)
}

pub fn acos(x: f64) -> f64 {
    libm::acos(x)
}

/// The angle of the point `(x, y)`, as `y.atan2(x)`.
pub fn atan2(y: f64, x: f64) -> f64 {
    libm::atan2(y, x)
}

/// `sqrt(x² + y²)` without undue overflow, as `x.hypot(y)`.
pub fn hypot(x: f64, y: f64) -> f64 {
    libm::hypot(x, y)
}

/// `x` to the power `y`, as `x.powf(y)`.
pub fn pow(x: f64, y: f64) -> f64 {
    libm::pow(x, y)
}

#[cfg(test)]
#[allow(clippy::disallowed_methods)] // Compared with the standard library's.
mod tests {
    use super::*;

    #[test]
    fn they_are_the_usual_functions() {
        let close = |a: f64, b: f64| (a - b).abs() <= 1e-15 * b.abs().max(1.0);
        for x in [-3.0, -1.0, -0.25, 0.0, 0.3, 1.0, 2.5, 100.0] {
            assert!(close(sin(x), x.sin()), "sin {x}");
            assert!(close(cos(x), x.cos()), "cos {x}");
            assert_eq!(sin_cos(x), (sin(x), cos(x)), "sin_cos {x}");
            assert!(close(tan(x), x.tan()), "tan {x}");
            assert!(close(atan2(x, 0.7), x.atan2(0.7)), "atan2 {x}");
            assert!(close(hypot(x, 4.0), x.hypot(4.0)), "hypot {x}");
            assert!(close(pow(x.abs(), 0.25), x.abs().powf(0.25)), "pow {x}");
        }
        for x in [-1.0, -0.5, 0.0, 0.5, 1.0] {
            assert!(close(acos(x), x.acos()), "acos {x}");
        }
    }
}
