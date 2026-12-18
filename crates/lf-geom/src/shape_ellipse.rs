// Ported from KiCad: libs/kimath/src/geometry/shape_ellipse.cpp (SHAPE_ELLIPSE constructors, normalize, updateCache, ConvertToPolyline, sweepRange, isAngleInSweep, BBox, subdivideEllipseArc) @ 2608f6001b
// Deliberate differences: only what builds the polyline and the box. The ellipse holds its centre, radii and angles, and the sine and cosine of its rotation as `updateCache` keeps them.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `SHAPE_ELLIPSE`: an ellipse or an elliptical arc as a polyline.

use crate::angle::EdaAngle;
use crate::box2::Box2I;
use crate::maths;
use crate::poly::ShapeLineChain;
use crate::units::ki_round;
use crate::vector::Vector2I;

/// The depth `ConvertToPolyline` gives `subdivideEllipseArc`.
const SUBDIVIDE_DEPTH: i32 = 20;

/// `SHAPE_ELLIPSE`.
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeEllipse {
    center: Vector2I,
    major_radius: i32,
    minor_radius: i32,
    rotation: EdaAngle,
    start_angle: EdaAngle,
    end_angle: EdaAngle,
    is_arc: bool,
    sin_rot: f64,
    cos_rot: f64,
}

impl ShapeEllipse {
    /// `SHAPE_ELLIPSE( center, major, minor, rotation )`: a whole ellipse.
    pub fn new(
        center: Vector2I,
        major_radius: i32,
        minor_radius: i32,
        rotation: EdaAngle,
    ) -> ShapeEllipse {
        let mut e = ShapeEllipse {
            center,
            major_radius,
            minor_radius,
            rotation,
            start_angle: EdaAngle::ANGLE_0,
            end_angle: EdaAngle::ANGLE_360,
            is_arc: false,
            sin_rot: 0.0,
            cos_rot: 1.0,
        };
        e.normalize();
        e
    }

    /// `SHAPE_ELLIPSE( center, major, minor, rotation, start, end )`: an elliptical arc.
    pub fn new_arc(
        center: Vector2I,
        major_radius: i32,
        minor_radius: i32,
        rotation: EdaAngle,
        start_angle: EdaAngle,
        end_angle: EdaAngle,
    ) -> ShapeEllipse {
        let mut e = ShapeEllipse {
            center,
            major_radius,
            minor_radius,
            rotation,
            start_angle,
            end_angle,
            is_arc: true,
            sin_rot: 0.0,
            cos_rot: 1.0,
        };
        e.normalize();
        e
    }

    /// `normalize`: radii of at least 1, the major one the larger, and the cache.
    fn normalize(&mut self) {
        self.major_radius = self.major_radius.max(1);
        self.minor_radius = self.minor_radius.max(1);
        if self.major_radius < self.minor_radius {
            std::mem::swap(&mut self.major_radius, &mut self.minor_radius);
            self.rotation = self.rotation + EdaAngle::ANGLE_90;
            if self.is_arc {
                self.start_angle = self.start_angle - EdaAngle::ANGLE_90;
                self.end_angle = self.end_angle - EdaAngle::ANGLE_90;
            }
        }
        self.update_cache();
    }

    /// `updateCache`.
    fn update_cache(&mut self) {
        let rot_rad = self.rotation.as_radians();
        self.sin_rot = maths::sin(rot_rad);
        self.cos_rot = maths::cos(rot_rad);
    }

    /// `sweepRange`: the parameter range, in radians.
    fn sweep_range(&self) -> (f64, f64) {
        let two_pi = 2.0 * std::f64::consts::PI;
        if !self.is_arc {
            return (0.0, two_pi);
        }
        let start = self.start_angle.as_radians();
        let mut end = self.end_angle.as_radians();
        let sweep = end - start;
        if sweep >= two_pi || sweep <= -two_pi {
            end = start + two_pi;
        } else if end < start {
            end += two_pi;
        }
        (start, end)
    }

    /// `isAngleInSweep`.
    fn is_angle_in_sweep(&self, angle: f64) -> bool {
        let two_pi = 2.0 * std::f64::consts::PI;
        let (start, end) = self.sweep_range();
        let mut t = angle;
        while t < start {
            t += two_pi;
        }
        while t >= start + two_pi {
            t -= two_pi;
        }
        t <= end
    }

    /// `BBox( 0 )`.
    pub fn bbox(&self) -> Box2I {
        let (a, b) = (f64::from(self.major_radius), f64::from(self.minor_radius));
        let (sin, cos) = (self.sin_rot, self.cos_rot);
        let (x0, y0, x1, y1) = if self.is_arc {
            let eval = |theta: f64| {
                let (ct, st) = (maths::cos(theta), maths::sin(theta));
                (a * ct * cos - b * st * sin, a * ct * sin + b * st * cos)
            };
            let (p0, p1) = (
                eval(self.start_angle.as_radians()),
                eval(self.end_angle.as_radians()),
            );
            let (mut x0, mut x1) = (p0.0.min(p1.0), p0.0.max(p1.0));
            let (mut y0, mut y1) = (p0.1.min(p1.1), p0.1.max(p1.1));
            let theta_x = maths::atan2(-b * sin, a * cos);
            let theta_y = maths::atan2(b * cos, a * sin);
            let pi = std::f64::consts::PI;
            for c in [theta_x, theta_x + pi, theta_y, theta_y + pi] {
                if self.is_angle_in_sweep(c) {
                    let p = eval(c);
                    (x0, x1) = (x0.min(p.0), x1.max(p.0));
                    (y0, y1) = (y0.min(p.1), y1.max(p.1));
                }
            }
            (x0.floor(), y0.floor(), x1.ceil(), y1.ceil())
        } else {
            let (cos2, sin2) = (cos * cos, sin * sin);
            let dx = (a * a * cos2 + b * b * sin2).sqrt().ceil();
            let dy = (a * a * sin2 + b * b * cos2).sqrt().ceil();
            (-dx, -dy, dx, dy)
        };
        Box2I::new(
            Vector2I::new(
                self.center.x.saturating_add(x0 as i32),
                self.center.y.saturating_add(y0 as i32),
            ),
            Vector2I::new((x1 - x0) as i32, (y1 - y0) as i32),
        )
    }

    /// `ConvertToPolyline( aMaxError )`: an arc is an open chain, a whole ellipse a closed one.
    pub fn convert_to_polyline(&self, max_error: i32) -> ShapeLineChain {
        let max_error = max_error.max(1);
        let a = f64::from(self.major_radius);
        let b = f64::from(self.minor_radius);
        let cx = f64::from(self.center.x);
        let cy = f64::from(self.center.y);
        let (sin_rot, cos_rot) = (self.sin_rot, self.cos_rot);

        let eval = move |theta: f64| -> Vector2I {
            let lx = a * maths::cos(theta);
            let ly = b * maths::sin(theta);
            let wx = lx * cos_rot - ly * sin_rot;
            let wy = lx * sin_rot + ly * cos_rot;
            Vector2I::new(ki_round(cx + wx), ki_round(cy + wy))
        };

        let (t_start, t_end) = self.sweep_range();
        let max_err_sq = f64::from(max_error) * f64::from(max_error);

        let mut out = ShapeLineChain::new();
        let p_start = eval(t_start);
        let p_end = eval(t_end);
        out.append(p_start);
        subdivide_ellipse_arc(
            t_start,
            p_start,
            t_end,
            p_end,
            max_err_sq,
            SUBDIVIDE_DEPTH,
            &eval,
            &mut out,
        );

        if !self.is_arc {
            if out.points.len() > 1 && out.points.first() == out.points.last() {
                out.points.pop();
                out.shapes.pop();
            }
            out.set_closed(true);
        }
        out
    }
}

/// `subdivideEllipseArc`: splits the curve in half where the straight line between two points
/// is too far from the curve at the middle, and stops when it is close enough.
#[allow(clippy::too_many_arguments)]
fn subdivide_ellipse_arc(
    t0: f64,
    p0: Vector2I,
    t1: f64,
    p1: Vector2I,
    max_err_sq: f64,
    depth: i32,
    eval: &impl Fn(f64) -> Vector2I,
    out: &mut ShapeLineChain,
) {
    if depth <= 0 {
        out.append(p1);
        return;
    }
    let tm = 0.5 * (t0 + t1);
    let pm = eval(tm);

    let mx = 0.5 * (f64::from(p0.x) + f64::from(p1.x));
    let my = 0.5 * (f64::from(p0.y) + f64::from(p1.y));
    let ex = f64::from(pm.x) - mx;
    let ey = f64::from(pm.y) - my;

    if ex * ex + ey * ey <= max_err_sq {
        out.append(p1);
        return;
    }

    subdivide_ellipse_arc(t0, p0, tm, pm, max_err_sq, depth - 1, eval, out);
    subdivide_ellipse_arc(tm, pm, t1, p1, max_err_sq, depth - 1, eval, out);
}
