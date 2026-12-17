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
    Shape::Simple(ShapeLineChain::from_points(points, true))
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
    let ring = |width| Shape::Chain {
        chain: ShapeLineChain::from_points(
            vec![
                v(-1000, -1000),
                v(1000, -1000),
                v(1000, 1000),
                v(-1000, 1000),
            ],
            true,
        ),
        width,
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
        Shape::Chain {
            chain: ShapeLineChain::from_points(vec![v(-50, -50), v(50, -50), v(50, 50)], false),
            width: 0,
        },
        Shape::Chain {
            chain: ShapeLineChain::from_points(
                vec![v(0, 0), v(1_000_000, 0), v(1_000_000, 900_000)],
                false,
            ),
            width: 100_000,
        },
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
