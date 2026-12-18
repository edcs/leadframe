// Ported from KiCad: none (Leadframe's tests of arcs, Bezier curves and ellipses)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

use lf_geom::maths;
use lf_geom::{
    BezierPoly, EdaAngle, ShapeArc, ShapeEllipse, ShapeLineChain, Vector2I, arc_central_angle,
    arc_end_angle, arc_from_center, arc_is_effective_line, arc_start_angle, polyline_of,
};

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

#[test]
fn dividing_a_vector_by_two_rounds_each_axis_away_from_zero() {
    assert_eq!(v(3, -3).div_round(2.0), v(2, -2));
    assert_eq!(v(5, 4).div_round(2.0), v(3, 2));
    assert_eq!(v(-7, 1).div_round(2.0), v(-4, 1));
    // The integer halving of a scalar truncates.
    assert_eq!(3 / 2, 1);
}

#[test]
fn an_arc_from_its_centre_turns_the_start_by_the_angle() {
    let arc = arc_from_center(v(0, 0), v(1_000_000, 0), EdaAngle(90.0), 7);
    assert_eq!(arc.start, v(1_000_000, 0));
    assert_eq!(arc.end, v(0, 1_000_000));
    assert_eq!(arc.mid, v(707_107, 707_107));
    assert_eq!(arc.width, 7);
    // A negative angle turns the other way.
    let back = arc_from_center(v(0, 0), v(1_000_000, 0), EdaAngle(-90.0), 0);
    assert_eq!(back.end, v(0, -1_000_000));
    // A full turn comes back to the start, half way round at the far side.
    let ring = arc_from_center(v(10, 10), v(1_010, 10), EdaAngle(360.0), 0);
    assert_eq!(ring.end, ring.start);
    assert_eq!(ring.mid, v(-990, 10));
}

#[test]
fn an_arc_is_a_line_only_when_its_points_are() {
    let line = ShapeArc {
        start: v(0, 0),
        mid: v(500_000, 0),
        end: v(1_000_000, 0),
        width: 0,
    };
    assert!(arc_is_effective_line(&line));
    let bent = arc_from_center(v(0, 0), v(1_000_000, 0), EdaAngle(90.0), 0);
    assert!(!arc_is_effective_line(&bent));
    // The middle point behind the start is a fold, not a line.
    let fold = ShapeArc {
        start: v(0, 0),
        mid: v(2_000_000, 0),
        end: v(1_000_000, 0),
        width: 0,
    };
    assert!(!arc_is_effective_line(&fold));
}

#[test]
fn arc_angles_follow_the_winding() {
    let ccw = arc_from_center(v(0, 0), v(1_000_000, 0), EdaAngle(90.0), 0);
    assert_eq!(arc_start_angle(&ccw), EdaAngle(0.0));
    assert_eq!(arc_end_angle(&ccw), EdaAngle(90.0));
    assert!((arc_central_angle(&ccw).0 - 90.0).abs() < 1e-9);
    let cw = arc_from_center(v(0, 0), v(1_000_000, 0), EdaAngle(-90.0), 0);
    assert!((arc_central_angle(&cw).0 + 90.0).abs() < 1e-9);
}

#[test]
fn a_chain_with_an_arc_gives_the_polyline_its_arc_is_cut_to() {
    let arc = arc_from_center(v(0, 0), v(10_000_000, 0), EdaAngle(90.0), 0);
    let mut chain = ShapeLineChain::new();
    chain.append(v(0, 0));
    chain.append_arc(arc);
    chain.set_closed(true);
    let flat = polyline_of(&chain);
    // The three points the chain holds became many, ending at the same places.
    assert!(flat.points.len() > chain.points.len());
    assert!(flat.points.contains(&arc.start));
    assert!(flat.points.contains(&arc.end));
    assert!(flat.closed);
    // Plain points: cut once, so nothing can cut them again.
    assert!(flat.arcs.is_empty());
    assert!(flat.shapes.iter().all(|s| *s == (-1, -1)));
    // Every cut point lies on the circle, within the error of the cut.
    for p in &flat.points[1..] {
        let r = maths::hypot(f64::from(p.x), f64::from(p.y));
        assert!((r - 10_000_000.0).abs() < 2_000.0, "{p:?} is off the arc");
    }
    // A chain without arcs comes back as it is.
    let plain = ShapeLineChain::from_points(vec![v(0, 0), v(5, 0), v(5, 5)], false);
    assert_eq!(polyline_of(&plain), plain);
}

fn cubic_at(c: [Vector2I; 4], t: f64) -> (f64, f64) {
    let u = 1.0 - t;
    let f = |g: fn(&Vector2I) -> i32| {
        u * u * u * f64::from(g(&c[0]))
            + 3.0 * t * u * u * f64::from(g(&c[1]))
            + 3.0 * t * t * u * f64::from(g(&c[2]))
            + t * t * t * f64::from(g(&c[3]))
    };
    (f(|p| p.x), f(|p| p.y))
}

fn distance_to_polyline(p: (f64, f64), poly: &[Vector2I]) -> f64 {
    poly.windows(2)
        .map(|w| {
            let (a, b) = (
                (f64::from(w[0].x), f64::from(w[0].y)),
                (f64::from(w[1].x), f64::from(w[1].y)),
            );
            let d = (b.0 - a.0, b.1 - a.1);
            let len_sq = d.0 * d.0 + d.1 * d.1;
            let t = if len_sq == 0.0 {
                0.0
            } else {
                (((p.0 - a.0) * d.0 + (p.1 - a.1) * d.1) / len_sq).clamp(0.0, 1.0)
            };
            maths::hypot(p.0 - (a.0 + t * d.0), p.1 - (a.1 + t * d.1))
        })
        .fold(f64::MAX, f64::min)
}

#[test]
fn a_cubic_bezier_polyline_stays_within_the_error_of_the_curve() {
    let curves = [
        // A plain bend.
        [
            v(0, 0),
            v(0, 10_000_000),
            v(10_000_000, 10_000_000),
            v(10_000_000, 0),
        ],
        // An S, with an inflection point.
        [
            v(0, 0),
            v(10_000_000, 10_000_000),
            v(0, 10_000_000),
            v(10_000_000, 0),
        ],
        // A loop, with two.
        [
            v(0, 0),
            v(20_000_000, 10_000_000),
            v(-10_000_000, 10_000_000),
            v(10_000_000, 0),
        ],
    ];
    for ctrl in curves {
        for max_error in [5_000, 100_000] {
            let poly = BezierPoly::cubic(ctrl[0], ctrl[1], ctrl[2], ctrl[3]).get_poly(max_error);
            assert_eq!(poly.first(), Some(&ctrl[0]));
            assert_eq!(poly.last(), Some(&ctrl[3]));
            for i in 0..=200 {
                let p = cubic_at(ctrl, f64::from(i) / 200.0);
                let d = distance_to_polyline(p, &poly);
                assert!(
                    d <= f64::from(max_error) + 1.0,
                    "{ctrl:?} at {max_error}: {d} from the curve at step {i}"
                );
            }
        }
    }
    // A finer error needs more points.
    let c = curves[0];
    let rough = BezierPoly::cubic(c[0], c[1], c[2], c[3]).get_poly(100_000);
    let fine = BezierPoly::cubic(c[0], c[1], c[2], c[3]).get_poly(5_000);
    assert!(fine.len() > rough.len());
}

#[test]
fn a_straight_cubic_is_its_two_ends() {
    let poly = BezierPoly::cubic(v(0, 0), v(1_000, 0), v(2_000, 0), v(3_000, 0)).get_poly(10);
    assert_eq!(poly, vec![v(0, 0), v(3_000, 0)]);
}

#[test]
fn a_quadratic_bezier_polyline_runs_from_end_to_end() {
    let ctrl = [v(0, 0), v(5_000_000, 10_000_000), v(10_000_000, 0)];
    let poly = BezierPoly::from_points(&ctrl).get_poly(5_000);
    assert_eq!(poly.first(), Some(&ctrl[0]));
    assert_eq!(poly.last(), Some(&ctrl[2]));
    assert!(poly.len() > 3);
    for i in 0..=100 {
        let t = f64::from(i) / 100.0;
        let u = 1.0 - t;
        let p = (
            u * u * 0.0 + 2.0 * u * t * 5_000_000.0 + t * t * 10_000_000.0,
            2.0 * u * t * 10_000_000.0,
        );
        assert!(distance_to_polyline(p, &poly) <= 5_001.0);
    }
    // An error of zero or less is 10.
    let zero = BezierPoly::from_points(&ctrl).get_poly(0);
    let ten = BezierPoly::from_points(&ctrl).get_poly(10);
    assert_eq!(zero, ten);
}

#[test]
fn an_ellipse_is_a_closed_polyline_on_the_curve() {
    let e = ShapeEllipse::new(v(1_000, 2_000), 10_000_000, 5_000_000, EdaAngle(0.0));
    let chain = e.convert_to_polyline(5_000);
    assert!(chain.closed);
    assert!(chain.points.len() > 8);
    // The first point is the end of the major axis, and none repeats it at the end.
    assert_eq!(chain.points[0], v(10_001_000, 2_000));
    assert_ne!(chain.points.last(), chain.points.first());
    for p in &chain.points {
        let (x, y) = (f64::from(p.x - 1_000), f64::from(p.y - 2_000));
        let on = (x / 10_000_000.0).powi(2) + (y / 5_000_000.0).powi(2);
        assert!((on - 1.0).abs() < 1e-6, "{p:?} is off the ellipse");
    }
}

#[test]
fn an_ellipse_arc_is_an_open_polyline_between_its_angles() {
    let e = ShapeEllipse::new_arc(
        v(0, 0),
        10_000_000,
        5_000_000,
        EdaAngle(0.0),
        EdaAngle(0.0),
        EdaAngle(90.0),
    );
    let chain = e.convert_to_polyline(5_000);
    assert!(!chain.closed);
    assert_eq!(chain.points.first(), Some(&v(10_000_000, 0)));
    assert_eq!(chain.points.last(), Some(&v(0, 5_000_000)));
    // An end angle before the start goes round the long way.
    let wrap = ShapeEllipse::new_arc(
        v(0, 0),
        10_000_000,
        5_000_000,
        EdaAngle(0.0),
        EdaAngle(270.0),
        EdaAngle(90.0),
    )
    .convert_to_polyline(5_000);
    assert_eq!(wrap.points.first(), Some(&v(0, -5_000_000)));
    assert_eq!(wrap.points.last(), Some(&v(0, 5_000_000)));
    assert!(wrap.points.contains(&v(10_000_000, 0)));
}

#[test]
fn an_ellipse_with_a_longer_minor_radius_is_turned_a_quarter() {
    let tall = ShapeEllipse::new(v(0, 0), 5_000_000, 10_000_000, EdaAngle(0.0));
    let wide = ShapeEllipse::new(v(0, 0), 10_000_000, 5_000_000, EdaAngle(90.0));
    assert_eq!(
        tall.convert_to_polyline(5_000),
        wide.convert_to_polyline(5_000)
    );
    // A radius under 1 is 1.
    let thin = ShapeEllipse::new(v(0, 0), 1_000, 0, EdaAngle(0.0)).convert_to_polyline(1);
    assert!(thin.points.iter().all(|p| p.y.abs() <= 1));
}

#[test]
fn a_bezier_splits_and_cuts_where_the_curve_is() {
    let b = lf_geom::Bezier {
        start: (0.0, 0.0),
        c1: (0.0, 10.0),
        c2: (10.0, 10.0),
        end: (10.0, 0.0),
    };
    let (left, right) = b.split(0.3);
    assert_eq!(left.start, b.start);
    assert_eq!(right.end, b.end);
    assert_eq!(left.end, right.start);
    let at = b.point_at(0.3);
    assert!((left.end.0 - at.0).abs() < 1e-12 && (left.end.1 - at.1).abs() < 1e-12);
    // A piece from 0.2 to 0.8 starts and ends on the curve.
    let piece = b.sub_curve(0.2, 0.8);
    let (p, q) = (b.point_at(0.2), b.point_at(0.8));
    assert!((piece.start.0 - p.0).abs() < 1e-9 && (piece.start.1 - p.1).abs() < 1e-9);
    assert!((piece.end.0 - q.0).abs() < 1e-9 && (piece.end.1 - q.1).abs() < 1e-9);
    // The whole range is the curve, and an empty one a point.
    assert_eq!(b.sub_curve(-1.0, 2.0), b);
    let none = b.sub_curve(0.5, 0.5);
    assert_eq!(none.start, none.end);
}
