// Ported from KiCad: pcbnew/pcb_group.cpp (PCB_GROUP_DESC), include/eda_group.h (SetName, GetName) @ 2608f6001b
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PCB_GROUP`'s properties: it masks `BOARD_ITEM`'s position and layer and adds
//! `EDA_GROUP`'s name.

use lf_board::{Board, BoardItem, ItemId};

use crate::classes::board_item;
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{PropValue, as_text};

const CLASS: &str = "EDA_GROUP";

fn get_name(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    match item {
        BoardItem::Group(g) => PropValue::Text(g.name.clone()),
        _ => PropValue::Unset,
    }
}

fn set_name(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let name = as_text(&NAME, &v)?.to_string();
    match item {
        BoardItem::Group(g) => g.name = name,
        _ => return Err(board_item::unported(item)),
    }
    Ok(())
}

pub static NAME: PropertyDesc =
    PropertyDesc::new("Name", "Group Properties", CLASS, PropType::Text, get_name)
        .with_set(set_name);

/// The properties `PCB_GROUP_DESC` registers, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[&NAME];

/// A group's properties, in KiCad's panel order.
pub static TABLE: &[&PropertyDesc] = &[&board_item::LOCKED, &NAME];
