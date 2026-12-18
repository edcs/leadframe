// Ported from KiCad: libs/kimath/src/convert_basic_shapes_to_polygon.cpp and libs/kimath/include/convert_basic_shapes_to_polygon.h (RECT_CHAMFER_POSITIONS, TransformCircleToPolygon for a SHAPE_LINE_CHAIN, TransformOvalToPolygon, ROUNDED_CORNER, CornerListToPolygon, CornerListRemoveDuplicates, TransformTrapezoidToPolygon, TransformRoundChamferedRectToPolygon), libs/kimath/src/geometry/geometry_utils.cpp (GetArcToSegmentCount, CircleToEndSegmentDeltaRadius, MIN_SEGCOUNT_FOR_CIRCLE), libs/kimath/include/math/vector2d.h (VECTOR2I::Resize, Perpendicular, EuclideanNorm), libs/kimath/src/geometry/seg.cpp (SEG::ReflectPoint), libs/kimath/include/math/util.h (rescale) @ 2608f6001b
// Deliberate differences: only ERROR_INSIDE is ported, which is what the painter asks for, so the corner rounding never moves its error outside. TransformOvalToPolygon skips its final BooleanIntersection with the segment's box: with the error inside, every vertex is already within the box, so the intersection changes nothing. A polygon is returned as one outline, a Vec of points, rather than appended to a SHAPE_POLY_SET. `rescale` rounds in i128, and `RoundedHypot` is a rounded `f64::hypot`.
// SPDX-License-Identifier: GPL-3.0-or-later

//! KiCad's polygon approximations of circles, ovals, trapezoids and rounded or chamfered
//! rectangles.

use crate::arc::angle_of_vector;
use crate::{EdaAngle, Vector2I, ki_round};

/// `RECT_CHAMFER_POSITIONS`: which corners of a rectangle are chamfered, as bits.
pub const RECT_CHAMFER_TOP_LEFT: i32 = 1;
pub const RECT_CHAMFER_TOP_RIGHT: i32 = 2;
pub const RECT_CHAMFER_BOTTOM_LEFT: i32 = 4;
pub const RECT_CHAMFER_BOTTOM_RIGHT: i32 = 8;

/// `MIN_SEGCOUNT_FOR_CIRCLE`.
const MIN_SEGCOUNT_FOR_CIRCLE: f64 = 8.0;

/// `GetArcToSegmentCount`: how many segments approximate an arc of `arc_angle` degrees so that
/// no segment's middle is further than `error_max` from the arc.
pub fn get_arc_to_segment_count(radius: i32, error_max: i32, arc_angle: f64) -> i32 {
    // Avoid divide-by-zero.
    let radius = radius.max(1);
    let error_max = error_max.max(1);
    // Error relative to the radius value.
    let rel_error = f64::from(error_max) / f64::from(radius);
    // Minimal arc increment in degrees.
    let mut arc_increment = 180.0 / std::f64::consts::PI * (1.0 - rel_error).acos() * 2.0;
    // Ensure a minimal arc increment reasonable value for a circle (360.0 degrees). For very
    // small radius values, this is mandatory.
    arc_increment = arc_increment.min(360.0 / MIN_SEGCOUNT_FOR_CIRCLE);
    let seg_count = ki_round(arc_angle.abs() / arc_increment);
    // Ensure at least two segments are used for algorithmic safety.
    seg_count.max(2)
}

/// `CircleToEndSegmentDeltaRadius`: how far the ends of the segments of a circle cut into
/// `seg_count` pieces lie outside the circle that touches their middles.
pub fn circle_to_end_segment_delta_radius(radius: i32, seg_count: i32) -> i32 {
    // The minimal seg count is 3, otherwise we cannot calculate the result.
    let seg_count = if seg_count <= 2 { 3 } else { seg_count };
    let alpha = std::f64::consts::PI / f64::from(seg_count);
    ki_round((f64::from(radius) * (1.0 - 1.0 / alpha.cos())).abs())
}

/// `rescale( a, b, c )`: `a * b / c`, rounded half away from zero, in wide integers.
fn rescale(a: i128, b: i128, c: i128) -> i128 {
    if c == 0 {
        return 0;
    }
    let num = a * b;
    let sign = if (num < 0) != (c < 0) { -1 } else { 1 };
    sign * ((num.abs() + c.abs() / 2) / c.abs())
}

/// `VECTOR2I::EuclideanNorm`: the length, rounded to the nearest integer.
fn euclidean_norm(v: Vector2I) -> i32 {
    ki_round(f64::from(v.x).hypot(f64::from(v.y)))
}

/// `VECTOR2I::Perpendicular`.
fn perpendicular(v: Vector2I) -> Vector2I {
    Vector2I::new(v.y.wrapping_neg(), v.x)
}

/// `VECTOR2I::Resize`: the same direction with length `new_length`, which may be negative.
fn resize(v: Vector2I, new_length: i32) -> Vector2I {
    if v.x == 0 && v.y == 0 {
        return Vector2I::new(0, 0);
    }
    let (new_x, new_y) = if v.x.unsigned_abs() == v.y.unsigned_abs() {
        let n = f64::from(new_length).abs() * std::f64::consts::FRAC_1_SQRT_2;
        (n, n)
    } else {
        let x_sq = i128::from(v.x) * i128::from(v.x);
        let y_sq = i128::from(v.y) * i128::from(v.y);
        let l_sq = x_sq + y_sq;
        let new_length_sq = i128::from(new_length) * i128::from(new_length);
        (
            (rescale(new_length_sq, x_sq, l_sq) as f64).sqrt(),
            (rescale(new_length_sq, y_sq, l_sq) as f64).sqrt(),
        )
    };
    let x = if v.x < 0 {
        ki_round(new_x).wrapping_neg()
    } else {
        ki_round(new_x)
    };
    let y = if v.y < 0 {
        ki_round(new_y).wrapping_neg()
    } else {
        ki_round(new_y)
    };
    let sign = new_length.signum();
    Vector2I::new(x.wrapping_mul(sign), y.wrapping_mul(sign))
}

/// `SEG( a, b ).ReflectPoint( p )`: `p` mirrored about the line through `a` and `b`.
fn reflect_point(a: Vector2I, b: Vector2I, p: Vector2I) -> Vector2I {
    let d = b - a;
    let l_squared = i128::from(d.x) * i128::from(d.x) + i128::from(d.y) * i128::from(d.y);
    let ap = p - a;
    let t = i128::from(d.x) * i128::from(ap.x) + i128::from(d.y) * i128::from(ap.y);
    let (cx, cy) = if l_squared == 0 {
        (i128::from(p.x), i128::from(p.y))
    } else {
        (
            i128::from(a.x) + rescale(t, i128::from(d.x), l_squared),
            i128::from(a.y) + rescale(t, i128::from(d.y), l_squared),
        )
    };
    let clamp = |v: i128| v.clamp(i128::from(i32::MIN), i128::from(i32::MAX)) as i32;
    Vector2I::new(
        clamp(2 * cx - i128::from(p.x)),
        clamp(2 * cy - i128::from(p.y)),
    )
}

/// `TransformCircleToPolygon( SHAPE_LINE_CHAIN&, ... )` with `ERROR_INSIDE`: the circle's
/// vertices, starting half a step past the +X axis.
pub fn transform_circle_to_polygon(
    center: Vector2I,
    radius: i32,
    error: i32,
    min_seg_count: i32,
) -> Vec<Vector2I> {
    let mut num_segs = get_arc_to_segment_count(radius, error, 360.0);
    num_segs = num_segs.max(min_seg_count);
    // Round up to 8 to make segment approximations align properly at 45-degrees.
    num_segs = (num_segs + 7) / 8 * 8;
    let delta = 360.0 / f64::from(num_segs);
    let mut out = Vec::with_capacity(num_segs as usize);
    let mut angle = delta / 2.0;
    while angle < 360.0 {
        let corner = Vector2I::new(radius, 0).rotate(EdaAngle(angle));
        out.push(corner + center);
        angle += delta;
    }
    out
}

/// `TransformOvalToPolygon` with `ERROR_INSIDE`: a segment from `start` to `end` of width
/// `width` with round ends.
pub fn transform_oval_to_polygon(
    start: Vector2I,
    end: Vector2I,
    width: i32,
    error: i32,
    min_seg_count: i32,
) -> Vec<Vector2I> {
    let radius = width / 2;
    let mut num_segs = get_arc_to_segment_count(radius, error, 360.0);
    num_segs = num_segs.max(min_seg_count);
    // Round up to 8 to make segment approximations align properly at 45-degrees.
    num_segs = (num_segs + 7) / 8 * 8;
    let delta = 360.0 / f64::from(num_segs);

    // The end point is relative to the start; normalise so that endp.x >= 0.
    let mut endp = end - start;
    let mut startp = start;
    if endp.x < 0 {
        endp = start - end;
        startp = end;
    }
    let delta_angle = angle_of_vector(f64::from(endp.x), f64::from(endp.y));
    let seg_len = euclidean_norm(endp);

    // The outline of the equivalent horizontal segment from (0, 0) to (seg_len, 0).
    let mut poly = Vec::with_capacity(num_segs as usize + 4);
    // The right rounded end.
    poly.push(Vector2I::new(seg_len, radius));
    let mut angle = delta / 2.0;
    while angle < 180.0 {
        let mut corner = Vector2I::new(0, radius).rotate(EdaAngle(angle));
        corner.x = corner.x.wrapping_add(seg_len);
        poly.push(corner);
        angle += delta;
    }
    poly.push(Vector2I::new(seg_len, -radius));
    // The left rounded end.
    poly.push(Vector2I::new(0, -radius));
    let mut angle = delta / 2.0;
    while angle < 180.0 {
        poly.push(Vector2I::new(0, -radius).rotate(EdaAngle(angle)));
        angle += delta;
    }
    poly.push(Vector2I::new(0, radius));

    // Rotate and move the polygon to its place.
    poly.iter()
        .map(|p| p.rotate(-delta_angle) + startp)
        .collect()
}

/// `ROUNDED_CORNER`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct RoundedCorner {
    position: Vector2I,
    radius: i32,
}

impl RoundedCorner {
    fn new(x: i32, y: i32, radius: i32) -> RoundedCorner {
        RoundedCorner {
            position: Vector2I::new(x, y),
            radius,
        }
    }
}

/// `CornerListToPolygon` with `ERROR_INSIDE`. The corners must be convex, clockwise and free
/// of duplicates.
fn corner_list_to_polygon(corners: &[RoundedCorner], inflate: i32, error: i32) -> Vec<Vector2I> {
    let mut outline = Vec::new();
    let (Some(first), Some(last)) = (corners.first(), corners.last()) else {
        return outline;
    };
    let mut incoming = first.position - last.position;
    let count = corners.len();
    for n in 0..count {
        let cur = corners[n];
        let next = corners[(n + 1) % count];
        let outgoing = next.position - cur.position;

        if inflate == 0 && cur.radius == 0 {
            outline.push(cur.position);
        } else {
            let mut corner_position = cur.position;
            let mut radius = cur.radius;
            let end_angle;
            let tan_angle2;
            if (incoming.x == 0 && outgoing.y == 0) || (incoming.y == 0 && outgoing.x == 0) {
                end_angle = 90.0;
                tan_angle2 = 1.0;
            } else {
                let cos_num = f64::from(incoming.x) * f64::from(outgoing.x)
                    + f64::from(incoming.y) * f64::from(outgoing.y);
                let cos_den =
                    f64::from(euclidean_norm(incoming)) * f64::from(euclidean_norm(outgoing));
                let angle = (cos_num / cos_den).acos();
                tan_angle2 = ((std::f64::consts::PI - angle) / 2.0).tan();
                end_angle = angle.to_degrees();
            }

            if inflate != 0 && tan_angle2 != 0.0 {
                radius = radius.wrapping_add(inflate);
                // `Resize` takes an int, so the distance is truncated.
                corner_position = corner_position
                    + resize(incoming, (f64::from(inflate) / tan_angle2) as i32)
                    + resize(perpendicular(incoming), -inflate);
            }

            // Ensure 16+ segments per 360deg and ensure first & last segment are the same size.
            let num_segs = 16.max(get_arc_to_segment_count(radius, error, 360.0));
            let ang_delta = 360.0 / f64::from(num_segs);
            let mut last_seg = end_angle;
            if last_seg > 0.0 {
                while last_seg > ang_delta {
                    last_seg -= ang_delta;
                }
            } else {
                while last_seg < -ang_delta {
                    last_seg += ang_delta;
                }
            }
            let mut ang_pos = if last_seg == 0.0 {
                ang_delta
            } else {
                (ang_delta + last_seg) / 2.0
            };

            let arc_transition_distance = if tan_angle2 > 0.0 {
                f64::from(radius) / tan_angle2
            } else {
                0.0
            };
            let arc_start = corner_position - resize(incoming, arc_transition_distance as i32);
            let arc_center = arc_start + resize(perpendicular(incoming), radius);

            let arc_end = reflect_point(corner_position, arc_center, arc_start);
            let arc_start_origin = arc_start - arc_center;
            outline.push(arc_start);

            while ang_pos < end_angle {
                let pt = arc_start_origin.rotate(EdaAngle(-ang_pos));
                outline.push(pt + arc_center);
                ang_pos += ang_delta;
            }
            outline.push(arc_end);
        }
        incoming = outgoing;
    }
    outline
}

/// `CornerListRemoveDuplicates`.
fn corner_list_remove_duplicates(corners: &mut Vec<RoundedCorner>) {
    let Some(first) = corners.first() else {
        return;
    };
    let mut prev = first.position;
    let mut pos = corners.len();
    while pos > 0 {
        pos -= 1;
        if corners[pos].position == prev {
            corners.remove(pos);
        } else {
            prev = corners[pos].position;
        }
    }
}

/// The placement both rectangle builders take: `aPosition`, `aSize` and `aRotation`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RectPlacement {
    pub position: Vector2I,
    pub size: Vector2I,
    pub rotation: EdaAngle,
}

/// `TransformTrapezoidToPolygon` with `ERROR_INSIDE`. A rectangle is a trapezoid with no
/// deltas; `delta` is `( aDeltaX, aDeltaY )`.
pub fn transform_trapezoid_to_polygon(
    rect: RectPlacement,
    delta: (i32, i32),
    mut inflate: i32,
    error: i32,
) -> Vec<Vector2I> {
    let RectPlacement {
        position,
        size,
        rotation,
    } = rect;
    let (mut delta_x, mut delta_y) = delta;
    let mut size = Vector2I::new(size.x / 2, size.y / 2);
    let mut corners: Vec<RoundedCorner> = Vec::new();

    if inflate < 0 {
        if delta_x == 0 && delta_y == 0 {
            // A rectangle.
            size.x = 1.max(size.x.wrapping_add(inflate));
            size.y = 1.max(size.y.wrapping_add(inflate));
        } else if delta_x != 0 {
            // A horizontal trapezoid.
            let slope = f64::from(delta_x) / f64::from(size.x);
            let y_shrink = ki_round(
                f64::from(size.x).hypot(f64::from(delta_x)) * f64::from(inflate)
                    / f64::from(size.x),
            );
            size.y = 1.max(size.y.wrapping_add(y_shrink));
            size.x = 1.max(size.x.wrapping_add(inflate));
            delta_x = ki_round(f64::from(size.x) * slope);
            if delta_x > size.y {
                // Shrinking turned the trapezoid into a triangle.
                corners.push(RoundedCorner::new(-size.x, -size.y - delta_x, 0));
                corners.push(RoundedCorner::new(
                    ki_round(f64::from(size.y) / slope),
                    0,
                    0,
                ));
                corners.push(RoundedCorner::new(-size.x, size.y + delta_x, 0));
            }
        } else {
            // A vertical trapezoid.
            let slope = f64::from(delta_y) / f64::from(size.y);
            let x_shrink = ki_round(
                f64::from(size.y).hypot(f64::from(delta_y)) * f64::from(inflate)
                    / f64::from(size.y),
            );
            size.x = 1.max(size.x.wrapping_add(x_shrink));
            size.y = 1.max(size.y.wrapping_add(inflate));
            delta_y = ki_round(f64::from(size.y) * slope);
            if delta_y > size.x {
                corners.push(RoundedCorner::new(
                    0,
                    -ki_round(f64::from(size.x) / slope),
                    0,
                ));
                corners.push(RoundedCorner::new(size.x + delta_y, size.y, 0));
                corners.push(RoundedCorner::new(-size.x - delta_y, size.y, 0));
            }
        }
        inflate = 0;
    }

    if corners.is_empty() {
        corners.push(RoundedCorner::new(-size.x + delta_y, -size.y - delta_x, 0));
        corners.push(RoundedCorner::new(size.x - delta_y, -size.y + delta_x, 0));
        corners.push(RoundedCorner::new(size.x + delta_y, size.y - delta_x, 0));
        corners.push(RoundedCorner::new(-size.x - delta_y, size.y + delta_x, 0));
        if delta_y.unsigned_abs() == size.x.unsigned_abs()
            || delta_x.unsigned_abs() == size.y.unsigned_abs()
        {
            corner_list_remove_duplicates(&mut corners);
        }
    }

    let outline = corner_list_to_polygon(&corners, inflate, error);
    place(outline, rotation, position)
}

/// `TransformRoundChamferedRectToPolygon` with `ERROR_INSIDE`. `chamfer` is
/// `( aChamferRatio, aChamferCorners )`.
pub fn transform_round_chamfered_rect_to_polygon(
    rect: RectPlacement,
    mut corner_radius: i32,
    chamfer: (f64, i32),
    mut inflate: i32,
    error: i32,
) -> Vec<Vector2I> {
    let RectPlacement {
        position,
        size,
        rotation,
    } = rect;
    let (chamfer_ratio, chamfer_corners) = chamfer;
    let full = size;
    let mut size = Vector2I::new(size.x / 2, size.y / 2);
    let mut chamfer_deduct = 0.0;

    if inflate < 0 {
        size.x = 1.max(size.x.wrapping_add(inflate));
        size.y = 1.max(size.y.wrapping_add(inflate));
        chamfer_deduct = f64::from(inflate) * (2.0 - std::f64::consts::SQRT_2);
        corner_radius = 0.max(corner_radius.wrapping_add(inflate));
        inflate = 0;
    }

    let mut corners = vec![
        RoundedCorner::new(-size.x, -size.y, corner_radius),
        RoundedCorner::new(size.x, -size.y, corner_radius),
        RoundedCorner::new(size.x, size.y, corner_radius),
        RoundedCorner::new(-size.x, size.y, corner_radius),
    ];

    if chamfer_corners != 0 {
        let shorter_side = full.x.min(full.y);
        let chamfer = 0.max(ki_round(
            chamfer_ratio * f64::from(shorter_side) + chamfer_deduct,
        ));
        let cham_id = [
            RECT_CHAMFER_TOP_LEFT,
            RECT_CHAMFER_TOP_RIGHT,
            RECT_CHAMFER_BOTTOM_RIGHT,
            RECT_CHAMFER_BOTTOM_LEFT,
        ];
        let sign = [0, 1, -1, 0, 0, -1, 1, 0];
        let mut pos = 0usize;
        for (cc, id) in cham_id.into_iter().enumerate() {
            if chamfer_corners & id != 0 {
                corners[pos].radius = 0;
                if chamfer != 0 {
                    let cc = cc as i32;
                    corners.insert(pos + 1, corners[pos]);
                    let s = |k: i32| sign[(k & 7) as usize];
                    corners[pos].position.x += s(2 * cc) * chamfer;
                    corners[pos].position.y += s(2 * cc - 2) * chamfer;
                    corners[pos + 1].position.x += s(2 * cc + 1) * chamfer;
                    corners[pos + 1].position.y += s(2 * cc - 1) * chamfer;
                    pos += 1;
                }
            }
            pos += 1;
        }
        corner_list_remove_duplicates(&mut corners);
    }

    let outline = corner_list_to_polygon(&corners, inflate, error);
    place(outline, rotation, position)
}

/// `outline.Rotate( rotation )` unless the rotation is zero, then `outline.Move( position )`.
fn place(outline: Vec<Vector2I>, rotation: EdaAngle, position: Vector2I) -> Vec<Vector2I> {
    let turn = rotation.0 != 0.0;
    outline
        .into_iter()
        .map(|p| if turn { p.rotate(rotation) } else { p } + position)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_counts_follow_the_error() {
        // A 1 mm radius at 5 um: 2 * acos(0.995) is about 11.46 degrees, so 31 segments.
        assert_eq!(get_arc_to_segment_count(1_000_000, 5_000, 360.0), 31);
        // Tiny radii still get eight segments per circle.
        assert_eq!(get_arc_to_segment_count(1, 5_000, 360.0), 8);
        assert_eq!(get_arc_to_segment_count(1, 5_000, 10.0), 2);
    }

    #[test]
    fn circles_round_up_to_eight_segments() {
        let pts = transform_circle_to_polygon(Vector2I::new(0, 0), 1_000_000, 5_000, 16);
        assert_eq!(pts.len(), 32);
        // Every vertex is on the circle, so the error is inside.
        for p in pts {
            let r = f64::from(p.x).hypot(f64::from(p.y));
            assert!((r - 1e6).abs() <= 1.0);
        }
    }

    #[test]
    fn a_chamfered_corner_adds_a_vertex() {
        let rect = RectPlacement {
            position: Vector2I::new(0, 0),
            size: Vector2I::new(2_000_000, 1_000_000),
            rotation: EdaAngle(0.0),
        };
        let plain = transform_round_chamfered_rect_to_polygon(rect, 0, (0.2, 0), 0, 5_000);
        assert_eq!(plain.len(), 4);
        let cut = transform_round_chamfered_rect_to_polygon(
            rect,
            0,
            (0.2, RECT_CHAMFER_TOP_LEFT),
            0,
            5_000,
        );
        assert_eq!(cut.len(), 5);
        assert!(cut.contains(&Vector2I::new(-1_000_000, -300_000)));
        assert!(cut.contains(&Vector2I::new(-800_000, -500_000)));
    }

    #[test]
    fn ovals_cover_the_segment() {
        let pts = transform_oval_to_polygon(
            Vector2I::new(0, 0),
            Vector2I::new(0, 2_000_000),
            1_000_000,
            5_000,
            16,
        );
        let max_y = pts.iter().map(|p| p.y).max().unwrap();
        let min_y = pts.iter().map(|p| p.y).min().unwrap();
        assert!(max_y <= 2_500_000 && max_y > 2_490_000);
        assert!((-500_000..-490_000).contains(&min_y));
    }
}
