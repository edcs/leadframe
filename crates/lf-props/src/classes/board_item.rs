// Ported from KiCad: pcbnew/board_item.cpp (BOARD_ITEM_DESC), include/board_item.h (BOARD_ITEM::SetX, SetY, SetLayer, SetLocked) @ 2608f6001b
// Deliberate differences: `Parent` is left out, as KiCad hides it from the panel (see desc_pending.toml). `Locked` reads and sets the item's own flag: KiCad's `IsLocked` also answers true inside a locked group, which the commands check on their own. A board here is never a footprint holder, so `Locked` always shows. The accessors cover the kinds whose tables are ported; another kind reads as unset and refuses a change until its table comes.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `BOARD_ITEM`'s properties: position, layer and lock.

use lf_board::{Board, BoardItem, ItemId, PcbLayerId};
use lf_geom::Vector2I;

use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{PropValue, as_bool, as_text, coord_x, coord_y, with_x, with_y};

pub(crate) const CLASS: &str = "BOARD_ITEM";
pub(crate) const BASIC: &str = "Basic Properties";

/// `BOARD_ITEM::GetPosition`.
fn position(item: &BoardItem) -> Option<Vector2I> {
    match item {
        BoardItem::Via(v) => Some(v.position),
        _ => None,
    }
}

/// `BOARD_ITEM::SetPosition`: `PCB_VIA::SetPosition` moves both ends, which are one point.
fn set_position(item: &mut BoardItem, p: Vector2I) -> Result<(), PropError> {
    match item {
        BoardItem::Via(v) => v.position = p,
        _ => return Err(unported(item)),
    }
    Ok(())
}

/// `BOARD_ITEM::GetLayer`: a via's is its start layer.
pub(crate) fn layer(item: &BoardItem) -> Option<PcbLayerId> {
    match item {
        BoardItem::Track(t) => Some(t.layer),
        BoardItem::Arc(a) => Some(a.track.layer),
        BoardItem::Via(v) => Some(v.layer()),
        _ => None,
    }
}

/// `BOARD_ITEM::SetLayer`.
pub(crate) fn set_layer(item: &mut BoardItem, layer: PcbLayerId) -> Result<(), PropError> {
    match item {
        BoardItem::Track(t) => t.layer = layer,
        BoardItem::Arc(a) => a.track.layer = layer,
        _ => return Err(unported(item)),
    }
    Ok(())
}

fn locked(item: &BoardItem) -> Option<bool> {
    match item {
        BoardItem::Track(t) => Some(t.locked),
        BoardItem::Arc(a) => Some(a.track.locked),
        BoardItem::Via(v) => Some(v.locked),
        _ => None,
    }
}

fn set_locked(item: &mut BoardItem, locked: bool) -> Result<(), PropError> {
    match item {
        BoardItem::Track(t) => t.locked = locked,
        BoardItem::Arc(a) => a.track.locked = locked,
        BoardItem::Via(v) => v.locked = locked,
        _ => return Err(unported(item)),
    }
    Ok(())
}

fn unported(item: &BoardItem) -> PropError {
    PropError::Unsupported(format!(
        "{} properties aren't ported yet",
        crate::registry::kind_name(item)
    ))
}

/// A layer by its canonical name, enabled on the board, and copper when `copper` is set, as
/// the panel's choices allow (`PCB_PROPERTIES_PANEL::updateLists`).
pub(crate) fn parse_layer(
    desc: &PropertyDesc,
    board: &Board,
    value: &PropValue,
    copper: bool,
) -> Result<PcbLayerId, PropError> {
    let name = as_text(desc, value)?;
    let layer = PcbLayerId::from_name(name)
        .ok_or_else(|| PropError::BadValue(format!("{}: no layer is named {name}", desc.name)))?;
    if !board.layers.is_enabled(layer) {
        return Err(PropError::BadValue(format!(
            "{}: {name} isn't enabled on the board",
            desc.name
        )));
    }
    if copper && !layer.is_copper() {
        return Err(PropError::BadValue(format!(
            "{}: {name} isn't a copper layer",
            desc.name
        )));
    }
    Ok(layer)
}

pub(crate) fn layer_value(layer: Option<PcbLayerId>) -> PropValue {
    layer.map_or(PropValue::Unset, |l| PropValue::Text(l.name()))
}

fn get_x(_: &Board, _: &ItemId, item: &BoardItem, frame: &ResolvedFrame) -> PropValue {
    position(item).map_or(PropValue::Unset, |p| coord_x(frame, p))
}

fn set_x(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    frame: &ResolvedFrame,
) -> Result<(), PropError> {
    let p = position(item).ok_or_else(|| unported(item))?;
    let p = with_x(&POSITION_X, frame, p, &v)?;
    set_position(item, p)
}

fn get_y(_: &Board, _: &ItemId, item: &BoardItem, frame: &ResolvedFrame) -> PropValue {
    position(item).map_or(PropValue::Unset, |p| coord_y(frame, p))
}

fn set_y(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    frame: &ResolvedFrame,
) -> Result<(), PropError> {
    let p = position(item).ok_or_else(|| unported(item))?;
    let p = with_y(&POSITION_Y, frame, p, &v)?;
    set_position(item, p)
}

fn get_layer(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    layer_value(layer(item))
}

fn set_layer_prop(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let layer = parse_layer(&LAYER, board, &v, false)?;
    set_layer(item, layer)
}

fn get_locked(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    locked(item).map_or(PropValue::Unset, PropValue::Bool)
}

fn set_locked_prop(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let locked = as_bool(&LOCKED, &v)?;
    set_locked(item, locked)
}

pub static POSITION_X: PropertyDesc =
    PropertyDesc::new("Position X", BASIC, CLASS, PropType::Coord, get_x).with_set(set_x);
pub static POSITION_Y: PropertyDesc =
    PropertyDesc::new("Position Y", BASIC, CLASS, PropType::Coord, get_y).with_set(set_y);
pub static LAYER: PropertyDesc =
    PropertyDesc::new("Layer", BASIC, CLASS, PropType::Layer, get_layer).with_set(set_layer_prop);
pub static LOCKED: PropertyDesc =
    PropertyDesc::new("Locked", BASIC, CLASS, PropType::Bool, get_locked).with_set(set_locked_prop);

/// The properties `BOARD_ITEM_DESC` registers that are ported, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[&POSITION_X, &POSITION_Y, &LAYER, &LOCKED];
