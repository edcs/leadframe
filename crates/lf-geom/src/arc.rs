// Ported from KiCad: libs/kimath/src/trigo.cpp (CalcArcCenter, IsStraightArc and their helpers), libs/kimath/include/geometry/eda_angle.h (EDA_ANGLE( const VECTOR2D& )), libs/kimath/include/math/vector2d.h (VECTOR2D::Resize) @ 2608f6001b
// Deliberate differences: only the three-point forms are ported (the integer CalcArcCenter and IsStraightArc), with the 128-bit integer arithmetic done in i128. VECTOR2D is a plain `(f64, f64)` pair.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Arc centre from three points, as KiCad computes it.

use crate::angle::EdaAngle;
use crate::maths;
use crate::units::ki_round;
use crate::vector::Vector2I;

type V2D = (f64, f64);

/// Smallest and largest bounding extent of three points that counts as one cluster, in IU.
const CLUSTER_EXTENT: f64 = 5.0;
const COINCIDENT_RADIUS: f64 = 2.0;
const COINCIDENT_RADIUS_SQUARED: f64 = COINCIDENT_RADIUS * COINCIDENT_RADIUS;
const SNAP_RADIUS_TOLERANCE: f64 = 1.0;
/// Stand-in radius for collinear points, whose true centre is at infinity.
const COLLINEAR_RADIUS: f64 = 1e17;
const MAX_EXACT_INTEGER: f64 = 9_007_199_254_740_992.0;
const MIN_ARC_CENTER: f64 = i32::MIN as f64 + 100.0;
const MAX_ARC_CENTER: f64 = i32::MAX as f64 - 100.0;

fn dist(a: V2D, b: V2D) -> f64 {
    let (dx, dy) = (a.0 - b.0, a.1 - b.1);
    (dx * dx + dy * dy).sqrt()
}

fn dist_sq(a: V2D, b: V2D) -> f64 {
    let (dx, dy) = (a.0 - b.0, a.1 - b.1);
    dx * dx + dy * dy
}

/// `EDA_ANGLE( const VECTOR2L& )`: the direction of a vector of 64-bit components.
pub(crate) fn vec_angle(d: (i64, i64)) -> EdaAngle {
    angle_of_vector(d.0 as f64, d.1 as f64)
}

/// `EDA_ANGLE( const VECTOR2D& )`: the direction of a vector, exact on the axes and diagonals.
pub fn angle_of_vector(x: f64, y: f64) -> EdaAngle {
    if x == 0.0 && y == 0.0 {
        EdaAngle(0.0)
    } else if y == 0.0 {
        EdaAngle(if x >= 0.0 { 0.0 } else { -180.0 })
    } else if x == 0.0 {
        EdaAngle(if y >= 0.0 { 90.0 } else { -90.0 })
    } else if x == y {
        EdaAngle(if x >= 0.0 { 45.0 } else { -180.0 + 45.0 })
    } else if x == -y {
        EdaAngle(if x >= 0.0 { -45.0 } else { 180.0 - 45.0 })
    } else {
        EdaAngle::from_radians(maths::atan2(y, x))
    }
}

/// `VECTOR2D::Resize` for doubles.
pub(crate) fn resize(v: V2D, new_length: f64) -> V2D {
    let (x, y) = v;
    if x == 0.0 && y == 0.0 {
        return (0.0, 0.0);
    }
    let (new_x, new_y);
    if x.abs() == y.abs() {
        new_x = new_length.abs() * std::f64::consts::FRAC_1_SQRT_2;
        new_y = new_x;
    } else {
        let x_sq = x * x;
        let y_sq = y * y;
        let l_sq = x_sq + y_sq;
        let new_sq = new_length * new_length;
        // `rescale( a, b, c )` is `a * b / c`.
        new_x = (new_sq * x_sq / l_sq).sqrt();
        new_y = (new_sq * y_sq / l_sq).sqrt();
    }
    let sign = if new_length < 0.0 {
        -1.0
    } else if new_length > 0.0 {
        1.0
    } else {
        0.0
    };
    (
        (if x < 0.0 { -new_x } else { new_x }) * sign,
        (if y < 0.0 { -new_y } else { new_y }) * sign,
    )
}

/// `degenerateArcCenter`: the centre of three points that can't define a circle, if so.
fn degenerate_arc_center(start: V2D, mid: V2D, end: V2D) -> Option<V2D> {
    let (min_x, max_x) = (start.0.min(mid.0).min(end.0), start.0.max(mid.0).max(end.0));
    let (min_y, max_y) = (start.1.min(mid.1).min(end.1), start.1.max(mid.1).max(end.1));
    if max_x - min_x < CLUSTER_EXTENT && max_y - min_y < CLUSTER_EXTENT {
        return Some((
            (start.0 + mid.0 + end.0) / 3.0,
            (start.1 + mid.1 + end.1) / 3.0,
        ));
    }
    let coincident = |a: V2D, b: V2D| dist_sq(a, b) < COINCIDENT_RADIUS_SQUARED;
    if coincident(start, mid) || coincident(mid, end) {
        return Some(((start.0 + end.0) / 2.0, (start.1 + end.1) / 2.0));
    }
    if coincident(start, end) {
        return Some(((start.0 + mid.0) / 2.0, (start.1 + mid.1) / 2.0));
    }
    None
}

/// `collinearArcCenter`.
fn collinear_arc_center(start: V2D, end: V2D) -> V2D {
    let chord = (end.0 - start.0, end.1 - start.1);
    let mid = ((start.0 + end.0) / 2.0, (start.1 + end.1) / 2.0);
    let off = resize((chord.1, -chord.0), COLLINEAR_RADIUS);
    (mid.0 + off.0, mid.1 + off.1)
}

/// `snapArcCenter`: prefer a 100 nm or 10 nm centre when it still lies on the circle to
/// within a nanometre.
#[allow(clippy::neg_cmp_op_on_partial_ord)] // `!( x < limit )` is true for NaN, as in the C++.
fn snap_arc_center(center: V2D, start: V2D, mid: V2D, end: V2D) -> V2D {
    if !(center.0.abs() < MAX_EXACT_INTEGER) || !(center.1.abs() < MAX_EXACT_INTEGER) {
        return center;
    }
    let radii_agree = |c: V2D| {
        let rs = dist(c, start);
        let rm = dist(c, mid);
        let re = dist(c, end);
        let min_r = rs.min(rm).min(re);
        let max_r = rs.max(rm).max(re);
        max_r - min_r <= SNAP_RADIUS_TOLERANCE
    };
    for grid in [100.0, 10.0] {
        let candidate = (
            (center.0 / grid + 0.5).floor() * grid,
            (center.1 / grid + 0.5).floor() * grid,
        );
        if radii_agree(candidate) {
            return candidate;
        }
    }
    center
}

/// `unclampedArcCenter( VECTOR2I, VECTOR2I, VECTOR2I )`: deltas exact in 64 bits and the
/// numerators in 128, so only the final divisions round.
fn unclamped_arc_center(start: Vector2I, mid: Vector2I, end: Vector2I) -> V2D {
    let d_start = (f64::from(start.x), f64::from(start.y));
    let d_mid = (f64::from(mid.x), f64::from(mid.y));
    let d_end = (f64::from(end.x), f64::from(end.y));
    if let Some(c) = degenerate_arc_center(d_start, d_mid, d_end) {
        return c;
    }
    let b = (
        i64::from(mid.x) - i64::from(start.x),
        i64::from(mid.y) - i64::from(start.y),
    );
    let c = (
        i64::from(end.x) - i64::from(start.x),
        i64::from(end.y) - i64::from(start.y),
    );
    let b2 = i128::from(b.0) * i128::from(b.0) + i128::from(b.1) * i128::from(b.1);
    let c2 = i128::from(c.0) * i128::from(c.0) + i128::from(c.1) * i128::from(c.1);
    let d = cross_wide(b, c) * 2;
    if d == 0 {
        return collinear_arc_center(d_start, d_end);
    }
    let dd = d as f64;
    let cx = (i128::from(start.x) * d + b2 * i128::from(c.1) - c2 * i128::from(b.1)) as f64 / dd;
    let cy = (i128::from(start.y) * d + c2 * i128::from(b.0) - b2 * i128::from(c.0)) as f64 / dd;
    snap_arc_center((cx, cy), d_start, d_mid, d_end)
}

/// `CrossWide`.
fn cross_wide(a: (i64, i64), b: (i64, i64)) -> i128 {
    i128::from(a.0) * i128::from(b.1) - i128::from(a.1) * i128::from(b.0)
}

/// `CalcArcCenter( const VECTOR2I&, const VECTOR2I&, const VECTOR2I& )`.
pub fn calc_arc_center(start: Vector2I, mid: Vector2I, end: Vector2I) -> Vector2I {
    let c = unclamped_arc_center(start, mid, end);
    Vector2I::new(
        ki_round(c.0.clamp(MIN_ARC_CENTER, MAX_ARC_CENTER)),
        ki_round(c.1.clamp(MIN_ARC_CENTER, MAX_ARC_CENTER)),
    )
}

/// `IsStraightArc`: three points that are collinear, or so near it that the centre falls
/// outside the integer range.
pub fn is_straight_arc(start: Vector2I, mid: Vector2I, end: Vector2I) -> bool {
    if start == end {
        return false;
    }
    let a = (
        i64::from(mid.x) - i64::from(start.x),
        i64::from(mid.y) - i64::from(start.y),
    );
    let b = (
        i64::from(end.x) - i64::from(start.x),
        i64::from(end.y) - i64::from(start.y),
    );
    if cross_wide(a, b) == 0 {
        return true;
    }
    let c = unclamped_arc_center(start, mid, end);
    !(c.0 >= MIN_ARC_CENTER
        && c.0 <= MAX_ARC_CENTER
        && c.1 >= MIN_ARC_CENTER
        && c.1 <= MAX_ARC_CENTER)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: i32, y: i32) -> Vector2I {
        Vector2I::new(x, y)
    }

    #[test]
    fn centre_of_a_quarter_circle() {
        // Radius 10 mm about the origin: start (10,0), mid at 45 degrees, end (0,10).
        let r = 10_000_000.0f64;
        let m = (r * std::f64::consts::FRAC_1_SQRT_2).round() as i32;
        assert_eq!(
            calc_arc_center(v(10_000_000, 0), v(m, m), v(0, 10_000_000)),
            v(0, 0)
        );
    }

    #[test]
    fn collinear_points_are_a_straight_arc() {
        assert!(is_straight_arc(
            v(0, 0),
            v(5_000_000, 5_000_000),
            v(10_000_000, 10_000_000)
        ));
        assert!(!is_straight_arc(
            v(0, 0),
            v(5_000_000, 1_000_000),
            v(10_000_000, 0)
        ));
        // A closed loop is never straight.
        assert!(!is_straight_arc(v(1, 1), v(5, 5), v(1, 1)));
    }

    #[test]
    fn vector_angles_are_exact_on_axes() {
        assert_eq!(angle_of_vector(0.0, 0.0).0, 0.0);
        assert_eq!(angle_of_vector(-3.0, 0.0).0, -180.0);
        assert_eq!(angle_of_vector(0.0, -2.0).0, -90.0);
        assert_eq!(angle_of_vector(2.0, 2.0).0, 45.0);
        assert_eq!(angle_of_vector(-2.0, 2.0).0, 135.0);
    }

    /// `Issue25650.ShallowArcIsNotStraight` of `qa/tests/pcbnew/test_issue25650_collinear_arc.cpp`.
    #[test]
    fn a_shallow_arc_is_straight_only_when_its_centre_is_out_of_range() {
        let mm = |v: f64| (v * 1_000_000.0) as i32;
        let p = |x: i32, y: i32| Vector2I::new(x, y);
        // A radius of about 1 m puts the centre in range, so the bow survives.
        assert!(!is_straight_arc(
            p(0, 0),
            p(mm(100.0), mm(5.0)),
            p(mm(200.0), 0)
        ));
        // A radius of about 5 m puts the centre out of range.
        assert!(is_straight_arc(
            p(0, 0),
            p(mm(100.0), mm(1.0)),
            p(mm(200.0), 0)
        ));
        assert!(is_straight_arc(p(0, 0), p(50, 50), p(100, 100)));
    }
}
