// Ported from KiCad: pcbnew/pcb_reference_image.h, pcbnew/pcb_reference_image.cpp (PCB_REFERENCE_IMAGE, Move, Rotate, Flip), common/reference_image.cpp (REFERENCE_IMAGE, SetOpacity, SetOrientation, Rotate, Flip, scaleBy) @ 2608f6001b
// Deliberate differences: an image keeps the bytes the file held, which KiCad also writes back untouched as long as the image is only moved or turned. A flip mirrors the pixels (`BITMAP_BASE::Mirror`) and clears the encoded bytes, so KiCad then saves a new image from its own encoder; that can't be matched byte for byte, so `Board::flip_footprint` refuses a footprint that holds an image and the item-level `flip` here leaves the bytes alone. Moving and turning don't touch the pixels (`REFERENCE_IMAGE::Rotate` changes the orientation only). The scale and pixel density it needs. The decoded raster, its bitmap, the mirroring flags of `BITMAP_BASE` and the transform origin offset are only for drawing, and nothing here moves the origin off its centre, so they aren't kept. KiCad refuses a move or a flip that would put the image's box outside its coordinate range; this doesn't check the range.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;

use lf_geom::{EdaAngle, FlipDirection, Vector2I, mirror_point};

use crate::{Kiid, PcbLayerId};

/// `PCB_REFERENCE_IMAGE`: a picture to trace over, written as `(image ...)`.
#[derive(Debug, Clone, PartialEq)]
pub struct ReferenceImage {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ.
    pub uuid: Option<Kiid>,
    pub locked: bool,
    /// `m_pos`: the centre of the image, in the board frame even inside a footprint.
    pub pos: Vector2I,
    pub layer: PcbLayerId,
    /// `m_orientation`, an `EDA_ORIENTATION`: always in `[0, 360)`. Set it through `set_orientation`.
    pub orientation: EdaAngle,
    /// `SetOpacity`: in `[0, 1]`.
    pub opacity: f64,
    /// `BITMAP_BASE::GetScale`.
    pub scale: f64,
    /// `m_imageData`: the image file's bytes, written back as read.
    pub data: Vec<u8>,
    pub custom_properties: BTreeMap<String, String>,
}

impl Default for ReferenceImage {
    /// `PCB_REFERENCE_IMAGE( nullptr )`: on F.Cu, unrotated, opaque and at its natural scale.
    fn default() -> Self {
        ReferenceImage {
            uuid: None,
            locked: false,
            pos: Vector2I::default(),
            layer: PcbLayerId::F_CU,
            orientation: EdaAngle::ANGLE_0,
            opacity: 1.0,
            scale: 1.0,
            data: Vec::new(),
            custom_properties: BTreeMap::new(),
        }
    }
}

impl ReferenceImage {
    /// `SetOpacity`.
    pub fn set_opacity(&mut self, opacity: f64) {
        self.opacity = opacity.clamp(0.0, 1.0);
    }

    /// `SetImageScale`: a scale that isn't above zero changes nothing. The image is scaled by
    /// the ratio to the scale it has, as `scaleBy` does.
    pub fn set_image_scale(&mut self, scale: f64) {
        if scale <= 0.0 || !scale.is_finite() {
            return;
        }
        let ratio = scale / self.scale;
        if ratio <= 0.0 || !ratio.is_finite() {
            return;
        }
        self.scale *= ratio;
    }

    /// `Move`.
    pub fn move_by(&mut self, offset: Vector2I) {
        self.pos = self.pos + offset;
    }

    /// `Rotate`: about a board-frame centre.
    pub fn rotate(&mut self, centre: Vector2I, angle: EdaAngle) {
        self.pos = self.pos.rotate_about(centre, angle);
        self.set_orientation(self.orientation + angle);
    }

    /// `EDA_ORIENTATION::SetAngle`: normalised, and never `-0`.
    pub fn set_orientation(&mut self, angle: EdaAngle) {
        let mut a = angle.normalized();
        if a.0 == 0.0 {
            a = EdaAngle::ANGLE_0;
        }
        self.orientation = a;
    }

    /// `Flip`: the position mirrors, the sense of the rotation reverses and the layer flips.
    /// The pixels aren't mirrored, so a board refuses to flip a footprint with an image.
    pub fn flip(
        &mut self,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
    ) {
        self.pos = mirror_point(self.pos, centre, direction);
        self.set_orientation(-self.orientation);
        self.layer = flip_layer(self.layer);
    }

    /// Raw sub-nodes held: none, every token is read.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scale_that_is_not_positive_is_ignored() {
        let mut image = ReferenceImage::default();
        image.set_image_scale(0.0);
        image.set_image_scale(-3.0);
        assert_eq!(image.scale, 1.0);
        image.set_image_scale(2.5);
        assert_eq!(image.scale, 2.5);
    }

    #[test]
    fn opacity_is_clamped() {
        let mut image = ReferenceImage::default();
        image.set_opacity(7.0);
        assert_eq!(image.opacity, 1.0);
        image.set_opacity(-1.0);
        assert_eq!(image.opacity, 0.0);
    }

    #[test]
    fn a_flip_reverses_the_rotation() {
        let mut image = ReferenceImage {
            pos: Vector2I::new(10, 20),
            orientation: EdaAngle(30.0),
            ..ReferenceImage::default()
        };
        image.flip(Vector2I::new(0, 0), FlipDirection::TopBottom, &|l| l);
        assert_eq!(image.pos, Vector2I::new(10, -20));
        assert_eq!(image.orientation, EdaAngle(330.0));
    }
}
