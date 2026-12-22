// Ported from KiCad: pcbnew/pcb_dimension.cpp (PCB_DIMENSION_BASE::Rotate, Mirror and Flip for a dimension on the board, PCB_DIM_ALIGNED::Mirror, PCB_DIM_ORTHOGONAL::Mirror, PCB_DIM_ORTHOGONAL::Rotate) @ 717864d
// Deliberate differences: the dimension's glyphs are dropped whenever it turns, mirrors or flips, where KiCad drops them as `SetTextAngle` does, which every one of these calls. The shapes `Update` draws aren't kept, so only the values it stores are worked out again.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Turning, mirroring and flipping a dimension that is on the board, not in a footprint.

use lf_geom::{EdaAngle, FlipDirection, Vector2I, mirror_point};

use crate::pcb_dimension::{DimOrientation, Dimension, DimensionKind};
use crate::pcb_text::is_side_specific;
use crate::{LayerType, PcbLayerId};

impl Dimension {
    /// `Rotate` for a dimension on the board: the text angle turns (kept as an orientation),
    /// the text, start and end turn about `centre`, then `Update` works out the value and the
    /// text's place again. An orthogonal dimension first takes the orientation and the sign
    /// of height the nearest quarter turn gives it, and turns by the angle brought into
    /// `(-180, 180]`.
    pub fn rotate(&mut self, centre: Vector2I, angle: EdaAngle) {
        let mut angle = angle;
        if self.kind == DimensionKind::Orthogonal {
            // Restrict the angle to -179.9 to 180.0 degrees.
            angle.normalize180();
            // Only the cases of -90, 0, 90 and 180 degrees come out exactly; others take the
            // nearest quarter turn's axis, 45 and 135 rounding towards zero.
            let a = angle.0;
            if a > 45.0 && a <= 135.0 {
                // About 90 degrees.
                if self.orientation == DimOrientation::Horizontal {
                    self.orientation = DimOrientation::Vertical;
                } else {
                    self.orientation = DimOrientation::Horizontal;
                    self.height = self.height.wrapping_neg();
                }
            } else if (-135.0..-45.0).contains(&a) {
                // About -90 degrees.
                if self.orientation == DimOrientation::Horizontal {
                    self.orientation = DimOrientation::Vertical;
                    self.height = self.height.wrapping_neg();
                } else {
                    self.orientation = DimOrientation::Horizontal;
                }
            } else if !(-135.0..=135.0).contains(&a) {
                // About 180 degrees.
                self.height = self.height.wrapping_neg();
            }
        }

        let new_angle = (self.text_angle(None) + angle).normalized();
        self.set_text_angle(None, new_angle);
        self.text.text.pos = self.text.text.pos.rotate_about(centre, angle);
        self.start = self.start.rotate_about(centre, angle);
        self.end = self.end.rotate_about(centre, angle);
        self.text.text.render_cache = None;
        self.update(None);
    }

    /// `Mirror( axis_pos, direction )` for a dimension on the board: an aligned dimension's
    /// height reverses, and an orthogonal one's when the height runs across the mirror; the
    /// text position mirrors and its angle is negated; the start and end mirror; a dimension
    /// on a side-specific layer changes its mirroring. The layer stays.
    pub fn mirror(
        &mut self,
        axis_pos: Vector2I,
        direction: FlipDirection,
        layer_type: &impl Fn(PcbLayerId) -> LayerType,
    ) {
        match self.kind {
            DimensionKind::Aligned => self.height = self.height.wrapping_neg(),
            // Only reverse the height if the height is aligned with the flip.
            DimensionKind::Orthogonal
                if (self.orientation == DimOrientation::Horizontal
                    && direction == FlipDirection::TopBottom)
                    || (self.orientation == DimOrientation::Vertical
                        && direction == FlipDirection::LeftRight) =>
            {
                self.height = self.height.wrapping_neg();
            }
            _ => {}
        }
        self.text.text.pos = mirror_point(self.text.text.pos, axis_pos, direction);
        // Invert the angle.
        let angle = self.text_angle(None);
        self.set_text_angle(None, -angle);
        self.start = mirror_point(self.start, axis_pos, direction);
        self.end = mirror_point(self.end, axis_pos, direction);
        if is_side_specific(self.text.layer, layer_type) {
            self.text.text.attributes.mirrored = !self.text.text.attributes.mirrored;
        }
        self.text.text.render_cache = None;
        self.update(None);
    }

    /// `PCB_DIMENSION_BASE::Flip` for a dimension on the board: [`Dimension::mirror`], then
    /// the other side's layer. The side-specific test sees the layer before it changes, as
    /// KiCad's `Mirror` runs first.
    pub fn flip(
        &mut self,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
        layer_type: &impl Fn(PcbLayerId) -> LayerType,
    ) {
        self.mirror(centre, direction, layer_type);
        self.text.layer = flip_layer(self.text.layer);
    }
}
