// Ported from KiCad: libs/kimath/src/geometry/geometry_utils.cpp (GetArcToSegmentCount, through shape_polygon), pcbnew/pcb_track.cpp (PCB_ARC::GetAngle) @ 2608f6001b
// Deliberate differences: KiCad cuts arcs, beziers and ellipses where it builds each shape (SHAPE_ARC::ConvertToPolyline, BEZIER_POLY, the ellipse's polyline); here one module cuts them for the renderer and the query core alike, in floating point. An arc is cut into equal pieces at KiCad's segment count for the maximum error; a bezier into even steps of the parameter, as many as the square root of its hull length over the maximum error (2 to 512); an ellipse into equal steps of its parameter, at least eight.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Curves as straight pieces: arcs, beziers, ellipses, and chains and polygon sets that hold
//! arcs. The renderer draws these points and the query core measures them, so the two agree.

use crate::maths;
use crate::shape_polygon::get_arc_to_segment_count;
use crate::{EdaAngle, ShapeLineChain, ShapePolySet, Vector2I, ki_round};

/// A point in board units, as a float.
pub type Point = (f64, f64);

/// A finite number above zero.
fn positive(v: f64) -> bool {
    v > 0.0 && v.is_finite()
}

fn finite(p: Point) -> bool {
    p.0.is_finite() && p.1.is_finite()
}

fn point(v: Vector2I) -> Point {
    (f64::from(v.x), f64::from(v.y))
}

/// An arc as a centre, a radius, a start angle and a signed sweep, in radians.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ArcGeom {
    pub center: Point,
    pub radius: f64,
    pub start: f64,
    pub sweep: f64,
}

impl ArcGeom {
    /// The point a fraction `t` of the way along the arc.
    pub fn point_at(&self, t: f64) -> Point {
        let a = self.start + self.sweep * t;
        (
            self.center.0 + self.radius * maths::cos(a),
            self.center.1 + self.radius * maths::sin(a),
        )
    }

    /// The arc through `start`, `mid` and `end`, or `None` when the points are in a line (or
    /// the same), which draws as straight segments instead.
    pub fn through(start: Point, mid: Point, end: Point) -> Option<ArcGeom> {
        if !(finite(start) && finite(mid) && finite(end)) {
            return None;
        }
        let d = 2.0
            * (start.0 * (mid.1 - end.1) + mid.0 * (end.1 - start.1) + end.0 * (start.1 - mid.1));
        let span = [start, mid, end]
            .iter()
            .flat_map(|p| [p.0.abs(), p.1.abs()])
            .fold(1.0f64, f64::max);
        // Nearly collinear points put the centre far away: treat them as straight.
        if d.abs() < 1e-9 * span * span.max(1.0) {
            return None;
        }
        let sq = |p: Point| p.0 * p.0 + p.1 * p.1;
        let cx = (sq(start) * (mid.1 - end.1)
            + sq(mid) * (end.1 - start.1)
            + sq(end) * (start.1 - mid.1))
            / d;
        let cy = (sq(start) * (end.0 - mid.0)
            + sq(mid) * (start.0 - end.0)
            + sq(end) * (mid.0 - start.0))
            / d;
        ArcGeom::around((cx, cy), start, mid, end)
    }

    /// A track arc (`PCB_ARC`) from `start` to `end` through `mid`, as `PCB_ARC::GetAngle`
    /// sweeps it: the turn from start to middle and from middle to end, each normalised to
    /// half a turn either way. That is [`ArcGeom::through`] unless the middle point isn't
    /// between the ends, when it is the short way round from start to end.
    pub fn track(start: Point, mid: Point, end: Point) -> Option<ArcGeom> {
        let arc = ArcGeom::through(start, mid, end)?;
        let angle = |p: Point| maths::atan2(p.1 - arc.center.1, p.0 - arc.center.0);
        // `EDA_ANGLE::Normalize180`: into (-180°, 180°].
        let half = |a: f64| {
            let pi = std::f64::consts::PI;
            let a = a.rem_euclid(2.0 * pi);
            if a > pi { a - 2.0 * pi } else { a }
        };
        let sweep = half(angle(mid) - angle(start)) + half(angle(end) - angle(mid));
        Some(ArcGeom { sweep, ..arc })
    }

    /// The arc about a known `center` from `start` through `mid` to `end`. Equal ends make a
    /// full circle.
    pub fn around(center: Point, start: Point, mid: Point, end: Point) -> Option<ArcGeom> {
        let radius = maths::hypot(start.0 - center.0, start.1 - center.1);
        if !positive(radius) || !radius.is_finite() {
            return None;
        }
        let tau = std::f64::consts::TAU;
        let angle = |p: Point| maths::atan2(p.1 - center.1, p.0 - center.0);
        let a0 = angle(start);
        let span = (angle(end) - a0).rem_euclid(tau);
        let to_mid = (angle(mid) - a0).rem_euclid(tau);
        let sweep = if start == end {
            tau
        } else if to_mid <= span {
            span
        } else {
            span - tau
        };
        Some(ArcGeom {
            center,
            radius,
            start: a0,
            sweep,
        })
    }

    /// The arc as points `max_error` from the true curve at most, ends included.
    pub fn flatten(&self, max_error: i32) -> Vec<Point> {
        let segs =
            get_arc_to_segment_count(ki_round(self.radius), max_error, self.sweep.to_degrees())
                .max(2) as usize;
        (0..=segs)
            .map(|k| self.point_at(k as f64 / segs as f64))
            .collect()
    }
}

/// The arc through `start`, `mid` and `end` as points, with its ends exactly the given ones,
/// so neighbouring pieces meet. Points in a line give the straight line from start to end.
pub fn arc_points(start: Point, mid: Point, end: Point, max_error: i32) -> Vec<Point> {
    match ArcGeom::through(start, mid, end) {
        Some(arc) => {
            let mut pts = arc.flatten(max_error);
            if let Some(first) = pts.first_mut() {
                *first = start;
            }
            if let Some(last) = pts.last_mut() {
                *last = end;
            }
            pts
        }
        None => vec![start, end],
    }
}

/// The points of a chain with its arcs cut into pieces. An arc is stored in the chain as its
/// start, middle and end points.
pub fn chain_points(chain: &ShapeLineChain, max_error: i32) -> Vec<Point> {
    debug_assert!(chain.check().is_ok(), "{:?}", chain.check());
    let pts = &chain.points;
    let n = pts.len();
    let mut out = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        let arc = chain.shapes.get(i).and_then(|&(a, b)| {
            [b, a].into_iter().find_map(|k| {
                let arc = chain.arcs.get(usize::try_from(k).ok()?)?;
                let (m, e) = (pts.get(i + 1)?, pts.get(i + 2)?);
                (pts[i] == arc.start && *m == arc.mid && *e == arc.end).then_some(*arc)
            })
        });
        match arc.and_then(|a| ArcGeom::through(point(a.start), point(a.mid), point(a.end))) {
            Some(geom) => {
                let flat = geom.flatten(max_error);
                out.extend_from_slice(&flat[..flat.len() - 1]);
                i += 2;
            }
            None => {
                out.push(point(pts[i]));
                i += 1;
            }
        }
    }
    out
}

/// A polygon set's outlines and holes, flattened, in order: each polygon's outline, then its
/// holes.
pub fn poly_contours(set: &ShapePolySet, max_error: i32) -> Vec<Vec<Point>> {
    set.polys
        .iter()
        .flat_map(|poly| poly.iter())
        .map(|chain| chain_points(chain, max_error))
        .collect()
}

/// A cubic Bezier as points, in even steps fine enough for `max_error`.
pub fn bezier_points(p: [Point; 4], max_error: i32) -> Vec<Point> {
    let hull: f64 = p
        .windows(2)
        .map(|w| maths::hypot(w[1].0 - w[0].0, w[1].1 - w[0].1))
        .sum();
    let steps = ((hull / f64::from(max_error.max(1))).sqrt().ceil() as usize).clamp(2, 512);
    (0..=steps)
        .map(|k| {
            let t = k as f64 / steps as f64;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            (
                a * p[0].0 + b * p[1].0 + c * p[2].0 + d * p[3].0,
                a * p[0].1 + b * p[1].1 + c * p[2].1 + d * p[3].1,
            )
        })
        .collect()
}

/// An ellipse, or with `arc` its arc between two parameter angles, as points:
/// `C + R(rotation) (a cos t, b sin t)`. A whole ellipse doesn't repeat its first point.
pub fn ellipse_points(
    center: Vector2I,
    radii: (i32, i32),
    rotation: EdaAngle,
    arc: Option<(EdaAngle, EdaAngle)>,
    max_error: i32,
) -> Vec<Point> {
    let (a, b) = (f64::from(radii.0), f64::from(radii.1));
    let (t0, mut t1) = match arc {
        Some((start, end)) => (start.0, end.0),
        None => (0.0, 360.0),
    };
    if t1 <= t0 {
        t1 += 360.0;
    }
    let segs = get_arc_to_segment_count(ki_round(a.max(b)), max_error, t1 - t0).max(8) as usize;
    let c = point(center);
    let (cr, sr) = {
        // `RotatePoint` turns counter-clockwise on a Y-down screen.
        let r = -rotation.0.to_radians();
        (maths::cos(r), maths::sin(r))
    };
    let count = if arc.is_some() { segs + 1 } else { segs };
    (0..count)
        .map(|k| {
            let t = (t0 + (t1 - t0) * k as f64 / segs as f64).to_radians();
            let (x, y) = (a * maths::cos(t), b * maths::sin(t));
            (c.0 + x * cr - y * sr, c.1 + x * sr + y * cr)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arc_points_keep_their_ends_and_follow_the_middle() {
        // A half circle through the top (Y down): from (1, 0) through (0, -1) to (-1, 0).
        let pts = arc_points((1e6, 0.0), (0.0, -1e6), (-1e6, 0.0), 1000);
        assert!(pts.len() > 3);
        assert!(pts.iter().all(|p| p.1 <= 1e-6));
        assert_eq!(pts[0], (1e6, 0.0));
        assert_eq!(*pts.last().unwrap(), (-1e6, 0.0));
        assert_eq!(
            arc_points((0.0, 0.0), (1.0, 0.0), (2.0, 0.0), 1000),
            vec![(0.0, 0.0), (2.0, 0.0)]
        );
    }
}
