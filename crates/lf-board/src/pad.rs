// Ported from KiCad: pcbnew/pad.h, pcbnew/pad.cpp (PAD::PAD, scaleInChildFrame, derivePadBoardSize, derivePadLibSize, derivePadBoardDrill, derivePadLibDrill, derivePadBoardOffset, SetPosition, GetPosition, SetSize, GetSize, SetPrimaryDrillSize, GetPrimaryDrillSize, GetOffset, CanHaveNumber, IsAperturePad, IsFreePad, SetAttribute, SetOrientation, SetFPRelativeOrientation, GetOrientation, GetPrimitiveLibScale, Flip, FlipPrimitives, mirrorChamferPositions, SetLayerSet, GetZoneLayerOverride, SetZoneLayerOverride, SetRemoveUnconnected, GetRemoveUnconnected, SetKeepTopBottom, GetKeepTopBottom, the local margin accessors), pcbnew/board_item.cpp (GetFPRelativePosition, SetFPRelativePosition), pcbnew/padstack.h (PAD_ATTRIB, PAD_PROP), pcbnew/pad.h (PAD_SIM_ELECTRICAL_TYPE) @ 2608f6001b
// Deliberate differences: a pad doesn't point at its footprint, so what reads or writes the board frame takes the footprint's transform (`None` for a pad on its own, which KiCad gives no parent); flipping takes the board's layer pairing too. The pad's own `m_layer`, which nothing reads, isn't kept, nor are the caches. The net is kept by name, as the other connected items keep it. Zone layer overrides keep only the layers that aren't `ZLO_NONE`, which is what a lookup of a missing layer returns.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;

use lf_geom::{EdaAngle, FlipDirection, TransformTrs, Vector2I, ki_round, mirror_point};

use crate::eda_text::orientation;
use crate::padstack::{
    DrillShape, PadShape, Padstack, RECT_CHAMFER_BOTTOM_LEFT, RECT_CHAMFER_BOTTOM_RIGHT,
    RECT_CHAMFER_TOP_LEFT, RECT_CHAMFER_TOP_RIGHT, UnconnectedLayerMode,
};
use crate::pcb_track::ZoneLayerOverride;
use crate::teardrop::TeardropParameters;
use crate::{Kiid, LayerSet, PcbLayerId};

/// `PAD_ATTRIB`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadAttrib {
    /// Plated through hole.
    Pth,
    /// Surface mount, on the paste layer.
    Smd,
    /// Like SMD, without paste: edge card connectors and the like.
    Conn,
    /// Not plated: mechanical, no connection.
    Npth,
    /// No hole and no component: a connection point for nets, such as a net tie.
    NonComponent,
}

/// `PAD_PROP`: the pad's fabrication property.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadProp {
    None,
    Bga,
    FiducialGlbl,
    FiducialLocal,
    Testpoint,
    Heatsink,
    Castellated,
    Mechanical,
    Pressfit,
}

/// `PAD_SIM_ELECTRICAL_TYPE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadSimElectricalType {
    None,
    Source,
    Sink,
}

/// `Mils2IU`.
const fn mils(n: i32) -> i32 {
    n * 25_400
}

/// `PAD`.
#[derive(Debug, Clone, PartialEq)]
pub struct Pad {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ: the reader gives a duplicate or missing UUID a
    /// free key of its own.
    pub uuid: Option<Kiid>,
    /// `m_number`: the pad number, which can be alphanumeric ("AA12").
    pub number: String,
    /// `m_pinFunction`: the pin name in the schematic.
    pub pin_function: String,
    /// `m_pinType`: the pin's electrical type in the schematic.
    pub pin_type: String,
    attribute: PadAttrib,
    pub property: PadProp,
    pub sim_electrical_type: PadSimElectricalType,
    /// `m_libPos`: the position in the footprint's library frame.
    pub lib_pos: Vector2I,
    /// `m_libOrientation`: an `EDA_ORIENTATION`, in `[0, 360)`.
    pub lib_orientation: EdaAngle,
    /// `m_padStack`, with the pad's layer set. Sizes, the drill and offsets are library-frame
    /// values.
    pub padstack: Padstack,
    pub net: Option<String>,
    /// `m_lengthPadToDie`.
    pub length_pad_to_die: i32,
    /// `m_delayPadToDie`, in the time unit.
    pub delay_pad_to_die: i32,
    pub teardrop: TeardropParameters,
    /// `m_zoneLayerOverrides`: only the layers that aren't `None`.
    zone_layer_overrides: BTreeMap<PcbLayerId, ZoneLayerOverride>,
    pub custom_properties: BTreeMap<String, String>,
}

impl Default for Pad {
    /// `PAD::PAD`: a 60 mil round plated pad with a 30 mil hole, on every copper layer and both
    /// masks.
    fn default() -> Self {
        let mut padstack = Padstack::new();
        padstack.set_size(Vector2I::new(mils(60), mils(60)), Padstack::ALL_LAYERS);
        padstack.drill.size = Vector2I::new(mils(30), mils(30));
        padstack.set_shape(PadShape::Circle, PcbLayerId::F_CU);
        padstack.set_anchor_shape(PadShape::Circle, PcbLayerId::F_CU);
        padstack.drill.shape = DrillShape::Circle;
        // From the IPC-7351C standard.
        padstack.set_round_rect_radius_ratio(0.25, PcbLayerId::F_CU);
        padstack.set_chamfer_ratio(0.2, PcbLayerId::F_CU);
        padstack.set_chamfer_positions(0, PcbLayerId::F_CU);
        // `PTHMask()`.
        let mut layers = LayerSet::all_cu_mask();
        layers.set(PcbLayerId::F_MASK);
        layers.set(PcbLayerId::B_MASK);
        padstack.layer_set = layers;
        Pad {
            uuid: None,
            number: String::new(),
            pin_function: String::new(),
            pin_type: String::new(),
            attribute: PadAttrib::Pth,
            property: PadProp::None,
            sim_electrical_type: PadSimElectricalType::None,
            lib_pos: Vector2I::default(),
            lib_orientation: EdaAngle::ANGLE_0,
            padstack,
            net: None,
            length_pad_to_die: 0,
            delay_pad_to_die: 0,
            teardrop: TeardropParameters::default(),
            zone_layer_overrides: BTreeMap::new(),
            custom_properties: BTreeMap::new(),
        }
    }
}

/// `scaleLength`.
fn scale_length(length: i32, factor: f64) -> i32 {
    ki_round(f64::from(length) * factor)
}

/// `scaleInChildFrame`: a footprint-frame scale seen in a frame turned by `rel_orient`.
fn scale_in_child_frame(sx: f64, sy: f64, rel_orient: EdaAngle) -> (f64, f64) {
    let (c, s) = (rel_orient.cos(), rel_orient.sin());
    (sx * c * c + sy * s * s, sx * s * s + sy * c * c)
}

/// The scale a pad's shape or drill gets: the mean of the two for a round one, which stays
/// round, else the footprint's scale in the pad's frame.
fn pad_scale(round: bool, fp: &TransformTrs, rel_orient: EdaAngle) -> (f64, f64) {
    let (sx, sy) = (fp.scale_x.abs(), fp.scale_y.abs());
    if round {
        let uniform = (sx + sy) * 0.5;
        (uniform, uniform)
    } else {
        scale_in_child_frame(sx, sy, rel_orient)
    }
}

impl Pad {
    pub fn attribute(&self) -> PadAttrib {
        self.attribute
    }

    /// `PAD::IsFreePad`: a pin the part leaves free, on the net KiCad makes for it.
    pub fn is_free_pad(&self) -> bool {
        // `GetShortNetname`: what follows the last slash.
        let net = self.net.as_deref().unwrap_or("");
        let short = net.rsplit('/').next().unwrap_or(net);
        short.starts_with("unconnected-(") && self.pin_type == "free"
    }

    /// `PAD::SetAttribute`: a plated pad goes on every copper layer; a pad with no hole keeps
    /// one copper layer at most (B.Cu if it had it) and loses its drills; an unplated one loses
    /// its number and its net.
    pub fn set_attribute(&mut self, attribute: PadAttrib) {
        if self.attribute == attribute {
            return;
        }
        self.attribute = attribute;
        match attribute {
            PadAttrib::Pth => {
                self.padstack.layer_set = self.padstack.layer_set | LayerSet::all_cu_mask();
            }
            PadAttrib::Smd | PadAttrib::Conn | PadAttrib::NonComponent => {
                let copper = LayerSet(self.padstack.layer_set.0 & LayerSet::all_cu_mask().0);
                if copper.count() > 1 {
                    let mut mask = LayerSet(self.padstack.layer_set.0 & !LayerSet::all_cu_mask().0);
                    let layer = if copper.contains(PcbLayerId::B_CU) {
                        PcbLayerId::B_CU
                    } else {
                        copper.seq()[0]
                    };
                    mask.set(layer);
                    self.padstack.layer_set = mask;
                }
                self.padstack.remove_all_drills();
            }
            PadAttrib::Npth => {
                self.number.clear();
                self.net = None;
            }
        }
    }

    /// `PAD::GetLayerSet`.
    pub fn layer_set(&self) -> LayerSet {
        self.padstack.layer_set
    }

    /// `PAD::SetLayerSet`.
    pub fn set_layer_set(&mut self, layers: LayerSet) {
        self.padstack.layer_set = layers;
    }

    /// `PAD::IsAperturePad`: a pad with no copper.
    pub fn is_aperture_pad(&self) -> bool {
        self.padstack.layer_set.0 & LayerSet::all_cu_mask().0 == 0
    }

    /// `PAD::CanHaveNumber`: not an aperture pad and not an unplated one.
    pub fn can_have_number(&self) -> bool {
        !self.is_aperture_pad() && self.attribute != PadAttrib::Npth
    }

    /// `PAD::SetRemoveUnconnected`.
    pub fn set_remove_unconnected(&mut self, set: bool) {
        self.padstack.unconnected_layer_mode = if set {
            UnconnectedLayerMode::RemoveAll
        } else {
            UnconnectedLayerMode::KeepAll
        };
    }

    /// `PAD::GetRemoveUnconnected`.
    pub fn remove_unconnected(&self) -> bool {
        self.padstack.unconnected_layer_mode != UnconnectedLayerMode::KeepAll
    }

    /// `PAD::SetKeepTopBottom`.
    pub fn set_keep_top_bottom(&mut self, set: bool) {
        self.padstack.unconnected_layer_mode = if set {
            UnconnectedLayerMode::RemoveExceptStartAndEnd
        } else {
            UnconnectedLayerMode::RemoveAll
        };
    }

    /// `PAD::GetKeepTopBottom`.
    pub fn keep_top_bottom(&self) -> bool {
        self.padstack.unconnected_layer_mode == UnconnectedLayerMode::RemoveExceptStartAndEnd
    }

    /// The zone-layer overrides the pad holds, by layer: every layer whose
    /// [`Pad::zone_layer_override`] isn't `None`.
    pub fn zone_layer_overrides(
        &self,
    ) -> impl Iterator<Item = (PcbLayerId, ZoneLayerOverride)> + '_ {
        self.zone_layer_overrides.iter().map(|(l, v)| (*l, *v))
    }

    /// `PAD::GetZoneLayerOverride`.
    pub fn zone_layer_override(&self, layer: PcbLayerId) -> ZoneLayerOverride {
        self.zone_layer_overrides
            .get(&layer)
            .copied()
            .unwrap_or(ZoneLayerOverride::None)
    }

    /// `PAD::SetZoneLayerOverride`.
    pub fn set_zone_layer_override(&mut self, layer: PcbLayerId, value: ZoneLayerOverride) {
        if value == ZoneLayerOverride::None {
            self.zone_layer_overrides.remove(&layer);
        } else {
            self.zone_layer_overrides.insert(layer, value);
        }
    }

    /// `PAD::SetLocalSolderMaskMargin`: both sides.
    pub fn set_local_solder_mask_margin(&mut self, margin: Option<i32>) {
        self.padstack.front_outer.solder_mask_margin = margin;
        self.padstack.back_outer.solder_mask_margin = margin;
    }

    /// `PAD::SetLocalSolderPasteMargin`: both sides.
    pub fn set_local_solder_paste_margin(&mut self, margin: Option<i32>) {
        self.padstack.front_outer.solder_paste_margin = margin;
        self.padstack.back_outer.solder_paste_margin = margin;
    }

    /// `PAD::SetLocalSolderPasteMarginRatio`: both sides.
    pub fn set_local_solder_paste_margin_ratio(&mut self, ratio: Option<f64>) {
        self.padstack.front_outer.solder_paste_margin_ratio = ratio;
        self.padstack.back_outer.solder_paste_margin_ratio = ratio;
    }

    /// `PAD::GetPosition` in a footprint placed by `fp`, or the position of a pad on its own.
    pub fn position(&self, fp: Option<&TransformTrs>) -> Vector2I {
        match fp {
            Some(t) => t.apply(self.lib_pos),
            None => self.lib_pos,
        }
    }

    /// `PAD::SetPosition`.
    pub fn set_position(&mut self, pos: Vector2I, fp: Option<&TransformTrs>) {
        self.lib_pos = match fp {
            Some(t) => t.inverse_apply(pos),
            None => pos,
        };
    }

    /// `BOARD_ITEM::GetFPRelativePosition`: the board position taken back to the footprint's
    /// frame, which can round differently from the library position.
    pub fn fp_relative_position(&self, fp: Option<&TransformTrs>) -> Vector2I {
        match fp {
            Some(t) => t.inverse_apply(t.apply(self.lib_pos)),
            None => self.lib_pos,
        }
    }

    /// `BOARD_ITEM::SetFPRelativePosition`.
    pub fn set_fp_relative_position(&mut self, pos: Vector2I, fp: Option<&TransformTrs>) {
        match fp {
            Some(t) => self.set_position(t.apply(pos), fp),
            None => self.set_position(pos, fp),
        }
    }

    /// `PAD::GetPosition` in a footprint placed by `fp`.
    pub fn fp_position(&self, fp: &TransformTrs) -> Vector2I {
        self.position(Some(fp))
    }

    /// `PAD::GetOrientation`: the library angle plus the footprint's rotation.
    pub fn orientation(&self, fp: Option<&TransformTrs>) -> EdaAngle {
        match fp {
            Some(t) => (self.lib_orientation + t.rotate).normalized(),
            None => self.lib_orientation,
        }
    }

    /// `PAD::GetOrientation` in a footprint placed by `fp`.
    pub fn fp_orientation(&self, fp: &TransformTrs) -> EdaAngle {
        self.orientation(Some(fp))
    }

    /// `PAD::SetOrientation`: a board angle, kept relative to the footprint.
    pub fn set_orientation(&mut self, angle: EdaAngle, fp: Option<&TransformTrs>) {
        self.lib_orientation = match fp {
            Some(t) => orientation(angle - t.rotate),
            None => orientation(angle),
        };
    }

    /// `PAD::SetFPRelativeOrientation`.
    pub fn set_fp_relative_orientation(&mut self, angle: EdaAngle) {
        self.lib_orientation = orientation(angle);
    }

    /// `PAD::GetShape`.
    pub fn shape(&self, layer: PcbLayerId) -> PadShape {
        self.padstack.shape(layer)
    }

    /// `PAD::GetSize`: the board-frame size.
    pub fn size(&self, layer: PcbLayerId, fp: Option<&TransformTrs>) -> Vector2I {
        let lib = self.padstack.size(layer);
        let Some(t) = fp else {
            return lib;
        };
        let round = self.shape(layer) == PadShape::Circle;
        let (sx, sy) = pad_scale(round, t, self.lib_orientation);
        Vector2I::new(scale_length(lib.x, sx), scale_length(lib.y, sy))
    }

    /// `PAD::SetSize`: a board-frame size.
    pub fn set_size(&mut self, layer: PcbLayerId, size: Vector2I, fp: Option<&TransformTrs>) {
        let lib = match fp {
            Some(t) => {
                let round = self.shape(layer) == PadShape::Circle;
                let (sx, sy) = pad_scale(round, t, self.lib_orientation);
                Vector2I::new(
                    scale_length(size.x, 1.0 / sx),
                    scale_length(size.y, 1.0 / sy),
                )
            }
            None => size,
        };
        self.padstack.set_size(lib, layer);
    }

    /// `PAD::GetDrillSize`: the board-frame drill.
    pub fn drill_size(&self, fp: Option<&TransformTrs>) -> Vector2I {
        let lib = self.padstack.drill.size;
        let Some(t) = fp else {
            return lib;
        };
        let round = self.padstack.drill.shape == DrillShape::Circle;
        let (sx, sy) = pad_scale(round, t, self.lib_orientation);
        Vector2I::new(scale_length(lib.x, sx), scale_length(lib.y, sy))
    }

    /// `PAD::SetDrillSize` (`SetPrimaryDrillSize`): a board-frame drill.
    pub fn set_drill_size(&mut self, size: Vector2I, fp: Option<&TransformTrs>) {
        self.padstack.drill.size = match fp {
            Some(t) => {
                let round = self.padstack.drill.shape == DrillShape::Circle;
                let (sx, sy) = pad_scale(round, t, self.lib_orientation);
                Vector2I::new(
                    scale_length(size.x, 1.0 / sx),
                    scale_length(size.y, 1.0 / sy),
                )
            }
            None => size,
        };
    }

    /// `PAD::GetPrimitiveLibScale`: the footprint's scale seen in the pad's frame, which a
    /// custom pad's primitives take (`rebakePrimitiveToFootprint`). 1 by 1 for a pad on its
    /// own.
    pub fn primitive_lib_scale(&self, fp: Option<&TransformTrs>) -> (f64, f64) {
        fp.map_or((1.0, 1.0), |t| {
            scale_in_child_frame(t.scale_x.abs(), t.scale_y.abs(), self.lib_orientation)
        })
    }

    /// `PAD::GetOffset`: the board-frame shape offset.
    pub fn offset(&self, layer: PcbLayerId, fp: Option<&TransformTrs>) -> Vector2I {
        let lib = self.padstack.offset(layer);
        let Some(t) = fp else {
            return lib;
        };
        let (sx, sy) = scale_in_child_frame(t.scale_x.abs(), t.scale_y.abs(), self.lib_orientation);
        Vector2I::new(scale_length(lib.x, sx), scale_length(lib.y, sy))
    }

    /// `PAD::mirrorChamferPositions`: the chamfered corners swap sides with the pad.
    fn mirror_chamfer_positions(&mut self, direction: FlipDirection) {
        let mirror_bits = |field: &mut i32, a: i32, b: i32| {
            let had_a = *field & a != 0;
            if *field & b != 0 {
                *field |= a;
            } else {
                *field &= !a;
            }
            if had_a {
                *field |= b;
            } else {
                *field &= !b;
            }
        };
        for layer in self.padstack.unique_layers() {
            let field = self.padstack.chamfer_positions_mut(layer);
            match direction {
                FlipDirection::LeftRight => {
                    mirror_bits(field, RECT_CHAMFER_TOP_LEFT, RECT_CHAMFER_TOP_RIGHT);
                    mirror_bits(field, RECT_CHAMFER_BOTTOM_LEFT, RECT_CHAMFER_BOTTOM_RIGHT);
                }
                FlipDirection::TopBottom => {
                    mirror_bits(field, RECT_CHAMFER_TOP_LEFT, RECT_CHAMFER_BOTTOM_LEFT);
                    mirror_bits(field, RECT_CHAMFER_TOP_RIGHT, RECT_CHAMFER_BOTTOM_RIGHT);
                }
            }
        }
    }

    /// `PAD::Flip`: the pad moves to the other side. In a footprint the position mirrors in
    /// the library frame; the shape offsets, trapezoid deltas, angle, chamfered corners,
    /// layers and custom primitives mirror with it. `flip_layer` is the board's layer pairing.
    pub fn flip(
        &mut self,
        centre: Vector2I,
        direction: FlipDirection,
        fp: Option<&TransformTrs>,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
    ) {
        match fp {
            Some(t) => {
                // Mirror in the footprint's library frame (rotation-independent).
                let lib_centre = t.inverse_apply(centre);
                self.lib_pos = mirror_point(self.lib_pos, lib_centre, direction);
            }
            None => {
                let pos = mirror_point(self.position(None), centre, direction);
                self.set_position(pos, None);
            }
        }

        for layer in self.padstack.unique_layers() {
            let offset = self.padstack.offset_mut(layer);
            *offset = mirror_point(*offset, Vector2I::default(), direction);
            let delta = self.padstack.trapezoid_delta_size_mut(layer);
            *delta = mirror_point(*delta, Vector2I::default(), direction);
        }

        self.set_fp_relative_orientation(-self.lib_orientation);

        self.mirror_chamfer_positions(direction);

        self.padstack.flip_layers(flip_layer);

        // The pad's layers flip after its padstack geometry.
        let flipped: LayerSet = self
            .padstack
            .layer_set
            .seq()
            .into_iter()
            .map(flip_layer)
            .collect();
        self.set_layer_set(flipped);

        // `FlipPrimitives`: the custom shapes, about the pad's own origin.
        for layer in self.padstack.unique_layers() {
            for primitive in self.padstack.primitives_mut(layer) {
                primitive
                    .shape
                    .flip_raw(Vector2I::default(), direction, flip_layer);
            }
        }
    }

    /// Raw sub-nodes this item still holds: none, as every part of a pad is typed.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn standard_flip(l: PcbLayerId) -> PcbLayerId {
        l.flipped(2)
    }

    #[test]
    fn a_new_pad_is_a_60_mil_plated_circle() {
        let pad = Pad::default();
        assert_eq!(pad.attribute(), PadAttrib::Pth);
        assert_eq!(
            pad.size(PcbLayerId::F_CU, None),
            Vector2I::new(1_524_000, 1_524_000)
        );
        assert_eq!(pad.drill_size(None), Vector2I::new(762_000, 762_000));
        assert_eq!(
            pad.padstack.anchor_shape(PcbLayerId::F_CU),
            PadShape::Circle
        );
        assert!(pad.layer_set().contains(PcbLayerId::IN1_CU));
        assert!(pad.layer_set().contains(PcbLayerId::B_MASK));
    }

    #[test]
    fn an_smd_pad_keeps_one_copper_layer_and_no_drill() {
        let mut pad = Pad::default();
        pad.set_attribute(PadAttrib::Smd);
        let copper = LayerSet(pad.layer_set().0 & LayerSet::all_cu_mask().0);
        assert_eq!(copper.seq(), vec![PcbLayerId::B_CU]);
        assert_eq!(pad.drill_size(None), Vector2I::default());
        assert_eq!(pad.padstack.drill.shape, DrillShape::Undefined);
    }

    #[test]
    fn an_npth_pad_loses_its_number_and_net() {
        let mut pad = Pad {
            number: "1".into(),
            net: Some("GND".into()),
            ..Pad::default()
        };
        pad.set_attribute(PadAttrib::Npth);
        assert!(pad.number.is_empty());
        assert_eq!(pad.net, None);
        assert!(!pad.can_have_number());
    }

    #[test]
    fn a_board_angle_is_kept_relative_to_the_footprint() {
        let fp = TransformTrs {
            rotate: EdaAngle(90.0),
            ..TransformTrs::default()
        };
        let mut pad = Pad::default();
        pad.set_orientation(EdaAngle(45.0), Some(&fp));
        assert_eq!(pad.lib_orientation, EdaAngle(315.0));
        assert_eq!(pad.orientation(Some(&fp)), EdaAngle(45.0));
    }

    #[test]
    fn flipping_mirrors_the_pad_in_the_library_frame() {
        // PadPrimitiveFlipStaysPadLocal and the chamfer swap of PAD::Flip.
        let fp = TransformTrs {
            translate: Vector2I::new(1000, 2000),
            ..TransformTrs::default()
        };
        let mut pad = Pad {
            lib_pos: Vector2I::new(100, 300),
            lib_orientation: EdaAngle(30.0),
            ..Pad::default()
        };
        pad.set_attribute(PadAttrib::Smd);
        pad.set_layer_set(LayerSet::from_layers(&[
            PcbLayerId::F_CU,
            PcbLayerId::F_MASK,
            PcbLayerId::F_PASTE,
        ]));
        pad.padstack
            .set_chamfer_positions(RECT_CHAMFER_TOP_LEFT, PcbLayerId::F_CU);
        *pad.padstack.offset_mut(PcbLayerId::F_CU) = Vector2I::new(5, 7);
        pad.flip(
            fp.translate,
            FlipDirection::TopBottom,
            Some(&fp),
            &standard_flip,
        );
        assert_eq!(pad.lib_pos, Vector2I::new(100, -300));
        assert_eq!(pad.lib_orientation, EdaAngle(330.0));
        assert_eq!(pad.padstack.offset(PcbLayerId::F_CU), Vector2I::new(5, -7));
        assert_eq!(
            pad.padstack.chamfer_positions(PcbLayerId::F_CU),
            RECT_CHAMFER_BOTTOM_LEFT
        );
        assert_eq!(
            pad.layer_set(),
            LayerSet::from_layers(&[PcbLayerId::B_CU, PcbLayerId::B_MASK, PcbLayerId::B_PASTE])
        );
    }

    #[test]
    fn a_left_right_flip_swaps_the_chamfers_across() {
        let mut pad = Pad::default();
        pad.padstack.set_chamfer_positions(
            RECT_CHAMFER_TOP_LEFT | RECT_CHAMFER_BOTTOM_RIGHT,
            PcbLayerId::F_CU,
        );
        pad.flip(
            Vector2I::default(),
            FlipDirection::LeftRight,
            None,
            &standard_flip,
        );
        assert_eq!(
            pad.padstack.chamfer_positions(PcbLayerId::F_CU),
            RECT_CHAMFER_TOP_RIGHT | RECT_CHAMFER_BOTTOM_LEFT
        );
    }
}
