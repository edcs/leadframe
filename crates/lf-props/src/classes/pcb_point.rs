// Ported from KiCad: pcbnew/pcb_point.cpp (PCB_POINT_DESC), pcbnew/pcb_point.h (SetSize, GetSize) @ 2608f6001b
// Deliberate differences: the board file keeps no lock for a point, so `Locked` reads false and a change is refused.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PCB_POINT`'s properties, and the point table.

use lf_board::{Board, BoardItem, ItemId};

use crate::classes::board_item;
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{PropValue, length, size_iu};

const CLASS: &str = "PCB_POINT";

fn get_size(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    match item {
        BoardItem::Point(p) => length(p.size),
        _ => PropValue::Unset,
    }
}

fn set_size(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let size = size_iu(&SIZE, &v)?;
    match item {
        BoardItem::Point(p) => p.size = size,
        _ => return Err(board_item::unported(item)),
    }
    Ok(())
}

pub static SIZE: PropertyDesc =
    PropertyDesc::new("Size", board_item::BASIC, CLASS, PropType::Length, get_size)
        .with_set(set_size);

/// The properties `PCB_POINT_DESC` registers, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[&SIZE];

/// A point's properties, in KiCad's panel order.
pub static TABLE: &[&PropertyDesc] = &[
    &board_item::POSITION_X,
    &board_item::POSITION_Y,
    &board_item::LAYER,
    &board_item::LOCKED,
    &SIZE,
];
