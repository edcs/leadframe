// Ported from KiCad: pcbnew/pcb_reference_image.cpp (PCB_REFERENCE_IMAGE_DESC, SetImageScale, GetImageScale, SetOrientation, GetOrientation, SetOpacity, GetOpacity) @ 2608f6001b
// Deliberate differences: `Transform Offset X`, `Transform Offset Y`, `Width` and `Height` wait (see desc_pending.toml): the board model keeps no transform offset (the file doesn't either) and doesn't decode the image to know its size.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PCB_REFERENCE_IMAGE`'s properties, and the reference image table.

use lf_board::{Board, BoardItem, ItemId, ReferenceImage};

use crate::classes::board_item::{self, BASIC, layer_value, parse_layer};
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{PropValue, angle, as_angle, as_number};

const CLASS: &str = "PCB_REFERENCE_IMAGE";
const GROUP: &str = "Image Properties";

fn read(item: &BoardItem, f: impl FnOnce(&ReferenceImage) -> PropValue) -> PropValue {
    match item {
        BoardItem::ReferenceImage(i) => f(i),
        _ => PropValue::Unset,
    }
}

fn image_mut(item: &mut BoardItem) -> Result<&mut ReferenceImage, PropError> {
    match item {
        BoardItem::ReferenceImage(i) => Ok(i),
        _ => Err(board_item::unported(item)),
    }
}

fn get_layer(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |i| layer_value(Some(i.layer)))
}

fn set_layer(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let layer = parse_layer(&LAYER, board, &v, false, board_item::layer(item))?;
    image_mut(item)?.layer = layer;
    Ok(())
}

fn get_scale(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |i| PropValue::Number(i.scale))
}

fn set_scale(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let scale = as_number(&SCALE, &v)?;
    image_mut(item)?.set_image_scale(scale);
    Ok(())
}

fn get_orientation(_: &Board, _: &ItemId, item: &BoardItem, frame: &ResolvedFrame) -> PropValue {
    read(item, |i| angle(frame, i.orientation))
}

fn set_orientation(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    frame: &ResolvedFrame,
) -> Result<(), PropError> {
    let a = as_angle(&ORIENTATION, frame, &v)?;
    image_mut(item)?.set_orientation(a);
    Ok(())
}

fn get_opacity(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |i| PropValue::Number(i.opacity))
}

fn set_opacity(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let opacity = as_number(&OPACITY, &v)?;
    if !opacity.is_finite() {
        return Err(PropError::BadValue("Opacity takes a finite number".into()));
    }
    image_mut(item)?.set_opacity(opacity);
    Ok(())
}

/// Replaces `BOARD_ITEM`'s `Layer`.
pub static LAYER: PropertyDesc =
    PropertyDesc::new("Associated Layer", BASIC, CLASS, PropType::Layer, get_layer)
        .with_set(set_layer);
pub static SCALE: PropertyDesc =
    PropertyDesc::new("Scale", GROUP, CLASS, PropType::Float, get_scale).with_set(set_scale);
pub static ORIENTATION: PropertyDesc = PropertyDesc::new(
    "Orientation",
    GROUP,
    CLASS,
    PropType::Angle,
    get_orientation,
)
.with_set(set_orientation);
pub static OPACITY: PropertyDesc =
    PropertyDesc::new("Opacity", GROUP, CLASS, PropType::Float, get_opacity).with_set(set_opacity);

/// The properties `PCB_REFERENCE_IMAGE_DESC` registers that are ported, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[&LAYER, &SCALE, &ORIENTATION, &OPACITY];

/// A reference image's properties, in KiCad's panel order.
pub static TABLE: &[&PropertyDesc] = &[
    &board_item::POSITION_X,
    &board_item::POSITION_Y,
    &board_item::LOCKED,
    &LAYER,
    &SCALE,
    &ORIENTATION,
    &OPACITY,
];
