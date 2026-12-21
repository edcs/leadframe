// Ported from KiCad: pcbnew/pad.h and pcbnew/pcb_track.h (PAD's and PCB_VIA's GetBackdrillMode, SetBackdrillMode, GetBottomBackdrillSize, SetBottomBackdrillSize, GetBottomBackdrillLayer, SetBottomBackdrillLayer and the top ones, which both hand to the padstack), pcbnew/padstack.cpp (the padstack's backdrill accessors, ported in lf-board), pcbnew/pad.cpp and pcbnew/pcb_track.cpp (ENUM_MAP<BACKDRILL_MODE>, and the registration of the backdrill properties) @ 2608f6001b
// Deliberate differences: a via's and a pad's backdrill properties have the same getters and setters, as both pass them to the padstack, so they are written once here, and the base descriptions are here too; each class's file takes them with its own group and class, and adds its availability. `Bottom Backdrill Must-Cut` and `Top Backdrill Must-Cut` don't take `null`, which would clear the side: the panel's choices are the board's copper layers, with no empty one.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The backdrill properties of vias and pads, which both read and write their padstack's.

use lf_board::padstack::BackdrillMode;
use lf_board::{Board, BoardItem, ItemId, Padstack, PcbLayerId};

use crate::classes::board_item;
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{PropValue, choice, choice_name, optional_length, size_iu};

/// `ENUM_MAP<BACKDRILL_MODE>`.
pub const BACKDRILL_MODES: &[&str] = &[
    "No backdrill",
    "Backdrill bottom",
    "Backdrill top",
    "Backdrill both",
];
const MODES: [BackdrillMode; 4] = [
    BackdrillMode::NoBackdrill,
    BackdrillMode::Bottom,
    BackdrillMode::Top,
    BackdrillMode::Both,
];

/// The padstack of a via or a pad.
pub(crate) fn padstack(item: &BoardItem) -> Option<&Padstack> {
    match item {
        BoardItem::Via(v) => Some(&v.padstack),
        BoardItem::Pad(p) => Some(&p.padstack),
        _ => None,
    }
}

fn padstack_mut(item: &mut BoardItem) -> Result<&mut Padstack, PropError> {
    match item {
        BoardItem::Via(v) => Ok(&mut v.padstack),
        BoardItem::Pad(p) => Ok(&mut p.padstack),
        _ => Err(PropError::Unsupported("not a via or a pad".into())),
    }
}

fn read(item: &BoardItem, f: impl FnOnce(&Padstack) -> PropValue) -> PropValue {
    padstack(item).map_or(PropValue::Unset, f)
}

/// Whether the item's backdrill mode includes the bottom, or the top.
pub(crate) fn has_side(item: &BoardItem, top: bool) -> bool {
    padstack(item).is_some_and(|p| match p.backdrill_mode() {
        BackdrillMode::Both => true,
        BackdrillMode::Top => top,
        BackdrillMode::Bottom => !top,
        BackdrillMode::NoBackdrill => false,
    })
}

pub(crate) fn get_mode(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| {
        choice_name(BACKDRILL_MODES, &MODES, &p.backdrill_mode())
    })
}

pub(crate) fn set_mode(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let mode = choice(&MODE, &MODES, &v)?;
    padstack_mut(item)?.set_backdrill_mode(mode);
    Ok(())
}

fn get_size(item: &BoardItem, top: bool) -> PropValue {
    read(item, |p| optional_length(p.backdrill_size(top)))
}

fn set_size(
    desc: &PropertyDesc,
    item: &mut BoardItem,
    v: &PropValue,
    top: bool,
) -> Result<(), PropError> {
    let size = match v {
        PropValue::Unset => None,
        v => Some(size_iu(desc, v)?),
    };
    padstack_mut(item)?.set_backdrill_size(top, size);
    Ok(())
}

pub(crate) fn get_bottom_size(
    _: &Board,
    _: &ItemId,
    item: &BoardItem,
    _: &ResolvedFrame,
) -> PropValue {
    get_size(item, false)
}

pub(crate) fn set_bottom_size(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    set_size(&BOTTOM_SIZE, item, &v, false)
}

pub(crate) fn get_top_size(
    _: &Board,
    _: &ItemId,
    item: &BoardItem,
    _: &ResolvedFrame,
) -> PropValue {
    get_size(item, true)
}

pub(crate) fn set_top_size(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    set_size(&TOP_SIZE, item, &v, true)
}

fn get_layer(item: &BoardItem, top: bool) -> PropValue {
    read(item, |p| {
        board_item::layer_value(
            Some(p.backdrill_end_layer(top)).filter(|l| *l != PcbLayerId::UNDEFINED),
        )
    })
}

fn set_layer(
    desc: &PropertyDesc,
    board: &Board,
    item: &mut BoardItem,
    v: &PropValue,
    top: bool,
) -> Result<(), PropError> {
    let current = padstack(item).map(|p| p.backdrill_end_layer(top));
    let layer = board_item::parse_layer(desc, board, v, current)?;
    padstack_mut(item)?.set_backdrill_end_layer(top, layer);
    Ok(())
}

pub(crate) fn get_bottom_layer(
    _: &Board,
    _: &ItemId,
    item: &BoardItem,
    _: &ResolvedFrame,
) -> PropValue {
    get_layer(item, false)
}

pub(crate) fn set_bottom_layer(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    set_layer(&BOTTOM_LAYER, board, item, &v, false)
}

pub(crate) fn get_top_layer(
    _: &Board,
    _: &ItemId,
    item: &BoardItem,
    _: &ResolvedFrame,
) -> PropValue {
    get_layer(item, true)
}

pub(crate) fn set_top_layer(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    set_layer(&TOP_LAYER, board, item, &v, true)
}

// The descriptions a via and a pad each take with their own group, class and availability.

pub static MODE: PropertyDesc =
    PropertyDesc::new("Backdrill Mode", "", "", PropType::Choice, get_mode)
        .with_set(set_mode)
        .with_choices(BACKDRILL_MODES);
pub static BOTTOM_SIZE: PropertyDesc = PropertyDesc::new(
    "Bottom Backdrill Size",
    "",
    "",
    PropType::Length,
    get_bottom_size,
)
.with_set(set_bottom_size);
pub static BOTTOM_LAYER: PropertyDesc = PropertyDesc::new(
    "Bottom Backdrill Must-Cut",
    "",
    "",
    PropType::Layer,
    get_bottom_layer,
)
.with_set(set_bottom_layer)
.with_copper_layers();
pub static TOP_SIZE: PropertyDesc =
    PropertyDesc::new("Top Backdrill Size", "", "", PropType::Length, get_top_size)
        .with_set(set_top_size);
pub static TOP_LAYER: PropertyDesc = PropertyDesc::new(
    "Top Backdrill Must-Cut",
    "",
    "",
    PropType::Layer,
    get_top_layer,
)
.with_set(set_top_layer)
.with_copper_layers();
