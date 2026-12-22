// Ported from KiCad: pcbnew/pcb_text.h, pcbnew/pcb_text.cpp (PCB_TEXT, GetTextSize, GetTextThickness, GetDrawRotation, Compare, GetTextAngle, SetTextAngle, GetTextPos, SetLibTextPos, Offset, Move, Rotate, Mirror, KeepUpright, OnFootprintTransformed, Flip), pcbnew/board_item.cpp (IsSideSpecific), common/eda_text.cpp @ 717864d
// Deliberate differences: the text's position and angle live in the `EdaText`. Inside a footprint they are the library-frame values (`EDA_TEXT::GetTextPos` and `m_libTextAngle`), and the board-frame ones are worked out from the footprint's transform, which the caller passes because a text doesn't point at its footprint. A hidden board text isn't kept, as in KiCad, which makes it visible on load. Moving or turning a footprint's text keeps its cached glyphs, where KiCad clears them and lays the text out again; a board text's move shifts them, as `EDA_TEXT::Offset` does.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::cmp::Ordering;
use std::collections::BTreeMap;

use lf_geom::{
    EdaAngle, FlipDirection, TransformTrs, Vector2I, ki_round, mirror_axis, mirror_point,
};

use crate::eda_text::{EdaText, HorizAlign, VertAlign, orientation};
use crate::{Kiid, LayerSet, LayerType, PcbLayerId};

/// `PCB_TEXT`: the text of `gr_text`, and of `fp_text` inside a footprint.
#[derive(Debug, Clone, PartialEq)]
pub struct Text {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ: the reader gives a duplicate or missing UUID a
    /// free key of its own.
    pub uuid: Option<Kiid>,
    pub text: EdaText,
    pub layer: PcbLayerId,
    /// `(layer "..." knockout)`.
    pub knockout: bool,
    pub locked: bool,
    pub custom_properties: BTreeMap<String, String>,
}

impl Default for Text {
    /// `PCB_TEXT( nullptr )`: on F.Cu, as `BOARD_ITEM` defaults every item.
    fn default() -> Self {
        Text {
            uuid: None,
            text: EdaText::default(),
            layer: PcbLayerId::F_CU,
            knockout: false,
            locked: false,
            custom_properties: BTreeMap::new(),
        }
    }
}

impl Text {
    /// `PCB_TEXT::GetTextAngle`, with no parent footprint.
    pub fn text_angle(&self) -> EdaAngle {
        self.text.attributes.angle
    }

    /// `PCB_TEXT::GetDrawRotation`: the angle the text is drawn at. In a footprint a text that
    /// keeps upright is turned into `(-90, 90]`.
    pub fn draw_rotation(&self, in_footprint: bool) -> EdaAngle {
        let mut rotation = self.text_angle();
        if in_footprint && self.text.attributes.keep_upright {
            while rotation.0 > 90.0 {
                rotation = rotation - EdaAngle::ANGLE_180;
            }
            while rotation.0 <= -90.0 {
                rotation = rotation + EdaAngle::ANGLE_180;
            }
            rotation
        } else {
            rotation.normalized()
        }
    }

    /// `PCB_TEXT( FOOTPRINT* )`: a footprint text keeps upright and sits on the silkscreen of
    /// the footprint's side, at the footprint's position (the library origin).
    pub fn new_in_footprint(back: bool) -> Text {
        let mut text = Text {
            layer: if back {
                PcbLayerId::B_SILKS
            } else {
                PcbLayerId::F_SILKS
            },
            ..Text::default()
        };
        text.text.attributes.keep_upright = true;
        text
    }

    /// `PCB_TEXT::GetTextAngle` in a footprint placed by `fp`: the library angle plus the
    /// footprint's rotation, in `[0, 360)`.
    pub fn fp_text_angle(&self, fp: &TransformTrs) -> EdaAngle {
        (self.text.attributes.angle + fp.rotate).normalized()
    }

    /// `PCB_TEXT::SetTextAngle` in a footprint: the board angle less the footprint's rotation
    /// becomes the library angle.
    pub fn fp_set_text_angle(&mut self, fp: &TransformTrs, angle: EdaAngle) {
        self.text.attributes.angle = orientation(angle - fp.rotate);
    }

    /// `PCB_TEXT::GetTextPos` in a footprint: the board position.
    pub fn fp_text_pos(&self, fp: &TransformTrs) -> Vector2I {
        fp.apply(self.text.pos)
    }

    /// `PCB_TEXT::SetTextPos` in a footprint: the library position the board position maps
    /// back to.
    pub fn fp_set_text_pos(&mut self, fp: &TransformTrs, pos: Vector2I) {
        self.text.pos = fp.inverse_apply(pos);
    }

    /// `PCB_TEXT::Move` (`Offset`) for a text that isn't in a footprint.
    pub(crate) fn move_by(&mut self, offset: Vector2I) {
        self.text.offset(offset);
    }

    /// `PCB_TEXT::Offset` (and `Move`) in a footprint: a board-frame move.
    pub fn fp_offset(&mut self, fp: &TransformTrs, offset: Vector2I) {
        let board = fp.apply(self.text.pos);
        self.text.pos = fp.inverse_apply(board + offset);
    }

    /// `PCB_TEXT::GetFPRelativePosition`: the position the file writes inside a footprint.
    pub fn fp_relative_pos(&self, fp: &TransformTrs) -> Vector2I {
        fp.inverse_apply(self.fp_text_pos(fp))
    }

    /// `PCB_TEXT::Rotate` in a footprint.
    pub fn fp_rotate(&mut self, fp: &TransformTrs, centre: Vector2I, angle: EdaAngle) {
        let pt = self.fp_text_pos(fp).rotate_about(centre, angle);
        self.fp_set_text_pos(fp, pt);
        let new_angle = (self.fp_text_angle(fp) + angle).normalized();
        self.fp_set_text_angle(fp, new_angle);
    }

    /// `PCB_TEXT::KeepUpright` in a footprint: a keep-upright text turned past 180 degrees is
    /// turned back half a turn with its justification swapped.
    pub fn fp_keep_upright(&mut self, fp: &TransformTrs) {
        if !self.text.attributes.keep_upright {
            return;
        }
        let mut new_angle = self.fp_text_angle(fp);
        new_angle.normalize();
        if new_angle.0 >= 180.0 {
            let a = &mut self.text.attributes;
            a.h_align = match a.h_align {
                HorizAlign::Left => HorizAlign::Right,
                HorizAlign::Center => HorizAlign::Center,
                HorizAlign::Right => HorizAlign::Left,
            };
            a.v_align = match a.v_align {
                VertAlign::Top => VertAlign::Bottom,
                VertAlign::Center => VertAlign::Center,
                VertAlign::Bottom => VertAlign::Top,
            };
            new_angle = (new_angle + EdaAngle::ANGLE_180).normalized();
            self.fp_set_text_angle(fp, new_angle);
        }
    }

    /// `PCB_TEXT::OnFootprintTransformed`: the library angle is worked out again from the
    /// board angle, as `SetTextAngle( GetTextAngle() )` does, and the glyphs cached for the
    /// old placement are dropped.
    pub fn fp_on_footprint_transformed(&mut self, fp: &TransformTrs) {
        let angle = self.fp_text_angle(fp);
        self.fp_set_text_angle(fp, angle);
        self.text.render_cache = None;
    }

    /// `PCB_TEXT::Flip` in a footprint: the library position mirrors about the centre taken
    /// into the library frame, the library angle reflects and turns half a turn as the text is
    /// now read from the other side, and the layer flips. A text on a side-specific layer
    /// changes its mirroring. `layer_type` is the board's `GetLayerType`.
    pub fn fp_flip(
        &mut self,
        fp: &TransformTrs,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
        layer_type: &impl Fn(PcbLayerId) -> LayerType,
    ) {
        let lib_centre = fp.inverse_apply(centre);
        self.text.pos = mirror_point(self.text.pos, lib_centre, direction);
        self.text.attributes.angle = reflect_and_turn(self.text.attributes.angle, direction);
        self.layer = flip_layer(self.layer);
        if is_side_specific(self.layer, layer_type) {
            self.text.attributes.mirrored = !self.text.attributes.mirrored;
        }
    }

    /// `PCB_TEXT::Rotate` for a text that isn't in a footprint: the position turns about
    /// `centre` and the angle turns with it, kept as an orientation. Setting the angle drops
    /// the cached glyphs.
    pub fn rotate(&mut self, centre: Vector2I, angle: EdaAngle) {
        self.text.pos = self.text.pos.rotate_about(centre, angle);
        self.text.attributes.angle = (self.text.attributes.angle + angle).normalized();
        self.text.render_cache = None;
    }

    /// `PCB_TEXT::Mirror( centre, direction )` for a text that isn't in a footprint: the
    /// position and the justification are mirrored, but not the text itself, which turns
    /// back half a turn rather than read upside down.
    pub fn mirror(&mut self, centre: Vector2I, direction: FlipDirection) {
        self.text.pos = mirror_point(self.text.pos, centre, direction);
        // `-EDA_ANGLE( aAxis.B - aAxis.A )`.
        let axis_angle = -mirror_axis(direction);
        let mut new_angle =
            EdaAngle(2.0 * axis_angle.0 - self.text.attributes.angle.0).normalized();
        // If we're mirroring "left-right-ish", swap the justification and fix the text
        // orientation.
        if new_angle.0 > 90.0 && new_angle.0 <= 270.0 {
            new_angle = new_angle - EdaAngle::ANGLE_180;
            let a = &mut self.text.attributes;
            a.h_align = match a.h_align {
                HorizAlign::Left => HorizAlign::Right,
                HorizAlign::Center => HorizAlign::Center,
                HorizAlign::Right => HorizAlign::Left,
            };
        }
        self.text.attributes.angle = without_negative_zero(new_angle);
        self.text.render_cache = None;
    }

    /// `PCB_TEXT::Flip` for a text that isn't in a footprint: [`Text::fp_flip`] with the
    /// board for its frame. The glyphs are laid out again.
    pub fn flip(
        &mut self,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
        layer_type: &impl Fn(PcbLayerId) -> LayerType,
    ) {
        self.text.pos = mirror_point(self.text.pos, centre, direction);
        self.text.attributes.angle = reflect_and_turn(self.text.attributes.angle, direction);
        self.layer = flip_layer(self.layer);
        if is_side_specific(self.layer, layer_type) {
            self.text.attributes.mirrored = !self.text.attributes.mirrored;
        }
        self.text.render_cache = None;
    }

    /// `PCB_TEXT::GetDrawRotation` in a footprint.
    pub fn fp_draw_rotation(&self, fp: &TransformTrs) -> EdaAngle {
        let mut rotation = self.fp_text_angle(fp);
        if self.text.attributes.keep_upright {
            while rotation.0 > 90.0 {
                rotation = rotation - EdaAngle::ANGLE_180;
            }
            while rotation.0 <= -90.0 {
                rotation = rotation + EdaAngle::ANGLE_180;
            }
            rotation
        } else {
            rotation.normalized()
        }
    }

    /// `EDA_TEXT::Compare`, which is what `PCB_TEXT::Compare` is.
    pub fn compare(&self, other: &Text) -> Ordering {
        self.text.compare(&other.text)
    }

    /// Raw sub-nodes this item holds: none, because every token a text can hold is typed.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}

/// `m_libTextAngle.Reflect( MIRROR_AXIS( direction ) ) + ANGLE_180`, kept as an orientation:
/// a flipped text reads from the other side.
pub fn reflect_and_turn(angle: EdaAngle, direction: FlipDirection) -> EdaAngle {
    let axis = mirror_axis(direction);
    orientation(EdaAngle(2.0 * axis.0 - angle.0) + EdaAngle::ANGLE_180)
}

/// The angle with `-0` read as `0`, which is how a file gives it back.
pub(crate) fn without_negative_zero(angle: EdaAngle) -> EdaAngle {
    if angle.0 == 0.0 {
        EdaAngle::ANGLE_0
    } else {
        angle
    }
}

/// `BOARD_ITEM::IsSideSpecific` for an item on one layer: a front or back technical layer or
/// a copper layer, or a layer the board types as front or back.
pub(crate) fn is_side_specific(
    layer: PcbLayerId,
    layer_type: &impl Fn(PcbLayerId) -> LayerType,
) -> bool {
    LayerSet::side_specific_mask().contains(layer)
        || matches!(layer_type(layer), LayerType::Front | LayerType::Back)
}

/// `PCB_TEXT::GetTextSize`: the library size scaled by the footprint's scale, `t` being the
/// footprint's transform when the text is in one.
pub fn scaled_size(lib: Vector2I, t: Option<&TransformTrs>) -> Vector2I {
    match t {
        Some(t) => Vector2I::new(
            ki_round(f64::from(lib.x) * t.scale_x.abs()),
            ki_round(f64::from(lib.y) * t.scale_y.abs()),
        ),
        None => lib,
    }
}

/// `PCB_TEXT::GetTextThickness`.
pub fn scaled_thickness(lib: i32, t: Option<&TransformTrs>) -> i32 {
    match t {
        Some(t) => ki_round(f64::from(lib) * (t.scale_x.abs() + t.scale_y.abs()) * 0.5),
        None => lib,
    }
}
