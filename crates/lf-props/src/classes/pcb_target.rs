// Ported from KiCad: pcbnew/pcb_target.cpp (PCB_TARGET_DESC), pcbnew/pcb_target.h (SetSize, GetSize, SetWidth, GetWidth, SetShape, GetShape) @ 2608f6001b
// Deliberate differences: the board file keeps no lock for a target, so `Locked` reads false and a change is refused. `Shape` is the integer KiCad registers (0 plus, 1 cross), as KiCad has no choice list for it; any integer is kept, as `SetShape` keeps it.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PCB_TARGET`'s properties, and the target table.

use lf_board::{Board, BoardItem, ItemId, Target};

use crate::classes::board_item;
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{PropValue, as_number, length, size_iu};

const CLASS: &str = "PCB_TARGET";

fn read(item: &BoardItem, f: impl FnOnce(&Target) -> PropValue) -> PropValue {
    match item {
        BoardItem::Target(t) => f(t),
        _ => PropValue::Unset,
    }
}

fn write(item: &mut BoardItem, f: impl FnOnce(&mut Target)) -> Result<(), PropError> {
    match item {
        BoardItem::Target(t) => {
            f(t);
            Ok(())
        }
        _ => Err(board_item::unported(item)),
    }
}

fn get_size(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |t| length(t.size))
}

fn set_size(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let size = size_iu(&SIZE, &v)?;
    write(item, |t| t.size = size)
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
    write(item, |t| t.width = width)
}

fn get_shape(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |t| PropValue::Number(f64::from(t.shape)))
}

fn set_shape(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let n = as_number(&SHAPE, &v)?;
    if n.fract() != 0.0 || !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&n) {
        return Err(PropError::BadValue("Shape takes an integer".into()));
    }
    write(item, |t| t.shape = n as i32)
}

pub static SIZE: PropertyDesc =
    PropertyDesc::new("Size", board_item::BASIC, CLASS, PropType::Length, get_size)
        .with_set(set_size);
pub static WIDTH: PropertyDesc = PropertyDesc::new(
    "Width",
    board_item::BASIC,
    CLASS,
    PropType::Length,
    get_width,
)
.with_set(set_width);
pub static SHAPE: PropertyDesc =
    PropertyDesc::new("Shape", board_item::BASIC, CLASS, PropType::Int, get_shape)
        .with_set(set_shape);

/// The properties `PCB_TARGET_DESC` registers, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[&SIZE, &WIDTH, &SHAPE];

/// A target's properties, in KiCad's panel order.
pub static TABLE: &[&PropertyDesc] = &[
    &board_item::POSITION_X,
    &board_item::POSITION_Y,
    &board_item::LAYER,
    &board_item::LOCKED,
    &SIZE,
    &WIDTH,
    &SHAPE,
];
