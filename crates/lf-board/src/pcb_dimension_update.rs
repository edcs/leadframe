// Ported from KiCad: pcbnew/pcb_dimension.cpp (segPolyIntersection, segCircleIntersection, CollectKnockedOutSegments, PCB_DIMENSION_BASE::drawAnArrow, GetShapes, GetEffectiveShape, and the shapes of PCB_DIM_ALIGNED::updateGeometry, PCB_DIM_ORTHOGONAL::updateGeometry, PCB_DIM_LEADER::updateGeometry, PCB_DIM_RADIAL::updateGeometry and PCB_DIM_CENTER::updateGeometry) @ 2608f6001b
// Deliberate differences: `Update` runs on a copy, so the dimension is never changed: the shapes, and the text's place, angle and value, come back in a `DimensionDrawing` rather than being stored in the item. The value and text placement are `Dimension::update`'s. The box the crossbar is cut around measures the text as stored, with its variables unresolved, in the stroke font (see `EdaText::text_box`). `GetEffectiveShape` is the drawing's shapes with the text's box, which `lf-inspect` puts together; the shapes have no width of their own here, the caller adds the line thickness.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The shapes a dimension draws: extension lines, the crossbar cut around its text, arrows,
//! a leader's frame and a centre mark.

use lf_geom::{Box2I, Circle, EdaAngle, Seg, ShapeLineChain, TransformTrs, Vector2I};

use crate::pcb_dimension::{ARROW_ANGLE, angle_of};
use crate::{ArrowDirection, DimOrientation, Dimension, DimensionKind};

/// `INWARD_ARROW_LENGTH_TO_HEAD_RATIO`.
const INWARD_ARROW_LENGTH_TO_HEAD_RATIO: i32 = 2;

/// `DIM_TEXT_BORDER::RECTANGLE`.
const TEXT_BORDER_RECTANGLE: i32 = 1;
/// `DIM_TEXT_BORDER::CIRCLE`.
const TEXT_BORDER_CIRCLE: i32 = 2;

/// One of the shapes in `m_shapes`, in the board frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DimShape {
    /// `SHAPE_SEGMENT`.
    Segment { start: Vector2I, end: Vector2I },
    /// `SHAPE_CIRCLE`: an outline, not filled.
    Circle { center: Vector2I, radius: i32 },
}

/// What `Update` leaves on a dimension: its shapes, and its text's place, angle and value, all
/// in the board frame.
#[derive(Debug, Clone, PartialEq)]
pub struct DimensionDrawing {
    pub shapes: Vec<DimShape>,
    pub text_pos: Vector2I,
    pub text_angle: EdaAngle,
    pub value_text: String,
}

/// `PCB_DIMENSION_BASE::Update` on a copy of `dim`: the shapes it draws, and its text. `fp` is
/// the transform of the footprint the dimension is in.
pub fn dimension_drawing(dim: &Dimension, fp: Option<&TransformTrs>) -> DimensionDrawing {
    let mut d = dim.clone();
    let mut shapes = Vec::new();
    match d.kind {
        DimensionKind::Aligned => aligned(&mut d, fp, &mut shapes),
        DimensionKind::Orthogonal => orthogonal(&mut d, fp, &mut shapes),
        DimensionKind::Leader => leader(&mut d, fp, &mut shapes),
        DimensionKind::Radial => radial(&mut d, fp, &mut shapes),
        DimensionKind::Center => center(&mut d, fp, &mut shapes),
    }
    DimensionDrawing {
        shapes,
        text_pos: d.text_pos(fp),
        text_angle: d.text_angle(fp),
        value_text: d.text.text.text.clone(),
    }
}

fn segment(start: Vector2I, end: Vector2I) -> DimShape {
    DimShape::Segment { start, end }
}

/// The text's box from `GetTextBox`, grown by half the text's width on the left and right and
/// by `dy` on the top and bottom, and the same box as a closed polygon turned by the text's
/// angle about its centre.
fn text_polygon(d: &Dimension, fp: Option<&TransformTrs>, dy: i32) -> (Box2I, ShapeLineChain) {
    let size = d.text_size(fp);
    let pen = d.effective_pen_width(fp);
    let mut text_box = d
        .text
        .text
        .text_box(&d.text.text.text, d.text_pos(fp), size, pen, true);
    text_box.inflate(size.x / 2, dy);

    let mut poly = ShapeLineChain::new();
    poly.closed = true;
    let (origin, end) = (text_box.origin, text_box.end());
    poly.append(origin);
    poly.append(Vector2I::new(origin.x, end.y));
    poly.append(end);
    poly.append(Vector2I::new(end.x, origin.y));
    poly.rotate(d.text_angle(fp), text_box.center());
    (text_box, poly)
}

/// `segPolyIntersection`: the point where `seg`, walked from its start (or from its end when
/// `from_start` is false), first meets the polygon; nothing when it starts inside the polygon
/// or never meets it.
fn seg_poly_intersection(poly: &ShapeLineChain, seg: &Seg, from_start: bool) -> Option<Vector2I> {
    let (start, mut endpoint) = if from_start {
        (seg.a, seg.b)
    } else {
        (seg.b, seg.a)
    };
    if poly.point_inside(start) {
        return None;
    }
    for i in 0..poly.segment_count() {
        if let Some(intersection) = poly.segment(i).intersect(seg)
            && (intersection - start).squared_euclidean_norm()
                < (endpoint - start).squared_euclidean_norm()
        {
            endpoint = intersection;
        }
    }
    (start != endpoint).then_some(endpoint)
}

/// `segCircleIntersection`.
fn seg_circle_intersection(circle: &Circle, seg: &Seg, from_start: bool) -> Option<Vector2I> {
    let (start, mut endpoint) = if from_start {
        (seg.a, seg.b)
    } else {
        (seg.b, seg.a)
    };
    if circle.contains(start) {
        return None;
    }
    for intersection in circle.intersect(seg) {
        if (intersection - start).squared_euclidean_norm()
            < (endpoint - start).squared_euclidean_norm()
        {
            endpoint = intersection;
        }
    }
    (start != endpoint).then_some(endpoint)
}

/// `CollectKnockedOutSegments`: `seg` with the polygon cut out of it, as nothing, one or two
/// segments.
fn collect_knocked_out_segments(poly: &ShapeLineChain, seg: &Seg, out: &mut Vec<DimShape>) {
    let contains_a = poly.point_inside(seg.a);
    let contains_b = poly.point_inside(seg.b);
    let endpoint_a = seg_poly_intersection(poly, seg, true);
    let endpoint_b = seg_poly_intersection(poly, seg, false);

    if let Some(a) = endpoint_a {
        out.push(segment(seg.a, a));
    }
    if let Some(b) = endpoint_b {
        let can_add = match endpoint_a {
            Some(a) => !((b == seg.a && a == seg.b) || (a == b && seg.a == seg.b)),
            None => true,
        };
        if can_add {
            out.push(segment(b, seg.b));
        }
    }
    if !contains_a && !contains_b && endpoint_a.is_none() && endpoint_b.is_none() {
        out.push(segment(seg.a, seg.b));
    }
}

/// `drawAnArrow`: an arrowhead at `start` pointing along `angle`, with a tail of `length`
/// when it isn't zero.
fn draw_an_arrow(
    out: &mut Vec<DimShape>,
    arrow_length: i32,
    start: Vector2I,
    angle: EdaAngle,
    length: i32,
) {
    if length != 0 {
        let tail = Vector2I::new(length, 0).rotate(-angle);
        out.push(segment(start, start + tail));
    }
    let pos = Vector2I::new(arrow_length, 0).rotate(-angle + ARROW_ANGLE);
    let neg = Vector2I::new(arrow_length, 0).rotate(-angle - ARROW_ANGLE);
    out.push(segment(start, start + pos));
    out.push(segment(start, start + neg));
}

/// The two arrows at the crossbar's ends: outward heads, or inward heads with tails.
fn crossbar_arrows(
    d: &Dimension,
    out: &mut Vec<DimShape>,
    cross_start: Vector2I,
    cross_end: Vector2I,
    angle: EdaAngle,
) {
    if d.arrow_direction == ArrowDirection::Inward {
        let tail = d
            .arrow_length
            .wrapping_mul(INWARD_ARROW_LENGTH_TO_HEAD_RATIO);
        draw_an_arrow(
            out,
            d.arrow_length,
            cross_start,
            angle + EdaAngle::ANGLE_180,
            tail,
        );
        draw_an_arrow(out, d.arrow_length, cross_end, angle, tail);
    } else {
        draw_an_arrow(out, d.arrow_length, cross_start, angle, 0);
        draw_an_arrow(
            out,
            d.arrow_length,
            cross_end,
            angle + EdaAngle::ANGLE_180,
            0,
        );
    }
}

/// `PCB_DIM_ALIGNED::updateGeometry`.
fn aligned(d: &mut Dimension, fp: Option<&TransformTrs>, out: &mut Vec<DimShape>) {
    let start = d.board_start(fp);
    let end = d.board_end(fp);
    let dimension = end - start;
    let extension = if d.height > 0 {
        Vector2I::new(dimension.y.wrapping_neg(), dimension.x)
    } else {
        Vector2I::new(dimension.y, dimension.x.wrapping_neg())
    };

    // The extension lines.
    let extension_height = d
        .height
        .wrapping_abs()
        .wrapping_sub(d.extension_offset)
        .wrapping_add(d.extension_height);
    for from in [start, end] {
        let ext_start = from + extension.resize(d.extension_offset);
        out.push(segment(
            ext_start,
            ext_start + extension.resize(extension_height),
        ));
    }

    let (cross_start, cross_end) = d.update_aligned(fp, false);

    let pen = d.effective_pen_width(fp);
    let (_, poly) = text_polygon(d, fp, pen.wrapping_neg());
    collect_knocked_out_segments(&poly, &Seg::new(cross_start, cross_end), out);
    crossbar_arrows(d, out, cross_start, cross_end, angle_of(dimension));
}

/// `PCB_DIM_ORTHOGONAL::updateGeometry`.
fn orthogonal(d: &mut Dimension, fp: Option<&TransformTrs>, out: &mut Vec<DimShape>) {
    let start = d.board_start(fp);
    let end = d.board_end(fp);
    let horizontal = d.orientation == DimOrientation::Horizontal;

    // The first extension line.
    let extension = if horizontal {
        Vector2I::new(0, d.height)
    } else {
        Vector2I::new(d.height, 0)
    };
    let extension_height = d
        .height
        .wrapping_abs()
        .wrapping_sub(d.extension_offset)
        .wrapping_add(d.extension_height);
    let ext_start = start + extension.resize(d.extension_offset);
    out.push(segment(
        ext_start,
        ext_start + extension.resize(extension_height),
    ));

    // The crossbar is worked out with the text, then the second extension line runs from the
    // end to the crossbar's end.
    let (cross_start, cross_end) = d.update_aligned(fp, true);
    let extension = if horizontal {
        Vector2I::new(0, end.y.wrapping_sub(cross_end.y))
    } else {
        Vector2I::new(end.x.wrapping_sub(cross_end.x), 0)
    };
    let extension_height = extension
        .euclidean_norm()
        .wrapping_sub(d.extension_offset)
        .wrapping_add(d.extension_height);
    let ext_start = cross_end - extension.resize(d.extension_height);
    out.push(segment(
        ext_start,
        ext_start + extension.resize(extension_height),
    ));

    let pen = d.effective_pen_width(fp);
    let (_, poly) = text_polygon(d, fp, pen);
    collect_knocked_out_segments(&poly, &Seg::new(cross_start, cross_end), out);
    crossbar_arrows(
        d,
        out,
        cross_start,
        cross_end,
        angle_of(cross_end - cross_start),
    );
}

/// `PCB_DIM_LEADER::updateGeometry`.
fn leader(d: &mut Dimension, fp: Option<&TransformTrs>, out: &mut Vec<DimShape>) {
    d.update(fp);
    let pen = d.effective_pen_width(fp);
    let (text_box, poly) = text_polygon(d, fp, pen.wrapping_mul(2));

    let board_start = d.board_start(fp);
    let board_end = d.board_end(fp);
    let first_line = board_end - board_start;
    let start = board_start + first_line.resize(d.extension_offset);

    let arrow_seg = Seg::new(board_start, board_end);
    let text_seg = Seg::new(board_end, d.text_pos(fp));
    // `CIRCLE( VECTOR2I, int )` and `SHAPE_CIRCLE` take the radius as an int.
    let circle = Circle::new(
        text_box.center(),
        (f64::from(text_box.size.x) / 2.0 - f64::from(pen) / 2.0) as i32,
    );
    let (arrow_seg_end, text_seg_end) = if d.text_border == TEXT_BORDER_CIRCLE {
        (
            seg_circle_intersection(&circle, &arrow_seg, true),
            seg_circle_intersection(&circle, &text_seg, true),
        )
    } else {
        (
            seg_poly_intersection(&poly, &arrow_seg, true),
            seg_poly_intersection(&poly, &text_seg, true),
        )
    };
    let arrow_seg_end = arrow_seg_end.unwrap_or(board_end);

    out.push(segment(start, arrow_seg_end));
    draw_an_arrow(out, d.arrow_length, start, angle_of(first_line), 0);

    if !d.text.text.text.is_empty() {
        match d.text_border {
            TEXT_BORDER_RECTANGLE => {
                for i in 0..poly.segment_count() {
                    let s = poly.segment(i);
                    out.push(segment(s.a, s.b));
                }
            }
            TEXT_BORDER_CIRCLE => out.push(DimShape::Circle {
                center: circle.center,
                radius: circle.radius,
            }),
            _ => {}
        }
    }

    if let Some(text_end) = text_seg_end
        && arrow_seg_end == board_end
    {
        out.push(segment(board_end, text_end));
    }
}

/// `PCB_DIM_RADIAL::updateGeometry`.
fn radial(d: &mut Dimension, fp: Option<&TransformTrs>, out: &mut Vec<DimShape>) {
    let board_start = d.board_start(fp);
    let board_end = d.board_end(fp);

    // The cross at the centre.
    let center = board_start;
    let mut center_arm = Vector2I::new(0, d.arrow_length);
    out.push(segment(center - center_arm, center + center_arm));
    center_arm = center_arm.rotate(-EdaAngle::ANGLE_90);
    out.push(segment(center - center_arm, center + center_arm));

    d.update(fp);

    let pen = d.effective_pen_width(fp);
    let (_, poly) = text_polygon(d, fp, pen);
    let radial = (board_end - board_start).resize(d.leader_length);
    let arrow_seg = Seg::new(board_end, board_end + radial);
    let text_seg = Seg::new(arrow_seg.b, d.text_pos(fp));
    collect_knocked_out_segments(&poly, &arrow_seg, out);
    collect_knocked_out_segments(&poly, &text_seg, out);
    draw_an_arrow(out, d.arrow_length, board_end, angle_of(radial), 0);
}

/// `PCB_DIM_CENTER::updateGeometry`.
fn center(d: &mut Dimension, fp: Option<&TransformTrs>, out: &mut Vec<DimShape>) {
    let center = d.board_start(fp);
    let mut arm = d.board_end(fp) - center;
    out.push(segment(center - arm, center + arm));
    arm = arm.rotate(-EdaAngle::ANGLE_90);
    out.push(segment(center - arm, center + arm));
    d.update(fp);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mm(v: f64) -> i32 {
        lf_geom::ki_round(v * 1e6)
    }

    #[test]
    fn inline_text_cuts_the_crossbar_in_two() {
        let mut dim = Dimension::new(DimensionKind::Aligned);
        dim.start = Vector2I::new(0, 0);
        dim.end = Vector2I::new(mm(40.0), 0);
        dim.height = mm(-4.0);
        dim.text_position = 1;
        dim.text.text.attributes.size = Vector2I::new(mm(1.0), mm(1.0));
        let drawing = dimension_drawing(&dim, None);
        let crossbar: Vec<_> = drawing
            .shapes
            .iter()
            .filter(|s| matches!(s, DimShape::Segment { start, end } if start.y == end.y && start.y == mm(-4.0) && (end.x - start.x).abs() > mm(5.0)))
            .collect();
        assert_eq!(crossbar.len(), 2, "{:?}", drawing.shapes);
        assert_eq!(drawing.text_pos, Vector2I::new(mm(20.0), mm(-4.0)));
    }

    #[test]
    fn a_centre_mark_is_a_cross() {
        let mut dim = Dimension::new(DimensionKind::Center);
        dim.start = Vector2I::new(mm(1.0), mm(1.0));
        dim.end = Vector2I::new(mm(1.0), mm(3.0));
        let drawing = dimension_drawing(&dim, None);
        assert_eq!(
            drawing.shapes,
            vec![
                segment(
                    Vector2I::new(mm(1.0), mm(-1.0)),
                    Vector2I::new(mm(1.0), mm(3.0))
                ),
                segment(
                    Vector2I::new(mm(3.0), mm(1.0)),
                    Vector2I::new(mm(-1.0), mm(1.0))
                ),
            ]
        );
        assert_eq!(drawing.text_pos, dim.start);
        assert_eq!(
            dim.text.text.pos,
            Vector2I::default(),
            "the dimension is unchanged"
        );
    }
}
