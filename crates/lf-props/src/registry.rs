// Ported from KiCad: common/properties/property_mgr.cpp (PROPERTY_MANAGER::GetProperties, CLASS_DESC::collectPropsRecur: a base class's properties come first, and a replaced property keeps its base's place) @ 2608f6001b
// Deliberate differences: the tables are static lists per kind of item, written out in order, not collected from registered classes at run time. Kinds without a table yet answer an empty list.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Which properties each kind of item has, and an item's properties with their values.

use lf_board::{Board, BoardItem, ItemId};

use crate::classes::{
    board_connected_item, board_item, eda_shape, eda_text, pad, pcb_arc, pcb_field, pcb_shape,
    pcb_table, pcb_text, pcb_textbox, pcb_track, pcb_via,
};
use crate::desc::PropertyDesc;
use crate::frame::ResolvedFrame;
use crate::value::Property;

/// The kind of an item, as results name it (`footprint`, `pad`, `track`, ...).
pub fn kind_name(item: &BoardItem) -> &'static str {
    match item {
        BoardItem::Footprint(_) => "footprint",
        BoardItem::Pad(_) => "pad",
        BoardItem::Track(_) => "track",
        BoardItem::Arc(_) => "arc",
        BoardItem::Via(_) => "via",
        BoardItem::Shape(_) => "shape",
        BoardItem::Text(_) => "text",
        BoardItem::Field(_) => "field",
        BoardItem::TextBox(_) => "text_box",
        BoardItem::Zone(_) => "zone",
        BoardItem::Point(_) => "point",
        BoardItem::Target(_) => "target",
        BoardItem::Group(_) => "group",
        BoardItem::Generator(_) => "generator",
        BoardItem::Constraint(_) => "constraint",
        BoardItem::DrillChart(_) => "drill_chart",
        BoardItem::DrillMap(_) => "drill_map",
        BoardItem::Barcode(_) => "barcode",
        BoardItem::ReferenceImage(_) => "reference_image",
        BoardItem::Table(_) => "table",
        BoardItem::Dimension(_) => "dimension",
    }
}

/// A kind's properties in KiCad's order: base classes first, a replaced property keeping its
/// base's place. Empty for a kind whose table isn't ported yet, or a name that isn't a kind.
pub fn properties_of(kind: &str) -> &'static [&'static PropertyDesc] {
    match kind {
        "track" => pcb_track::TABLE,
        "arc" => pcb_arc::TABLE,
        "via" => pcb_via::TABLE,
        "pad" => pad::TABLE,
        "shape" => pcb_shape::TABLE,
        "text" => pcb_text::TABLE,
        "field" => pcb_field::TABLE,
        "text_box" => pcb_textbox::TABLE,
        "table" => pcb_table::TABLE,
        _ => &[],
    }
}

/// Every ported property of every class, each once.
pub fn ported() -> impl Iterator<Item = &'static PropertyDesc> {
    [
        board_item::PROPERTIES,
        board_connected_item::PROPERTIES,
        pcb_track::PROPERTIES,
        pcb_via::PROPERTIES,
        pad::PROPERTIES,
        eda_shape::PROPERTIES,
        pcb_shape::PROPERTIES,
        eda_text::PROPERTIES,
        pcb_text::PROPERTIES,
        pcb_field::PROPERTIES,
        pcb_textbox::PROPERTIES,
        pcb_table::PROPERTIES,
    ]
    .into_iter()
    .flatten()
    .copied()
}

/// The properties shown for this item now, with values, as `get_item` lists them: those
/// its kind's table shows for it, less overrides that aren't set. Empty when the board has
/// no item with that id, or its kind has no table yet.
pub fn item_properties(board: &Board, id: &ItemId, frame: &ResolvedFrame) -> Vec<Property> {
    let Some(item) = board.item(id) else {
        return Vec::new();
    };
    properties_of(kind_name(item))
        .iter()
        .filter(|d| (d.available)(board, id, item))
        .filter_map(|d| {
            let value = (d.get)(board, id, item, frame).display()?;
            Some(Property {
                name: d.name.to_string(),
                value,
                unit: d.ty.unit().map(str::to_string),
            })
        })
        .collect()
}
