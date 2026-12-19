// Ported from KiCad: pcbnew/pcb_track.cpp (TRACK_VIA_DESC: the PCB_VIA part with its validators, PCB_VIA::ValidateViaParameters, SetTopLayer, SetBottomLayer, TopLayer, BottomLayer), pcbnew/pcb_track.h (PCB_VIA::SetViaType, SetFrontWidth, GetFrontWidth, SetDrill, SetIsNotFree, GetIsNotFree), pcbnew/dialogs/dialog_track_via_properties.cpp (the layer pair greyed out for a through via) @ 2608f6001b
// Deliberate differences: `Layer Top` and `Layer Bottom` can't be written on a through via, as KiCad's via dialog greys them out; its panel lets them be set, and `SanitizeLayers` puts them straight back. Setting the layers or the type keeps the zone layer overrides, as `SanitizeLayers` does; `Via::sanitize_layers` clears them, so they are put back. A validator's refusal is the setter's `BadValue`, with KiCad's message; the backdrill checks are left out with the backdrill properties. The net class's drill is the board's default class's (see `Via::drill_value`). The table lists the base classes' properties first, as `get_item` has always listed them. Tenting, covering, plugging, capping, filling, backdrill and post-machining are left out (see desc_pending.toml).
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PCB_VIA`'s properties, and the via table.

use lf_board::{Board, BoardItem, ItemId, PcbLayerId, Via, ViaType, ZoneLayerOverride};

use crate::classes::{board_connected_item, board_item};
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{PropValue, as_bool, as_text, length, size_iu};

const CLASS: &str = "PCB_VIA";
const BASIC: &str = board_item::BASIC;
const VIA_GROUP: &str = "Via Properties";

/// `GEOMETRY_MIN_SIZE`: 0.001 mm.
const GEOMETRY_MIN_SIZE: i32 = 1_000;

/// `ENUM_MAP<VIATYPE>`.
pub const VIA_TYPES: &[&str] = &["Through", "Blind", "Buried", "Micro"];

fn via(item: &BoardItem) -> Option<&Via> {
    match item {
        BoardItem::Via(v) => Some(v),
        _ => None,
    }
}

fn via_mut(item: &mut BoardItem) -> Result<&mut Via, PropError> {
    match item {
        BoardItem::Via(v) => Ok(v),
        _ => Err(PropError::Unsupported("not a via".into())),
    }
}

fn read(item: &BoardItem, f: impl FnOnce(&Via) -> PropValue) -> PropValue {
    via(item).map_or(PropValue::Unset, f)
}

/// `PCB_VIA::GetDrillValue`, with the board's default net class.
fn drill_value(board: &Board, via: &Via) -> i32 {
    let class = &board.design_settings.net_settings.default_netclass;
    via.drill_value((class.via_drill, class.microvia_drill))
}

/// `LSET::AllCuMask( count ).Contains( layer )`.
fn in_stack(layer: PcbLayerId, copper_count: usize) -> bool {
    if layer == PcbLayerId::F_CU || layer == PcbLayerId::B_CU {
        return true;
    }
    let inner = (layer.0 - PcbLayerId::IN1_CU.0) / 2;
    layer.0 >= PcbLayerId::IN1_CU.0 && (inner as usize) < copper_count.saturating_sub(2)
}

/// `PCB_VIA::ValidateViaParameters` for the primary drill: KiCad's message when the
/// diameter, drill or layers don't make a via.
fn validate(
    board: &Board,
    diameter: i32,
    drill: i32,
    start: PcbLayerId,
    end: PcbLayerId,
) -> Result<(), PropError> {
    let refuse = |m: &str| Err(PropError::BadValue(m.to_string()));
    if diameter < GEOMETRY_MIN_SIZE {
        return refuse("Via diameter is too small.");
    }
    if drill < GEOMETRY_MIN_SIZE {
        return refuse("Via drill is too small.");
    }
    if diameter <= drill {
        return refuse("Via hole size must be smaller than via diameter");
    }
    let count = board.layers.copper_layer_count();
    for layer in [start, end] {
        if layer == PcbLayerId::UNDEFINED {
            continue;
        }
        if !layer.is_copper() {
            return refuse("Via layer must be a copper layer.");
        }
        if count > 0 && !in_stack(layer, count) {
            return refuse("Via layer is outside the board stack.");
        }
    }
    if start == end && start != PcbLayerId::UNDEFINED {
        return refuse("Via start layer and end layer cannot be the same");
    }
    Ok(())
}

/// `PCB_VIA::SanitizeLayers` as KiCad has it: the layers are put right and the zone layer
/// overrides kept. `Via::sanitize_layers` also clears the overrides, so they are put back.
fn sanitize_layers(via: &mut Via) {
    let overrides: Vec<_> = (0..PcbLayerId::COUNT)
        .map(PcbLayerId)
        .map(|l| (l, via.zone_layer_override(l)))
        .filter(|(_, o)| *o != ZoneLayerOverride::None)
        .collect();
    via.sanitize_layers();
    for (layer, o) in overrides {
        via.set_zone_layer_override(layer, o);
    }
}

fn not_through(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    via(item).is_some_and(|v| v.via_type != ViaType::Through)
}

fn get_auto_net(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |v| PropValue::Bool(!v.is_free))
}

/// `SetIsNotFree`.
fn set_auto_net(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let not_free = as_bool(&AUTO_NET, &v)?;
    via_mut(item)?.is_free = !not_free;
    Ok(())
}

/// `GetFrontWidth`.
fn get_diameter(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |v| length(v.width(PcbLayerId::F_CU)))
}

/// `viaDiameterPropertyValidator`, then `SetFrontWidth`.
fn set_diameter(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let diameter = size_iu(&DIAMETER, &v)?;
    let via = via_mut(item)?;
    let drill = drill_value(board, via);
    validate(
        board,
        diameter,
        drill,
        via.padstack.drill.start,
        via.padstack.drill.end,
    )?;
    via.set_width(PcbLayerId::F_CU, diameter);
    Ok(())
}

/// `GetDrillValue`.
fn get_hole(board: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |v| length(drill_value(board, v)))
}

/// `viaDrillPropertyValidator`, then `SetDrill`.
fn set_hole(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let drill = size_iu(&HOLE, &v)?;
    let via = via_mut(item)?;
    validate(
        board,
        via.width(PcbLayerId::F_CU),
        drill,
        via.padstack.drill.start,
        via.padstack.drill.end,
    )?;
    via.set_drill(drill);
    Ok(())
}

/// `GetLayer`: the drill's start layer.
fn get_top(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |v| PropValue::Text(v.padstack.drill.start.name()))
}

/// `BottomLayer`: the drill's end layer.
fn get_bottom(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |v| PropValue::Text(v.padstack.drill.end.name()))
}

/// `viaStartLayerPropertyValidator`, then `SetTopLayer`, which keeps a via whose ends would
/// be one layer as it is.
fn set_top(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let layer = board_item::parse_layer(&LAYER_TOP, board, &v, true)?;
    let via = via_mut(item)?;
    let end = via.padstack.drill.end;
    validate(
        board,
        via.width(PcbLayerId::F_CU),
        drill_value(board, via),
        layer,
        end,
    )?;
    if layer != end {
        via.padstack.drill.start = layer;
        sanitize_layers(via);
    }
    Ok(())
}

/// `viaEndLayerPropertyValidator`, then `SetBottomLayer`.
fn set_bottom(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let layer = board_item::parse_layer(&LAYER_BOTTOM, board, &v, true)?;
    let via = via_mut(item)?;
    let start = via.padstack.drill.start;
    validate(
        board,
        via.width(PcbLayerId::F_CU),
        drill_value(board, via),
        start,
        layer,
    )?;
    if layer != start {
        via.padstack.drill.end = layer;
        sanitize_layers(via);
    }
    Ok(())
}

fn type_name(t: ViaType) -> &'static str {
    match t {
        ViaType::Through => VIA_TYPES[0],
        ViaType::Blind => VIA_TYPES[1],
        ViaType::Buried => VIA_TYPES[2],
        ViaType::Microvia => VIA_TYPES[3],
    }
}

fn get_type(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |v| PropValue::Text(type_name(v.via_type).into()))
}

/// `SetViaType`, which sanitizes the layers: a through via goes from F.Cu to B.Cu.
fn set_type(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let name = as_text(&VIA_TYPE, &v)?;
    let via_type = [
        ViaType::Through,
        ViaType::Blind,
        ViaType::Buried,
        ViaType::Microvia,
    ]
    .into_iter()
    .find(|t| type_name(*t) == name)
    .ok_or_else(|| {
        PropError::BadValue(format!("Via Type takes one of {}", VIA_TYPES.join(", ")))
    })?;
    let via = via_mut(item)?;
    via.via_type = via_type;
    sanitize_layers(via);
    Ok(())
}

pub static AUTO_NET: PropertyDesc = PropertyDesc::new(
    "Automatically Update Net",
    BASIC,
    CLASS,
    PropType::Bool,
    get_auto_net,
)
.with_set(set_auto_net);
pub static DIAMETER: PropertyDesc =
    PropertyDesc::new("Diameter", VIA_GROUP, CLASS, PropType::Length, get_diameter)
        .with_set(set_diameter);
pub static HOLE: PropertyDesc =
    PropertyDesc::new("Hole", VIA_GROUP, CLASS, PropType::Length, get_hole).with_set(set_hole);
pub static LAYER_TOP: PropertyDesc =
    PropertyDesc::new("Layer Top", VIA_GROUP, CLASS, PropType::Layer, get_top)
        .with_set(set_top)
        .with_writable(not_through);
pub static LAYER_BOTTOM: PropertyDesc = PropertyDesc::new(
    "Layer Bottom",
    VIA_GROUP,
    CLASS,
    PropType::Layer,
    get_bottom,
)
.with_set(set_bottom)
.with_writable(not_through);
pub static VIA_TYPE: PropertyDesc =
    PropertyDesc::new("Via Type", VIA_GROUP, CLASS, PropType::Choice, get_type)
        .with_set(set_type)
        .with_choices(VIA_TYPES);

/// The properties `TRACK_VIA_DESC` registers for `PCB_VIA` that are ported, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[
    &AUTO_NET,
    &DIAMETER,
    &HOLE,
    &LAYER_TOP,
    &LAYER_BOTTOM,
    &VIA_TYPE,
];

/// A via's properties. `BOARD_CONNECTED_ITEM`'s `Layer` is masked: a via names its two ends.
pub static TABLE: &[&PropertyDesc] = &[
    &board_item::POSITION_X,
    &board_item::POSITION_Y,
    &board_item::LOCKED,
    &board_connected_item::NET,
    &AUTO_NET,
    &DIAMETER,
    &HOLE,
    &LAYER_TOP,
    &LAYER_BOTTOM,
    &VIA_TYPE,
];
