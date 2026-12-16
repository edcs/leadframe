// Ported from KiCad: pcbnew/pcb_barcode.h, pcbnew/pcb_barcode.cpp (PCB_BARCODE, GetPosition, GetAngle, SetPosition, SetOrientation, SetTextSize, Move, Rotate, Flip, Compare) @ 2608f6001b
// Deliberate differences: a barcode keeps what its file holds. The polygons KiCad builds from it with zint (`AssembleBarcode`, the symbol and the text under it) are only for drawing and aren't kept. The barcode's text is a field of its own here, not a `PCB_TEXT`: only its string, its visibility and its height are ever written.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::cmp::Ordering;
use std::collections::BTreeMap;

use lf_geom::{EdaAngle, FlipDirection, TransformTrs, Vector2I, ki_round, mirror_point};

use crate::eda_text::{EdaText, orientation};
use crate::pcb_text::reflect_and_turn;
use crate::{Kiid, PcbLayerId};

/// `BARCODE_T`, in KiCad's numbering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BarcodeKind {
    Code39 = 0,
    Code128 = 1,
    DataMatrix = 2,
    QrCode = 3,
    MicroQrCode = 4,
}

/// `BARCODE_ECC_T`, in KiCad's numbering.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum BarcodeEcc {
    L = 1,
    M = 2,
    Q = 3,
    H = 4,
}

/// `PCB_BARCODE`: written as `(barcode ...)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Barcode {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ.
    pub uuid: Option<Kiid>,
    pub locked: bool,
    /// `m_libPos`: in a footprint the library-frame position; on the board the position.
    pub lib_pos: Vector2I,
    /// `m_libAngle`: an orientation in `[0, 360)`, footprint-relative in a footprint.
    pub lib_angle: EdaAngle,
    pub layer: PcbLayerId,
    pub width: i32,
    pub height: i32,
    pub margin: Vector2I,
    pub text: String,
    /// `m_text.GetTextHeight()`.
    pub text_height: i32,
    /// `m_text.IsVisible()`.
    pub show_text: bool,
    pub kind: BarcodeKind,
    pub ecc: BarcodeEcc,
    pub knockout: bool,
    pub custom_properties: BTreeMap<String, String>,
}

impl Default for Barcode {
    /// `PCB_BARCODE( nullptr )`: a 40 mm QR code on `Dwgs.User`.
    fn default() -> Self {
        Barcode {
            uuid: None,
            locked: false,
            lib_pos: Vector2I::default(),
            lib_angle: EdaAngle::ANGLE_0,
            layer: PcbLayerId::DWGS_USER,
            width: 40_000_000,
            height: 40_000_000,
            margin: Vector2I::default(),
            text: String::new(),
            text_height: EdaText::default().attributes.size.y,
            show_text: true,
            kind: BarcodeKind::QrCode,
            ecc: BarcodeEcc::L,
            knockout: false,
            custom_properties: BTreeMap::new(),
        }
    }
}

impl Barcode {
    /// `GetPosition`, for a barcode in a footprint placed by `fp`, if it is in one.
    pub fn position(&self, fp: Option<&TransformTrs>) -> Vector2I {
        match fp {
            Some(t) => t.apply(self.lib_pos),
            None => self.lib_pos,
        }
    }

    /// `GetAngle`.
    pub fn angle(&self, fp: Option<&TransformTrs>) -> EdaAngle {
        match fp {
            Some(t) => orientation(self.lib_angle + t.rotate),
            None => self.lib_angle,
        }
    }

    /// `SetTextSize`: the text is never smaller than one internal unit.
    pub fn set_text_size(&mut self, size: i32) {
        self.text_height = size.max(1);
    }

    /// `Move`: a board-frame offset.
    pub fn move_by(&mut self, fp: Option<&TransformTrs>, offset: Vector2I) {
        match fp {
            Some(t) => {
                self.lib_pos =
                    self.lib_pos + (t.inverse_apply(offset) - t.inverse_apply(Vector2I::default()));
            }
            None => self.lib_pos = self.lib_pos + offset,
        }
    }

    /// `SetPosition`: moves by the difference from where the barcode is.
    pub fn set_position(&mut self, fp: Option<&TransformTrs>, pos: Vector2I) {
        let delta = pos - self.position(fp);
        self.move_by(fp, delta);
    }

    /// `Rotate` about a board-frame centre.
    pub fn rotate(&mut self, fp: Option<&TransformTrs>, centre: Vector2I, angle: EdaAngle) {
        let board = self.position(fp).rotate_about(centre, angle);
        self.lib_pos = match fp {
            Some(t) => t.inverse_apply(board),
            None => board,
        };
        self.lib_angle = orientation(self.lib_angle + angle);
    }

    /// `SetOrientation`: turns the barcode about its own position to this angle in degrees.
    pub fn set_orientation(&mut self, fp: Option<&TransformTrs>, degrees: f64) {
        let new_angle = EdaAngle(degrees).normalized();
        let old_angle = self.angle(fp);
        if new_angle != old_angle {
            let centre = self.position(fp);
            self.rotate(fp, centre, new_angle - old_angle);
        }
    }

    /// `Flip` in a footprint placed by `fp`: the library position mirrors about the centre
    /// taken into the library frame, the angle reflects and turns half a turn, and the layer
    /// flips. On the board `fp` is `None` and the centre is used as it is.
    pub fn flip(
        &mut self,
        fp: Option<&TransformTrs>,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
    ) {
        let lib_centre = fp.map_or(centre, |t| t.inverse_apply(centre));
        self.lib_pos = mirror_point(self.lib_pos, lib_centre, direction);
        self.lib_angle = reflect_and_turn(self.lib_angle, direction);
        self.layer = flip_layer(self.layer);
    }

    /// `PCB_BARCODE::Compare`.
    pub fn compare(
        &self,
        other: &Barcode,
        fp_a: Option<&TransformTrs>,
        fp_b: Option<&TransformTrs>,
    ) -> Ordering {
        let (pa, pb) = (self.position(fp_a), other.position(fp_b));
        let tenths = |a: EdaAngle| ki_round(a.0 * 10.0);
        pa.x.cmp(&pb.x)
            .then(pa.y.cmp(&pb.y))
            .then_with(|| self.text.cmp(&other.text))
            .then(self.width.cmp(&other.width))
            .then(self.height.cmp(&other.height))
            .then(self.text_height.cmp(&other.text_height))
            .then(self.kind.cmp(&other.kind))
            .then(tenths(self.angle(fp_a)).cmp(&tenths(other.angle(fp_b))))
            .then(self.ecc.cmp(&other.ecc))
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
    fn setting_a_position_in_a_turned_footprint_reads_back() {
        let t = TransformTrs {
            translate: Vector2I::new(10_000_000, 5_000_000),
            rotate: EdaAngle(90.0),
            scale_x: 1.0,
            scale_y: 1.0,
        };
        let mut b = Barcode::default();
        b.set_position(Some(&t), Vector2I::new(12_000_000, 5_000_000));
        assert_eq!(b.position(Some(&t)), Vector2I::new(12_000_000, 5_000_000));
        b.set_orientation(Some(&t), 90.0);
        assert_eq!(b.angle(Some(&t)), EdaAngle(90.0));
        assert_eq!(b.lib_angle, EdaAngle(0.0));
    }

    #[test]
    fn a_text_size_is_at_least_one() {
        let mut b = Barcode::default();
        b.set_text_size(0);
        assert_eq!(b.text_height, 1);
    }
}
