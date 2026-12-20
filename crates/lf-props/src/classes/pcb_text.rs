// Ported from KiCad: pcbnew/pcb_text.cpp (PCB_TEXT_DESC), include/board_item.h (BOARD_ITEM::SetIsKnockout, IsKnockout), include/eda_text.h (EDA_TEXT::SetKeepUpright, IsKeepUpright) @ 2608f6001b
// Deliberate differences: `Knockout` changes no cached glyphs, as KiCad's setter doesn't. `Hyperlink` and `Color` are masked (see desc_pending.toml).
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PCB_TEXT`'s properties, and the text table.

use lf_board::{Board, BoardItem, ItemId};

use crate::classes::board_item;
use crate::classes::board_item::owner_transform;
use crate::classes::eda_text::{self, GROUP, clearing, text};
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{PropValue, as_bool};

const CLASS: &str = "PCB_TEXT";

/// `BOARD_ITEM::IsKnockout` of a text or a field.
pub(crate) fn knockout(item: &BoardItem) -> Option<bool> {
    match item {
        BoardItem::Text(t) => Some(t.knockout),
        BoardItem::Field(f) => Some(f.text.knockout),
        BoardItem::TextBox(tb) => Some(tb.knockout),
        _ => None,
    }
}

pub(crate) fn set_knockout(item: &mut BoardItem, on: bool) -> Result<(), PropError> {
    match item {
        BoardItem::Text(t) => t.knockout = on,
        BoardItem::Field(f) => f.text.knockout = on,
        BoardItem::TextBox(tb) => tb.knockout = on,
        _ => return Err(PropError::Unsupported("not a text".into())),
    }
    Ok(())
}

pub(crate) fn get_knockout(
    _: &Board,
    _: &ItemId,
    item: &BoardItem,
    _: &ResolvedFrame,
) -> PropValue {
    knockout(item).map_or(PropValue::Unset, PropValue::Bool)
}

fn set_knockout_prop(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    set_knockout(item, as_bool(&KNOCKOUT, &v)?)
}

fn get_keep_upright(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    text(item).map_or(PropValue::Unset, |t| {
        PropValue::Bool(t.attributes.keep_upright)
    })
}

/// `EDA_TEXT::SetKeepUpright`: no glyph cache needs clearing for a stroke-font text, and an
/// outline-font one can't be laid out again yet.
fn set_keep_upright(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let on = as_bool(&KEEP_UPRIGHT, &v)?;
    clearing(item)?.attributes.keep_upright = on;
    Ok(())
}

/// `isFootprintText`: the text has a parent footprint.
fn is_footprint_text(board: &Board, id: &ItemId, item: &BoardItem) -> bool {
    matches!(
        item,
        BoardItem::Text(_) | BoardItem::Field(_) | BoardItem::Dimension(_)
    ) && owner_transform(board, id).is_some()
}

pub static KNOCKOUT: PropertyDesc =
    PropertyDesc::new("Knockout", GROUP, CLASS, PropType::Bool, get_knockout)
        .with_set(set_knockout_prop);
pub static KEEP_UPRIGHT: PropertyDesc = PropertyDesc::new(
    "Keep Upright",
    GROUP,
    CLASS,
    PropType::Bool,
    get_keep_upright,
)
.with_set(set_keep_upright)
.with_available(is_footprint_text, "the text is in a footprint");

/// The properties `PCB_TEXT_DESC` registers that are ported, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[&KNOCKOUT, &KEEP_UPRIGHT];

/// A text's properties, which a field's too: `BOARD_ITEM`'s, `EDA_TEXT`'s, then its own.
pub static TABLE: &[&PropertyDesc] = &[
    &board_item::POSITION_X,
    &board_item::POSITION_Y,
    &board_item::LAYER,
    &board_item::LOCKED,
    &eda_text::ORIENTATION,
    &eda_text::TEXT,
    &eda_text::FONT,
    &eda_text::AUTO_THICKNESS,
    &eda_text::THICKNESS,
    &eda_text::ITALIC,
    &eda_text::BOLD,
    &eda_text::MIRRORED,
    &eda_text::VISIBLE,
    &eda_text::WIDTH,
    &eda_text::HEIGHT,
    &eda_text::HORIZONTAL_JUSTIFICATION,
    &eda_text::VERTICAL_JUSTIFICATION,
    &KNOCKOUT,
    &KEEP_UPRIGHT,
];
