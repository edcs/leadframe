// Ported from KiCad: pcbnew/pcb_track.h (PCB_TRACK::Move, PCB_ARC::Move), pcbnew/pcb_track.cpp (the constructors, PCB_TRACK::Rotate, Mirror, Flip, PCB_ARC::Rotate, Mirror, Flip, PCB_VIA::Flip, PCB_VIA::SetLayerPair, LayerPair, SanitizeLayers, GetLayerSet, GetZoneLayerOverride, SetZoneLayerOverride, GetDrillValue, cmp_tracks), pcbnew/pcb_track_types.h, include/layer_ids.h (IsCopperLayer, IsCopperLayerLowerThan) @ 717864d
// Deliberate differences: a via keeps its padstack, its zone-layer overrides and its teardrop parameters as plain fields, and there is no connectivity or clearance cache to invalidate. `SanitizeLayers` takes the board's copper layer count, where KiCad asks the via's board (none is zero), and `set_layer_pair` passes 32, which `BoardCopperLayerCount` reports for an item off the board. The net is held as its name, so no net code is kept. An arc holds a track and the middle point, since `PCB_ARC` adds only that to `PCB_TRACK`. A via's drill from the net class (`GetDrillValue`) reads the board's default class, because the project file's class assignments aren't part of the board model.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;

use lf_geom::{EdaAngle, FlipDirection, Vector2I, mirror_point};

use crate::padstack::{DrillProps, Padstack, UnconnectedLayerMode};
use crate::teardrop::TeardropParameters;
use crate::{Kiid, PcbLayerId};

/// `UNDEFINED_DRILL_DIAMETER`.
pub const UNDEFINED_DRILL_DIAMETER: i32 = -1;

/// `DEFAULT_VIA_DRILL` and `DEFAULT_UVIA_DRILL` of the default net class, in millimetres.
const DEFAULT_VIA_DRILL_MM: f64 = 0.3;
const DEFAULT_UVIA_DRILL_MM: f64 = 0.1;

/// `IsCopperLayer`: any even layer number below the layer count, which is wider than the
/// layers a board can enable.
pub fn is_copper_layer(layer: PcbLayerId) -> bool {
    layer.0 & 1 == 0 && layer.0 < PcbLayerId::COUNT && layer.0 >= 0
}

/// `IsCopperLayerLowerThan`: B.Cu is the lowest; otherwise a larger number is lower.
pub fn is_copper_layer_lower_than(a: PcbLayerId, b: PcbLayerId) -> bool {
    if a == b {
        false
    } else if a == PcbLayerId::B_CU {
        true
    } else if b == PcbLayerId::B_CU {
        false
    } else {
        a > b
    }
}

/// `PCB_TRACK`: a straight copper segment.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ: the reader gives a duplicate or missing UUID a
    /// free key of its own.
    pub uuid: Option<Kiid>,
    pub start: Vector2I,
    pub end: Vector2I,
    pub width: i32,
    pub layer: PcbLayerId,
    /// `m_hasSolderMask`: the track is also open on the mask beside its copper layer.
    pub has_solder_mask: bool,
    pub solder_mask_margin: Option<i32>,
    pub locked: bool,
    /// The name of the net the track is on, when it is on one.
    pub net: Option<String>,
    pub custom_properties: BTreeMap<String, String>,
}

impl Default for Track {
    /// `PCB_TRACK( nullptr )`: 0.2 mm wide, on F.Cu as `BOARD_ITEM` defaults every item.
    fn default() -> Self {
        Track {
            uuid: None,
            start: Vector2I::default(),
            end: Vector2I::default(),
            width: lf_geom::mm_to_iu(0.2),
            layer: PcbLayerId::F_CU,
            has_solder_mask: false,
            solder_mask_margin: None,
            locked: false,
            net: None,
            custom_properties: BTreeMap::new(),
        }
    }
}

impl Track {
    /// The points `PCB_TRACK::Move` shifts: the start and the end.
    pub(crate) fn moved_points(&mut self, f: &mut impl FnMut(&mut Vector2I)) {
        f(&mut self.start);
        f(&mut self.end);
    }

    /// `PCB_TRACK::Move`.
    pub(crate) fn move_by(&mut self, offset: Vector2I) {
        self.moved_points(&mut |p| *p = *p + offset);
    }

    /// `PCB_TRACK::Rotate`: the ends turn about `centre`.
    pub fn rotate(&mut self, centre: Vector2I, angle: EdaAngle) {
        self.moved_points(&mut |p| *p = p.rotate_about(centre, angle));
    }

    /// `PCB_TRACK::Mirror`: the ends mirror about `centre`; the layer stays.
    pub fn mirror(&mut self, centre: Vector2I, direction: FlipDirection) {
        self.moved_points(&mut |p| *p = mirror_point(*p, centre, direction));
    }

    /// `PCB_TRACK::Flip`: the ends mirror and the track goes to the other side's layer.
    pub fn flip(
        &mut self,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
    ) {
        self.mirror(centre, direction);
        self.layer = flip_layer(self.layer);
    }

    /// Raw sub-nodes this item still holds: those of its file text that aren't typed yet.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}

/// `PCB_ARC`: a track along an arc.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Arc {
    /// The track fields; `start` and `end` are the ends of the arc.
    pub track: Track,
    /// `m_Mid`: a point on the arc between its ends.
    pub mid: Vector2I,
}

impl Arc {
    /// The points `PCB_ARC::Move` shifts: the start, the middle and the end.
    pub(crate) fn moved_points(&mut self, f: &mut impl FnMut(&mut Vector2I)) {
        f(&mut self.track.start);
        f(&mut self.mid);
        f(&mut self.track.end);
    }

    /// `PCB_ARC::Move`.
    pub(crate) fn move_by(&mut self, offset: Vector2I) {
        self.moved_points(&mut |p| *p = *p + offset);
    }

    /// `PCB_ARC::Rotate`: the ends and the middle turn about `centre`.
    pub fn rotate(&mut self, centre: Vector2I, angle: EdaAngle) {
        self.moved_points(&mut |p| *p = p.rotate_about(centre, angle));
    }

    /// `PCB_ARC::Mirror`: the ends and the middle mirror about `centre`. The ends don't swap,
    /// so the arc runs the other way round; the layer stays.
    pub fn mirror(&mut self, centre: Vector2I, direction: FlipDirection) {
        self.moved_points(&mut |p| *p = mirror_point(*p, centre, direction));
    }

    /// `PCB_ARC::Flip`: [`Arc::mirror`], and the other side's layer.
    pub fn flip(
        &mut self,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
    ) {
        self.mirror(centre, direction);
        self.track.layer = flip_layer(self.track.layer);
    }

    /// Raw sub-nodes this item still holds: those of its file text that aren't typed yet.
    pub fn raw_node_count(&self) -> usize {
        self.track.raw_node_count()
    }
}

/// `VIATYPE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViaType {
    Through,
    Blind,
    Buried,
    Microvia,
}

/// `ZONE_LAYER_OVERRIDE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZoneLayerOverride {
    None,
    ForceNoZoneConnection,
    ForceFlashed,
}

/// `PCB_VIA`.
#[derive(Debug, Clone, PartialEq)]
pub struct Via {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ: the reader gives a duplicate or missing UUID a
    /// free key of its own.
    pub uuid: Option<Kiid>,
    /// `m_Start`, which is `m_End` too.
    pub position: Vector2I,
    pub via_type: ViaType,
    pub padstack: Padstack,
    pub teardrop: TeardropParameters,
    /// `m_zoneLayerOverrides`: only the layers that aren't `None`.
    zone_layer_overrides: BTreeMap<PcbLayerId, ZoneLayerOverride>,
    pub locked: bool,
    /// `m_isFree`.
    pub is_free: bool,
    pub net: Option<String>,
    pub custom_properties: BTreeMap<String, String>,
}

impl Default for Via {
    /// `PCB_VIA( nullptr )`.
    fn default() -> Self {
        let mut padstack = Padstack::new();
        padstack.drill.start = PcbLayerId::F_CU;
        padstack.drill.end = PcbLayerId::B_CU;
        // `SetDrillDefault`.
        padstack.drill.size = Vector2I::new(UNDEFINED_DRILL_DIAMETER, UNDEFINED_DRILL_DIAMETER);
        padstack.unconnected_layer_mode = UnconnectedLayerMode::KeepAll;
        Via {
            uuid: None,
            position: Vector2I::default(),
            via_type: ViaType::Through,
            padstack,
            teardrop: TeardropParameters::default(),
            zone_layer_overrides: BTreeMap::new(),
            locked: false,
            is_free: false,
            net: None,
            custom_properties: BTreeMap::new(),
        }
    }
}

/// `hasLayerOrdinal`: F.Cu to In30.Cu carry a distinct override slot.
fn has_layer_ordinal(layer: PcbLayerId) -> bool {
    is_copper_layer(layer) && layer <= PcbLayerId::IN30_CU
}

/// `LSET::AllCuMask( count )` as a list of layers, front to back.
fn cu_stack_of(count: usize) -> Vec<PcbLayerId> {
    let count = count.clamp(2, 32);
    let mut stack = vec![PcbLayerId::F_CU];
    stack.extend((0..count - 2).map(|n| PcbLayerId(PcbLayerId::IN1_CU.0 + 2 * n as i32)));
    stack.push(PcbLayerId::B_CU);
    stack
}

impl Via {
    /// `PCB_VIA::GetWidth( layer )`.
    pub fn width(&self, layer: PcbLayerId) -> i32 {
        self.padstack.size(layer).x
    }

    /// `PCB_VIA::SetWidth( layer, width )`.
    pub fn set_width(&mut self, layer: PcbLayerId, width: i32) {
        self.padstack.set_size(Vector2I::new(width, width), layer);
    }

    /// `PCB_VIA::GetLayer`: a via's layer is its start layer.
    pub fn layer(&self) -> PcbLayerId {
        self.padstack.drill.start
    }

    /// `PCB_VIA::GetDrill`: the local drill, which may be undefined.
    pub fn drill(&self) -> i32 {
        self.padstack.drill.size.x
    }

    /// `PCB_VIA::SetDrill`.
    pub fn set_drill(&mut self, drill: i32) {
        self.padstack.drill.size = Vector2I::new(drill, drill);
    }

    /// `PCB_VIA::GetDrillValue`: the local drill, or the net class's. `default_class` is the
    /// via drill and microvia drill of the via's net's effective class
    /// (`effective_shape::net_class_drills`) when they are known.
    pub fn drill_value(&self, default_class: (Option<i32>, Option<i32>)) -> i32 {
        if self.padstack.drill.size.x > 0 {
            return self.padstack.drill.size.x;
        }
        if self.via_type == ViaType::Microvia {
            default_class
                .1
                .unwrap_or_else(|| lf_geom::mm_to_iu(DEFAULT_UVIA_DRILL_MM))
        } else {
            default_class
                .0
                .unwrap_or_else(|| lf_geom::mm_to_iu(DEFAULT_VIA_DRILL_MM))
        }
    }

    /// `PCB_VIA::SetRemoveUnconnected`.
    pub fn set_remove_unconnected(&mut self, set: bool) {
        self.padstack.unconnected_layer_mode = if set {
            UnconnectedLayerMode::RemoveAll
        } else {
            UnconnectedLayerMode::KeepAll
        };
    }

    /// `PCB_VIA::GetRemoveUnconnected`.
    pub fn remove_unconnected(&self) -> bool {
        self.padstack.unconnected_layer_mode != UnconnectedLayerMode::KeepAll
    }

    /// `PCB_VIA::SetKeepStartEnd`.
    pub fn set_keep_start_end(&mut self, set: bool) {
        self.padstack.unconnected_layer_mode = if set {
            UnconnectedLayerMode::RemoveExceptStartAndEnd
        } else {
            UnconnectedLayerMode::RemoveAll
        };
    }

    /// `PCB_VIA::GetZoneLayerOverride`.
    pub fn zone_layer_override(&self, layer: PcbLayerId) -> ZoneLayerOverride {
        if !has_layer_ordinal(layer) {
            return ZoneLayerOverride::None;
        }
        self.zone_layer_overrides
            .get(&layer)
            .copied()
            .unwrap_or(ZoneLayerOverride::None)
    }

    /// `PCB_VIA::SetZoneLayerOverride`.
    pub fn set_zone_layer_override(&mut self, layer: PcbLayerId, value: ZoneLayerOverride) {
        if !has_layer_ordinal(layer) {
            return;
        }
        if value == ZoneLayerOverride::None {
            self.zone_layer_overrides.remove(&layer);
        } else {
            self.zone_layer_overrides.insert(layer, value);
        }
    }

    /// `PCB_VIA::SanitizeLayers` on a board of `copper_count` copper layers (none known is
    /// zero): a through via spans the board, and the pair is ordered top to bottom. A backdrill
    /// layer that isn't copper, or isn't on the board, becomes undefined, and a backdrill with
    /// no layer to cut loses its size. The zone overrides stay.
    pub fn sanitize_layers(&mut self, copper_count: usize) {
        if self.via_type == ViaType::Through {
            self.padstack.drill.start = PcbLayerId::F_CU;
            self.padstack.drill.end = PcbLayerId::B_CU;
        }
        if !is_copper_layer_lower_than(self.padstack.drill.end, self.padstack.drill.start) {
            let d = &mut self.padstack.drill;
            std::mem::swap(&mut d.start, &mut d.end);
        }
        let sanitize_backdrill = |drill: &mut DrillProps| {
            for layer in [&mut drill.start, &mut drill.end] {
                if *layer != PcbLayerId::UNDEFINED
                    && (!layer.is_copper()
                        || (copper_count > 0 && !layer.in_copper_stack(copper_count)))
                {
                    *layer = PcbLayerId::UNDEFINED;
                }
            }
            // A backdrill side with no must-cut layer does not exist.
            if drill.end == PcbLayerId::UNDEFINED {
                drill.size = Vector2I::new(0, 0);
            }
        };
        sanitize_backdrill(&mut self.padstack.secondary_drill);
        sanitize_backdrill(&mut self.padstack.tertiary_drill);
    }

    /// `PCB_VIA::SetLayerPair` for a via off the board, whose `BoardCopperLayerCount` is 32.
    pub fn set_layer_pair(&mut self, top: PcbLayerId, bottom: PcbLayerId) {
        self.set_layer_pair_in(top, bottom, 32);
    }

    /// `PCB_VIA::SetLayerPair` for a via on a board of `copper_count` copper layers.
    pub fn set_layer_pair_in(&mut self, top: PcbLayerId, bottom: PcbLayerId, copper_count: usize) {
        self.padstack.drill.start = top;
        self.padstack.drill.end = bottom;
        self.sanitize_layers(copper_count);
    }

    /// `PCB_VIA::LayerPair`: the top and bottom layers.
    pub fn layer_pair(&self) -> (PcbLayerId, PcbLayerId) {
        let (mut top, mut bottom) = (PcbLayerId::F_CU, PcbLayerId::B_CU);
        if self.via_type != ViaType::Through {
            bottom = self.padstack.drill.end;
            top = self.padstack.drill.start;
            if !is_copper_layer_lower_than(bottom, top) {
                std::mem::swap(&mut bottom, &mut top);
            }
        }
        (top, bottom)
    }

    /// The copper layers of `PCB_VIA::GetLayerSet` on a board with `copper_count` copper
    /// layers: all of them for a through via, otherwise the stretch from the start layer to the
    /// end layer.
    pub fn copper_layers(&self, copper_count: usize) -> Vec<PcbLayerId> {
        let (start, end) = (self.padstack.drill.start, self.padstack.drill.end);
        if start.0 < 0 {
            return Vec::new();
        }
        let stack = cu_stack_of(copper_count);
        if self.via_type == ViaType::Through {
            return stack;
        }
        // The range runs from one layer to the other in stack order, whichever is on top.
        let at = |layer: PcbLayerId| stack.iter().position(|l| *l == layer);
        match (at(start), at(end)) {
            (Some(a), Some(b)) => stack[a.min(b)..=a.max(b)].to_vec(),
            _ => Vec::new(),
        }
    }

    /// `PCB_VIA::Move`, which is `PCB_TRACK::Move` on a via whose start is its end.
    pub(crate) fn move_by(&mut self, offset: Vector2I) {
        self.position = self.position + offset;
    }

    /// `PCB_TRACK::Rotate` on a via: the position turns about `centre`.
    pub fn rotate(&mut self, centre: Vector2I, angle: EdaAngle) {
        self.position = self.position.rotate_about(centre, angle);
    }

    /// `PCB_TRACK::Mirror` on a via: the position mirrors about `centre`.
    pub fn mirror(&mut self, centre: Vector2I, direction: FlipDirection) {
        self.position = mirror_point(self.position, centre, direction);
    }

    /// `PCB_VIA::Flip` on a board of `copper_count` copper layers: the position mirrors, and
    /// a via that isn't through takes the opposites of its layer pair. The padstack's own
    /// layers stay.
    pub fn flip(
        &mut self,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
        copper_count: usize,
    ) {
        self.mirror(centre, direction);
        if self.via_type != ViaType::Through {
            let (top, bottom) = self.layer_pair();
            self.set_layer_pair_in(flip_layer(top), flip_layer(bottom), copper_count);
        }
    }

    /// Raw sub-nodes this item still holds: those of its file text that aren't typed yet.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_via_is_a_through_via_with_no_drill() {
        let via = Via::default();
        assert_eq!(via.via_type, ViaType::Through);
        assert_eq!(via.drill(), UNDEFINED_DRILL_DIAMETER);
        assert_eq!(via.layer_pair(), (PcbLayerId::F_CU, PcbLayerId::B_CU));
        assert_eq!(via.layer(), PcbLayerId::F_CU);
        assert!(!via.remove_unconnected());
        assert_eq!(via.drill_value((None, None)), 300_000);
    }

    #[test]
    fn set_layer_pair_orders_top_to_bottom_and_keeps_overrides() {
        let mut via = Via {
            via_type: ViaType::Blind,
            ..Via::default()
        };
        via.set_zone_layer_override(PcbLayerId::F_CU, ZoneLayerOverride::ForceFlashed);
        via.set_layer_pair(PcbLayerId::B_CU, PcbLayerId::IN1_CU);
        // B.Cu is the lowest layer, so it ends up the bottom.
        assert_eq!(via.layer_pair(), (PcbLayerId::IN1_CU, PcbLayerId::B_CU));
        assert_eq!(
            via.zone_layer_override(PcbLayerId::F_CU),
            ZoneLayerOverride::ForceFlashed
        );
        via.via_type = ViaType::Through;
        via.sanitize_layers(0);
        assert_eq!(via.padstack.drill.start, PcbLayerId::F_CU);
        assert_eq!(via.padstack.drill.end, PcbLayerId::B_CU);
    }

    #[test]
    fn overrides_only_exist_for_layers_with_an_ordinal() {
        let mut via = Via::default();
        via.set_zone_layer_override(PcbLayerId::F_MASK, ZoneLayerOverride::ForceFlashed);
        assert_eq!(
            via.zone_layer_override(PcbLayerId::F_MASK),
            ZoneLayerOverride::None
        );
        via.set_zone_layer_override(PcbLayerId::IN30_CU, ZoneLayerOverride::ForceFlashed);
        assert_eq!(
            via.zone_layer_override(PcbLayerId::IN30_CU),
            ZoneLayerOverride::ForceFlashed
        );
    }

    #[test]
    fn a_blind_vias_copper_layers_run_from_start_to_end() {
        let mut via = Via {
            via_type: ViaType::Blind,
            ..Via::default()
        };
        via.set_layer_pair(PcbLayerId::F_CU, PcbLayerId(6));
        assert_eq!(
            via.copper_layers(4),
            vec![PcbLayerId::F_CU, PcbLayerId::IN1_CU, PcbLayerId(6)]
        );
        via.via_type = ViaType::Through;
        assert_eq!(via.copper_layers(4).len(), 4);
        assert_eq!(via.copper_layers(2).len(), 2);
    }

    #[test]
    fn the_drill_comes_from_the_class_only_when_the_via_has_none() {
        let mut via = Via::default();
        assert_eq!(via.drill_value((Some(400_000), Some(90_000))), 400_000);
        via.via_type = ViaType::Microvia;
        assert_eq!(via.drill_value((Some(400_000), Some(90_000))), 90_000);
        via.set_drill(250_000);
        assert_eq!(via.drill_value((Some(400_000), Some(90_000))), 250_000);
    }

    #[test]
    fn a_track_starts_0_2_mm_wide_on_front_copper() {
        let track = Track::default();
        assert_eq!(track.width, 200_000);
        assert_eq!(track.layer, PcbLayerId::F_CU);
    }

    #[test]
    fn sanitizing_clears_a_backdrill_with_no_layer_to_cut() {
        let mut via = Via::default();
        let drill = |start, end| DrillProps {
            size: Vector2I::new(400_000, 400_000),
            start,
            end,
            ..DrillProps::undefined()
        };
        // A layer that isn't copper is undefined, and with it the must-cut layer, the size.
        via.padstack.secondary_drill = drill(PcbLayerId::F_CU, PcbLayerId::F_MASK);
        // A layer outside a four-layer stack is undefined too.
        via.padstack.tertiary_drill = drill(PcbLayerId::B_CU, PcbLayerId(2 * 5));
        via.sanitize_layers(4);
        assert_eq!(via.padstack.secondary_drill.start, PcbLayerId::F_CU);
        assert_eq!(via.padstack.secondary_drill.end, PcbLayerId::UNDEFINED);
        assert_eq!(via.padstack.secondary_drill.size.x, 0);
        assert_eq!(via.padstack.tertiary_drill.end, PcbLayerId::UNDEFINED);
        assert_eq!(via.padstack.tertiary_drill.size.x, 0);

        // With no stack known, a copper layer stays.
        via.padstack.tertiary_drill = drill(PcbLayerId::B_CU, PcbLayerId(2 * 5));
        via.sanitize_layers(0);
        assert_eq!(via.padstack.tertiary_drill.end, PcbLayerId(10));
        assert_eq!(via.padstack.tertiary_drill.size.x, 400_000);
    }
}
