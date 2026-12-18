// Ported from KiCad: libs/kimath/include/bezier_curves.h (BEZIER<double>: PointAt, Split, SubCurve), libs/kimath/src/bezier_curves.cpp (BEZIER_POLY: GetPoly, isFlat, isNaN, eval, getQuadPoly, getCubicPoly, cubicParabolicApprox, recursiveSegmentation, subdivide, numberOfInflectionPoints, findInflectionPoints, thirdControlPointDeviation, approx_int, approx_inv_int) @ 2608f6001b
// Deliberate differences: only the points, not the class around them, and `BEZIER` is `double` only. A `double` cast to `int` (the segment count of a quadratic) saturates where the C++ leaves it undefined, and a NaN gives 0. The debug trace is dropped.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `BEZIER_POLY`: a quadratic or cubic Bezier curve as a polyline.

use crate::maths;
use crate::units::ki_round;
use crate::vector::Vector2I;

type V2 = (f64, f64);

fn sub(a: V2, b: V2) -> V2 {
    (a.0 - b.0, a.1 - b.1)
}

fn add(a: V2, b: V2) -> V2 {
    (a.0 + b.0, a.1 + b.1)
}

fn scale(k: f64, a: V2) -> V2 {
    (k * a.0, k * a.1)
}

fn dot(a: V2, b: V2) -> f64 {
    a.0 * b.0 + a.1 * b.1
}

fn cross(a: V2, b: V2) -> f64 {
    a.0 * b.1 - a.1 * b.0
}

fn norm_sq(a: V2) -> f64 {
    a.0 * a.0 + a.1 * a.1
}

fn norm(a: V2) -> f64 {
    norm_sq(a).sqrt()
}

fn approx_int(x: f64) -> f64 {
    let d = 0.6744897501960817_f64;
    let d4 = d * d * d * d;
    x / (1.0 - d + maths::pow(d4 + x * x * 0.25, 0.25))
}

fn approx_inv_int(x: f64) -> f64 {
    let p = 0.39538816_f64;
    x * (1.0 - p + (p * p + 0.25 * x * x).sqrt())
}

/// `BEZIER_POLY`: the control points of a quadratic (three) or cubic (four) curve.
#[derive(Debug, Clone, PartialEq)]
pub struct BezierPoly {
    ctrl: Vec<V2>,
}

impl BezierPoly {
    /// `BEZIER_POLY( start, ctrl1, ctrl2, end )`.
    pub fn cubic(start: Vector2I, c1: Vector2I, c2: Vector2I, end: Vector2I) -> BezierPoly {
        BezierPoly::from_points(&[start, c1, c2, end])
    }

    /// `BEZIER_POLY( const std::vector<VECTOR2I>& )`.
    pub fn from_points(points: &[Vector2I]) -> BezierPoly {
        BezierPoly {
            ctrl: points
                .iter()
                .map(|p| (f64::from(p.x), f64::from(p.y)))
                .collect(),
        }
    }

    /// `BEZIER_POLY( const std::vector<VECTOR2D>& )`.
    pub fn from_doubles(points: Vec<(f64, f64)>) -> BezierPoly {
        BezierPoly { ctrl: points }
    }

    /// `GetPoly( std::vector<VECTOR2I>&, int )`: the points, each rounded.
    pub fn get_poly(&self, max_error: i32) -> Vec<Vector2I> {
        self.get_poly_f64(f64::from(max_error))
            .into_iter()
            .map(|p| Vector2I::new(ki_round(p.0), ki_round(p.1)))
            .collect()
    }

    /// `GetPoly( std::vector<VECTOR2D>&, double )`. An error of zero or less is 10.
    pub fn get_poly_f64(&self, max_error: f64) -> Vec<(f64, f64)> {
        let max_error = if max_error <= 0.0 { 10.0 } else { max_error };
        let mut out = Vec::new();
        match self.ctrl.len() {
            3 => self.quad_poly(&mut out, max_error),
            4 => self.cubic_poly(&mut out, max_error),
            _ => {}
        }
        out
    }

    fn is_nan(&self) -> bool {
        self.ctrl.iter().any(|p| p.0.is_nan() || p.1.is_nan())
    }

    fn is_flat(&self, max_error: f64) -> bool {
        let c = &self.ctrl;
        if c.len() == 3 {
            let d21 = sub(c[1], c[0]);
            let d31 = sub(c[2], c[0]);
            let t = dot(d21, d31) / norm_sq(d31);
            // `std::min( std::max( t, 0.0 ), 1.0 )`, which a NaN passes through.
            let low = if t < 0.0 { 0.0 } else { t };
            let u = if 1.0 < low { 1.0 } else { low };
            let p = add(c[0], scale(u, d31));
            let delta = sub(c[1], p);
            return 0.5 * norm(delta) <= max_error;
        }
        if c.len() == 4 {
            let delta = sub(c[3], c[0]);
            let d21 = sub(c[1], c[0]);
            let d31 = sub(c[2], c[0]);
            let cross1 = cross(delta, d21);
            let cross2 = cross(delta, d31);
            let inv_delta_sq = 1.0 / norm_sq(delta);
            let d1 = (cross1 * cross1) * inv_delta_sq;
            let d2 = (cross2 * cross2) * inv_delta_sq;
            let factor = if cross1 * cross2 > 0.0 {
                3.0 / 4.0
            } else {
                4.0 / 9.0
            };
            let f2 = factor * factor;
            let tol = max_error * max_error;
            return d1 * f2 <= tol && d2 * f2 <= tol;
        }
        false
    }

    fn eval(&self, t: f64) -> V2 {
        let c = &self.ctrl;
        let omt = 1.0 - t;
        let omt2 = omt * omt;
        if c.len() == 3 {
            add(
                add(scale(omt2, c[0]), scale(2.0 * omt * t, c[1])),
                scale(t * t, c[2]),
            )
        } else if c.len() == 4 {
            let omt3 = omt * omt2;
            let t2 = t * t;
            let t3 = t * t2;
            add(
                add(
                    add(scale(omt3, c[0]), scale(3.0 * t * omt2, c[1])),
                    scale(3.0 * t2 * omt, c[2]),
                ),
                scale(t3, c[3]),
            )
        } else {
            (0.0, 0.0)
        }
    }

    fn quad_poly(&self, out: &mut Vec<V2>, max_error: f64) {
        let c = &self.ctrl;
        let ddx = 2.0 * c[1].0 - c[0].0 - c[2].0;
        let ddy = 2.0 * c[1].1 - c[0].1 - c[2].1;
        let u0 = (c[1].0 - c[0].0) * ddx + (c[1].1 - c[0].1) * ddy;
        let u2 = (c[2].0 - c[1].0) * ddx + (c[2].1 - c[1].1) * ddy;
        let cross = (c[2].0 - c[0].0) * ddy - (c[2].1 - c[0].1) * ddx;
        let x0 = u0 / cross;
        let x2 = u2 / cross;
        let scale = cross.abs() / (maths::hypot(ddx, ddy) * (x2 - x0).abs());

        let a0 = approx_int(x0);
        let a2 = approx_int(x2);
        let n = (0.5 * (a2 - a0).abs() * (scale / max_error).sqrt()).ceil() as i32;
        let v0 = approx_inv_int(a0);
        let v2 = approx_inv_int(a2);

        out.push(c[0]);
        for ii in 0..n {
            let u = approx_inv_int(a0 + (a2 - a0) * f64::from(ii) / f64::from(n));
            let t = (u - v0) / (v2 - v0);
            out.push(self.eval(t));
        }
        out.push(c[2]);
    }

    fn number_of_inflection_points(&self) -> i32 {
        let c = &self.ctrl;
        let d21 = sub(c[1], c[0]);
        let d32 = sub(c[2], c[1]);
        let d43 = sub(c[3], c[2]);
        let cross1 = cross(d21, d32) * cross(d32, d43);
        let cross2 = cross(d21, d32) * cross(d21, d43);
        if cross1 < 0.0 {
            return 1;
        } else if cross2 > 0.0 {
            return 0;
        }
        let b1 = dot(d21, d32) > 0.0;
        let b2 = dot(d32, d43) > 0.0;
        if b1 ^ b2 {
            return 0;
        }
        // The rare cases where there are potentially 2 or 0 inflection points.
        -1
    }

    fn third_control_point_deviation(&self) -> f64 {
        let c = &self.ctrl;
        let delta = sub(c[1], c[0]);
        let len_sq = norm_sq(delta);
        if len_sq < 1e-6 {
            return 0.0;
        }
        let len = len_sq.sqrt();
        let r = (c[1].1 - c[0].1) / len;
        let s = (c[0].0 - c[1].0) / len;
        let u = (c[1].0 * c[0].1 - c[0].0 * c[1].1) / len;
        (r * c[2].0 + s * c[2].1 + u).abs()
    }

    /// `subdivide` for a cubic: the left and right halves at `t`.
    fn subdivide(&self, t: f64) -> (BezierPoly, BezierPoly) {
        let c = &self.ctrl;
        let left_ctrl1 = add(c[0], scale(t, sub(c[1], c[0])));
        let tmp = add(c[1], scale(t, sub(c[2], c[1])));
        let left_ctrl2 = add(left_ctrl1, scale(t, sub(tmp, left_ctrl1)));
        let right_ctrl2 = add(c[2], scale(t, sub(c[3], c[2])));
        let right_ctrl1 = add(tmp, scale(t, sub(right_ctrl2, tmp)));
        let shared = add(left_ctrl2, scale(t, sub(right_ctrl1, left_ctrl2)));
        (
            BezierPoly {
                ctrl: vec![c[0], left_ctrl1, left_ctrl2, shared],
            },
            BezierPoly {
                ctrl: vec![shared, right_ctrl1, right_ctrl2, c[3]],
            },
        )
    }

    fn recursive_segmentation(&self, out: &mut Vec<V2>, threshold: f64) {
        let mut stack = vec![self.clone()];
        while let Some(bezier) = stack.last() {
            if bezier.ctrl[3] == bezier.ctrl[0] {
                // A zero length segment is dropped.
                stack.pop();
            } else if bezier.is_flat(threshold) {
                out.push(bezier.ctrl[3]);
                stack.pop();
            } else {
                let (left, right) = bezier.subdivide(0.5);
                let top = stack.len() - 1;
                stack[top] = right;
                stack.push(left);
            }
        }
    }

    fn find_inflection_points(&self) -> (i32, f64, f64) {
        let c = &self.ctrl;
        let a = (
            -c[0].0 + 3.0 * c[1].0 - 3.0 * c[2].0 + c[3].0,
            -c[0].1 + 3.0 * c[1].1 - 3.0 * c[2].1 + c[3].1,
        );
        let b = (
            3.0 * c[0].0 - 6.0 * c[1].0 + 3.0 * c[2].0,
            3.0 * c[0].1 - 6.0 * c[1].1 + 3.0 * c[2].1,
        );
        let cc = (-3.0 * c[0].0 + 3.0 * c[1].0, -3.0 * c[0].1 + 3.0 * c[1].1);

        let qa = 3.0 * cross(a, b);
        let qb = 3.0 * cross(a, cc);
        let qc = cross(b, cc);
        let r2 = qb * qb - 4.0 * qa * qc;

        if r2 >= 0.0 && qa != 0.0 {
            let r = r2.sqrt();
            let mut t1 = (-qb + r) / (2.0 * qa);
            let mut t2 = (-qb - r) / (2.0 * qa);
            if t1 > 0.0 && t1 < 1.0 && t2 > 0.0 && t2 < 1.0 {
                if t1 > t2 {
                    std::mem::swap(&mut t1, &mut t2);
                }
                return if t2 - t1 > 0.00001 {
                    (2, t1, t2)
                } else {
                    (1, t1, t2)
                };
            } else if t1 > 0.0 && t1 < 1.0 {
                return (1, t1, 0.0);
            } else if t2 > 0.0 && t2 < 1.0 {
                return (1, t2, 0.0);
            }
        }
        (0, 0.0, 0.0)
    }

    fn cubic_parabolic_approx(&self, out: &mut Vec<V2>, max_error: f64) {
        let mut c = self.clone();
        loop {
            if c.is_nan() {
                break;
            }
            if c.is_flat(max_error) {
                // The deviation satisfies the flatness criterion: store the last point.
                out.push(c.ctrl[3]);
                break;
            }
            let d = c.third_control_point_deviation();
            // A vanishing deviation yields no valid split parameter.
            if d == 0.0 {
                c.recursive_segmentation(out, max_error);
                break;
            }
            // Formula 2 in Hain et al.
            let t = 2.0 * (max_error / (3.0 * d)).sqrt();
            if t > 1.0 {
                c.recursive_segmentation(out, max_error);
                break;
            }
            let (first, second) = c.subdivide(t);
            // The first subsegment should have its deviation equal to the flatness.
            if first.is_flat(max_error) {
                out.push(first.ctrl[3]);
            } else {
                first.recursive_segmentation(out, max_error);
            }
            // Repeat for the left over subsegment.
            c = second;
        }
    }

    fn cubic_poly(&self, out: &mut Vec<V2>, max_error: f64) {
        out.push(self.ctrl[0]);

        if self.number_of_inflection_points() == 0 {
            self.cubic_parabolic_approx(out, max_error);
            return;
        }

        let (count, t1, _t2) = self.find_inflection_points();
        if count == 2 {
            let (sub1, tmp1) = self.subdivide(t1);
            sub1.cubic_parabolic_approx(out, max_error);

            let (found, u1, _u2) = tmp1.find_inflection_points();
            if found == 0 {
                out.push(tmp1.ctrl[3]);
                return;
            }
            let (sub2, sub3) = tmp1.subdivide(u1);
            sub2.recursive_segmentation(out, max_error);
            sub3.cubic_parabolic_approx(out, max_error);
        } else if count == 1 {
            let (sub1, sub2) = self.subdivide(t1);
            sub1.cubic_parabolic_approx(out, max_error);
            sub2.cubic_parabolic_approx(out, max_error);
        } else {
            self.cubic_parabolic_approx(out, max_error);
        }
    }
}

/// `BEZIER<double>`: a cubic curve by its four control points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bezier {
    pub start: (f64, f64),
    pub c1: (f64, f64),
    pub c2: (f64, f64),
    pub end: (f64, f64),
}

impl Bezier {
    /// `PointAt`: the point at `t`, which need not be in `[0, 1]`.
    pub fn point_at(&self, t: f64) -> (f64, f64) {
        let t2 = t * t;
        let t3 = t2 * t;
        let t_m1 = 1.0 - t;
        let t_m1_2 = t_m1 * t_m1;
        let t_m1_3 = t_m1_2 * t_m1;
        add(
            add(
                add(scale(t_m1_3, self.start), scale(3.0 * t * t_m1_2, self.c1)),
                scale(3.0 * t2 * t_m1, self.c2),
            ),
            scale(t3, self.end),
        )
    }

    /// `Split`: the curve from 0 to `t` and the curve from `t` to 1, by de Casteljau.
    pub fn split(&self, t: f64) -> (Bezier, Bezier) {
        let start_c1 = add(self.start, scale(t, sub(self.c1, self.start)));
        let c1_c2 = add(self.c1, scale(t, sub(self.c2, self.c1)));
        let c2_end = add(self.c2, scale(t, sub(self.end, self.c2)));
        let left_c2 = add(start_c1, scale(t, sub(c1_c2, start_c1)));
        let right_c1 = add(c1_c2, scale(t, sub(c2_end, c1_c2)));
        let shared = add(left_c2, scale(t, sub(right_c1, left_c2)));
        (
            Bezier {
                start: self.start,
                c1: start_c1,
                c2: left_c2,
                end: shared,
            },
            Bezier {
                start: shared,
                c1: right_c1,
                c2: c2_end,
                end: self.end,
            },
        )
    }

    /// `SubCurve`: the curve from `t0` to `t1`, each clamped to `[0, 1]`. A `t1` that is not
    /// after `t0` gives a point.
    pub fn sub_curve(&self, t0: f64, t1: f64) -> Bezier {
        let t0 = t0.clamp(0.0, 1.0);
        let t1 = t1.clamp(0.0, 1.0);
        if t1 <= t0 {
            let p = self.point_at(t0);
            return Bezier {
                start: p,
                c1: p,
                c2: p,
                end: p,
            };
        }
        if t0 == 0.0 && t1 == 1.0 {
            return *self;
        }
        if t0 == 0.0 {
            return self.split(t1).0;
        }
        if t1 == 1.0 {
            return self.split(t0).1;
        }
        let (left, _) = self.split(t1);
        left.split(t0 / t1).1
    }
}
