// Ported from KiCad: pcbnew/pcb_shape.cpp (PCB_SHAPE_DESC, PCB_SHAPE::SetHasSolderMask, SetLocalSolderMaskMargin, IsOnCopperLayer), include/layer_ids.h (IsExternalCopperLayer) @ 2608f6001b
// Deliberate differences: the table lists, in `EDA_SHAPE`'s place, the properties as `PCB_SHAPE`'s overrides leave them: KiCad shows a property when its own availability function and the class's override both allow it, and each such pair is one rule here. `Number Box` and `Thermal Spoke Template` show only in the footprint editor's pad editing, which Leadframe has no board for (see desc_pending.toml).
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PCB_SHAPE`'s properties, and the shape table.

use lf_board::{Board, BoardItem, ItemId, PcbLayerId, ShapeKind};

use crate::classes::{board_connected_item, board_item, eda_shape};
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{PropValue, as_bool, optional_length, optional_length_iu};

const CLASS: &str = "PCB_SHAPE";
const TECH_LAYERS: &str = "Technical Layers";

/// The shape as the board has it (`eda_shape::board_kind`).
fn kind(board: &Board, id: &ItemId, item: &BoardItem) -> Option<ShapeKind> {
    eda_shape::board_kind(board, id, item)
}

/// `isPolygonOrEllipse`, `PCB_SHAPE`'s override of `Position X` and `Position Y`.
fn is_polygon_or_ellipse(board: &Board, id: &ItemId, item: &BoardItem) -> bool {
    matches!(
        kind(board, id, item),
        Some(ShapeKind::Poly | ShapeKind::Ellipse | ShapeKind::EllipseArc)
    )
}

/// `EDA_SHAPE`'s `isNotPolygonOrCircle` and `PCB_SHAPE`'s `isNotCircleOrEllipse`, both of which
/// `Start X`, `Start Y`, `End X` and `End Y` need.
fn has_ends(board: &Board, id: &ItemId, item: &BoardItem) -> bool {
    matches!(
        kind(board, id, item),
        Some(ShapeKind::Segment | ShapeKind::Rectangle | ShapeKind::Arc | ShapeKind::Bezier)
    )
}

/// `fillAvailable` and `isNotBezierOrEllipseArc`.
fn has_fill(board: &Board, id: &ItemId, item: &BoardItem) -> bool {
    matches!(
        kind(board, id, item),
        Some(ShapeKind::Poly | ShapeKind::Rectangle | ShapeKind::Circle | ShapeKind::Ellipse)
    )
}

/// `isCopper`: `IsOnCopperLayer`.
fn is_copper(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    eda_shape::shape(item).is_some_and(|s| s.layer.is_copper())
}

/// `isExternalCuLayer`.
fn is_external(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    eda_shape::shape(item)
        .is_some_and(|s| s.layer == PcbLayerId::F_CU || s.layer == PcbLayerId::B_CU)
}

const POLYGON_OR_ELLIPSE: &str = "the shape is a polygon, an ellipse or an elliptical arc";
const ENDS: &str = "the shape is a segment, rectangle, arc or bezier curve";
const FILL: &str = "the shape is a polygon, rectangle, circle or ellipse";
const COPPER: &str = "the shape is on a copper layer";
const EXTERNAL: &str = "the shape is on F.Cu or B.Cu";

fn get_soldermask(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    eda_shape::shape(item).map_or(PropValue::Unset, |s| PropValue::Bool(s.has_solder_mask))
}

fn set_soldermask(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let on = as_bool(&SOLDERMASK, &v)?;
    eda_shape::shape_mut(item)?.has_solder_mask = on;
    Ok(())
}

fn get_margin(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    eda_shape::shape(item).map_or(PropValue::Unset, |s| optional_length(s.solder_mask_margin))
}

/// `SetLocalSolderMaskMargin`: unset clears the override. A margin may be negative.
fn set_margin(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let margin = optional_length_iu(&SOLDERMASK_MARGIN, &v)?;
    eda_shape::shape_mut(item)?.solder_mask_margin = margin;
    Ok(())
}

/// Replaces `BOARD_CONNECTED_ITEM`'s `Layer`: any layer the board has.
pub static LAYER: PropertyDesc = PropertyDesc {
    class: CLASS,
    ..board_item::LAYER
};
pub static SOLDERMASK: PropertyDesc = PropertyDesc::new(
    "Soldermask",
    TECH_LAYERS,
    CLASS,
    PropType::Bool,
    get_soldermask,
)
.with_set(set_soldermask)
.with_available(is_external, EXTERNAL);
pub static SOLDERMASK_MARGIN: PropertyDesc = PropertyDesc::new(
    "Soldermask Margin Override",
    TECH_LAYERS,
    CLASS,
    PropType::Length,
    get_margin,
)
.with_set(set_margin)
.with_available(is_external, EXTERNAL);

// The base classes' properties as `PCB_SHAPE` overrides them.

pub static POSITION_X: PropertyDesc =
    board_item::POSITION_X.with_available(is_polygon_or_ellipse, POLYGON_OR_ELLIPSE);
pub static POSITION_Y: PropertyDesc =
    board_item::POSITION_Y.with_available(is_polygon_or_ellipse, POLYGON_OR_ELLIPSE);
pub static NET: PropertyDesc = board_connected_item::NET.with_available(is_copper, COPPER);
static START_X: PropertyDesc = eda_shape::START_X.with_available(has_ends, ENDS);
static START_Y: PropertyDesc = eda_shape::START_Y.with_available(has_ends, ENDS);
static END_X: PropertyDesc = eda_shape::END_X.with_available(has_ends, ENDS);
static END_Y: PropertyDesc = eda_shape::END_Y.with_available(has_ends, ENDS);
static FILL_PROP: PropertyDesc = eda_shape::FILL.with_available(has_fill, FILL);

/// The properties `PCB_SHAPE_DESC` registers that are ported, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[&LAYER, &SOLDERMASK, &SOLDERMASK_MARGIN];

/// A shape's properties: `BOARD_ITEM`'s and `BOARD_CONNECTED_ITEM`'s, `EDA_SHAPE`'s and then
/// `PCB_SHAPE`'s own. `Line Color` and `Fill Color` are masked.
pub static TABLE: &[&PropertyDesc] = &[
    &POSITION_X,
    &POSITION_Y,
    &board_item::LOCKED,
    &NET,
    &LAYER,
    &SOLDERMASK,
    &SOLDERMASK_MARGIN,
    &eda_shape::SHAPE,
    &START_X,
    &START_Y,
    &eda_shape::CENTER_X,
    &eda_shape::CENTER_Y,
    &eda_shape::RADIUS,
    &END_X,
    &END_Y,
    &eda_shape::WIDTH,
    &eda_shape::HEIGHT,
    &eda_shape::CORNER_RADIUS,
    &eda_shape::MAJOR_RADIUS,
    &eda_shape::MINOR_RADIUS,
    &eda_shape::ELLIPSE_ROTATION,
    &eda_shape::ARC_START_ANGLE,
    &eda_shape::ARC_END_ANGLE,
    &eda_shape::LINE_WIDTH,
    &eda_shape::LINE_STYLE,
    &eda_shape::ANGLE,
    &FILL_PROP,
    &eda_shape::START_SHAPE,
    &eda_shape::START_LENGTH,
    &eda_shape::START_WIDTH,
    &eda_shape::START_STROKE_WIDTH,
    &eda_shape::END_SHAPE,
    &eda_shape::END_LENGTH,
    &eda_shape::END_WIDTH,
    &eda_shape::END_STROKE_WIDTH,
];
