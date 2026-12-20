// Ported from KiCad: pcbnew/pcb_drill_map.cpp (PCB_DRILL_MAP_DESC), pcbnew/pcb_drill_map.h (SetOffsetX, GetOffsetX, SetOffsetY, GetOffsetY, SetSymbolSize, GetSymbolSize, SetSpanChoice, GetSpanChoice, SetOutlineSlots, GetOutlineSlots, SetGuideCross, GetGuideCross) @ 2608f6001b
// Deliberate differences: `Hole Span`'s choices are the board's drill spans, which the panel fills in from the stackup; here it reads as the index of the map's span among the board's (-1 for every span), and a change is refused until board-wide tools come (milestone 2). `Offset X` and `Offset Y` are relative coordinates (`REL_X_COORD`, `REL_Y_COORD`): a frame that turns the Y axis up turns the Y offset's sign, and no origin is subtracted.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PCB_DRILL_MAP`'s properties, and the drill map table.

use lf_board::{Board, BoardItem, DrillMap, ItemId};
use lf_geom::Vector2I;

use crate::classes::board_item;
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::{PointMm, ResolvedFrame};
use crate::value::{PropValue, as_bool, as_number, length, size_iu};

const CLASS: &str = "PCB_DRILL_MAP";
const GROUP: &str = "Drill Map Properties";
/// Who brings a change of `Hole Span`.
pub const HOLE_SPAN_OWNER: &str = "milestone 2: board-wide tools";

fn read(item: &BoardItem, f: impl FnOnce(&DrillMap) -> PropValue) -> PropValue {
    match item {
        BoardItem::DrillMap(m) => f(m),
        _ => PropValue::Unset,
    }
}

fn map_mut(item: &mut BoardItem) -> Result<&mut DrillMap, PropError> {
    match item {
        BoardItem::DrillMap(m) => Ok(m),
        _ => Err(board_item::unported(item)),
    }
}

/// A relative board vector in the frame: the frame's axes, with no origin.
fn rel_to_frame(frame: &ResolvedFrame, d: Vector2I) -> PointMm {
    let p = frame.to_frame(d);
    let o = frame.to_frame(Vector2I::default());
    PointMm {
        x: p.x - o.x,
        y: p.y - o.y,
    }
}

/// The board vector for a relative frame vector: the inverse of [`rel_to_frame`].
fn rel_from_frame(
    desc: &PropertyDesc,
    frame: &ResolvedFrame,
    d: PointMm,
) -> Result<Vector2I, PropError> {
    let o = frame.to_frame(Vector2I::default());
    frame
        .from_frame(PointMm {
            x: o.x + d.x,
            y: o.y + d.y,
        })
        .map_err(|e| PropError::BadValue(format!("{}: {e}", desc.name)))
}

fn get_offset_x(_: &Board, _: &ItemId, item: &BoardItem, frame: &ResolvedFrame) -> PropValue {
    read(item, |m| PropValue::Number(rel_to_frame(frame, m.offset).x))
}

fn set_offset_x(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    frame: &ResolvedFrame,
) -> Result<(), PropError> {
    let map = map_mut(item)?;
    let mut d = rel_to_frame(frame, map.offset);
    d.x = as_number(&OFFSET_X, &v)?;
    map.offset.x = rel_from_frame(&OFFSET_X, frame, d)?.x;
    Ok(())
}

fn get_offset_y(_: &Board, _: &ItemId, item: &BoardItem, frame: &ResolvedFrame) -> PropValue {
    read(item, |m| PropValue::Number(rel_to_frame(frame, m.offset).y))
}

fn set_offset_y(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    frame: &ResolvedFrame,
) -> Result<(), PropError> {
    let map = map_mut(item)?;
    let mut d = rel_to_frame(frame, map.offset);
    d.y = as_number(&OFFSET_Y, &v)?;
    map.offset.y = rel_from_frame(&OFFSET_Y, frame, d)?.y;
    Ok(())
}

fn get_symbol_size(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |m| length(m.symbol_size))
}

fn set_symbol_size(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let size = size_iu(&SYMBOL_SIZE, &v)?;
    map_mut(item)?.set_symbol_size(size);
    Ok(())
}

/// `GetSpanChoice`.
fn get_hole_span(board: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |m| {
        PropValue::Number(f64::from(m.span_choice(Some(board))))
    })
}

fn set_hole_span(
    _: &Board,
    _: &ItemId,
    _: &mut BoardItem,
    _: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    Err(PropError::Unsupported(format!(
        "choosing a drill map's hole span waits for {HOLE_SPAN_OWNER}"
    )))
}

fn get_outline_slots(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |m| PropValue::Bool(m.outline_slots))
}

fn set_outline_slots(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let on = as_bool(&OUTLINE_SLOTS, &v)?;
    map_mut(item)?.outline_slots = on;
    Ok(())
}

fn get_guide_cross(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |m| PropValue::Bool(m.guide_cross))
}

fn set_guide_cross(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let on = as_bool(&GUIDE_CROSS, &v)?;
    map_mut(item)?.guide_cross = on;
    Ok(())
}

pub static OFFSET_X: PropertyDesc =
    PropertyDesc::new("Offset X", GROUP, CLASS, PropType::Coord, get_offset_x)
        .with_set(set_offset_x);
pub static OFFSET_Y: PropertyDesc =
    PropertyDesc::new("Offset Y", GROUP, CLASS, PropType::Coord, get_offset_y)
        .with_set(set_offset_y);
pub static SYMBOL_SIZE: PropertyDesc = PropertyDesc::new(
    "Symbol Size",
    GROUP,
    CLASS,
    PropType::Length,
    get_symbol_size,
)
.with_set(set_symbol_size);
pub static HOLE_SPAN: PropertyDesc =
    PropertyDesc::new("Hole Span", GROUP, CLASS, PropType::Int, get_hole_span)
        .with_set(set_hole_span);
pub static OUTLINE_SLOTS: PropertyDesc = PropertyDesc::new(
    "Outline Slots",
    GROUP,
    CLASS,
    PropType::Bool,
    get_outline_slots,
)
.with_set(set_outline_slots);
pub static GUIDE_CROSS: PropertyDesc =
    PropertyDesc::new("Guide Cross", GROUP, CLASS, PropType::Bool, get_guide_cross)
        .with_set(set_guide_cross);

/// The properties `PCB_DRILL_MAP_DESC` registers, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[
    &OFFSET_X,
    &OFFSET_Y,
    &SYMBOL_SIZE,
    &HOLE_SPAN,
    &OUTLINE_SLOTS,
    &GUIDE_CROSS,
];

/// A drill map's properties, in KiCad's panel order.
pub static TABLE: &[&PropertyDesc] = &[
    &board_item::LAYER,
    &board_item::LOCKED,
    &OFFSET_X,
    &OFFSET_Y,
    &SYMBOL_SIZE,
    &HOLE_SPAN,
    &OUTLINE_SLOTS,
    &GUIDE_CROSS,
];
