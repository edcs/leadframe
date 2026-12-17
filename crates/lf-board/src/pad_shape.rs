// Ported from KiCad: pcbnew/pad.cpp (PAD::TransformShapeToPolygon, PAD::ShapePos, PAD::IsRound, PAD::IsRoundDrill, PAD::BuildEffectiveShapes for the hole, PAD::MergePrimitivesAsPolygon for the anchor, PAD::GetSolderPasteMargin, PAD::GetSolderMaskExpansion), pcbnew/padstack.cpp (PADSTACK::RoundRectRadius) @ 2608f6001b
// Deliberate differences: a pad reads its board-frame values through its footprint's transform, as the board model gives them. Only ERROR_INSIDE is ported. A custom pad isn't merged into one polygon: its anchor comes back as a polygon and its primitives are drawn one by one (they share a colour and a depth, so the overlap doesn't show), and a margin on a custom pad isn't applied. GetSolderPasteMargin and GetSolderMaskExpansion don't evaluate DRC rules, which a board file alone doesn't carry.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The polygon of a pad's shape on a layer, its hole, and its paste margin.

use crate::padstack::{DrillShape, PadShape, is_back_layer, is_front_layer};
use crate::{Board, Footprint, LayerSet, Pad, PcbLayerId};
use lf_geom::{EdaAngle, TransformTrs, Vector2I, ki_round};

use lf_geom::shape_polygon::{
    RectPlacement, transform_circle_to_polygon, transform_oval_to_polygon,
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

/// `PAD::IsRound`.
fn is_round(pad: &Pad, layer: PcbLayerId, size: Vector2I) -> bool {
    let shape = pad.shape(layer);
    shape == PadShape::Circle || (shape == PadShape::Oval && size.x == size.y)
}

/// `PADSTACK::RoundRectRadius` on the board-frame size.
pub fn round_rect_radius(pad: &Pad, layer: PcbLayerId, size: Vector2I) -> i32 {
    ki_round(f64::from(size.x.min(size.y)) * pad.padstack.round_rect_radius_ratio(layer))
}

/// `PAD::TransformShapeToPolygon( buffer, layer, clearance, maxError, ERROR_INSIDE )`, with the
/// pad's size overridable (the painter draws a pad with a margin that differs between axes as
/// a resized copy).
pub fn transform_shape_to_polygon(
    pad: &Pad,
    layer: PcbLayerId,
    fp: Option<&TransformTrs>,
    size: Vector2I,
    corner_radius: i32,
    clearance: i32,
    max_error: i32,
) -> PadPolygon {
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
    let half_size = Vector2I::new(drill.x / 2, drill.y / 2);
    let round = pad.padstack.drill.shape == DrillShape::Circle
        || (pad.padstack.drill.shape == DrillShape::Oblong && drill.x == drill.y);
    let (half_width, half_len) = if round {
        (half_size.x, Vector2I::new(0, 0))
    } else {
        let half_width = half_size.x.min(half_size.y);
        (
            half_width,
            Vector2I::new(half_size.x - half_width, half_size.y - half_width),
        )
    };
    let half_len = half_len.rotate(pad.orientation(fp));
    let pos = pad.position(fp);
    Some((pos - half_len, pos + half_len, half_width.wrapping_mul(2)))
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
