// Ported from KiCad: pcbnew/pcb_track.cpp (TRACK_VIA_DESC: the PCB_TRACK part), pcbnew/pcb_track.h (PCB_TRACK::SetWidth, SetStartX, SetStartY, SetEndX, SetEndY, SetHasSolderMask, SetLocalSolderMaskMargin), include/layer_ids.h (IsExternalCopperLayer) @ 2608f6001b
// Deliberate differences: the table lists `Start X` and `Start Y` where `BOARD_ITEM`'s `Position X` and `Position Y` stood, which they replace, and the base classes' properties first, as `get_item` has always listed them. A width can't be negative, as the panel's size field doesn't take one.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PCB_TRACK`'s properties, and the track table.

use lf_board::{Board, BoardItem, ItemId, PcbLayerId, Track};
use lf_geom::Vector2I;

use crate::classes::{board_connected_item, board_item};
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{
    PropValue, as_bool, coord_x, coord_y, length, optional_length, optional_length_iu, size_iu,
    with_x, with_y,
};

const CLASS: &str = "PCB_TRACK";
const BASIC: &str = board_item::BASIC;
const TECH_LAYERS: &str = "Technical Layers";

/// The track part of a track or an arc.
pub(crate) fn track(item: &BoardItem) -> Option<&Track> {
    match item {
        BoardItem::Track(t) => Some(t),
        BoardItem::Arc(a) => Some(&a.track),
        _ => None,
    }
}

fn track_mut(item: &mut BoardItem) -> Result<&mut Track, PropError> {
    match item {
        BoardItem::Track(t) => Ok(t),
        BoardItem::Arc(a) => Ok(&mut a.track),
        _ => Err(PropError::Unsupported("not a track".into())),
    }
}

fn read(item: &BoardItem, f: impl FnOnce(&Track) -> PropValue) -> PropValue {
    track(item).map_or(PropValue::Unset, f)
}

/// `isExternalLayerTrack`.
fn is_external_layer_track(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    track(item).is_some_and(|t| t.layer == PcbLayerId::F_CU || t.layer == PcbLayerId::B_CU)
}

fn get_width(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |t| length(t.width))
}

fn set_width(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let width = size_iu(&WIDTH, &v)?;
    track_mut(item)?.width = width;
    Ok(())
}

/// A coordinate of one end: `start` picks the end, `x` the axis.
fn get_end(item: &BoardItem, frame: &ResolvedFrame, start: bool, x: bool) -> PropValue {
    read(item, |t| {
        let p = if start { t.start } else { t.end };
        if x {
            coord_x(frame, p)
        } else {
            coord_y(frame, p)
        }
    })
}

fn set_end(
    desc: &PropertyDesc,
    item: &mut BoardItem,
    v: &PropValue,
    frame: &ResolvedFrame,
    start: bool,
    x: bool,
) -> Result<(), PropError> {
    let t = track_mut(item)?;
    let p: &mut Vector2I = if start { &mut t.start } else { &mut t.end };
    *p = if x {
        with_x(desc, frame, *p, v)?
    } else {
        with_y(desc, frame, *p, v)?
    };
    Ok(())
}

fn get_start_x(_: &Board, _: &ItemId, item: &BoardItem, frame: &ResolvedFrame) -> PropValue {
    get_end(item, frame, true, true)
}

fn get_start_y(_: &Board, _: &ItemId, item: &BoardItem, frame: &ResolvedFrame) -> PropValue {
    get_end(item, frame, true, false)
}

fn get_end_x(_: &Board, _: &ItemId, item: &BoardItem, frame: &ResolvedFrame) -> PropValue {
    get_end(item, frame, false, true)
}

fn get_end_y(_: &Board, _: &ItemId, item: &BoardItem, frame: &ResolvedFrame) -> PropValue {
    get_end(item, frame, false, false)
}

fn set_start_x(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    frame: &ResolvedFrame,
) -> Result<(), PropError> {
    set_end(&START_X, item, &v, frame, true, true)
}

fn set_start_y(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    frame: &ResolvedFrame,
) -> Result<(), PropError> {
    set_end(&START_Y, item, &v, frame, true, false)
}

fn set_end_x(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    frame: &ResolvedFrame,
) -> Result<(), PropError> {
    set_end(&END_X, item, &v, frame, false, true)
}

fn set_end_y(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    frame: &ResolvedFrame,
) -> Result<(), PropError> {
    set_end(&END_Y, item, &v, frame, false, false)
}

fn get_soldermask(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |t| PropValue::Bool(t.has_solder_mask))
}

fn set_soldermask(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let on = as_bool(&SOLDERMASK, &v)?;
    track_mut(item)?.has_solder_mask = on;
    Ok(())
}

fn get_margin(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |t| optional_length(t.solder_mask_margin))
}

/// `SetLocalSolderMaskMargin`: unset clears the override. A margin may be negative.
fn set_margin(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let margin = optional_length_iu(&SOLDERMASK_MARGIN, &v)?;
    track_mut(item)?.solder_mask_margin = margin;
    Ok(())
}

const EXTERNAL: &str = "the track is on F.Cu or B.Cu";

pub static WIDTH: PropertyDesc =
    PropertyDesc::new("Width", BASIC, CLASS, PropType::Length, get_width).with_set(set_width);
/// Replaces `BOARD_ITEM`'s `Position X`.
pub static START_X: PropertyDesc =
    PropertyDesc::new("Start X", BASIC, CLASS, PropType::Coord, get_start_x).with_set(set_start_x);
/// Replaces `BOARD_ITEM`'s `Position Y`.
pub static START_Y: PropertyDesc =
    PropertyDesc::new("Start Y", BASIC, CLASS, PropType::Coord, get_start_y).with_set(set_start_y);
pub static END_X: PropertyDesc =
    PropertyDesc::new("End X", BASIC, CLASS, PropType::Coord, get_end_x).with_set(set_end_x);
pub static END_Y: PropertyDesc =
    PropertyDesc::new("End Y", BASIC, CLASS, PropType::Coord, get_end_y).with_set(set_end_y);
pub static SOLDERMASK: PropertyDesc = PropertyDesc::new(
    "Soldermask",
    TECH_LAYERS,
    CLASS,
    PropType::Bool,
    get_soldermask,
)
.with_set(set_soldermask)
.with_available(is_external_layer_track, EXTERNAL);
pub static SOLDERMASK_MARGIN: PropertyDesc = PropertyDesc::new(
    "Soldermask Margin Override",
    TECH_LAYERS,
    CLASS,
    PropType::Length,
    get_margin,
)
.with_set(set_margin)
.with_available(is_external_layer_track, EXTERNAL);

/// The properties `TRACK_VIA_DESC` registers for `PCB_TRACK`, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[
    &WIDTH,
    &START_X,
    &START_Y,
    &END_X,
    &END_Y,
    &SOLDERMASK,
    &SOLDERMASK_MARGIN,
];

/// A track's properties.
pub static TABLE: &[&PropertyDesc] = &[
    &START_X,
    &START_Y,
    &board_connected_item::LAYER,
    &board_item::LOCKED,
    &board_connected_item::NET,
    &WIDTH,
    &END_X,
    &END_Y,
    &SOLDERMASK,
    &SOLDERMASK_MARGIN,
];
