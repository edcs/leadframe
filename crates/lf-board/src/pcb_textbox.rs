// Ported from KiCad: pcbnew/pcb_textbox.h, pcbnew/pcb_textbox.cpp (PCB_TEXTBOX, Move, GetLegacyTextMargin, Flip, Mirror, GetTextAngle, GetCornersInSequence, GetDrawPos, Rotate, GetBoundingBox, OnFootprintTransformed for a rectangle), common/eda_shape.cpp (Compare, GetCornersInSequence) @ e3efa3e
// Deliberate differences: as for `Shape`, a text box holds the geometry its file gave. Its text angle is the one the file gave; KiCad keeps a separate library-frame copy that equals it at board level. A table cell is a text box in KiCad; the table family adds its own type. A footprint's text box keeps only its library-frame box, so the board-frame box `OnFootprintTransformed` caches is worked out when asked for.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::cmp::Ordering;
use std::collections::BTreeMap;

use lf_geom::{
    EdaAngle, FlipDirection, ShapePolySet, TransformTrs, Vector2I, ki_round, mirror_axis,
    mirror_point,
};

use crate::eda_text::{EdaText, HorizAlign, VertAlign};
use crate::pcb_shape::{Shape, ShapeKind};
use crate::pcb_text::{is_side_specific, reflect_and_turn, without_negative_zero};
use crate::{Kiid, LayerType, PcbLayerId};

/// `PCB_TEXTBOX`: the text box of `gr_text_box`, and of `fp_text_box` inside a footprint.
#[derive(Debug, Clone, PartialEq)]
pub struct TextBox {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ: the reader gives a duplicate or missing UUID a
    /// free key of its own.
    pub uuid: Option<Kiid>,
    pub text: EdaText,
    /// The box: a rectangle (`start` and `end`) or a polygon (`poly`).
    pub shape: Shape,
    /// Left, top, right and bottom margins.
    pub margins: [i32; 4],
    /// `m_borderEnabled`.
    pub border: bool,
    pub knockout: bool,
    pub locked: bool,
    pub custom_properties: BTreeMap<String, String>,
}

impl Default for TextBox {
    /// `PCB_TEXTBOX( nullptr )`: a rectangle, with the text left aligned, and the margins the
    /// legacy rule gives.
    fn default() -> Self {
        let mut text = EdaText::default();
        text.attributes.h_align = HorizAlign::Left;
        text.attributes.v_align = VertAlign::Center;
        let shape = Shape {
            kind: ShapeKind::Rectangle,
            poly: ShapePolySet::default(),
            ..Shape::default()
        };
        let mut tb = TextBox {
            uuid: None,
            text,
            shape,
            margins: [0; 4],
            border: true,
            knockout: false,
            locked: false,
            custom_properties: BTreeMap::new(),
        };
        tb.margins = [tb.legacy_text_margin(); 4];
        tb
    }
}

impl TextBox {
    /// `PCB_TEXTBOX::Flip` in a footprint: the box flips as a shape does, then the library
    /// text angle reflects and turns half a turn, and the mirroring changes on a side-specific
    /// layer.
    pub fn fp_flip(
        &mut self,
        fp: &TransformTrs,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
        layer_type: &impl Fn(PcbLayerId) -> LayerType,
    ) {
        self.shape
            .flip_lib(fp.inverse_apply(centre), direction, flip_layer);
        self.text.attributes.angle = reflect_and_turn(self.text.attributes.angle, direction);
        if is_side_specific(self.shape.layer, layer_type) {
            self.text.attributes.mirrored = !self.text.attributes.mirrored;
        }
    }

    /// The points `PCB_TEXTBOX::Move` shifts: the box's, then the text's.
    pub(crate) fn moved_points(&mut self, f: &mut impl FnMut(&mut Vector2I)) {
        self.shape.moved_points(f);
        self.text.moved_points(f);
    }

    /// `PCB_TEXTBOX::Move` for a box that isn't in a footprint: the box moves as a shape
    /// does (`PCB_SHAPE::Move`), and the text as `EDA_TEXT::Offset` moves it.
    pub(crate) fn move_by(&mut self, offset: Vector2I) {
        self.shape.move_by(offset);
        self.text.offset(offset);
    }

    /// `GetLegacyTextMargin`.
    pub fn legacy_text_margin(&self) -> i32 {
        ki_round(f64::from(self.shape.stroke.width) / 2.0)
            + ki_round(f64::from(self.text.attributes.size.y) * 0.75)
    }

    /// `PCB_SHAPE::Compare`, then `EDA_TEXT::Compare`, as `BOARD::cmp_drawings` does for a
    /// text box.
    pub fn compare(&self, other: &TextBox) -> Ordering {
        self.shape
            .compare(&other.shape)
            .then_with(|| self.text.compare(&other.text))
    }

    /// `GetTextAngle`: the library angle, turned with the footprint `t` that holds the box.
    pub fn text_angle(&self, t: Option<&TransformTrs>) -> EdaAngle {
        match t {
            Some(t) => (self.text.attributes.angle + t.rotate).normalized(),
            None => self.text.attributes.angle,
        }
    }

    /// The box's rectangle in the board frame, `start` and `end`: as the file gives it, or for
    /// a box in footprint `t`, `OnFootprintTransformed`'s, which moves the box's centre and
    /// scales its sides but keeps it square to the axes (the turn lives in the text angle).
    pub fn board_rect(&self, t: Option<&TransformTrs>) -> (Vector2I, Vector2I) {
        let (start, end) = (self.shape.start, self.shape.end);
        let Some(t) = t else {
            return (start, end);
        };
        let lib_center = Vector2I::new(
            start.x.wrapping_add(end.x) / 2,
            start.y.wrapping_add(end.y) / 2,
        );
        let lib_half_w = end.x.wrapping_sub(start.x).wrapping_abs() / 2;
        let lib_half_h = end.y.wrapping_sub(start.y).wrapping_abs() / 2;
        let c = t.apply(lib_center);
        let half_w = ki_round(f64::from(lib_half_w) * t.scale_x).wrapping_abs();
        let half_h = ki_round(f64::from(lib_half_h) * t.scale_y).wrapping_abs();
        (
            Vector2I::new(c.x.wrapping_sub(half_w), c.y.wrapping_sub(half_h)),
            Vector2I::new(c.x.wrapping_add(half_w), c.y.wrapping_add(half_h)),
        )
    }

    /// `PCB_TEXTBOX::GetCornersInSequence( angle )` for a box in footprint `t`, if any. A
    /// rectangle's corners turn about its centre; a polygon takes `EDA_SHAPE`'s sequence.
    pub fn corners_in_sequence(&self, t: Option<&TransformTrs>, angle: EdaAngle) -> Vec<Vector2I> {
        let angle = angle.normalized();
        if self.shape.kind == ShapeKind::Rectangle {
            let (start, end) = self.board_rect(t);
            let (left, right) = (start.x.min(end.x), start.x.max(end.x));
            let (top, bottom) = (start.y.min(end.y), start.y.max(end.y));
            let center = Vector2I::new(left.wrapping_add(right) / 2, top.wrapping_add(bottom) / 2);
            let pts = [
                Vector2I::new(left, top),
                Vector2I::new(right, top),
                Vector2I::new(right, bottom),
                Vector2I::new(left, bottom),
            ];
            return if angle == EdaAngle::ANGLE_0 {
                pts.to_vec()
            } else {
                pts.map(|p| p.rotate_about(center, angle)).to_vec()
            };
        }
        let map = |p: Vector2I| t.map_or(p, |t| t.apply(p));
        let points: Vec<Vector2I> = match self.shape.kind {
            ShapeKind::Poly => (0..self.shape.poly.outline_count())
                .flat_map(|i| self.shape.poly.outline(i).points.iter().copied())
                .map(map)
                .collect(),
            _ => vec![map(self.shape.start), map(self.shape.end)],
        };
        eda_shape_corners_in_sequence(&points, self.shape.width(t) / 2, angle)
    }

    /// `GetCorners`: the corners in the sequence of the draw angle.
    pub fn corners(&self, t: Option<&TransformTrs>) -> Vec<Vector2I> {
        self.corners_in_sequence(t, self.text_angle(t))
    }

    /// `PCB_TEXTBOX::GetDrawPos( aIsFlipped )`: where the text is anchored in the box whose
    /// `corners` are given in the sequence of the draw `angle`, on a view flipped or not.
    pub fn draw_pos_in(&self, corners: &[Vector2I], angle: EdaAngle, flipped: bool) -> Vector2I {
        let mid = |a: Vector2I, b: Vector2I| {
            Vector2I::new(a.x.wrapping_add(b.x) / 2, a.y.wrapping_add(b.y) / 2)
        };
        let [c0, c1, c2, c3] = match corners {
            [a, b, c, d] => [*a, *b, *c, *d],
            _ => return Vector2I::default(),
        };
        let a = &self.text.attributes;
        let mut h = a.h_align;
        if a.mirrored != flipped {
            h = match h {
                HorizAlign::Left => HorizAlign::Right,
                HorizAlign::Center => HorizAlign::Center,
                HorizAlign::Right => HorizAlign::Left,
            };
        }
        let v = a.v_align;
        let centre = Vector2I::new(
            c0.x.wrapping_add(c1.x)
                .wrapping_add(c2.x)
                .wrapping_add(c3.x)
                / 4,
            c0.y.wrapping_add(c1.y)
                .wrapping_add(c2.y)
                .wrapping_add(c3.y)
                / 4,
        );
        let anchor = match (h, v) {
            (HorizAlign::Left, VertAlign::Top) => c0,
            (HorizAlign::Center, VertAlign::Top) => mid(c0, c1),
            (HorizAlign::Right, VertAlign::Top) => c1,
            (HorizAlign::Left, VertAlign::Center) => mid(c0, c3),
            (HorizAlign::Center, VertAlign::Center) => centre,
            (HorizAlign::Right, VertAlign::Center) => mid(c1, c2),
            (HorizAlign::Left, VertAlign::Bottom) => c3,
            (HorizAlign::Center, VertAlign::Bottom) => mid(c3, c2),
            (HorizAlign::Right, VertAlign::Bottom) => c2,
        };
        // Margins are left, top, right, bottom.
        let m = &self.margins;
        let mut offset = Vector2I::default();
        match h {
            HorizAlign::Left => offset.x = m[0],
            HorizAlign::Right => offset.x = m[2].wrapping_neg(),
            HorizAlign::Center => {}
        }
        match v {
            VertAlign::Top => offset.y = m[1],
            VertAlign::Bottom => offset.y = m[3].wrapping_neg(),
            VertAlign::Center => {}
        }
        anchor + offset.rotate(angle)
    }

    /// `PCB_TEXTBOX::GetDrawPos()` for a box on the board.
    pub fn draw_pos(&self) -> Vector2I {
        let angle = self.text_angle(None);
        self.draw_pos_in(&self.corners_in_sequence(None, angle), angle, false)
    }

    /// `PCB_TEXTBOX::Rotate` for a box on the board: the box slides so its centre turns about
    /// `centre`, and the turn goes into the text angle.
    pub fn rotate(&mut self, centre: Vector2I, angle: EdaAngle) {
        let (start, end) = (self.shape.start, self.shape.end);
        let old = (
            (f64::from(start.x) + f64::from(end.x)) * 0.5,
            (f64::from(start.y) + f64::from(end.y)) * 0.5,
        );
        let (cx, cy) = (f64::from(centre.x), f64::from(centre.y));
        let turned = lf_geom::rotate_point_f64(old.0 - cx, old.1 - cy, angle);
        let new = (turned.0 + cx, turned.1 + cy);
        let delta = Vector2I::new(ki_round(new.0 - old.0), ki_round(new.1 - old.1));
        self.shape.start = start + delta;
        self.shape.end = end + delta;
        self.text.attributes.angle = (self.text.attributes.angle + angle).normalized();
    }

    /// `PCB_TEXTBOX::Mirror( centre, direction )` for a box that isn't in a footprint: the
    /// position and justification are mirrored, but not the text itself. A rectangle slides
    /// so its centre mirrors (the turn lives in the text angle); a polygon is the drawn box
    /// already, so its vertices mirror. The text angle reflects.
    pub fn mirror(&mut self, centre: Vector2I, direction: FlipDirection) {
        if self.shape.kind == ShapeKind::Rectangle {
            let (start, end) = (self.shape.start, self.shape.end);
            let middle = Vector2I::new(
                start.x.wrapping_add(end.x) / 2,
                start.y.wrapping_add(end.y) / 2,
            );
            let delta = mirror_point(middle, centre, direction) - middle;
            self.shape.start = start + delta;
            self.shape.end = end + delta;
        } else {
            self.shape.mirror(centre, direction);
        }
        // `-EDA_ANGLE( aAxis.B - aAxis.A )`.
        let axis_angle = -mirror_axis(direction);
        self.text.attributes.angle =
            without_negative_zero(EdaAngle(2.0 * axis_angle.0 - self.text.attributes.angle.0));
        self.text.render_cache = None;
    }

    /// `PCB_TEXTBOX::Flip` for a box that isn't in a footprint: the box flips as a shape does
    /// (`PCB_SHAPE::Flip`, which takes it to the other side's layer), then the text angle
    /// reflects and turns half a turn, and the mirroring changes on a side-specific layer.
    pub fn flip(
        &mut self,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
        layer_type: &impl Fn(PcbLayerId) -> LayerType,
    ) {
        self.shape.flip_raw(centre, direction, flip_layer);
        self.text.attributes.angle = reflect_and_turn(self.text.attributes.angle, direction);
        if is_side_specific(self.shape.layer, layer_type) {
            self.text.attributes.mirrored = !self.text.attributes.mirrored;
        }
        self.text.render_cache = None;
    }

    /// `PCB_TEXTBOX::GetBoundingBox`: the box round the corners, grown by half the border's
    /// width, as `[x_min, y_min, x_max, y_max]`; `None` with no corners.
    pub fn bounding_box(&self, t: Option<&TransformTrs>) -> Option<[i32; 4]> {
        let corners = self.corners(t);
        let first = corners.first()?;
        let mut b = [first.x, first.y, first.x, first.y];
        for p in &corners {
            b = [b[0].min(p.x), b[1].min(p.y), b[2].max(p.x), b[3].max(p.y)];
        }
        let grow = self.shape.stroke.width.max(0) / 2;
        Some([
            b[0].saturating_sub(grow),
            b[1].saturating_sub(grow),
            b[2].saturating_add(grow),
            b[3].saturating_add(grow),
        ])
    }

    /// Raw sub-nodes this item holds: none, because every token a text box can hold is typed.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}

/// `EDA_SHAPE::GetCornersInSequence` for a shape that isn't a text box's rectangle, from its
/// points in the board frame: at a cardinal angle the corners of `getBoundingBox`, the box
/// round them grown by `grow` (half the shape's width), starting where the turned text starts;
/// otherwise the extreme points, in an order set by the angle.
fn eda_shape_corners_in_sequence(points: &[Vector2I], grow: i32, angle: EdaAngle) -> Vec<Vector2I> {
    let Some(first) = points.first() else {
        return Vec::new();
    };
    let v = Vector2I::new;
    if angle.0 % 90.0 == 0.0 {
        let (mut left, mut right, mut top, mut bottom) = (first.x, first.x, first.y, first.y);
        for p in points {
            left = left.min(p.x);
            right = right.max(p.x);
            top = top.min(p.y);
            bottom = bottom.max(p.y);
        }
        let (left, top) = (left.saturating_sub(grow), top.saturating_sub(grow));
        let (right, bottom) = (right.saturating_add(grow), bottom.saturating_add(grow));
        return if angle == EdaAngle::ANGLE_90 {
            vec![
                v(left, bottom),
                v(left, top),
                v(right, top),
                v(right, bottom),
            ]
        } else if angle == EdaAngle::ANGLE_180 {
            vec![
                v(right, bottom),
                v(left, bottom),
                v(left, top),
                v(right, top),
            ]
        } else if angle == EdaAngle::ANGLE_270 {
            vec![
                v(right, top),
                v(right, bottom),
                v(left, bottom),
                v(left, top),
            ]
        } else {
            vec![
                v(left, top),
                v(right, top),
                v(right, bottom),
                v(left, bottom),
            ]
        };
    }
    let mut corners = points.to_vec();
    while corners.len() < 4 {
        let last = corners[corners.len() - 1];
        corners.push(last + v(10, 10));
    }
    let (mut min_x, mut max_x, mut min_y, mut max_y) =
        (corners[0], corners[0], corners[0], corners[0]);
    for c in &corners {
        if c.x < min_x.x {
            min_x = *c;
        }
        if c.x > max_x.x {
            max_x = *c;
        }
        if c.y < min_y.y {
            min_y = *c;
        }
        if c.y > max_y.y {
            max_y = *c;
        }
    }
    if angle.0 < 90.0 {
        vec![min_x, min_y, max_x, max_y]
    } else if angle.0 < 180.0 {
        vec![max_y, min_x, min_y, max_x]
    } else if angle.0 < 270.0 {
        vec![max_x, max_y, min_x, min_y]
    } else {
        vec![min_y, max_x, max_y, min_x]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MM: i32 = 1_000_000;

    fn rect_box() -> TextBox {
        let mut tb = TextBox::default();
        tb.shape.start = Vector2I::new(0, 0);
        tb.shape.end = Vector2I::new(20 * MM, 10 * MM);
        tb.shape.stroke.width = 0;
        tb
    }

    /// A polygon box at a cardinal angle takes the corners of `EDA_SHAPE::getBoundingBox`,
    /// which grows the box round its points by half the border's width, so its border is drawn
    /// outside the points (issue25889's text box).
    #[test]
    fn a_polygon_box_takes_corners_half_its_border_outside_its_points() {
        let mut tb = TextBox::default();
        tb.shape.kind = ShapeKind::Poly;
        tb.shape.stroke.width = MM / 5;
        let pts = [(0, 0), (10, 0), (10, 5)].map(|(x, y)| Vector2I::new(x * MM, y * MM));
        tb.shape
            .poly
            .add_outline(lf_geom::ShapeLineChain::from_points(pts.to_vec(), true));
        let tenth = MM / 10;
        assert_eq!(
            tb.corners(None),
            [
                (-tenth, -tenth),
                (10 * MM + tenth, -tenth),
                (10 * MM + tenth, 5 * MM + tenth),
                (-tenth, 5 * MM + tenth),
            ]
            .map(|(x, y)| Vector2I::new(x, y))
        );
    }

    /// The rectangle stays square to the axes and its turn lives in the text angle: at 90
    /// degrees its corners turn about its centre.
    #[test]
    fn a_turned_rectangle_turns_its_corners_about_its_centre() {
        let mut tb = rect_box();
        assert_eq!(
            tb.corners(None),
            [(0, 0), (20, 0), (20, 10), (0, 10)].map(|(x, y)| Vector2I::new(x * MM, y * MM))
        );
        tb.text.attributes.angle = EdaAngle::ANGLE_90;
        assert_eq!(
            tb.corners(None),
            [(5, 15), (5, -5), (15, -5), (15, 15)].map(|(x, y)| Vector2I::new(x * MM, y * MM))
        );
    }

    /// In a footprint turned 90 degrees the box's centre moves and its sides keep their
    /// lengths; the footprint's turn joins the text angle.
    #[test]
    fn a_footprint_moves_the_centre_and_turns_the_text() {
        let tb = rect_box();
        let t = TransformTrs {
            translate: Vector2I::new(100 * MM, 0),
            rotate: EdaAngle::ANGLE_90,
            ..TransformTrs::default()
        };
        let (start, end) = tb.board_rect(Some(&t));
        let centre = t.apply(Vector2I::new(10 * MM, 5 * MM));
        assert_eq!(start, centre - Vector2I::new(10 * MM, 5 * MM));
        assert_eq!(end, centre + Vector2I::new(10 * MM, 5 * MM));
        assert_eq!(tb.text_angle(Some(&t)), EdaAngle::ANGLE_90);
        let b = tb.bounding_box(Some(&t)).unwrap();
        // Turned about its centre, the 20 by 10 box stands 10 by 20.
        assert_eq!(b[2] - b[0], 10 * MM);
        assert_eq!(b[3] - b[1], 20 * MM);
    }
}
