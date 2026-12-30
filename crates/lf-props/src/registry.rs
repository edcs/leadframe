// Ported from KiCad: common/properties/property_mgr.cpp (PROPERTY_MANAGER::GetProperties, CLASS_DESC::collectPropsRecur), pcbnew/widgets/pcb_properties_panel.cpp (the panel's grouping) @ 97647cd
// Deliberate differences: the tables are static lists, written out in KiCad's panel order, not collected from registered classes at run time. The panel order: the groups come first in the order the item's own class uses them, with the basic group always first, then each base class's groups, depth first in `InheritsAfter` order; within a group, properties come in `collectPropsRecur`'s display order, where a base class's properties come before a derived class's and a replacement takes the replacing class's place, not its base's. `tests/desc_check.rs` works the order out from KiCad's sources and checks every table against it. A generator and a dimension have a table per class (an orthogonal dimension and a centre mark register no group of their own, so their text group comes first), which `table_of` picks.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Which properties each kind of item has, and an item's properties with their values.

use lf_board::{Board, BoardItem, ItemId};

use crate::classes::footprint::{user_field_text, user_fields};
use crate::classes::{
    board_connected_item, board_item, eda_shape, eda_text, footprint, pad, pcb_arc, pcb_barcode,
    pcb_constraint, pcb_dimension, pcb_drill_chart, pcb_drill_map, pcb_field, pcb_generator,
    pcb_group, pcb_point, pcb_reference_image, pcb_shape, pcb_table, pcb_target, pcb_text,
    pcb_textbox, pcb_track, pcb_via, zone,
};
use crate::desc::{Linked, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{PropValue, Property};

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

/// A kind's properties in KiCad's panel order. A generator's are a microvia stack's and a
/// dimension's an aligned dimension's; [`table_of`] gives an item's own. Empty for a name
/// that isn't a kind.
pub fn properties_of(kind: &str) -> &'static [&'static PropertyDesc] {
    match kind {
        "footprint" => footprint::TABLE,
        "zone" => zone::TABLE,
        "point" => pcb_point::TABLE,
        "target" => pcb_target::TABLE,
        "group" => pcb_group::TABLE,
        "generator" => pcb_generator::STACK_TABLE,
        "constraint" => pcb_constraint::TABLE,
        "drill_chart" => pcb_drill_chart::TABLE,
        "drill_map" => pcb_drill_map::TABLE,
        "barcode" => pcb_barcode::TABLE,
        "reference_image" => pcb_reference_image::TABLE,
        "dimension" => pcb_dimension::TABLE,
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

/// An item's properties in KiCad's panel order: its kind's, or for a generator or a dimension
/// its class's.
pub fn table_of(item: &BoardItem) -> &'static [&'static PropertyDesc] {
    match item {
        BoardItem::Generator(g) => pcb_generator::table(g.kind),
        BoardItem::Dimension(d) => pcb_dimension::table(d.kind),
        item => properties_of(kind_name(item)),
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
        footprint::PROPERTIES,
        zone::PROPERTIES,
        pcb_point::PROPERTIES,
        pcb_target::PROPERTIES,
        pcb_group::PROPERTIES,
        pcb_generator::PROPERTIES,
        pcb_constraint::PROPERTIES,
        pcb_drill_chart::PROPERTIES,
        pcb_drill_map::PROPERTIES,
        pcb_barcode::PROPERTIES,
        pcb_reference_image::PROPERTIES,
        pcb_dimension::PROPERTIES,
    ]
    .into_iter()
    .flatten()
    .copied()
}

/// The properties shown for this item now, with values, as `get_item` lists them: those
/// its table shows for it, less overrides that aren't set, and after a footprint's `Fields`
/// group its user fields. Empty when the board has no item with that id.
pub fn item_properties(board: &Board, id: &ItemId, frame: &ResolvedFrame) -> Vec<Property> {
    let Some(item) = board.item(id) else {
        return Vec::new();
    };
    let table = table_of(item);
    let value = |d: &&PropertyDesc| {
        if !(d.available)(board, id, item) {
            return None;
        }
        let value = (d.get)(board, id, item, frame).display_as(d.ty)?;
        Some(Property {
            name: d.name.to_string(),
            value,
            unit: d.ty.unit().map(str::to_string),
        })
    };
    let (head, rest) = table.split_at(dynamic_at(table));
    let users = user_fields(board, item)
        .into_iter()
        .filter_map(|(name, field)| {
            let text = PropValue::Text(user_field_text(board, &field, &Linked::new()));
            Some(Property {
                name,
                value: text.display_as(PropType::Text)?,
                unit: None,
            })
        });
    head.iter()
        .filter_map(value)
        .chain(users)
        .chain(rest.iter().filter_map(value))
        .collect()
}

/// Where in `table` a footprint's dynamic properties go: after the last property of its
/// `Fields` group. The end for a table without the group, whose items have none.
pub fn dynamic_at(table: &[&PropertyDesc]) -> usize {
    table
        .iter()
        .rposition(|d| d.group == "Fields")
        .map_or(table.len(), |at| at + 1)
}
