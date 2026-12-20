// Ported from KiCad: pcbnew/pcb_table.cpp (PCB_TABLE_DESC, GetPosition, SetPosition), pcbnew/pcb_table.h (SetStrokeExternal, StrokeExternal, SetStrokeHeaderSeparator, StrokeHeaderSeparator, SetBorderWidth, GetBorderWidth, SetBorderStyle, GetBorderStyle, SetStrokeRows, StrokeRows, SetStrokeColumns, StrokeColumns, SetSeparatorsWidth, GetSeparatorsWidth, SetSeparatorsStyle, GetSeparatorsStyle) @ 2608f6001b
// Deliberate differences: `Border Color` and `Separators Color` wait for a colour format (see desc_pending.toml). A table's `Start X` and `Start Y` read and move the table as `Position X` and `Position Y` do. A table has no net, so none shows. Table cells aren't items of their own here, so `PCB_TABLECELL`'s properties wait too.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PCB_TABLE`'s properties, and the table table.

use lf_board::{Board, BoardItem, ItemId, Table};

use crate::classes::board_item;
use crate::classes::eda_shape::{LINE_STYLES, line_style, line_style_name};
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{PropValue, as_bool, length, size_iu};

const CLASS: &str = "PCB_TABLE";
const GROUP: &str = "Table Properties";

fn table(item: &BoardItem) -> Option<&Table> {
    match item {
        BoardItem::Table(t) => Some(t),
        BoardItem::DrillChart(c) => Some(&c.table),
        _ => None,
    }
}

fn table_mut(item: &mut BoardItem) -> Result<&mut Table, PropError> {
    match item {
        BoardItem::Table(t) => Ok(t),
        BoardItem::DrillChart(c) => Ok(&mut c.table),
        _ => Err(PropError::Unsupported("not a table".into())),
    }
}

macro_rules! flag {
    ($get:ident, $set:ident, $desc:ident, $field:ident) => {
        fn $get(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
            table(item).map_or(PropValue::Unset, |t| PropValue::Bool(t.$field))
        }
        fn $set(
            _: &Board,
            _: &ItemId,
            item: &mut BoardItem,
            v: PropValue,
            _: &ResolvedFrame,
        ) -> Result<(), PropError> {
            let on = as_bool(&$desc, &v)?;
            table_mut(item)?.$field = on;
            Ok(())
        }
    };
}

macro_rules! stroke {
    ($get_width:ident, $set_width:ident, $width:ident, $get_style:ident, $set_style:ident, $style:ident, $field:ident) => {
        fn $get_width(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
            table(item).map_or(PropValue::Unset, |t| length(t.$field.width))
        }
        fn $set_width(
            _: &Board,
            _: &ItemId,
            item: &mut BoardItem,
            v: PropValue,
            _: &ResolvedFrame,
        ) -> Result<(), PropError> {
            let w = size_iu(&$width, &v)?;
            table_mut(item)?.$field.width = w;
            Ok(())
        }
        fn $get_style(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
            table(item).map_or(PropValue::Unset, |t| {
                PropValue::Text(line_style_name(t.$field.style).to_string())
            })
        }
        fn $set_style(
            _: &Board,
            _: &ItemId,
            item: &mut BoardItem,
            v: PropValue,
            _: &ResolvedFrame,
        ) -> Result<(), PropError> {
            let style = line_style(&$style, &v)?;
            table_mut(item)?.$field.style = style;
            Ok(())
        }
    };
}

flag!(get_external, set_external, EXTERNAL_BORDER, stroke_external);
flag!(
    get_header,
    set_header,
    HEADER_BORDER,
    stroke_header_separator
);
flag!(get_rows, set_rows, ROW_SEPARATORS, stroke_rows);
flag!(get_columns, set_columns, CELL_SEPARATORS, stroke_columns);
stroke!(
    get_border_width,
    set_border_width,
    BORDER_WIDTH,
    get_border_style,
    set_border_style,
    BORDER_STYLE,
    border_stroke
);
stroke!(
    get_separators_width,
    set_separators_width,
    SEPARATORS_WIDTH,
    get_separators_style,
    set_separators_style,
    SEPARATORS_STYLE,
    separators_stroke
);

/// `PCB_TABLE`'s own `Start X`: the table's position.
pub static START_X: PropertyDesc = PropertyDesc {
    name: "Start X",
    class: CLASS,
    ..board_item::POSITION_X
};
pub static START_Y: PropertyDesc = PropertyDesc {
    name: "Start Y",
    class: CLASS,
    ..board_item::POSITION_Y
};
pub static EXTERNAL_BORDER: PropertyDesc = PropertyDesc::new(
    "External Border",
    GROUP,
    CLASS,
    PropType::Bool,
    get_external,
)
.with_set(set_external);
pub static HEADER_BORDER: PropertyDesc =
    PropertyDesc::new("Header Border", GROUP, CLASS, PropType::Bool, get_header)
        .with_set(set_header);
pub static BORDER_WIDTH: PropertyDesc = PropertyDesc::new(
    "Border Width",
    GROUP,
    CLASS,
    PropType::Length,
    get_border_width,
)
.with_set(set_border_width);
pub static BORDER_STYLE: PropertyDesc = PropertyDesc::new(
    "Border Style",
    GROUP,
    CLASS,
    PropType::Choice,
    get_border_style,
)
.with_set(set_border_style)
.with_choices(LINE_STYLES);
pub static ROW_SEPARATORS: PropertyDesc =
    PropertyDesc::new("Row Separators", GROUP, CLASS, PropType::Bool, get_rows).with_set(set_rows);
pub static CELL_SEPARATORS: PropertyDesc =
    PropertyDesc::new("Cell Separators", GROUP, CLASS, PropType::Bool, get_columns)
        .with_set(set_columns);
pub static SEPARATORS_WIDTH: PropertyDesc = PropertyDesc::new(
    "Separators Width",
    GROUP,
    CLASS,
    PropType::Length,
    get_separators_width,
)
.with_set(set_separators_width);
pub static SEPARATORS_STYLE: PropertyDesc = PropertyDesc::new(
    "Separators Style",
    GROUP,
    CLASS,
    PropType::Choice,
    get_separators_style,
)
.with_set(set_separators_style)
.with_choices(LINE_STYLES);

/// The properties `PCB_TABLE_DESC` registers that are ported, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[
    &START_X,
    &START_Y,
    &EXTERNAL_BORDER,
    &HEADER_BORDER,
    &BORDER_WIDTH,
    &BORDER_STYLE,
    &ROW_SEPARATORS,
    &CELL_SEPARATORS,
    &SEPARATORS_WIDTH,
    &SEPARATORS_STYLE,
];

/// A table's properties, in KiCad's panel order.
pub static TABLE: &[&PropertyDesc] = &[
    &board_item::POSITION_X,
    &board_item::POSITION_Y,
    &board_item::LAYER,
    &board_item::LOCKED,
    &START_X,
    &START_Y,
    &EXTERNAL_BORDER,
    &HEADER_BORDER,
    &BORDER_WIDTH,
    &BORDER_STYLE,
    &ROW_SEPARATORS,
    &CELL_SEPARATORS,
    &SEPARATORS_WIDTH,
    &SEPARATORS_STYLE,
];
