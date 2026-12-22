// Ported from KiCad: pcbnew/pcb_reference_image.h, pcbnew/pcb_reference_image.cpp (PCB_REFERENCE_IMAGE, Move, Rotate, Flip, Mirror), common/reference_image.cpp (REFERENCE_IMAGE, SetOpacity, SetOrientation, Rotate, Flip, Mirror, scaleBy), common/bitmap_base.cpp (BITMAP_BASE::Mirror, m_isMirroredX, m_isMirroredY) @ 717864d
// Deliberate differences: an image keeps the bytes the file held, which KiCad also writes back untouched as long as the image is only moved or turned (`REFERENCE_IMAGE::Rotate` changes the orientation only). A flip or a mirror mirrors the pixels and clears KiCad's encoded bytes, so its save writes a new PNG; here the new PNG is made at once (see `bitmap_mirror`) and becomes the bytes, and the pixels are kept beside them for the next mirror. Data other than a PNG can't be mirrored this way, so a flip or a mirror of it is refused. The mirror flags are kept, though, as in KiCad, nothing is written for them and the bytes already hold the mirrored pixels. The scale is kept, not the pixel density it needs. The bitmap made for drawing and the transform origin offset are only for drawing, and nothing here moves the origin off its centre, so they aren't kept. KiCad refuses a move or a flip that would put the image's box outside its coordinate range; this doesn't check the range.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;
use std::sync::Arc;

use lf_geom::{EdaAngle, FlipDirection, Vector2I, mirror_point};

use crate::bitmap_mirror::{Bitmap, BitmapError};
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
    /// `m_imageData`: the image file's bytes, written back as read; after a flip or a mirror,
    /// the PNG KiCad's save writes for the mirrored pixels.
    pub data: Vec<u8>,
    pub custom_properties: BTreeMap<String, String>,
    /// `BITMAP_BASE::m_image` once a flip or a mirror has changed the pixels: what the next one
    /// mirrors, as KiCad doesn't read its own save back in between. `None` while `data` is what
    /// the file held. Whoever sets `data` sets this to `None`.
    pub pixels: Option<Arc<Bitmap>>,
    /// `m_isMirroredX`: the image has been mirrored left to right an odd number of times.
    pub mirrored_x: bool,
    /// `m_isMirroredY`: the image has been mirrored top to bottom an odd number of times.
    pub mirrored_y: bool,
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
            pixels: None,
            mirrored_x: false,
            mirrored_y: false,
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

    /// `PCB_REFERENCE_IMAGE::Flip`: the position mirrors, the pixels mirror in the same
    /// direction, the sense of the rotation reverses and the layer flips. Refused, with nothing
    /// changed, when the data isn't a PNG.
    pub fn flip(
        &mut self,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
    ) -> Result<(), BitmapError> {
        self.mirror_pixels(direction)?;
        self.pos = mirror_point(self.pos, centre, direction);
        self.set_orientation(-self.orientation);
        self.layer = flip_layer(self.layer);
        Ok(())
    }

    /// `PCB_REFERENCE_IMAGE::Mirror( const SEG& )` about the axis through `centre` that
    /// `MIRROR_AXIS( centre, direction )` gives, as the mirror tool calls it: the position
    /// reflects, the pixels mirror top to bottom whichever the axis, and the orientation
    /// reflects about the axis (`-o` across a horizontal one, `-180 - o` across a vertical
    /// one). The layer stays. Refused, with nothing changed, when the data isn't a PNG.
    pub fn mirror(
        &mut self,
        centre: Vector2I,
        direction: FlipDirection,
    ) -> Result<(), BitmapError> {
        self.mirror_pixels(FlipDirection::TopBottom)?;
        self.pos = mirror_point(self.pos, centre, direction);
        // `EDA_ANGLE::Reflect( -EDA_ANGLE( B - A ) )`: the axis is 90 degrees for a vertical
        // segment and 0 for a horizontal one.
        let axis = match direction {
            FlipDirection::LeftRight => -90.0,
            FlipDirection::TopBottom => 0.0,
        };
        self.set_orientation(EdaAngle(2.0 * axis - self.orientation.0));
        Ok(())
    }

    /// `BITMAP_BASE::Mirror`: the pixels mirror and their flag toggles; the bytes become the
    /// PNG KiCad's save writes for them.
    fn mirror_pixels(&mut self, direction: FlipDirection) -> Result<(), BitmapError> {
        let mut bitmap = match self.pixels.take() {
            Some(pixels) => Arc::unwrap_or_clone(pixels),
            None => Bitmap::read(&self.data)?,
        };
        bitmap.mirror(direction);
        self.data = bitmap.write_png();
        self.pixels = Some(Arc::new(bitmap));
        match direction {
            FlipDirection::TopBottom => self.mirrored_y = !self.mirrored_y,
            FlipDirection::LeftRight => self.mirrored_x = !self.mirrored_x,
        }
        Ok(())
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

    fn png_image() -> ReferenceImage {
        ReferenceImage {
            pos: Vector2I::new(10, 20),
            orientation: EdaAngle(30.0),
            data: crate::bitmap_mirror::tests::rgba_image(),
            ..ReferenceImage::default()
        }
    }

    #[test]
    fn a_flip_reverses_the_rotation() {
        let mut image = png_image();
        image
            .flip(Vector2I::new(0, 0), FlipDirection::TopBottom, &|l| l)
            .unwrap();
        assert_eq!(image.pos, Vector2I::new(10, -20));
        assert_eq!(image.orientation, EdaAngle(330.0));
    }

    #[test]
    fn flip_keeps_the_mirror_flags_kicad_writes() {
        let start = png_image();
        let pixels = Bitmap::read(&start.data).unwrap();
        let flip_layer = |l: PcbLayerId| {
            if l == PcbLayerId::F_CU {
                PcbLayerId::B_CU
            } else {
                PcbLayerId::F_CU
            }
        };
        for direction in [FlipDirection::TopBottom, FlipDirection::LeftRight] {
            let mut image = start.clone();
            image
                .flip(Vector2I::new(0, 0), direction, &flip_layer)
                .unwrap();
            assert_eq!(image.layer, PcbLayerId::B_CU);
            let flags = (image.mirrored_x, image.mirrored_y);
            assert_eq!(
                flags,
                (
                    direction == FlipDirection::LeftRight,
                    direction == FlipDirection::TopBottom
                )
            );
            // The bytes are the new PNG, and they hold the mirrored pixels.
            let mut mirrored = pixels.clone();
            mirrored.mirror(direction);
            assert_eq!(image.data, mirrored.write_png());
            assert_eq!(Bitmap::read(&image.data).unwrap(), mirrored);
            assert_eq!(image.pixels.as_deref(), Some(&mirrored));
            // Flipped back: the pixels, the flags and the place it started from.
            image
                .flip(Vector2I::new(0, 0), direction, &flip_layer)
                .unwrap();
            assert_eq!((image.mirrored_x, image.mirrored_y), (false, false));
            assert_eq!(image.pixels.as_deref(), Some(&pixels));
            assert_eq!(
                (image.pos, image.orientation, image.layer),
                (start.pos, start.orientation, start.layer)
            );
        }
    }

    #[test]
    fn a_mirror_reflects_the_orientation_and_mirrors_the_pixels_top_to_bottom() {
        let pixels = Bitmap::read(&png_image().data).unwrap();
        let mut upside_down = pixels.clone();
        upside_down.mirror(FlipDirection::TopBottom);

        let mut image = png_image();
        image
            .mirror(Vector2I::new(0, 0), FlipDirection::LeftRight)
            .unwrap();
        assert_eq!(image.pos, Vector2I::new(-10, 20));
        // -180 - 30.
        assert_eq!(image.orientation, EdaAngle(150.0));
        assert_eq!(image.layer, PcbLayerId::F_CU);
        assert_eq!((image.mirrored_x, image.mirrored_y), (false, true));
        assert_eq!(image.pixels.as_deref(), Some(&upside_down));

        let mut image = png_image();
        image
            .mirror(Vector2I::new(0, 0), FlipDirection::TopBottom)
            .unwrap();
        assert_eq!(image.pos, Vector2I::new(10, -20));
        assert_eq!(image.orientation, EdaAngle(330.0));
        assert_eq!(image.pixels.as_deref(), Some(&upside_down));
    }

    #[test]
    fn data_that_is_not_a_png_refuses_to_mirror() {
        let mut image = ReferenceImage {
            data: b"\xff\xd8\xff\xe0 a JPEG".to_vec(),
            ..png_image()
        };
        let before = image.clone();
        assert_eq!(
            image.flip(Vector2I::new(0, 0), FlipDirection::TopBottom, &|l| l),
            Err(BitmapError::NotPng)
        );
        assert_eq!(
            image.mirror(Vector2I::new(0, 0), FlipDirection::LeftRight),
            Err(BitmapError::NotPng)
        );
        assert_eq!(image, before);
    }
}
