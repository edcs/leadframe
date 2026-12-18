// Ported from KiCad: pcbnew/pad.cpp (PAD::FlashLayer, PAD::IsBackdrilledOrPostMachined, PAD::GetBackdrillOrPostMachiningKnockout), pcbnew/pad.h (PAD::ConditionallyFlashed), pcbnew/pcb_track.cpp (PCB_VIA::FlashLayer, PCB_VIA::IsOnLayer, PCB_VIA::IsBackdrilledOrPostMachined, PCB_VIA::GetBackdrillOrPostMachiningKnockout), pcbnew/pcb_track.h (PCB_VIA::ConditionallyFlashed), pcbnew/padstack.cpp (PADSTACK::MachiningKnockout, PADSTACK::PostMachiningKnockout, surfaceKnockout, effectiveDrillDiameter), include/layer_range.h (LAYER_RANGE::Contains) @ 2608f6001b
// Deliberate differences: the connectivity answer, `IsConnectedOnLayer`, is a closure the caller gives, and a pad or via is taken to be on a board: without one KiCad returns true early. `aOnlyCheckIfPermitted` is a closure that answers true. A via on a mask layer is on it when its start or end is that side's outer layer and it isn't tented, where an unset tenting reads as tented, since `IsTented` would ask the board, which isn't an argument; the connectivity engine only asks this about copper, and takes a via's mask layers from `Via::layer_set`, which has the board. `is_backdrilled_or_post_machined` takes the board, which `GetBoard()` gives KiCad. `Flashing` keeps the layers by item ID in a map the engine fills, and finds a pad's footprint by searching the board when it has to.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Which layers a pad or via has copper on.

use lf_geom::maths;
use std::collections::HashMap;

use lf_geom::TransformTrs;

use crate::padstack::{
    DrillShape, PadShape, Padstack, PostMachiningMode, PostMachiningProps, UnconnectedLayerMode,
};
use crate::pcb_track::{ZoneLayerOverride, is_copper_layer};
use crate::{Board, BoardItem, ItemId, LayerSet, Pad, PadAttrib, PcbLayerId, Via};

/// `PAD::ConditionallyFlashed` and `PCB_VIA::ConditionallyFlashed`, which read the padstack.
fn conditionally_flashed(padstack: &Padstack, layer: PcbLayerId) -> bool {
    match padstack.unconnected_layer_mode {
        UnconnectedLayerMode::KeepAll => false,
        UnconnectedLayerMode::RemoveAll => true,
        UnconnectedLayerMode::RemoveExceptStartAndEnd | UnconnectedLayerMode::StartEndOnly => {
            layer != padstack.drill.start && layer != padstack.drill.end
        }
    }
}

/// `LAYER_RANGE::Contains`: B.Cu is the lowest copper layer in the Z order.
fn layer_range_contains(start: PcbLayerId, end: PcbLayerId, test: PcbLayerId) -> bool {
    let order = |l: PcbLayerId| if l == PcbLayerId::B_CU { i32::MAX } else { l.0 };
    let (mut start, mut end, test) = (order(start), order(end), order(test));
    if start > end {
        std::mem::swap(&mut start, &mut end);
    }
    test >= start && test <= end
}

/// `effectiveDrillDiameter`: only an oblong drill's narrow axis is cleared all the way round
/// the hole.
fn effective_drill_diameter(size: lf_geom::Vector2I) -> i32 {
    if size.y > 0 {
        size.x.min(size.y)
    } else {
        size.x
    }
}

/// `surfaceKnockout`.
fn surface_knockout(
    board: &Board,
    props: &PostMachiningProps,
    surface: PcbLayerId,
    layer: PcbLayerId,
) -> i32 {
    let Some(mode) = props.mode else {
        return 0;
    };
    if mode == PostMachiningMode::NotPostMachined
        || mode == PostMachiningMode::Unknown
        || props.size <= 0
    {
        return 0;
    }
    let tapered = mode == PostMachiningMode::Countersink && props.angle > 0;
    let tan_half_angle = if tapered {
        maths::tan((f64::from(props.angle) / 10.0) * std::f64::consts::PI / 360.0)
    } else {
        0.0
    };
    let mut depth = props.depth;
    // A countersink given no depth bottoms out where its taper closes on the drill.
    if depth <= 0 && tapered {
        depth = ((f64::from(props.size) / 2.0) / tan_half_angle) as i32;
    }
    if depth <= 0 {
        return 0;
    }
    let layer_dist = board.design_settings.stackup.layer_distance(surface, layer);
    if layer_dist >= depth {
        return 0;
    }
    0.max(props.size - (2.0 * f64::from(layer_dist) * tan_half_angle) as i32)
}

/// `PADSTACK::PostMachiningKnockout`.
fn post_machining_knockout(padstack: &Padstack, board: &Board, layer: PcbLayerId) -> i32 {
    surface_knockout(
        board,
        &padstack.front_post_machining,
        PcbLayerId::F_CU,
        layer,
    )
    .max(surface_knockout(
        board,
        &padstack.back_post_machining,
        PcbLayerId::B_CU,
        layer,
    ))
}

/// `PADSTACK::MachiningKnockout`, behind `GetBackdrillOrPostMachiningKnockout`'s copper layer
/// test.
fn machining_knockout(padstack: &Padstack, board: &Board, layer: PcbLayerId) -> i32 {
    if !is_copper_layer(layer) {
        return 0;
    }
    if padstack.secondary_drill.size.x <= 0
        && padstack.tertiary_drill.size.x <= 0
        && padstack.front_post_machining.mode.is_none()
        && padstack.back_post_machining.mode.is_none()
    {
        return 0;
    }
    let mut knockout = post_machining_knockout(padstack, board, layer);
    for drill in [&padstack.secondary_drill, &padstack.tertiary_drill] {
        if drill.size.x <= 0
            || drill.start == PcbLayerId::UNDEFINED
            || drill.end == PcbLayerId::UNDEFINED
        {
            continue;
        }
        // An off-stack endpoint would widen the span onto layers the drill never reaches.
        if !board.layers.is_enabled(drill.start) || !board.layers.is_enabled(drill.end) {
            continue;
        }
        if layer_range_contains(drill.start, drill.end, layer) {
            knockout = knockout.max(effective_drill_diameter(drill.size));
        }
    }
    knockout
}

impl Pad {
    /// `PAD::ConditionallyFlashed`: whether the pad's copper on `layer` depends on what
    /// connects to it.
    pub fn conditionally_flashed(&self, layer: PcbLayerId) -> bool {
        conditionally_flashed(&self.padstack, layer)
    }

    /// `PAD::IsBackdrilledOrPostMachined`.
    pub fn is_backdrilled_or_post_machined(&self, board: &Board, layer: PcbLayerId) -> bool {
        machining_knockout(&self.padstack, board, layer) > 0
    }
}

impl Via {
    /// `PCB_VIA::ConditionallyFlashed`.
    pub fn conditionally_flashed(&self, layer: PcbLayerId) -> bool {
        conditionally_flashed(&self.padstack, layer)
    }

    /// `PCB_VIA::IsBackdrilledOrPostMachined`.
    pub fn is_backdrilled_or_post_machined(&self, board: &Board, layer: PcbLayerId) -> bool {
        machining_knockout(&self.padstack, board, layer) > 0
    }

    /// `PCB_VIA::IsOnLayer`.
    fn is_on_layer(&self, layer: PcbLayerId) -> bool {
        let drill = &self.padstack.drill;
        if is_copper_layer(layer) && layer_range_contains(drill.start, drill.end, layer) {
            return true;
        }
        // On a mask layer when not tented there, on the side its outer copper layer is.
        let untented = |side: Option<bool>| side == Some(false);
        if layer == PcbLayerId::F_MASK {
            return drill.start == PcbLayerId::F_CU
                && untented(self.padstack.front_outer.has_solder_mask);
        }
        if layer == PcbLayerId::B_MASK {
            return drill.end == PcbLayerId::B_CU
                && untented(self.padstack.back_outer.has_solder_mask);
        }
        false
    }
}

/// `PAD::FlashLayer( layer )`. `connected` answers `IsConnectedOnLayer`; it is asked only when
/// the answer depends on it.
pub fn pad_flashes(
    pad: &Pad,
    fp: Option<&TransformTrs>,
    layer: PcbLayerId,
    connected: impl FnOnce() -> bool,
) -> bool {
    if layer == PcbLayerId::UNDEFINED {
        return true;
    }
    // Sometimes this is called with GAL layers and should just return true.
    if layer.0 > PcbLayerId::COUNT {
        return true;
    }
    if !pad.layer_set().contains(layer) {
        return false;
    }

    if pad.attribute() == PadAttrib::Npth && is_copper_layer(layer) {
        let shape = pad.shape(layer);
        let drill_shape = pad.padstack.drill.shape;
        let drill = pad.drill_size(fp);
        let size = pad.size(layer, fp);
        let centred = pad.offset(layer, fp) == lf_geom::Vector2I::new(0, 0);
        if shape == PadShape::Circle && drill_shape == DrillShape::Circle {
            if centred && drill.x >= size.x {
                return false;
            }
        } else if shape == PadShape::Oval
            && drill_shape == DrillShape::Oblong
            && centred
            && drill.x >= size.x
            && drill.y >= size.y
        {
            return false;
        }
    }

    if pad.attribute() == PadAttrib::Pth
        && (layer == PcbLayerId::F_MASK || layer == PcbLayerId::B_MASK)
    {
        return true;
    }

    // `FrontBoardTechMask` and `BackBoardTechMask`.
    let mapped = match layer {
        PcbLayerId::F_SILKS | PcbLayerId::F_MASK | PcbLayerId::F_ADHES | PcbLayerId::F_PASTE => {
            PcbLayerId::F_CU
        }
        PcbLayerId::B_SILKS | PcbLayerId::B_MASK | PcbLayerId::B_ADHES | PcbLayerId::B_PASTE => {
            PcbLayerId::B_CU
        }
        other => other,
    };

    if pad.attribute() == PadAttrib::Pth && is_copper_layer(mapped) {
        let drill = &pad.padstack.drill;
        match pad.padstack.unconnected_layer_mode {
            UnconnectedLayerMode::KeepAll => return true,
            // Plated through hole pads need copper on the top and bottom layers for proper
            // soldering, unless the user has removed them in the pad dialog.
            UnconnectedLayerMode::StartEndOnly => {
                return mapped == drill.start || mapped == drill.end;
            }
            UnconnectedLayerMode::RemoveExceptStartAndEnd
                if mapped == PcbLayerId::F_CU || mapped == PcbLayerId::B_CU =>
            {
                return true;
            }
            _ => {}
        }
        if pad.zone_layer_override(layer) == ZoneLayerOverride::ForceFlashed {
            return true;
        }
        return connected();
    }

    true
}

/// `PCB_VIA::FlashLayer( layer )`.
pub fn via_flashes(via: &Via, layer: PcbLayerId, connected: impl FnOnce() -> bool) -> bool {
    // Return the "normal" shape if the caller doesn't specify a particular layer.
    if layer == PcbLayerId::UNDEFINED {
        return true;
    }
    if !via.is_on_layer(layer) {
        return false;
    }
    if !is_copper_layer(layer) {
        return true;
    }

    let drill = &via.padstack.drill;
    match via.padstack.unconnected_layer_mode {
        UnconnectedLayerMode::KeepAll => return true,
        UnconnectedLayerMode::RemoveExceptStartAndEnd => {
            if layer == drill.start || layer == drill.end {
                return true;
            }
        }
        UnconnectedLayerMode::RemoveAll => {}
        UnconnectedLayerMode::StartEndOnly => return layer == drill.start || layer == drill.end,
    }

    if via.zone_layer_override(layer) == ZoneLayerOverride::ForceFlashed {
        true
    } else {
        connected()
    }
}

/// The copper layers of the pads and vias whose copper depends on what connects to them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Flashing {
    layers: HashMap<ItemId, LayerSet>,
}

impl Flashing {
    pub fn set(&mut self, id: ItemId, layers: LayerSet) {
        self.layers.insert(id, layers);
    }

    pub fn remove(&mut self, id: &ItemId) {
        self.layers.remove(id);
    }

    /// The layers set for `id`, if any are.
    pub fn get(&self, id: &ItemId) -> Option<LayerSet> {
        self.layers.get(id).copied()
    }

    /// Takes `other`'s layers for `id`, or forgets them when `other` has none.
    pub fn copy_from(&mut self, other: &Flashing, id: &ItemId) {
        match other.get(id) {
            Some(layers) => self.set(*id, layers),
            None => self.remove(id),
        }
    }

    /// Whether the pad `id` has copper on a copper layer: one layer of
    /// [`Flashing::copper_layers`] at a time, without building the set, and `id` looked up once.
    /// `fp` is its footprint's transform.
    pub fn pad_copper<'a>(
        &self,
        id: &ItemId,
        pad: &'a Pad,
        fp: Option<&'a TransformTrs>,
    ) -> impl Fn(PcbLayerId) -> bool + 'a {
        let set = self.get(id);
        move |layer| match set {
            Some(on) => on.contains(layer),
            None => pad_flashes(pad, fp, layer, || true),
        }
    }

    /// [`Flashing::pad_copper`] for a via.
    pub fn via_copper<'a>(&self, id: &ItemId, via: &'a Via) -> impl Fn(PcbLayerId) -> bool + 'a {
        let set = self.get(id);
        move |layer| match set {
            Some(on) => on.contains(layer),
            None => via_flashes(via, layer, || true),
        }
    }

    /// The copper layers `id` really has copper on. A pad or via missing from the map gets
    /// every layer it may flash, `aOnlyCheckIfPermitted`.
    pub fn copper_layers(&self, board: &Board, id: &ItemId) -> LayerSet {
        if let Some(layers) = self.layers.get(id) {
            return *layers;
        }
        let Some(item) = board.item(id) else {
            return LayerSet::new();
        };
        // The copper layers of the set that the board has.
        let copper = |set: LayerSet| {
            let mut out = LayerSet::new();
            for layer in LayerSet(set.0 & LayerSet::all_cu_mask().0).seq() {
                if board.layers.is_enabled(layer) {
                    out.set(layer);
                }
            }
            out
        };
        match item {
            BoardItem::Pad(pad) => {
                // Only an unplated pad's answer reads its size through its footprint.
                let transform = if pad.attribute() == PadAttrib::Npth {
                    board.items().find_map(|(_, i)| match i {
                        BoardItem::Footprint(f) if f.pads.contains(id) => Some(f.transform),
                        _ => None,
                    })
                } else {
                    None
                };
                let mut out = LayerSet::new();
                for layer in copper(pad.layer_set()).seq() {
                    if pad_flashes(pad, transform.as_ref(), layer, || true) {
                        out.set(layer);
                    }
                }
                out
            }
            BoardItem::Via(via) => {
                let mut out = LayerSet::new();
                for layer in via.copper_layers(board.layers.copper_layer_count()) {
                    if via_flashes(via, layer, || true) {
                        out.set(layer);
                    }
                }
                out
            }
            BoardItem::Track(_) | BoardItem::Arc(_) | BoardItem::Shape(_) | BoardItem::Zone(_) => {
                copper(board.item_layer_set(id))
            }
            _ => LayerSet::new(),
        }
    }
}
