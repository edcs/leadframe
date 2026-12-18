// Ported from KiCad: pcbnew/pad.cpp (PAD::HitTest), pcbnew/pcb_track.cpp (PCB_TRACK::HitTest, PCB_ARC::HitTest, PCB_VIA::HitTest, PCB_ARC::GetRadius, GetAngle, GetArcAngleStart), pcbnew/pcb_shape.h (PCB_SHAPE::HitTest), common/eda_shape.cpp (EDA_SHAPE::hitTest) @ 2608f6001b
// Deliberate differences: (1) Only the tests of a point, with no accuracy. (2) `PAD::HitTest` first passes over a point outside the pad's bounding radius. That is left out: it can only matter at the very corner of a pad, where the radius is rounded. (3) The drawn parts of a custom pad, an ellipse, and the edge of an unfilled rectangle with round corners are tested as their effective shapes, where KiCad cuts the first and the last into polygons and works out the distance to an ellipse. The answers are the same to within the board's maximum error. (4) The hatch lines aren't made here. A hatched circle, rectangle, polygon or ellipse is hit anywhere inside, where KiCad is hit on its edge and its hatch lines; a hatched arc or ellipse arc is hit on its own line only, where KiCad is hit on its hatch lines too. So a point between the hatch lines counts as on the shape, and one on an arc's hatch lines doesn't. It can move the end of a missing connection, but not change how many there are. (5) Differences of coordinates are worked in 64 bits, where the C++ wraps.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Whether a point is on an item, by KiCad's own rule for each kind. It isn't always the same as
//! touching the item's copper: a filled arc is hit across its whole sector, and a filled rectangle
//! in its corners even when they are round.

use lf_geom::arc::{angle_of_vector, calc_arc_center};
use lf_geom::units::rounded_hypot;
use lf_geom::{
    BezierPoly, EdaAngle, Seg, Shape, ShapeLineChain, Vector2I, polyline_of, test_segment_hit,
};

use crate::Shape as PcbShape;
use crate::bounding_box::is_ghost_layer;
use crate::effective_shape::{arc_center, calc_arc_angles, pad_flashed_shape, radius, shape_parts};
use crate::pad_shape::{
    PadPolygon, effective_hole_segment, round_rect_radius, transform_shape_to_polygon,
};
use crate::pcb_shape::FillMode;
use crate::shape_line_endings::shapes_with_line_endings;
use crate::stroke_params::LineEndingStyle;
use crate::{Arc, Board, BoardItem, Footprint, Pad, ShapeKind, Via};

/// `HitTest( p )` of a pad, track, arc, via or shape. False for anything else. `fp` is a pad's
/// footprint.
pub fn hit_test(board: &Board, item: &BoardItem, fp: Option<&Footprint>, p: Vector2I) -> bool {
    let max_error = board.design_settings.legacy.max_error;
    match item {
        BoardItem::Pad(pad) => pad_hit_test(pad, fp, p, max_error),
        BoardItem::Track(t) => test_segment_hit(p, t.start, t.end, t.width / 2),
        BoardItem::Arc(arc) => arc_hit_test(arc, p),
        BoardItem::Via(via) => via_hit_test(board, via, p),
        BoardItem::Shape(s) => shape_hit_test(s, p, max_error),
        _ => false,
    }
}

/// `b - a`.
fn way(a: Vector2I, b: Vector2I) -> (f64, f64) {
    (
        (i64::from(b.x) - i64::from(a.x)) as f64,
        (i64::from(b.y) - i64::from(a.y)) as f64,
    )
}

/// `VECTOR2I::Distance`.
fn distance(a: Vector2I, b: Vector2I) -> f64 {
    let (dx, dy) = way(a, b);
    (dx * dx + dy * dy).sqrt()
}

/// The angle of the way from `a` to `b`.
fn direction(a: Vector2I, b: Vector2I) -> EdaAngle {
    let (dx, dy) = way(a, b);
    angle_of_vector(dx, dy)
}

/// `PAD::HitTest`: inside the polygon of any layer, or in the hole.
fn pad_hit_test(pad: &Pad, fp: Option<&Footprint>, p: Vector2I, max_error: i32) -> bool {
    let transform = fp.map(|fp| &fp.transform);
    // A pad without a hole has one of no width, which is hit at its middle.
    let (a, b, width) = effective_hole_segment(pad, transform);
    let hole = Shape::Segment {
        seg: Seg::new(a, b),
        width,
    };
    hole.collides_point(p)
        || pad.padstack.unique_layers().into_iter().any(|layer| {
            let polygon = transform_shape_to_polygon(
                pad,
                layer,
                transform,
                pad.size(layer, transform),
                round_rect_radius(pad, layer, pad.padstack.size(layer)),
                0,
                max_error,
            );
            let inside = |points| ShapeLineChain::from_points(points, true).point_inside(p);
            match polygon {
                PadPolygon::Convex(outline) => inside(outline),
                PadPolygon::Custom { anchor, .. } => {
                    inside(anchor)
                        || pad_flashed_shape(pad, transform, layer, max_error).collides_point(p)
                }
            }
        })
}

/// `PCB_ARC::HitTest`.
fn arc_hit_test(arc: &Arc, p: Vector2I) -> bool {
    let (start, end) = (arc.track.start, arc.track.end);
    let reach = f64::from(arc.track.width) / 2.0;
    if distance(start, p) <= reach || distance(end, p) <= reach {
        return true;
    }
    let center = calc_arc_center(start, arc.mid, end);
    let away = rounded_hypot(
        i64::from(p.x) - i64::from(center.x),
        i64::from(p.y) - i64::from(center.y),
    );
    let radius = distance(center, start).min(f64::from(i32::MAX) / 2.0);
    if (away as f64 - radius).abs() > reach {
        return false;
    }
    // `GetAngle`.
    let from_start = direction(center, start);
    let mid = direction(center, arc.mid);
    let angle = (mid - from_start).normalize180() + (direction(center, end) - mid).normalize180();
    let around = (direction(center, p) - from_start.normalized()).normalized();
    if angle < EdaAngle::ANGLE_0 {
        around >= EdaAngle::ANGLE_360 + angle
    } else {
        around <= angle
    }
}

/// `PCB_VIA::HitTest`: on any layer the via reaches.
fn via_hit_test(board: &Board, via: &Via, p: Vector2I) -> bool {
    let (dx, dy) = way(via.position, p);
    let mut layers = via.padstack.unique_layers().into_iter();
    layers.any(|layer| {
        let reach = f64::from(via.width(layer) / 2);
        !is_ghost_layer(board, via, layer) && dx * dx + dy * dy <= reach * reach
    })
}

/// `EDA_SHAPE::hitTest`.
fn shape_hit_test(s: &PcbShape, p: Vector2I, max_error: i32) -> bool {
    let none = LineEndingStyle::None;
    if s.start_ending.style != none || s.end_ending.style != none {
        let shapes = shapes_with_line_endings(s, s.width(None), max_error);
        return shapes.iter().any(|shape| shape.collides_point(p));
    }
    let on_effective_shape = || {
        let parts = shape_parts(s, max_error);
        parts.into_iter().any(|t| t.into_shape().collides_point(p))
    };
    let hatched = matches!(
        s.fill,
        FillMode::Hatch | FillMode::ReverseHatch | FillMode::CrossHatch
    );
    let area = [ShapeKind::Circle, ShapeKind::Rectangle, ShapeKind::Poly];
    if hatched && area.contains(&s.kind) {
        return on_effective_shape();
    }
    let filled = s.fill == FillMode::FilledShape;
    let max_dist = f64::from(s.width(None).max(0)) / 2.0;
    // An `int` where KiCad passes it on.
    let reach = max_dist as i32;
    let reach_sq = i64::from(reach) * i64::from(reach);
    match s.kind {
        ShapeKind::Circle => {
            let (radius, dist) = (f64::from(radius(s)), distance(s.start, p));
            if filled {
                dist <= radius + max_dist
            } else {
                (radius - dist).abs() <= max_dist
            }
        }
        ShapeKind::Arc => {
            if distance(s.start, p) <= max_dist || distance(s.end, p) <= max_dist {
                return true;
            }
            let center = arc_center(s);
            let (radius, dist) = (f64::from(radius(s)), distance(center, p));
            let near = if filled {
                dist <= radius + max_dist
            } else {
                (radius - dist).abs() <= max_dist
            };
            let (start, end) = calc_arc_angles(s);
            let (start, end) = (start.normalized(), end.normalized());
            let at = direction(center, p).normalized();
            near && if end > start {
                at >= start && at <= end
            } else {
                at >= start || at <= end
            }
        }
        ShapeKind::Bezier => BezierPoly::cubic(s.start, s.bezier_c1, s.bezier_c2, s.end)
            .get_poly(max_error)
            .windows(2)
            .any(|pair| test_segment_hit(p, pair[0], pair[1], reach)),
        ShapeKind::Segment => test_segment_hit(p, s.start, s.end, reach),
        ShapeKind::Rectangle => {
            let (a, c) = (s.start, s.end);
            let corners = [a, Vector2I::new(c.x, a.y), c, Vector2I::new(a.x, c.y)];
            if filled {
                let outline = ShapeLineChain::from_points(corners.to_vec(), true);
                filled_outline_hit(&outline, p, reach_sq)
            } else if s.corner_radius > 0 {
                on_effective_shape()
            } else {
                (0..4).any(|i| test_segment_hit(p, corners[i], corners[(i + 1) % 4], reach))
            }
        }
        ShapeKind::Poly => (0..s.poly.outline_count()).any(|i| {
            let mut outline = polyline_of(s.poly.outline(i));
            if filled {
                outline.set_closed(true);
                filled_outline_hit(&outline, p, reach_sq)
            } else {
                // `SHAPE_POLY_SET::CollideEdge`, which counts an edge just in reach.
                let mut edges = (0..outline.segment_count()).map(|j| outline.segment(j));
                edges.any(|edge| edge.squared_distance(p) <= reach_sq)
            }
        }),
        ShapeKind::Ellipse | ShapeKind::EllipseArc => on_effective_shape(),
    }
}

/// `SHAPE_POLY_SET::Collide( p, clearance )` for one closed outline.
fn filled_outline_hit(outline: &ShapeLineChain, p: Vector2I, clearance_sq: i64) -> bool {
    outline.point_inside(p)
        || (0..outline.segment_count()).any(|i| {
            let d = outline.segment(i).squared_distance(p);
            d == 0 || d < clearance_sq
        })
}
