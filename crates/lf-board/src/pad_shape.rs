// Ported from KiCad: pcbnew/pad.cpp (PAD::TransformShapeToPolygon, PAD::ShapePos, PAD::SwapShapePositions, PAD::IsRound, PAD::IsRoundDrill, PAD::BuildEffectiveShapes for the hole, PAD::MergePrimitivesAsPolygon for the anchor, PAD::GetSolderPasteMargin, PAD::GetSolderMaskExpansion, PAD::rebakePrimitiveToFootprint), pcbnew/padstack.cpp (PADSTACK::RoundRectRadius), pcbnew/pcb_shape.cpp (PCB_SHAPE::RebakeWithScale, rebakeFromTransform, transformPolyVertices) @ 717864d
// Deliberate differences: a pad reads its board-frame values through its footprint's transform, as the board model gives them. A custom pad isn't merged into one polygon: its anchor comes back as a polygon and its primitives are drawn one by one (they share a colour and a depth, so the overlap doesn't show), and a margin on a custom pad isn't applied. GetSolderPasteMargin and GetSolderMaskExpansion don't evaluate DRC rules, which a board file alone doesn't carry. A custom pad's primitives are rebaked for the footprint's scale when drawn or measured rather than kept rebaked; an ellipse primitive scaled unevenly always becomes a polygon, where KiCad keeps an axis-aligned one an ellipse of the same curve, and a polygon's arcs scaled unevenly move by their three points.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The polygon of a pad's shape on a layer, its hole, and its paste margin.

use crate::padstack::{DrillShape, PadShape, is_back_layer, is_front_layer};
use crate::{Board, Footprint, LayerSet, Pad, PcbLayerId};
use lf_geom::{EdaAngle, TransformTrs, Vector2I, ki_round};

use lf_geom::shape_polygon::{
    ArcError, RectPlacement, transform_circle_to_polygon, transform_oval_to_polygon,
    transform_round_chamfered_rect_to_polygon, transform_trapezoid_to_polygon,
};

/// A pad's shape on one layer.
#[derive(Debug, Clone, PartialEq)]
pub enum PadPolygon {
    /// A convex outline in board coordinates.
    Convex(Vec<Vector2I>),
    /// A custom shape: the anchor's convex outline, and the frame its primitives are drawn in
    /// (they turn by `angle` about the origin, then move to `origin`).
    Custom {
        anchor: Vec<Vector2I>,
        angle: EdaAngle,
        origin: Vector2I,
    },
}

/// `PAD::ShapePos`: the shape's centre, which a shape offset moves away from the hole.
pub fn shape_pos(pad: &Pad, layer: PcbLayerId, fp: Option<&TransformTrs>) -> Vector2I {
    let pos = pad.position(fp);
    let offset = pad.offset(layer, fp);
    if offset.x == 0 && offset.y == 0 {
        return pos;
    }
    pos + offset.rotate(pad.orientation(fp))
}

/// `PAD::SwapShapePositions`: two pads trade the centres of their copper shapes on `layer`
/// (the active layer, for a padstack with more than one shape), each keeping its own shape
/// offset and orientation. Both pads are in the footprint placed by `fp`.
pub fn swap_shape_positions(
    lhs: &mut Pad,
    rhs: &mut Pad,
    layer: PcbLayerId,
    fp: Option<&TransformTrs>,
) {
    let lhs_shape = shape_pos(lhs, layer, fp);
    let rhs_shape = shape_pos(rhs, layer, fp);
    let lhs_offset = lhs.offset(layer, fp).rotate(lhs.orientation(fp));
    let rhs_offset = rhs.offset(layer, fp).rotate(rhs.orientation(fp));
    lhs.set_position(rhs_shape - lhs_offset, fp);
    rhs.set_position(lhs_shape - rhs_offset, fp);
}

/// `PAD::IsRound`.
pub(crate) fn is_round(pad: &Pad, layer: PcbLayerId, size: Vector2I) -> bool {
    let shape = pad.shape(layer);
    shape == PadShape::Circle || (shape == PadShape::Oval && size.x == size.y)
}

/// `PADSTACK::RoundRectRadius` on the board-frame size.
pub fn round_rect_radius(pad: &Pad, layer: PcbLayerId, size: Vector2I) -> i32 {
    ki_round(f64::from(size.x.min(size.y)) * pad.padstack.round_rect_radius_ratio(layer))
}

/// `PAD::TransformShapeToPolygon( buffer, layer, clearance, maxError, errorLoc )`, with the
/// pad's size overridable (the painter draws a pad with a margin that differs between axes as
/// a resized copy).
pub fn transform_shape_to_polygon(
    pad: &Pad,
    layer: PcbLayerId,
    fp: Option<&TransformTrs>,
    size: Vector2I,
    corner_radius: i32,
    clearance: i32,
    max_error: impl Into<ArcError>,
) -> PadPolygon {
    let max_error = max_error.into();
    // Minimal segment count to approximate a circle to create the polygonal pad shape. This
    // minimal value is mainly for very small pads, like SM0402.
    const PAD_MIN_SEG_PER_CIRCLE_COUNT: i32 = 16;
    let dx = size.x / 2;
    let dy = size.y / 2;
    let pos = shape_pos(pad, layer, fp);
    let orientation = pad.orientation(fp);

    match pad.shape(layer) {
        PadShape::Circle | PadShape::Oval => {
            // Note: dx == dy is not guaranteed for circle pads in legacy boards.
            if is_round(pad, layer, size) {
                PadPolygon::Convex(transform_circle_to_polygon(
                    pos,
                    dx.wrapping_add(clearance),
                    max_error,
                    PAD_MIN_SEG_PER_CIRCLE_COUNT,
                ))
            } else {
                let half_width = dx.min(dy);
                let delta = Vector2I::new(dx - half_width, dy - half_width).rotate(orientation);
                PadPolygon::Convex(transform_oval_to_polygon(
                    pos - delta,
                    pos + delta,
                    half_width.wrapping_add(clearance).wrapping_mul(2),
                    max_error,
                    PAD_MIN_SEG_PER_CIRCLE_COUNT,
                ))
            }
        }
        shape @ (PadShape::Trapezoid | PadShape::Rectangle) => {
            let trap_delta = pad.padstack.trapezoid_delta_size(layer);
            let (ddx, ddy) = if shape == PadShape::Trapezoid {
                (trap_delta.x / 2, trap_delta.y / 2)
            } else {
                (0, 0)
            };
            PadPolygon::Convex(transform_trapezoid_to_polygon(
                RectPlacement {
                    position: pos,
                    size,
                    rotation: orientation,
                },
                (ddx, ddy),
                clearance,
                max_error,
            ))
        }
        shape @ (PadShape::ChamferedRect | PadShape::RoundRect) => {
            let do_chamfer = shape == PadShape::ChamferedRect;
            let chamfer = if do_chamfer {
                (
                    pad.padstack.chamfer_ratio(layer),
                    pad.padstack.chamfer_positions(layer),
                )
            } else {
                (0.0, 0)
            };
            PadPolygon::Convex(transform_round_chamfered_rect_to_polygon(
                RectPlacement {
                    position: pos,
                    size,
                    rotation: orientation,
                },
                corner_radius,
                chamfer,
                clearance,
                max_error,
            ))
        }
        PadShape::Custom => {
            // `MergePrimitivesAsPolygon`: the anchor pad is always at 0,0.
            let anchor = match pad.padstack.anchor_shape(layer) {
                PadShape::Rectangle => {
                    let (x0, y0) = (-size.x / 2, -size.y / 2);
                    vec![
                        Vector2I::new(x0, y0),
                        Vector2I::new(x0 + size.x, y0),
                        Vector2I::new(x0 + size.x, y0 + size.y),
                        Vector2I::new(x0, y0 + size.y),
                    ]
                }
                _ => transform_circle_to_polygon(Vector2I::new(0, 0), size.x / 2, max_error, 0),
            };
            let anchor = anchor
                .into_iter()
                .map(|p| p.rotate(orientation) + pos)
                .collect();
            PadPolygon::Custom {
                anchor,
                angle: orientation,
                origin: pos,
            }
        }
    }
}

/// `PAD::IsRoundDrill`.
pub(crate) fn is_round_drill(pad: &Pad, fp: Option<&TransformTrs>) -> bool {
    let drill = pad.drill_size(fp);
    pad.padstack.drill.shape == DrillShape::Circle
        || (pad.padstack.drill.shape == DrillShape::Oblong && drill.x == drill.y)
}

/// `PAD::BuildEffectiveShapes` for the hole: a segment and its width, whatever the drill
/// size. The ends are the same point for a round hole.
pub(crate) fn effective_hole_segment(
    pad: &Pad,
    fp: Option<&TransformTrs>,
) -> (Vector2I, Vector2I, i32) {
    let drill = pad.drill_size(fp);
    // `GetDrillSize() / 2`, which rounds.
    let half_size = drill.div_round(2.0);
    let (half_width, half_len) = if is_round_drill(pad, fp) {
        (half_size.x, Vector2I::new(0, 0))
    } else {
        let half_width = half_size.x.min(half_size.y);
        (
            half_width,
            Vector2I::new(
                half_size.x.wrapping_sub(half_width),
                half_size.y.wrapping_sub(half_width),
            ),
        )
    };
    let half_len = half_len.rotate(pad.orientation(fp));
    let pos = pad.position(fp);
    (pos - half_len, pos + half_len, half_width.wrapping_mul(2))
}

/// The pad's hole, `GetEffectiveHoleShape`: a segment and its width. The ends are the same
/// point for a round hole. `None` when the pad has no hole.
pub fn effective_hole_shape(
    pad: &Pad,
    fp: Option<&TransformTrs>,
) -> Option<(Vector2I, Vector2I, i32)> {
    let drill = pad.drill_size(fp);
    if drill.x <= 0 || drill.y <= 0 {
        return None;
    }
    Some(effective_hole_segment(pad, fp))
}

/// `PAD::GetSolderMaskExpansion( layer )`, without DRC rules: the pad's own margin, else its
/// footprint's, else the board's, no less than minus half the pad's smaller side.
pub fn solder_mask_expansion(
    pad: &Pad,
    layer: PcbLayerId,
    fp: Option<(&Footprint, &TransformTrs)>,
    board: &Board,
) -> i32 {
    // Pads defined only on mask layers (and perhaps on other tech layers) use the shape
    // defined by the pad settings only.
    if pad.layer_set().0 & LayerSet::all_cu_mask().0 == 0 {
        return 0;
    }
    let (outer, cu_layer) = if is_front_layer(layer) {
        (&pad.padstack.front_outer, PcbLayerId::F_CU)
    } else if is_back_layer(layer) {
        (&pad.padstack.back_outer, PcbLayerId::B_CU)
    } else {
        return 0;
    };
    let mut margin = outer
        .solder_mask_margin
        .or_else(|| fp.and_then(|(f, _)| f.local_solder_mask_margin))
        .unwrap_or(board.design_settings.solder_mask_expansion);
    // Ensure the mask has a size always >= 0.
    if margin < 0 {
        let size = pad.padstack.size(cu_layer);
        margin = margin.max(-size.x.min(size.y) / 2);
    }
    margin
}

/// `PAD::GetSolderPasteMargin( layer )`, without DRC rules.
pub fn solder_paste_margin(
    pad: &Pad,
    layer: PcbLayerId,
    fp: Option<(&Footprint, &TransformTrs)>,
    board: &Board,
) -> Vector2I {
    // Pads defined only on mask layers (and perhaps on other tech layers) use the shape
    // defined by the pad settings only.
    if pad.layer_set().0 & LayerSet::all_cu_mask().0 == 0 {
        return Vector2I::new(0, 0);
    }
    let (outer, cu_layer) = if is_front_layer(layer) {
        (&pad.padstack.front_outer, PcbLayerId::F_CU)
    } else if is_back_layer(layer) {
        (&pad.padstack.back_outer, PcbLayerId::B_CU)
    } else {
        return Vector2I::new(0, 0);
    };
    let bds = &board.design_settings;
    let margin = outer
        .solder_paste_margin
        .or_else(|| fp.and_then(|(f, _)| f.local_solder_paste_margin))
        .unwrap_or(bds.solder_paste_margin);
    let ratio = outer
        .solder_paste_margin_ratio
        .or_else(|| fp.and_then(|(f, _)| f.local_solder_paste_margin_ratio))
        .unwrap_or(bds.solder_paste_margin_ratio);
    let size = pad.size(cu_layer, fp.map(|(_, t)| t));
    let mut m = Vector2I::new(
        margin.wrapping_add(ki_round(f64::from(size.x) * ratio)),
        margin.wrapping_add(ki_round(f64::from(size.y) * ratio)),
    );
    // Ensure paste have a size always >= 0.
    if pad.shape(layer) != PadShape::Custom {
        m.x = m.x.max(-size.x / 2);
        m.y = m.y.max(-size.y / 2);
    }
    m
}

/// `PCB_SHAPE::RebakeWithScale`: a custom pad's primitive, kept in the pad's frame at the
/// library's size, as the scale `(sx, sy)` puts it (`PAD::GetPrimitiveLibScale`). The line
/// width stays: `PCB_SHAPE::GetWidth` doesn't scale a pad's primitive. A circle or arc scaled
/// unevenly becomes an ellipse or an elliptical arc, and an ellipse scaled unevenly a polygon
/// through its points (where KiCad keeps an axis-aligned one an ellipse, the same curve).
pub fn rebake_primitive(
    shape: &crate::Shape,
    (sx, sy): (f64, f64),
    max_error: i32,
) -> crate::Shape {
    use crate::ShapeKind;
    use lf_geom::arc::{angle_of_vector, calc_arc_center};
    let xform = TransformTrs {
        scale_x: sx,
        scale_y: sy,
        ..TransformTrs::default()
    };
    let mut out = shape.clone();
    if xform.has_unit_scale() {
        return out;
    }
    let uniform = xform.is_uniform_scale();
    let apply = |p: Vector2I| xform.apply(p);
    let polyline = |out: &mut crate::Shape, points: Vec<(f64, f64)>, closed: bool| {
        let chain = lf_geom::ShapeLineChain::from_points(
            points
                .into_iter()
                .map(|(x, y)| apply(Vector2I::new(ki_round(x), ki_round(y))))
                .collect(),
            closed,
        );
        let mut poly = lf_geom::ShapePolySet::new();
        poly.add_outline(chain);
        out.kind = ShapeKind::Poly;
        out.poly = poly;
    };
    match shape.kind {
        ShapeKind::Circle => {
            if uniform {
                out.start = apply(shape.start);
                out.end = apply(shape.end);
            } else {
                let r = f64::from((shape.end - shape.start).euclidean_norm());
                let (mut major, mut minor) = (ki_round(r * sx).abs(), ki_round(r * sy).abs());
                let mut rotation = EdaAngle::ANGLE_0;
                if minor > major {
                    std::mem::swap(&mut major, &mut minor);
                    rotation = rotation + EdaAngle::ANGLE_90;
                }
                out.kind = ShapeKind::Ellipse;
                out.ellipse.center = apply(shape.start);
                out.ellipse.major_radius = major;
                out.ellipse.minor_radius = minor;
                out.ellipse.rotation = rotation;
            }
        }
        ShapeKind::Arc => {
            if uniform {
                out.start = apply(shape.start);
                out.arc_mid = apply(shape.arc_mid);
                out.end = apply(shape.end);
            } else {
                let centre = calc_arc_center(shape.start, shape.arc_mid, shape.end);
                let r = f64::from((shape.start - centre).euclidean_norm());
                let (mut major, mut minor) = (ki_round(r * sx).abs(), ki_round(r * sy).abs());
                let mut rotation = EdaAngle::ANGLE_0;
                let angle = |p: Vector2I| {
                    let d = p - centre;
                    angle_of_vector(f64::from(d.x), f64::from(d.y))
                };
                let (mut start, mid, mut end) =
                    (angle(shape.start), angle(shape.arc_mid), angle(shape.end));
                let wrap = |mut a: EdaAngle, base: EdaAngle| {
                    while a < base {
                        a = a + EdaAngle::ANGLE_360;
                    }
                    a
                };
                if wrap(mid, start) > wrap(end, start) {
                    std::mem::swap(&mut start, &mut end);
                }
                while end < start {
                    end = end + EdaAngle::ANGLE_360;
                }
                if minor > major {
                    std::mem::swap(&mut major, &mut minor);
                    rotation = rotation + EdaAngle::ANGLE_90;
                    start = start - EdaAngle::ANGLE_90;
                    end = end - EdaAngle::ANGLE_90;
                }
                out.kind = ShapeKind::EllipseArc;
                out.ellipse.center = apply(centre);
                out.ellipse.major_radius = major;
                out.ellipse.minor_radius = minor;
                out.ellipse.rotation = rotation;
                out.ellipse.start_angle = start;
                out.ellipse.end_angle = end;
            }
        }
        ShapeKind::Ellipse | ShapeKind::EllipseArc => {
            let arc = shape.kind == ShapeKind::EllipseArc;
            if uniform {
                let s = sx.abs();
                out.ellipse.center = apply(shape.ellipse.center);
                out.ellipse.major_radius = ki_round(f64::from(shape.ellipse.major_radius) * s);
                out.ellipse.minor_radius = ki_round(f64::from(shape.ellipse.minor_radius) * s);
            } else {
                polyline(&mut out, shape.ellipse.points(arc, max_error), !arc);
            }
        }
        ShapeKind::Rectangle => {
            // A scale alone keeps the rectangle square-on.
            let (c1, c3) = (apply(shape.start), apply(shape.end));
            if shape.corner_radius == 0 || uniform {
                out.start = Vector2I::new(c1.x.min(c3.x), c1.y.min(c3.y));
                out.end = Vector2I::new(c1.x.max(c3.x), c1.y.max(c3.y));
                out.corner_radius = ki_round(
                    f64::from(shape.corner_radius) * if uniform { sx } else { (sx + sy) / 2.0 },
                );
            } else {
                let (s, e) = (shape.start, shape.end);
                let centre = Vector2I::new(
                    ((i64::from(s.x) + i64::from(e.x)) / 2) as i32,
                    ((i64::from(s.y) + i64::from(e.y)) / 2) as i32,
                );
                let size = Vector2I::new((e.x - s.x).abs(), (e.y - s.y).abs());
                let rounded = transform_round_chamfered_rect_to_polygon(
                    RectPlacement {
                        position: centre,
                        size,
                        rotation: EdaAngle::ANGLE_0,
                    },
                    shape.corner_radius,
                    (0.0, 0),
                    0,
                    max_error,
                );
                polyline(
                    &mut out,
                    rounded
                        .into_iter()
                        .map(|p| (f64::from(p.x), f64::from(p.y)))
                        .collect(),
                    true,
                );
                out.start = c1;
                out.end = c3;
            }
        }
        ShapeKind::Poly => {
            // `transformPolyVertices`: each vertex, and each arc's three points.
            for i in 0..out.poly.polys.len() {
                for chain in &mut out.poly.polys[i] {
                    chain.for_each_point_mut(&mut |p| *p = apply(*p));
                }
            }
        }
        ShapeKind::Segment | ShapeKind::Bezier => {
            out.start = apply(shape.start);
            out.end = apply(shape.end);
            out.bezier_c1 = apply(shape.bezier_c1);
            out.bezier_c2 = apply(shape.bezier_c2);
        }
    }
    out
}

#[cfg(test)]
mod rebake_tests {
    use super::*;
    use crate::{Shape, ShapeKind};

    fn circle() -> Shape {
        Shape {
            kind: ShapeKind::Circle,
            start: Vector2I::new(1_000_000, 0),
            end: Vector2I::new(2_000_000, 0),
            ..Shape::default()
        }
    }

    /// `rebakeFromTransform`: a circle scaled evenly stays a circle; unevenly it becomes an
    /// ellipse whose major axis is the longer one, turned 90 degrees when that is Y.
    #[test]
    fn a_circle_scaled_unevenly_is_an_ellipse() {
        let even = rebake_primitive(&circle(), (2.0, 2.0), 1000);
        assert_eq!(
            (even.kind, even.start, even.end),
            (
                ShapeKind::Circle,
                Vector2I::new(2_000_000, 0),
                Vector2I::new(4_000_000, 0)
            )
        );
        let wide = rebake_primitive(&circle(), (2.0, 1.0), 1000);
        assert_eq!(wide.kind, ShapeKind::Ellipse);
        assert_eq!(wide.ellipse.center, Vector2I::new(2_000_000, 0));
        assert_eq!(
            (wide.ellipse.major_radius, wide.ellipse.minor_radius),
            (2_000_000, 1_000_000)
        );
        assert_eq!(wide.ellipse.rotation, EdaAngle::ANGLE_0);
        let tall = rebake_primitive(&circle(), (1.0, 2.0), 1000);
        assert_eq!(
            (tall.ellipse.major_radius, tall.ellipse.minor_radius),
            (2_000_000, 1_000_000)
        );
        assert_eq!(tall.ellipse.rotation, EdaAngle::ANGLE_90);
        // The width stays, and no scale changes nothing.
        assert_eq!(wide.stroke.width, circle().stroke.width);
        assert_eq!(rebake_primitive(&circle(), (1.0, 1.0), 1000), circle());
    }

    #[test]
    fn an_arc_scaled_unevenly_is_an_elliptical_arc() {
        let arc = Shape {
            kind: ShapeKind::Arc,
            start: Vector2I::new(1_000_000, 0),
            arc_mid: Vector2I::new(0, 1_000_000),
            end: Vector2I::new(-1_000_000, 0),
            ..Shape::default()
        };
        let e = rebake_primitive(&arc, (2.0, 1.0), 1000);
        assert_eq!(e.kind, ShapeKind::EllipseArc);
        assert_eq!(
            (e.ellipse.major_radius, e.ellipse.minor_radius),
            (2_000_000, 1_000_000)
        );
        assert_eq!(
            (e.ellipse.start_angle, e.ellipse.end_angle),
            (EdaAngle(0.0), EdaAngle(180.0))
        );
        let even = rebake_primitive(&arc, (3.0, 3.0), 1000);
        assert_eq!(even.arc_mid, Vector2I::new(0, 3_000_000));
    }
}
