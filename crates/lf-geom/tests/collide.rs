// Ported from KiCad: none (Leadframe's tests of the collision checks between shapes)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

use lf_geom::{Box2I, Circle, Seg, Shape, ShapeArc, ShapeLineChain, Vector2I};

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

fn circle(x: i32, y: i32, radius: i32) -> Shape {
    Shape::Circle(Circle::new(v(x, y), radius))
}

fn segment(a: (i32, i32), b: (i32, i32), width: i32) -> Shape {
    Shape::Segment {
        seg: Seg::new(v(a.0, a.1), v(b.0, b.1)),
        width,
    }
}

fn rect(x: i32, y: i32, w: i32, h: i32) -> Shape {
    Shape::Rect(Box2I::new(v(x, y), v(w, h)))
}

fn polygon(points: &[(i32, i32)]) -> Shape {
    let points = points.iter().map(|p| v(p.0, p.1)).collect();
    Shape::simple(ShapeLineChain::from_points(points, true))
}

/// The upper half of a circle of radius 1000000 about the origin, from east through north
/// to west.
fn half_circle(width: i32) -> Shape {
    Shape::Arc {
        arc: ShapeArc {
            start: v(1_000_000, 0),
            mid: v(0, 1_000_000),
            end: v(-1_000_000, 0),
            width: 0,
        },
        width,
    }
}

fn both_ways(a: &Shape, b: &Shape) -> bool {
    let ab = a.collides(b);
    assert_eq!(ab, b.collides(a), "{a:?} against {b:?}");
    ab
}

#[test]
fn circles_touch_at_one_nanometre() {
    let a = circle(0, 0, 500_000);
    // KiCad compares with `<`: the centres must be closer than the radii add up to.
    assert!(both_ways(&a, &circle(749_999, 0, 250_000)));
    assert!(!both_ways(&a, &circle(750_000, 0, 250_000)));
    assert!(!both_ways(&a, &circle(750_001, 0, 250_000)));
    assert!(both_ways(&a, &circle(0, 0, 250_000)));
}

#[test]
fn segments_touch_end_to_side() {
    let axis = segment((-1_000_000, 0), (1_000_000, 0), 200_000);
    let end_at = |y: i32| segment((0, y), (0, y + 1_000_000), 200_000);
    assert!(both_ways(&axis, &end_at(100_000)));
    assert!(both_ways(&axis, &end_at(199_999)));
    // Exactly as far as the two half widths reach: KiCad compares with `<`, so no contact.
    assert!(!both_ways(&axis, &end_at(200_000)));
    assert!(!both_ways(&axis, &end_at(200_001)));
}

#[test]
fn segments_that_cross_collide_whatever_the_width() {
    let a = segment((0, 0), (1000, 1000), 0);
    let b = segment((0, 1000), (1000, 0), 0);
    assert!(both_ways(&a, &b));
    // A zero-width pair that only touches at an end still shares that point.
    assert!(both_ways(&a, &segment((1000, 1000), (2000, 0), 0)));
    assert!(!both_ways(&a, &segment((1001, 1001), (2000, 0), 0)));
}

#[test]
fn segments_of_odd_width_can_answer_differently_in_the_two_orders() {
    // KiCad adds `(width + 1) / 2` for the first and `width / 2` for the second.
    let wide = segment((0, 0), (1000, 0), 3);
    let thin = segment((0, 2), (1000, 2), 2);
    assert!(wide.collides(&thin));
    assert!(!thin.collides(&wide));
}

#[test]
fn circle_inside_a_polygon_collides() {
    let square = polygon(&[
        (-1_000_000, -1_000_000),
        (1_000_000, -1_000_000),
        (1_000_000, 1_000_000),
        (-1_000_000, 1_000_000),
    ]);
    let inner = circle(0, 0, 10);
    assert!(both_ways(&square, &inner));
    assert!(!both_ways(&square, &circle(3_000_000, 0, 10)));
    // A small polygon inside a big one touches no edge either.
    let small = polygon(&[(-10, -10), (10, -10), (10, 10), (-10, 10)]);
    assert!(both_ways(&square, &small));
}

#[test]
fn polygon_notch_is_outside() {
    let u = polygon(&[
        (0, 0),
        (3000, 0),
        (3000, 3000),
        (2000, 3000),
        (2000, 1000),
        (1000, 1000),
        (1000, 3000),
        (0, 3000),
    ]);
    assert!(!both_ways(&u, &circle(1500, 2000, 100)));
    assert!(both_ways(&u, &circle(1500, 2000, 600)));
    assert!(both_ways(&u, &circle(500, 2000, 10)));
}

#[test]
fn arc_track_meets_its_own_curve() {
    let arc = half_circle(0);
    assert!(both_ways(&arc, &circle(0, 1_000_000, 100_000)));
    assert!(!both_ways(&arc, &circle(0, 0, 100_000)));
    // The far side of the circle the arc belongs to is not on the arc.
    assert!(!both_ways(&arc, &circle(0, -1_000_000, 100_000)));
}

#[test]
fn a_circle_that_holds_the_whole_arc_does_not_touch_it() {
    // KiCad measures the arc against the circle's outline, not its disc.
    assert!(!both_ways(&half_circle(0), &circle(0, 0, 5_000_000)));
}

#[test]
fn arc_against_segment_rect_and_polygon() {
    let arc = half_circle(0);
    assert!(both_ways(&arc, &segment((0, 900_000), (0, 1_100_000), 0)));
    assert!(!both_ways(&arc, &segment((0, 100), (0, 500_000), 0)));
    assert!(both_ways(&arc, &rect(-100_000, 900_000, 200_000, 200_000)));
    assert!(!both_ways(&arc, &rect(-100_000, 100_000, 200_000, 200_000)));
    // The arc starts inside the rectangle.
    assert!(both_ways(&arc, &rect(900_000, -100_000, 200_000, 200_000)));
    let square = polygon(&[
        (-100_000, 900_000),
        (100_000, 900_000),
        (100_000, 1_100_000),
        (-100_000, 1_100_000),
    ]);
    assert!(both_ways(&arc, &square));
    let far = polygon(&[(-100, 100), (100, 100), (100, 300), (-100, 300)]);
    assert!(!both_ways(&arc, &far));
}

#[test]
fn arc_against_arc() {
    let arc = half_circle(0);
    let crossing = Shape::Arc {
        arc: ShapeArc {
            start: v(0, 0),
            mid: v(500_000, 500_000),
            end: v(1_000_000, 0),
            width: 0,
        },
        width: 0,
    };
    assert!(both_ways(&arc, &crossing));
    let inside = Shape::Arc {
        arc: ShapeArc {
            start: v(-300_000, 0),
            mid: v(0, 300_000),
            end: v(300_000, 0),
            width: 0,
        },
        width: 0,
    };
    assert!(!both_ways(&arc, &inside));
}

#[test]
fn a_point_on_an_arc_counts_up_to_half_its_width() {
    // KiCad compares an arc's distance with `<=`.
    let arc = half_circle(200_000);
    assert!(arc.collides_point(v(0, 1_100_000)));
    assert!(!arc.collides_point(v(0, 1_100_001)));
    assert!(!half_circle(0).collides_point(v(0, 1_000_001)));
    assert!(half_circle(0).collides_point(v(0, 1_000_000)));
    // Below the arc's own half of the circle the nearest point is an end.
    assert!(!half_circle(0).collides_point(v(0, -1_000_000)));
}

#[test]
fn touching_counts_as_a_collision_for_rectangles_only() {
    let r = rect(0, 0, 1000, 1000);
    assert!(both_ways(&r, &rect(1000, 0, 1000, 1000)));
    assert!(!both_ways(&r, &rect(1001, 0, 1000, 1000)));
    // A circle whose edge just reaches the rectangle does not collide: `<`.
    assert!(!both_ways(&r, &circle(1100, 500, 100)));
    assert!(both_ways(&r, &circle(1099, 500, 100)));
    assert!(both_ways(&r, &circle(500, 500, 10)));
    assert!(r.collides_point(v(1000, 1000)));
    assert!(!r.collides_point(v(1001, 1000)));
    assert!(!circle(0, 0, 100).collides_point(v(100, 0)));
    assert!(circle(0, 0, 100).collides_point(v(99, 0)));
    assert!(segment((0, 0), (1000, 0), 200).collides_point(v(500, 99)));
    assert!(!segment((0, 0), (1000, 0), 200).collides_point(v(500, 100)));
}

#[test]
fn rect_against_segment_and_polygon() {
    let r = rect(0, 0, 1000, 1000);
    assert!(both_ways(&r, &segment((-500, 500), (1500, 500), 0)));
    assert!(both_ways(&r, &segment((500, 500), (600, 600), 0)));
    assert!(!both_ways(&r, &segment((-500, 1100), (1500, 1100), 0)));
    assert!(both_ways(&r, &segment((-500, 1100), (1500, 1100), 400)));
    assert!(!both_ways(&r, &segment((-500, 1200), (1500, 1200), 400)));
    let tri = polygon(&[(2000, 2000), (3000, 2000), (2500, 3000)]);
    assert!(!both_ways(&r, &tri));
    let around = polygon(&[(-100, -100), (2000, -100), (2000, 2000), (-100, 2000)]);
    assert!(both_ways(&r, &around));
}

#[test]
fn a_chain_with_a_width_is_a_stroke_without_an_inside() {
    let ring = |width| {
        Shape::chain(
            ShapeLineChain::from_points(
                vec![
                    v(-1000, -1000),
                    v(1000, -1000),
                    v(1000, 1000),
                    v(-1000, 1000),
                ],
                true,
            ),
            width,
        )
    };
    // Unstroked, a closed chain is a filled outline.
    assert!(both_ways(&ring(0), &circle(0, 0, 10)));
    assert!(!both_ways(&ring(100), &circle(0, 0, 10)));
    assert!(both_ways(&ring(100), &circle(1040, 0, 10)));
    assert!(!both_ways(&ring(100), &circle(1100, 0, 10)));
    assert!(!both_ways(
        &ring(100),
        &segment((-500, -500), (500, 500), 0)
    ));
    assert!(both_ways(
        &ring(100),
        &segment((-500, -500), (1500, -500), 0)
    ));
}

#[test]
fn compound_is_any() {
    let compound = Shape::Compound(vec![circle(0, 0, 100), circle(10_000, 0, 100)]);
    let through_second = segment((9000, 0), (20_000, 0), 10);
    assert!(both_ways(&compound, &through_second));
    assert!(!both_ways(&compound, &segment((2000, 0), (8000, 0), 10)));
    let other = Shape::Compound(vec![
        circle(50_000, 0, 10),
        segment((9950, 0), (9950, 1000), 10),
    ]);
    assert!(both_ways(&compound, &other));
    assert!(!both_ways(&compound, &Shape::Compound(Vec::new())));
    assert!(compound.collides_point(v(10_050, 0)));
    assert!(!compound.collides_point(v(5000, 0)));
}

#[test]
fn collides_is_symmetric() {
    let shapes = vec![
        circle(0, 0, 500_000),
        circle(600_000, 0, 250_000),
        circle(0, 1_000_000, 100_000),
        segment((-1_000_000, 0), (1_000_000, 0), 200_000),
        segment((0, 100_000), (0, 2_000_000), 200_000),
        segment((5_000_000, 5_000_000), (6_000_000, 5_000_000), 0),
        rect(-100_000, 900_000, 200_000, 200_000),
        rect(-2_000_000, -2_000_000, 100_000, 100_000),
        polygon(&[
            (-2_000_000, -2_000_000),
            (2_000_000, -2_000_000),
            (2_000_000, 2_000_000),
            (-2_000_000, 2_000_000),
        ]),
        polygon(&[
            (0, 0),
            (3000, 0),
            (3000, 3000),
            (2000, 3000),
            (2000, 1000),
            (1000, 1000),
        ]),
        half_circle(0),
        half_circle(200_000),
        Shape::chain(
            ShapeLineChain::from_points(vec![v(-50, -50), v(50, -50), v(50, 50)], false),
            0,
        ),
        Shape::chain(
            ShapeLineChain::from_points(
                vec![v(0, 0), v(1_000_000, 0), v(1_000_000, 900_000)],
                false,
            ),
            100_000,
        ),
        Shape::Compound(vec![
            circle(0, 0, 100),
            segment((0, 0), (3_000_000, 0), 100),
        ]),
    ];
    for a in &shapes {
        for b in &shapes {
            both_ways(a, b);
        }
    }
}

#[test]
fn far_coordinates_do_not_overflow() {
    let far = 2_147_000_000;
    let spanning = segment((-far, 0), (far, 0), 1000);
    // Near the high end, the middle and the low end of a segment as long as the whole range.
    assert!(both_ways(&spanning, &circle(far - 100, 400, 200)));
    assert!(both_ways(&spanning, &circle(0, 600, 200)));
    assert!(!both_ways(&spanning, &circle(0, 701, 200)));
    assert!(!both_ways(&spanning, &circle(-far, -2000, 500)));
    assert!(both_ways(&spanning, &circle(-far, -999, 500)));

    assert!(both_ways(
        &circle(far, far, 500),
        &circle(far - 900, far, 500)
    ));
    assert!(!both_ways(
        &circle(far, far, 500),
        &circle(far - 1000, far, 500)
    ));
    assert!(!both_ways(&circle(-far, -far, 500), &circle(far, far, 500)));

    let corner = polygon(&[
        (far - 1000, far - 1000),
        (far, far - 1000),
        (far, far),
        (far - 1000, far),
    ]);
    assert!(both_ways(&corner, &circle(far - 500, far - 500, 10)));
    assert!(!both_ways(&corner, &circle(far - 2000, far - 500, 10)));
    assert!(both_ways(
        &rect(far - 1000, far - 1000, 1000, 1000),
        &circle(far, far, 10)
    ));

    let big = Shape::Arc {
        arc: ShapeArc {
            start: v(far, 0),
            mid: v(0, far),
            end: v(-far, 0),
            width: 0,
        },
        width: 0,
    };
    assert!(both_ways(&big, &circle(0, far, 1000)));
    assert!(!both_ways(&big, &circle(0, 0, 1000)));
}

#[test]
fn bbox_covers_the_shape() {
    let b = circle(100, 200, 50).bbox().unwrap();
    assert_eq!((b.origin, b.size), (v(50, 150), v(100, 100)));
    let b = segment((0, 0), (1000, 0), 200).bbox().unwrap();
    assert_eq!((b.origin, b.size), (v(-100, -100), v(1200, 200)));
    let b = rect(10, 10, -5, -5).bbox().unwrap();
    assert_eq!((b.origin, b.size), (v(5, 5), v(5, 5)));
    let b = half_circle(0).bbox().unwrap();
    assert_eq!(
        (b.origin, b.size),
        (v(-1_000_000, 0), v(2_000_000, 1_000_000))
    );
    let b = Shape::Compound(vec![circle(0, 0, 10), circle(100, 0, 10)])
        .bbox()
        .unwrap();
    assert_eq!((b.origin, b.size), (v(-10, -10), v(120, 20)));
    assert!(Shape::Compound(Vec::new()).bbox().is_none());
}

fn arc3(start: (i32, i32), mid: (i32, i32), end: (i32, i32), width: i32) -> Shape {
    Shape::Arc {
        arc: ShapeArc {
            start: v(start.0, start.1),
            mid: v(mid.0, mid.1),
            end: v(end.0, end.1),
            width: 0,
        },
        width,
    }
}

#[test]
fn an_arc_of_enormous_radius_is_measured_along_its_chords() {
    // The radius passes half the `int` range, where KiCad tests the arc's own chords. The
    // track ends about 5.4 mm from the arc's start, further than the two strokes reach.
    let arc = arc3(
        (2_694_025, 1_399_405),
        (49_860, 1_747_874),
        (-5_905_706, 2_512_014),
        1_026_218,
    );
    let track = segment((9_890_278, 4_721_548), (7_471_184, 3_821_477), 1_608_616);
    assert!(!both_ways(&arc, &track));
    let near = segment((9_890_278, 4_721_548), (3_500_000, 1_600_000), 1_608_616);
    assert!(both_ways(&arc, &near));

    let flat = arc3(
        (0, -200_000_000),
        (50_000_000, -199_990_000),
        (100_000_000, -200_000_000),
        0,
    );
    assert!(both_ways(&flat, &circle(50_000_000, -199_400_000, 50_000)));
}

#[test]
fn a_huge_arc_meets_a_circle_on_its_start_point() {
    let far = 2_147_000_000;
    let big = arc3((far, 0), (0, far), (-far, 0), 0);
    assert!(both_ways(&big, &circle(far, 0, 1000)));
    assert!(both_ways(&big, &circle(-far, 0, 1000)));
    assert!(!both_ways(&big, &circle(0, 0, 1000)));
}

#[test]
fn arcs_whose_products_pass_64_bits_are_measured() {
    // About 6.2 million apart at their nearest, with strokes reaching 1.5 million each way.
    // Both radii pass the `int` range, which the C++ casts without defining the result, so only
    // the answer that distance fixes is pinned.
    let a = arc3(
        (2_798_822, -8_622_036),
        (-3_423_633, -1_314_266),
        (-8_408_991, 4_498_320),
        1_560_338,
    );
    let b = arc3(
        (1_942_483, 1_934_935),
        (401_964, 253_613),
        (5_868_117, 6_237_080),
        1_407_682,
    );
    assert!(!both_ways(&a, &b));
}

#[test]
fn a_straight_arc_of_the_whole_range_is_measured_by_its_chords() {
    let far = 2_147_000_000;
    // A right angle on a circle of radius far * sqrt( 2 ): past half the `int` range, so KiCad
    // measures the two chords.
    let corner = arc3((-far, -far), (far, -far), (far, far), 0);
    assert!(corner.collides_point(v(far, -far)));
    assert!(corner.collides_point(v(0, -far)));
    assert!(!corner.collides_point(v(0, 0)));
    assert!(!corner.collides_point(v(-far, far)));
    let other = arc3((far, -far), (far, far), (-far, far), 0);
    assert!(other.collides_point(v(far, far)));
    assert!(!other.collides_point(v(-far, -far)));
}

#[test]
fn an_outline_with_an_arc_over_the_whole_range_is_built() {
    // The polyline of an arc this large needs a square root of a saturated square.
    let far = 2_147_000_000;
    let mut chain = ShapeLineChain::new();
    chain.append_arc(ShapeArc {
        start: v(-far, -far),
        mid: v(far, far),
        end: v(-far + 1000, -far),
        width: 0,
    });
    chain.set_closed(true);
    let disc = Shape::simple(chain);
    assert!(disc.bbox().is_some());
    assert!(disc.collides_point(v(-far, -far)));
}

#[test]
fn an_outline_with_an_arc_is_measured_along_the_arc() {
    let mut chain = ShapeLineChain::new();
    chain.append_arc(ShapeArc {
        start: v(1_000_000, 0),
        mid: v(0, 1_000_000),
        end: v(-1_000_000, 0),
        width: 0,
    });
    chain.set_closed(true);
    for disc in [Shape::simple(chain.clone()), Shape::chain(chain, 0)] {
        // Neither is inside the triangle through the arc's three points.
        let small = circle(565_685, 565_685, 10_000);
        let short = segment((636_396, 636_396), (640_000, 640_000), 0);
        assert!(both_ways(&disc, &small));
        assert!(both_ways(&disc, &short));
        assert!(disc.collides_point(v(636_396, 636_396)));
        assert!(!both_ways(&disc, &circle(800_000, 800_000, 10_000)));
        assert!(!both_ways(
            &disc,
            &segment((800_000, 800_000), (820_000, 820_000), 0)
        ));
    }
}

#[test]
fn a_rectangle_with_no_width_is_a_line() {
    // Inside the bow of the arc and off it.
    assert!(!both_ways(&half_circle(0), &rect(0, 500_000, 0, 100_000)));
    assert!(both_ways(&half_circle(0), &rect(0, 900_000, 0, 200_000)));
}

#[test]
fn a_simple_outline_tests_a_point_by_its_nearest_point() {
    let sliver = polygon(&[(0, 0), (1000, 1), (1000, 1000), (0, 1000)]);
    assert!(!sliver.collides_point(v(600, 0)));
    assert!(sliver.collides_point(v(600, 1)));
}

#[test]
fn a_simple_outline_is_closed() {
    let open = Shape::simple(ShapeLineChain::from_points(
        vec![v(0, 0), v(1000, 0), v(1000, 1000)],
        false,
    ));
    assert!(both_ways(&open, &circle(800, 400, 10)));
}

#[test]
fn arcs_with_a_width_touch_when_their_strokes_do() {
    let wide = half_circle(100_000);
    let around = |radius: i32| arc3((radius, 0), (0, radius), (-radius, 0), 100_000);
    assert!(both_ways(&wide, &around(1_099_999)));
    assert!(both_ways(&wide, &around(1_100_000)));
    assert!(!both_ways(&wide, &around(1_100_001)));
}

#[test]
fn an_effectively_straight_arc_is_its_chord() {
    let flat = arc3((0, 0), (500_000, 0), (1_000_000, 0), 0);
    assert!(both_ways(
        &flat,
        &segment((500_000, -1000), (500_000, 1000), 0)
    ));
    assert!(both_ways(&flat, &circle(500_000, 10_000, 10_001)));
    assert!(!both_ways(&flat, &circle(500_000, 10_000, 10_000)));
    assert!(both_ways(&flat, &rect(400_000, -10, 100_000, 20)));
}

#[test]
fn an_arc_that_nearly_closes_leaves_its_gap_open() {
    let almost = arc3((1_000_000, 0), (-1_000_000, 0), (1_000_000, -1414), 0);
    assert!(both_ways(&almost, &circle(0, 1_000_000, 1000)));
    assert!(both_ways(&almost, &circle(0, -1_000_000, 1000)));
    assert!(!both_ways(&almost, &circle(0, 0, 1000)));
}
