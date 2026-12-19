// Ported from KiCad: pcbnew/pcb_textbox.cpp (PCB_TEXTBOX_DESC, SetBorderEnabled, IsBorderEnabled, SetBorderWidth, GetBorderWidth, SetLineStyle), pcbnew/pcb_textbox.h (SetMarginLeft and the other margins), common/eda_shape.cpp (GetLineStyle) @ 2608f6001b
// Deliberate differences: the border is the box's stroke, as in KiCad, so `Border Style` and `Border Width` are the shape's `Line Style` and `Line Width` under their own names (in a footprint, as library-frame values). A text box takes a net property from `BOARD_CONNECTED_ITEM` that KiCad shows and no net can be set on. `Knockout` is `PCB_TEXT`'s property registered again for the box.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PCB_TEXTBOX`'s properties, and the text box table.

use lf_board::{Board, BoardItem, ItemId};

use crate::classes::eda_shape::{self, LINE_STYLES, line_style, line_style_name};
use crate::classes::{board_connected_item, board_item, eda_text, pcb_shape, pcb_text};
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{PropValue, as_bool, length, size_iu};

const CLASS: &str = "PCB_TEXTBOX";
const BORDER_GROUP: &str = "Border Properties";
const MARGINS: &str = "Margins";

fn text_box(item: &BoardItem) -> Option<&lf_board::TextBox> {
    eda_shape::text_box(item)
}

fn text_box_mut(item: &mut BoardItem) -> Result<&mut lf_board::TextBox, PropError> {
    match item {
        BoardItem::TextBox(tb) => Ok(tb),
        _ => Err(PropError::Unsupported("not a text box".into())),
    }
}

fn get_border(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    text_box(item).map_or(PropValue::Unset, |tb| PropValue::Bool(tb.border))
}

fn set_border(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let on = as_bool(&BORDER, &v)?;
    text_box_mut(item)?.border = on;
    Ok(())
}

fn get_border_style(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    text_box(item).map_or(PropValue::Unset, |tb| {
        PropValue::Text(line_style_name(tb.shape.stroke.style).to_string())
    })
}

fn set_border_style(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let style = line_style(&BORDER_STYLE, &v)?;
    text_box_mut(item)?.shape.stroke.style = style;
    Ok(())
}

fn get_border_width(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    text_box(item).map_or(PropValue::Unset, |tb| length(tb.shape.stroke.width))
}

fn set_border_width(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let w = size_iu(&BORDER_WIDTH, &v)?;
    text_box_mut(item)?.shape.stroke.width = w;
    Ok(())
}

macro_rules! margin {
    ($get:ident, $set:ident, $desc:ident, $index:expr) => {
        fn $get(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
            text_box(item).map_or(PropValue::Unset, |tb| length(tb.margins[$index]))
        }
        fn $set(
            _: &Board,
            _: &ItemId,
            item: &mut BoardItem,
            v: PropValue,
            _: &ResolvedFrame,
        ) -> Result<(), PropError> {
            let m = size_iu(&$desc, &v)?;
            text_box_mut(item)?.margins[$index] = m;
            Ok(())
        }
    };
}

margin!(get_margin_left, set_margin_left, MARGIN_LEFT, 0);
margin!(get_margin_top, set_margin_top, MARGIN_TOP, 1);
margin!(get_margin_right, set_margin_right, MARGIN_RIGHT, 2);
margin!(get_margin_bottom, set_margin_bottom, MARGIN_BOTTOM, 3);

pub static KNOCKOUT: PropertyDesc = PropertyDesc {
    class: CLASS,
    ..pcb_text::KNOCKOUT
};
pub static BORDER: PropertyDesc =
    PropertyDesc::new("Border", BORDER_GROUP, CLASS, PropType::Bool, get_border)
        .with_set(set_border);
pub static BORDER_STYLE: PropertyDesc = PropertyDesc::new(
    "Border Style",
    BORDER_GROUP,
    CLASS,
    PropType::Choice,
    get_border_style,
)
.with_set(set_border_style)
.with_choices(LINE_STYLES);
pub static BORDER_WIDTH: PropertyDesc = PropertyDesc::new(
    "Border Width",
    BORDER_GROUP,
    CLASS,
    PropType::Length,
    get_border_width,
)
.with_set(set_border_width);
pub static MARGIN_LEFT: PropertyDesc = PropertyDesc::new(
    "Margin Left",
    MARGINS,
    CLASS,
    PropType::Length,
    get_margin_left,
)
.with_set(set_margin_left);
pub static MARGIN_TOP: PropertyDesc = PropertyDesc::new(
    "Margin Top",
    MARGINS,
    CLASS,
    PropType::Length,
    get_margin_top,
)
.with_set(set_margin_top);
pub static MARGIN_RIGHT: PropertyDesc = PropertyDesc::new(
    "Margin Right",
    MARGINS,
    CLASS,
    PropType::Length,
    get_margin_right,
)
.with_set(set_margin_right);
pub static MARGIN_BOTTOM: PropertyDesc = PropertyDesc::new(
    "Margin Bottom",
    MARGINS,
    CLASS,
    PropType::Length,
    get_margin_bottom,
)
.with_set(set_margin_bottom);

/// The properties `PCB_TEXTBOX_DESC` registers that are ported, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[
    &KNOCKOUT,
    &BORDER,
    &BORDER_STYLE,
    &BORDER_WIDTH,
    &MARGIN_LEFT,
    &MARGIN_TOP,
    &MARGIN_RIGHT,
    &MARGIN_BOTTOM,
];

/// A text box's properties: `BOARD_ITEM`'s and `BOARD_CONNECTED_ITEM`'s, the `EDA_SHAPE` ones
/// the box doesn't mask (a text box has no start, end or fill), `EDA_TEXT`'s, then its own.
/// KiCad's overrides on `PCB_SHAPE` don't reach a class that inherits from it, so `Net` shows
/// whatever the layer.
pub static TABLE: &[&PropertyDesc] = &[
    &board_item::POSITION_X,
    &board_item::POSITION_Y,
    &board_item::LOCKED,
    &board_connected_item::NET,
    &pcb_shape::LAYER,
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
    &BORDER,
    &BORDER_STYLE,
    &BORDER_WIDTH,
    &MARGIN_LEFT,
    &MARGIN_TOP,
    &MARGIN_RIGHT,
    &MARGIN_BOTTOM,
    &eda_shape::CENTER_X,
    &eda_shape::CENTER_Y,
    &eda_shape::RADIUS,
    &eda_shape::MAJOR_RADIUS,
    &eda_shape::MINOR_RADIUS,
    &eda_shape::ELLIPSE_ROTATION,
    &eda_shape::ARC_START_ANGLE,
    &eda_shape::ARC_END_ANGLE,
    &eda_shape::ANGLE,
    &eda_shape::FILL,
    &eda_shape::START_SHAPE,
    &eda_shape::START_LENGTH,
    &eda_shape::START_WIDTH,
    &eda_shape::START_STROKE_WIDTH,
    &eda_shape::END_SHAPE,
    &eda_shape::END_LENGTH,
    &eda_shape::END_WIDTH,
    &eda_shape::END_STROKE_WIDTH,
];
