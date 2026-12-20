// Ported from KiCad: pcbnew/constraints/pcb_constraint.cpp (PCB_CONSTRAINT_DESC), pcbnew/constraints/pcb_constraint.h (SetDriving, IsDriving) @ 2608f6001b
// Deliberate differences: none. KiCad masks every `BOARD_ITEM` property, so `Driving` is all a constraint shows; its type and value are no longer listed, as KiCad doesn't list them.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PCB_CONSTRAINT`'s properties.

use lf_board::{Board, BoardItem, ItemId};

use crate::classes::board_item;
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{PropValue, as_bool};

const CLASS: &str = "PCB_CONSTRAINT";

fn get_driving(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    match item {
        BoardItem::Constraint(c) => PropValue::Bool(c.driving),
        _ => PropValue::Unset,
    }
}

fn set_driving(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let driving = as_bool(&DRIVING, &v)?;
    match item {
        BoardItem::Constraint(c) => c.driving = driving,
        _ => return Err(board_item::unported(item)),
    }
    Ok(())
}

pub static DRIVING: PropertyDesc = PropertyDesc::new(
    "Driving",
    "Constraint Properties",
    CLASS,
    PropType::Bool,
    get_driving,
)
.with_set(set_driving);

/// The properties `PCB_CONSTRAINT_DESC` registers, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[&DRIVING];

/// A constraint's properties, in KiCad's panel order.
pub static TABLE: &[&PropertyDesc] = &[&DRIVING];
