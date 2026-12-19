// Ported from KiCad: pcbnew/pad.cpp (PAD_DESC with its availability and writeability functions and validators, PAD::SetAttribute through `Pad::set_attribute`, SetFrontShape, SetSizeXProp, SetSizeYProp, SetFrontRoundRectRadiusRatio, SetFrontRoundRectRadiusSize, GetFrontRoundRectRadiusSize, SetPrimaryDrillShape, SetPrimaryDrillSizeX, SetPrimaryDrillSizeY), pcbnew/pad.h (the property accessors: GetOrientationDegrees, GetFrontShape, the post-machining accessors, getZoneConnectionProperty, getLocalThermalSpokeWidthProperty, getThermalSpokeAngleProperty, getLocalThermalGapProperty and their setters; the backdrill ones are in backdrill.rs), pcbnew/pad_utils.cpp (PadHasMeaningfulRoundingRadius, GetDefaultIpcRoundingRatio, GetPadAttributeString, CheckPad and checkPadLayer: the checks the pad dialog counts as errors), pcbnew/drc/drc_item.cpp (ConvertPadCheckToDrcCode: which checks are errors), include/properties/property_validators.h (PositiveIntValidator, RangeIntValidator) @ 2608f6001b
// Deliberate differences: `Size X` and `Size Y` refuse a size of zero or less, where `SetSizeXProp` and `SetSizeYProp` ignore it without a word. A validator's refusal is the setter's `BadValue`, with KiCad's message. The setters don't run `CheckPad`, as KiCad's panel doesn't; `check_pad` runs its errors for the command to call once per pad, as the pad dialog does on OK, and leaves out its warnings, which never refuse. Of the errors, "custom pad shape must resolve to a single polygon" isn't checked, as Leadframe doesn't merge a custom pad's primitives into one polygon, and the trapezoid check compares the library-frame delta with the library-frame size. `Pad To Die Delay` (a time) is left out (see desc_pending.toml). A post-machining mode the file leaves unknown reads as unset. Two guards KiCad doesn't have: `Corner Radius Size` is refused on a pad with no size (KiCad divides by the shorter side), and `set_shape` skips the IPC rounding ratio when it isn't finite.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PAD`'s properties, the pad table, and `CheckPad`.

use lf_board::padstack::{
    DrillShape, PadShape, PadstackMode, PostMachiningMode, UnconnectedLayerMode,
};
use lf_board::{
    Board, BoardItem, ItemId, LayerSet, Pad, PadAttrib, PadProp, PadSimElectricalType, Padstack,
    PcbLayerId,
};
use lf_geom::{EdaAngle, TransformTrs, Vector2I, ki_round};

use crate::classes::{backdrill, board_connected_item, board_item};
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{
    PropValue, angle, as_angle, as_number, as_text, choice, length, optional_length,
    optional_length_iu, size_iu,
};

const CLASS: &str = "PAD";
const PAD_GROUP: &str = "Pad Properties";
const POST_MACHINING: &str = "Post-machining Properties";
const BACKDRILL_GROUP: &str = "Backdrill Properties";
const OVERRIDES: &str = "Overrides";

/// `ENUM_MAP<PAD_ATTRIB>`.
pub const PAD_TYPES: &[&str] = &[
    "Through-hole",
    "SMD",
    "Edge connector",
    "NPTH, mechanical",
    "Non-component",
];
const ATTRIBS: [PadAttrib; 5] = [
    PadAttrib::Pth,
    PadAttrib::Smd,
    PadAttrib::Conn,
    PadAttrib::Npth,
    PadAttrib::NonComponent,
];

/// `ENUM_MAP<PAD_SHAPE>`.
pub const PAD_SHAPES: &[&str] = &[
    "Circle",
    "Rectangle",
    "Oval",
    "Trapezoid",
    "Rounded rectangle",
    "Chamfered rectangle",
    "Custom",
];
const SHAPES: [PadShape; 7] = [
    PadShape::Circle,
    PadShape::Rectangle,
    PadShape::Oval,
    PadShape::Trapezoid,
    PadShape::RoundRect,
    PadShape::ChamferedRect,
    PadShape::Custom,
];

/// `ENUM_MAP<PAD_PROP>`.
pub const FABRICATION_PROPERTIES: &[&str] = &[
    "None",
    "BGA pad",
    "Fiducial, global to board",
    "Fiducial, local to footprint",
    "Test point pad",
    "Heatsink pad",
    "Castellated pad",
    "Mechanical pad",
    "Press-fit pad",
];
const PROPS: [PadProp; 9] = [
    PadProp::None,
    PadProp::Bga,
    PadProp::FiducialGlbl,
    PadProp::FiducialLocal,
    PadProp::Testpoint,
    PadProp::Heatsink,
    PadProp::Castellated,
    PadProp::Mechanical,
    PadProp::Pressfit,
];

/// `ENUM_MAP<PAD_DRILL_SHAPE>`.
pub const HOLE_SHAPES: &[&str] = &["Undefined", "Round", "Oblong"];
const DRILL_SHAPES: [DrillShape; 3] = [
    DrillShape::Undefined,
    DrillShape::Circle,
    DrillShape::Oblong,
];

/// `ENUM_MAP<PAD_SIM_ELECTRICAL_TYPE>`.
pub const SIM_TYPES: &[&str] = &["None", "Source", "Sink"];
const SIMS: [PadSimElectricalType; 3] = [
    PadSimElectricalType::None,
    PadSimElectricalType::Source,
    PadSimElectricalType::Sink,
];

/// `ENUM_MAP<PAD_DRILL_POST_MACHINING_MODE>`; `UNKNOWN` has no name.
pub const POST_MACHINING_MODES: &[&str] = &["Not post-machined", "Counterbore", "Countersink"];
pub(crate) const PM_MODES: [PostMachiningMode; 3] = [
    PostMachiningMode::NotPostMachined,
    PostMachiningMode::Counterbore,
    PostMachiningMode::Countersink,
];

/// `ENUM_MAP<ZONE_CONNECTION>`, for `ZONE_CONNECTION` -1 (inherited) to 3.
pub const ZONE_CONNECTIONS: &[&str] = &[
    "Inherited",
    "None",
    "Thermal reliefs",
    "Solid",
    "Thermal reliefs for PTH",
];

/// `ENUM_MAP<UNCONNECTED_LAYER_MODE>`.
pub const COPPER_LAYER_MODES: &[&str] = &[
    "All copper layers",
    "Connected layers only",
    "Front, back and connected layers",
    "Start and end layers only",
];
const LAYER_MODES: [UnconnectedLayerMode; 4] = [
    UnconnectedLayerMode::KeepAll,
    UnconnectedLayerMode::RemoveAll,
    UnconnectedLayerMode::RemoveExceptStartAndEnd,
    UnconnectedLayerMode::StartEndOnly,
];

/// `pcbIUScale.mmToIU( ZONE_THICKNESS_MIN_VALUE_MM )`: 0.025 mm.
const MIN_ZONE_WIDTH: i32 = 25_000;

/// `PADSTACK::ALL_LAYERS`, which `PADSTACK::TEMP_ALL_LAYERS` and `F_Cu` also name.
const ALL: PcbLayerId = Padstack::ALL_LAYERS;

fn pad(item: &BoardItem) -> Option<&Pad> {
    match item {
        BoardItem::Pad(p) => Some(p),
        _ => None,
    }
}

fn pad_mut(item: &mut BoardItem) -> Result<&mut Pad, PropError> {
    match item {
        BoardItem::Pad(p) => Ok(p),
        _ => Err(PropError::Unsupported("not a pad".into())),
    }
}

fn read(item: &BoardItem, f: impl FnOnce(&Pad) -> PropValue) -> PropValue {
    pad(item).map_or(PropValue::Unset, f)
}

fn transform(board: &Board, id: &ItemId) -> Option<TransformTrs> {
    board_item::owner_transform(board, id)
}

/// A choice's name, or `Unset` for a value with none.
fn name_of<T: PartialEq>(values: &[T], names: &'static [&'static str], v: T) -> PropValue {
    values
        .iter()
        .position(|x| *x == v)
        .map_or(PropValue::Unset, |i| PropValue::Text(names[i].into()))
}

/// A validator's refusal of a value below `min`, as `VALIDATION_ERROR_TOO_SMALL` words it.
fn too_small(desc: &PropertyDesc, min: i32) -> PropError {
    PropError::BadValue(format!(
        "{}: Value must be greater than or equal to {} mm",
        desc.name,
        crate::value::number(f64::from(min) / lf_geom::IU_PER_MM)
    ))
}

// Availability and writeability.

/// `isCopperPad`.
fn is_copper_pad(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    pad(item).is_some_and(|p| p.attribute() != PadAttrib::Npth)
}

/// `padCanHaveHole`.
fn can_have_hole(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    pad(item).is_some_and(|p| matches!(p.attribute(), PadAttrib::Pth | PadAttrib::Npth))
}

/// `hasNormalPadstack`.
fn has_normal_padstack(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    pad(item).is_none_or(|p| p.padstack.mode() == PadstackMode::Normal)
}

/// `Size Y`'s rule: a normal padstack, and not a circle, which has no Y size.
fn has_size_y(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    pad(item).is_none_or(|p| {
        p.padstack.mode() == PadstackMode::Normal && p.shape(ALL) != PadShape::Circle
    })
}

/// `PAD_UTILS::PadHasMeaningfulRoundingRadius`.
fn has_meaningful_rounding_radius(p: &Pad, layer: PcbLayerId) -> bool {
    matches!(
        p.shape(layer),
        PadShape::RoundRect | PadShape::ChamferedRect
    )
}

/// `hasRoundRadius`.
fn has_round_radius(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    pad(item).is_some_and(|p| {
        p.padstack.mode() == PadstackMode::Normal
            && has_meaningful_rounding_radius(p, PcbLayerId::F_CU)
    })
}

/// `Hole Size Y`'s rule: a round hole has no Y size.
fn hole_not_round(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    pad(item).is_none_or(|p| p.padstack.drill.shape != DrillShape::Circle)
}

fn hole_round(p: &Pad) -> bool {
    p.padstack.drill.shape == DrillShape::Circle
}

fn is_round_hole(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    pad(item).is_some_and(hole_round)
}

fn front_mode(p: &Pad) -> Option<PostMachiningMode> {
    p.padstack.front_post_machining.mode
}

fn back_mode(p: &Pad) -> Option<PostMachiningMode> {
    p.padstack.back_post_machining.mode
}

fn machined(mode: Option<PostMachiningMode>) -> bool {
    matches!(
        mode,
        Some(PostMachiningMode::Counterbore | PostMachiningMode::Countersink)
    )
}

fn front_machined(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    pad(item).is_some_and(|p| hole_round(p) && machined(front_mode(p)))
}

fn front_counterbore(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    pad(item)
        .is_some_and(|p| hole_round(p) && front_mode(p) == Some(PostMachiningMode::Counterbore))
}

fn front_countersink(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    pad(item)
        .is_some_and(|p| hole_round(p) && front_mode(p) == Some(PostMachiningMode::Countersink))
}

fn back_machined(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    pad(item).is_some_and(|p| hole_round(p) && machined(back_mode(p)))
}

fn back_counterbore(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    pad(item).is_some_and(|p| hole_round(p) && back_mode(p) == Some(PostMachiningMode::Counterbore))
}

fn back_countersink(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    pad(item).is_some_and(|p| hole_round(p) && back_mode(p) == Some(PostMachiningMode::Countersink))
}

/// The backdrill sizes' rule: a round hole, and a mode that includes the side.
fn has_bottom_backdrill(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    pad(item).is_some_and(hole_round) && backdrill::has_side(item, false)
}

fn has_top_backdrill(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    pad(item).is_some_and(hole_round) && backdrill::has_side(item, true)
}

const COPPER_PAD: &str = "the pad isn't NPTH";
const NORMAL: &str = "the padstack is the same on every layer";
const SIZE_Y_RULE: &str = "the padstack is the same on every layer and the pad isn't a circle";
const ROUND_RADIUS: &str =
    "the padstack is the same on every layer and the pad is a rounded or chamfered rectangle";
const HOLE_NOT_ROUND: &str = "the hole isn't round";
const ROUND_HOLE: &str = "the hole is round";
const FRONT_MACHINED: &str = "the hole is round and counterbored or countersunk on top";
const FRONT_COUNTERBORE: &str = "the hole is round and counterbored on top";
const FRONT_COUNTERSINK: &str = "the hole is round and countersunk on top";
const BACK_MACHINED: &str = "the hole is round and counterbored or countersunk on the bottom";
const BACK_COUNTERBORE: &str = "the hole is round and counterbored on the bottom";
const BACK_COUNTERSINK: &str = "the hole is round and countersunk on the bottom";
const BOTTOM_BACKDRILL: &str = "the hole is round and the backdrill mode includes the bottom";
const TOP_BACKDRILL: &str = "the hole is round and the backdrill mode includes the top";

// Getters and setters, in `PAD_DESC`'s order.

/// `GetOrientationDegrees`.
fn get_orientation(
    board: &Board,
    id: &ItemId,
    item: &BoardItem,
    frame: &ResolvedFrame,
) -> PropValue {
    read(item, |p| {
        angle(frame, p.orientation(transform(board, id).as_ref()))
    })
}

/// `SetOrientationDegrees`.
fn set_orientation(
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    frame: &ResolvedFrame,
) -> Result<(), PropError> {
    let a = as_angle(&ORIENTATION, frame, &v)?;
    pad_mut(item)?.set_orientation(a, transform(board, id).as_ref());
    Ok(())
}

fn get_type(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| name_of(&ATTRIBS, PAD_TYPES, p.attribute()))
}

/// `SetAttribute`: the layers and drills follow the type.
fn set_type(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let attribute = choice(&PAD_TYPE, &ATTRIBS, &v)?;
    pad_mut(item)?.set_attribute(attribute);
    Ok(())
}

/// `GetFrontShape`.
fn get_shape(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| {
        name_of(&SHAPES, PAD_SHAPES, p.shape(PcbLayerId::F_CU))
    })
}

/// `PAD_UTILS::GetDefaultIpcRoundingRatio`: a quarter of the shorter side, at most 0.25 mm.
fn default_ipc_rounding_ratio(size: Vector2I) -> f64 {
    let min = f64::from(size.x.min(size.y));
    (250_000.0_f64).min(min * 0.25) / min
}

/// `SetFrontShape`: the size stays; a pad that becomes rounded gets the IPC rounding.
fn set_shape(
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let shape = choice(&PAD_SHAPE, &SHAPES, &v)?;
    let t = transform(board, id);
    let p = pad_mut(item)?;
    let was_roundable = has_meaningful_rounding_radius(p, PcbLayerId::F_CU);
    p.padstack.set_shape(shape, PcbLayerId::F_CU);
    if !was_roundable && has_meaningful_rounding_radius(p, PcbLayerId::F_CU) {
        let ratio = default_ipc_rounding_ratio(p.size(PcbLayerId::F_CU, t.as_ref()));
        // A pad with no size has no ratio to take.
        if ratio.is_finite() {
            p.padstack
                .set_round_rect_radius_ratio(ratio, PcbLayerId::F_CU);
        }
    }
    Ok(())
}

fn get_number(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| PropValue::Text(p.number.clone()))
}

fn set_number(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let number = as_text(&PAD_NUMBER, &v)?.to_string();
    pad_mut(item)?.number = number;
    Ok(())
}

fn get_pin_name(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| PropValue::Text(p.pin_function.clone()))
}

fn set_pin_name(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let name = as_text(&PIN_NAME, &v)?.to_string();
    pad_mut(item)?.pin_function = name;
    Ok(())
}

fn get_pin_type(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| PropValue::Text(p.pin_type.clone()))
}

/// `SetPinType`: any text, as the panel's choices are only offered.
fn set_pin_type(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let pin_type = as_text(&PIN_TYPE, &v)?.to_string();
    pad_mut(item)?.pin_type = pin_type;
    Ok(())
}

fn get_sim(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| name_of(&SIMS, SIM_TYPES, p.sim_electrical_type))
}

fn set_sim(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let sim = choice(&SIM_TYPE, &SIMS, &v)?;
    pad_mut(item)?.sim_electrical_type = sim;
    Ok(())
}

/// `GetSizeXProp`: the board-frame size.
fn get_size_x(board: &Board, id: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| {
        length(p.size(ALL, transform(board, id).as_ref()).x)
    })
}

fn get_size_y(board: &Board, id: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| {
        length(p.size(ALL, transform(board, id).as_ref()).y)
    })
}

/// `SetSizeXProp` and `SetSizeYProp`: a circle keeps both sides equal.
fn set_size_side(
    desc: &PropertyDesc,
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    v: &PropValue,
    x: bool,
) -> Result<(), PropError> {
    let side = size_iu(desc, v)?;
    if side <= 0 {
        return Err(PropError::BadValue(format!(
            "{} takes a length greater than zero",
            desc.name
        )));
    }
    let t = transform(board, id);
    let p = pad_mut(item)?;
    let mut size = p.size(ALL, t.as_ref());
    let circle = p.shape(ALL) == PadShape::Circle;
    if x || circle {
        size.x = side;
    }
    if !x || circle {
        size.y = side;
    }
    p.set_size(ALL, size, t.as_ref());
    Ok(())
}

fn set_size_x(
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    set_size_side(&SIZE_X, board, id, item, &v, true)
}

fn set_size_y(
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    set_size_side(&SIZE_Y, board, id, item, &v, false)
}

/// `GetFrontRoundRectRadiusRatio`.
fn get_radius_ratio(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| {
        PropValue::Number(p.padstack.round_rect_radius_ratio(PcbLayerId::F_CU))
    })
}

/// `SetFrontRoundRectRadiusRatio`: clamped to 0 to 0.5.
fn set_ratio(p: &mut Pad, ratio: f64) {
    p.padstack
        .set_round_rect_radius_ratio(ratio.clamp(0.0, 0.5), PcbLayerId::F_CU);
}

fn set_radius_ratio(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let ratio = as_number(&CORNER_RADIUS_RATIO, &v)?;
    set_ratio(pad_mut(item)?, ratio);
    Ok(())
}

/// The shorter side of the board-frame front size.
fn min_side(board: &Board, id: &ItemId, p: &Pad) -> i32 {
    let size = p.size(PcbLayerId::F_CU, transform(board, id).as_ref());
    size.x.min(size.y)
}

/// `GetFrontRoundRectRadiusSize`.
fn get_radius_size(board: &Board, id: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| {
        let ratio = p.padstack.round_rect_radius_ratio(PcbLayerId::F_CU);
        length(ki_round(ratio * f64::from(min_side(board, id, p))))
    })
}

/// `SetFrontRoundRectRadiusSize`: the radius as a ratio of the shorter side.
fn set_radius_size(
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let radius = size_iu(&CORNER_RADIUS_SIZE, &v)?;
    let min = pad(item).map_or(0, |p| min_side(board, id, p));
    if min <= 0 {
        return Err(PropError::BadValue(
            "Corner Radius Size: the pad has no size to round".into(),
        ));
    }
    set_ratio(pad_mut(item)?, f64::from(radius) / f64::from(min));
    Ok(())
}

fn get_hole_shape(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| {
        name_of(&DRILL_SHAPES, HOLE_SHAPES, p.padstack.drill.shape)
    })
}

/// `SetPrimaryDrillShape`: a round hole takes its X size for both.
fn set_hole_shape(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let shape = choice(&HOLE_SHAPE, &DRILL_SHAPES, &v)?;
    let drill = &mut pad_mut(item)?.padstack.drill;
    drill.shape = shape;
    if shape == DrillShape::Circle {
        drill.size.y = drill.size.x;
    }
    Ok(())
}

/// `GetDrillSizeXProp`: the board-frame drill.
fn get_hole_x(board: &Board, id: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| {
        length(p.drill_size(transform(board, id).as_ref()).x)
    })
}

fn get_hole_y(board: &Board, id: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| {
        length(p.drill_size(transform(board, id).as_ref()).y)
    })
}

/// `PositiveIntValidator`, then `SetPrimaryDrillSizeX` or `SetPrimaryDrillSizeY`: a round
/// hole's X size is its Y size too.
fn set_hole_side(
    desc: &PropertyDesc,
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    v: &PropValue,
    x: bool,
) -> Result<(), PropError> {
    let side = crate::value::length_iu(desc, v)?;
    if side < 0 {
        return Err(too_small(desc, 0));
    }
    let t = transform(board, id);
    let p = pad_mut(item)?;
    let mut drill = p.drill_size(t.as_ref());
    if x {
        drill.x = side;
        if hole_round(p) {
            drill.y = side;
        }
    } else {
        drill.y = side;
    }
    p.set_drill_size(drill, t.as_ref());
    Ok(())
}

fn set_hole_x(
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    set_hole_side(&HOLE_SIZE_X, board, id, item, &v, true)
}

fn set_hole_y(
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    set_hole_side(&HOLE_SIZE_Y, board, id, item, &v, false)
}

/// The post-machining of one side.
fn machining(p: &Pad, top: bool) -> &lf_board::padstack::PostMachiningProps {
    if top {
        &p.padstack.front_post_machining
    } else {
        &p.padstack.back_post_machining
    }
}

fn machining_mut(
    item: &mut BoardItem,
    top: bool,
) -> Result<&mut lf_board::padstack::PostMachiningProps, PropError> {
    let p = pad_mut(item)?;
    Ok(if top {
        &mut p.padstack.front_post_machining
    } else {
        &mut p.padstack.back_post_machining
    })
}

/// `GetFrontPostMachiningMode`, `GetBackPostMachiningMode`: none set is not post-machined.
fn get_mode(item: &BoardItem, top: bool) -> PropValue {
    read(item, |p| {
        let mode = machining(p, top)
            .mode
            .unwrap_or(PostMachiningMode::NotPostMachined);
        name_of(&PM_MODES, POST_MACHINING_MODES, mode)
    })
}

fn set_mode(
    desc: &PropertyDesc,
    item: &mut BoardItem,
    v: &PropValue,
    top: bool,
) -> Result<(), PropError> {
    let mode = choice(desc, &PM_MODES, v)?;
    machining_mut(item, top)?.mode = Some(mode);
    Ok(())
}

fn get_top_mode(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    get_mode(item, true)
}

fn set_top_mode(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    set_mode(&TOP_POST_MACHINING, item, &v, true)
}

fn get_bottom_mode(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    get_mode(item, false)
}

fn set_bottom_mode(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    set_mode(&BOTTOM_POST_MACHINING, item, &v, false)
}

fn get_top_size(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| length(machining(p, true).size))
}

fn set_top_size(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let size = size_iu(&TOP_POST_MACHINING_SIZE, &v)?;
    machining_mut(item, true)?.size = size;
    Ok(())
}

fn get_top_depth(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| length(machining(p, true).depth))
}

fn set_top_depth(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let depth = size_iu(&TOP_COUNTERBORE_DEPTH, &v)?;
    machining_mut(item, true)?.depth = depth;
    Ok(())
}

/// A countersink's angle, kept in tenths of a degree (`PT_DECIDEGREE`); it is the drill's
/// own angle, not turned by the frame.
pub(crate) fn decidegrees(angle: i32) -> PropValue {
    PropValue::Number(f64::from(angle) / 10.0)
}

pub(crate) fn as_decidegrees(desc: &PropertyDesc, v: &PropValue) -> Result<i32, PropError> {
    let tenths = as_number(desc, v)? * 10.0;
    if !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&tenths) {
        return Err(PropError::BadValue(format!("{} takes an angle", desc.name)));
    }
    Ok(ki_round(tenths))
}

fn get_top_angle(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| decidegrees(machining(p, true).angle))
}

fn set_top_angle(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let a = as_decidegrees(&TOP_COUNTERSINK_ANGLE, &v)?;
    machining_mut(item, true)?.angle = a;
    Ok(())
}

fn get_bottom_size(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| length(machining(p, false).size))
}

fn set_bottom_size(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let size = size_iu(&BOTTOM_POST_MACHINING_SIZE, &v)?;
    machining_mut(item, false)?.size = size;
    Ok(())
}

fn get_bottom_depth(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| length(machining(p, false).depth))
}

fn set_bottom_depth(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let depth = size_iu(&BOTTOM_COUNTERBORE_DEPTH, &v)?;
    machining_mut(item, false)?.depth = depth;
    Ok(())
}

fn get_bottom_angle(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| decidegrees(machining(p, false).angle))
}

fn set_bottom_angle(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let a = as_decidegrees(&BOTTOM_COUNTERSINK_ANGLE, &v)?;
    machining_mut(item, false)?.angle = a;
    Ok(())
}

fn get_fabrication(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| {
        name_of(&PROPS, FABRICATION_PROPERTIES, p.property)
    })
}

fn set_fabrication(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let property = choice(&FABRICATION_PROPERTY, &PROPS, &v)?;
    pad_mut(item)?.property = property;
    Ok(())
}

fn get_copper_layers(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| {
        name_of(
            &LAYER_MODES,
            COPPER_LAYER_MODES,
            p.padstack.unconnected_layer_mode,
        )
    })
}

fn set_copper_layers(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let mode = choice(&COPPER_LAYERS, &LAYER_MODES, &v)?;
    pad_mut(item)?.padstack.unconnected_layer_mode = mode;
    Ok(())
}

fn get_die_length(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| length(p.length_pad_to_die))
}

fn set_die_length(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let die = size_iu(&PAD_TO_DIE_LENGTH, &v)?;
    pad_mut(item)?.length_pad_to_die = die;
    Ok(())
}

/// `GetLocalClearance`: the front copper layer's.
fn get_clearance(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| {
        optional_length(p.padstack.clearance(PcbLayerId::F_CU))
    })
}

/// `SetLocalClearance`: the front copper layer's; unset clears it.
fn set_clearance(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let clearance = optional_length_iu(&CLEARANCE, &v)?;
    *pad_mut(item)?.padstack.clearance_mut(PcbLayerId::F_CU) = clearance;
    Ok(())
}

/// `GetLocalSolderMaskMargin`: the front's.
fn get_mask_margin(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| {
        optional_length(p.padstack.front_outer.solder_mask_margin)
    })
}

/// `SetLocalSolderMaskMargin`: both sides.
fn set_mask_margin(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let margin = optional_length_iu(&SOLDERMASK_MARGIN, &v)?;
    pad_mut(item)?.set_local_solder_mask_margin(margin);
    Ok(())
}

/// `GetLocalSolderPasteMargin`: the front's.
fn get_paste_margin(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| {
        optional_length(p.padstack.front_outer.solder_paste_margin)
    })
}

/// `SetLocalSolderPasteMargin`: both sides.
fn set_paste_margin(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let margin = optional_length_iu(&SOLDERPASTE_MARGIN, &v)?;
    pad_mut(item)?.set_local_solder_paste_margin(margin);
    Ok(())
}

/// `GetLocalSolderPasteMarginRatio`: the front's.
fn get_paste_ratio(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| {
        p.padstack
            .front_outer
            .solder_paste_margin_ratio
            .map_or(PropValue::Unset, PropValue::Number)
    })
}

/// `SetLocalSolderPasteMarginRatio`: both sides; unset clears it.
fn set_paste_ratio(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let ratio = match v {
        PropValue::Unset => None,
        v => Some(as_number(&SOLDERPASTE_RATIO, &v)?),
    };
    pad_mut(item)?.set_local_solder_paste_margin_ratio(ratio);
    Ok(())
}

/// Sets something on every unique layer of the padstack, as the property setters do: the
/// panel shows one value for all of them.
fn each_layer(
    item: &mut BoardItem,
    mut f: impl FnMut(&mut Padstack, PcbLayerId),
) -> Result<(), PropError> {
    let padstack = &mut pad_mut(item)?.padstack;
    for layer in padstack.unique_layers() {
        f(padstack, layer);
    }
    Ok(())
}

/// `getZoneConnectionProperty`: the front's, inherited when unset.
fn get_zone_connection(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| {
        let zc = p.padstack.zone_connection(ALL).unwrap_or(-1);
        usize::try_from(zc + 1)
            .ok()
            .and_then(|i| ZONE_CONNECTIONS.get(i))
            .map_or(PropValue::Unset, |n| PropValue::Text((*n).into()))
    })
}

/// `setZoneConnectionProperty`: every layer.
fn set_zone_connection(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let zc = choice(&ZONE_CONNECTION, &[-1, 0, 1, 2, 3], &v)?;
    each_layer(item, |ps, layer| *ps.zone_connection_mut(layer) = Some(zc))
}

/// `getLocalThermalSpokeWidthProperty`: `GetLocalSpokeWidthOverride`, which reads an unset
/// width as 0.
fn get_spoke_width(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| {
        length(p.padstack.thermal_spoke_width(ALL).unwrap_or(0))
    })
}

/// `RangeIntValidator< 0.025 mm, INT_MAX >`, then `setLocalThermalSpokeWidthProperty`: every
/// layer.
fn set_spoke_width(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let width = optional_length_iu(&THERMAL_SPOKE_WIDTH, &v)?;
    if width.is_some_and(|w| w < MIN_ZONE_WIDTH) {
        return Err(too_small(&THERMAL_SPOKE_WIDTH, MIN_ZONE_WIDTH));
    }
    each_layer(item, |ps, layer| *ps.thermal_spoke_width_mut(layer) = width)
}

/// `getThermalSpokeAngleProperty`: the pad's own angle, not turned by the frame.
fn get_spoke_angle(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| {
        PropValue::Number(p.padstack.thermal_spoke_angle(ALL).0)
    })
}

/// `setThermalSpokeAngleProperty`: every layer.
fn set_spoke_angle(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let a = EdaAngle(as_number(&THERMAL_SPOKE_ANGLE, &v)?);
    each_layer(item, |ps, layer| ps.set_thermal_spoke_angle(a, layer))
}

/// `getLocalThermalGapProperty`.
fn get_thermal_gap(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |p| optional_length(p.padstack.thermal_gap(ALL)))
}

/// `PositiveIntValidator`, then `setLocalThermalGapProperty`: every layer.
fn set_thermal_gap(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let gap = optional_length_iu(&THERMAL_GAP, &v)?;
    if gap.is_some_and(|g| g < 0) {
        return Err(too_small(&THERMAL_GAP, 0));
    }
    each_layer(item, |ps, layer| *ps.thermal_gap_mut(layer) = gap)
}

pub static ORIENTATION: PropertyDesc = PropertyDesc::new(
    "Orientation",
    board_item::BASIC,
    CLASS,
    PropType::Angle,
    get_orientation,
)
.with_set(set_orientation);
pub static PAD_TYPE: PropertyDesc =
    PropertyDesc::new("Pad Type", PAD_GROUP, CLASS, PropType::Choice, get_type)
        .with_set(set_type)
        .with_choices(PAD_TYPES);
pub static PAD_SHAPE: PropertyDesc =
    PropertyDesc::new("Pad Shape", PAD_GROUP, CLASS, PropType::Choice, get_shape)
        .with_set(set_shape)
        .with_choices(PAD_SHAPES)
        .with_available(has_normal_padstack, NORMAL);
pub static PAD_NUMBER: PropertyDesc =
    PropertyDesc::new("Pad Number", PAD_GROUP, CLASS, PropType::Text, get_number)
        .with_set(set_number)
        .with_available(is_copper_pad, COPPER_PAD);
pub static PIN_NAME: PropertyDesc =
    PropertyDesc::new("Pin Name", PAD_GROUP, CLASS, PropType::Text, get_pin_name)
        .with_set(set_pin_name);
pub static PIN_TYPE: PropertyDesc =
    PropertyDesc::new("Pin Type", PAD_GROUP, CLASS, PropType::Text, get_pin_type)
        .with_set(set_pin_type);
pub static SIM_TYPE: PropertyDesc = PropertyDesc::new(
    "Simulation Electrical Type",
    PAD_GROUP,
    CLASS,
    PropType::Choice,
    get_sim,
)
.with_set(set_sim)
.with_choices(SIM_TYPES);
pub static SIZE_X: PropertyDesc =
    PropertyDesc::new("Size X", PAD_GROUP, CLASS, PropType::Length, get_size_x)
        .with_set(set_size_x)
        .with_available(has_normal_padstack, NORMAL);
pub static SIZE_Y: PropertyDesc =
    PropertyDesc::new("Size Y", PAD_GROUP, CLASS, PropType::Length, get_size_y)
        .with_set(set_size_y)
        .with_available(has_size_y, SIZE_Y_RULE);
pub static CORNER_RADIUS_RATIO: PropertyDesc = PropertyDesc::new(
    "Corner Radius Ratio",
    PAD_GROUP,
    CLASS,
    PropType::Float,
    get_radius_ratio,
)
.with_set(set_radius_ratio)
.with_available(has_round_radius, ROUND_RADIUS);
pub static CORNER_RADIUS_SIZE: PropertyDesc = PropertyDesc::new(
    "Corner Radius Size",
    PAD_GROUP,
    CLASS,
    PropType::Length,
    get_radius_size,
)
.with_set(set_radius_size)
.with_available(has_round_radius, ROUND_RADIUS);
pub static HOLE_SHAPE: PropertyDesc = PropertyDesc::new(
    "Hole Shape",
    PAD_GROUP,
    CLASS,
    PropType::Choice,
    get_hole_shape,
)
.with_set(set_hole_shape)
.with_choices(HOLE_SHAPES)
.with_writable(can_have_hole);
pub static HOLE_SIZE_X: PropertyDesc = PropertyDesc::new(
    "Hole Size X",
    PAD_GROUP,
    CLASS,
    PropType::Length,
    get_hole_x,
)
.with_set(set_hole_x)
.with_writable(can_have_hole);
pub static HOLE_SIZE_Y: PropertyDesc = PropertyDesc::new(
    "Hole Size Y",
    PAD_GROUP,
    CLASS,
    PropType::Length,
    get_hole_y,
)
.with_set(set_hole_y)
.with_writable(can_have_hole)
.with_available(hole_not_round, HOLE_NOT_ROUND);
pub static TOP_POST_MACHINING: PropertyDesc = PropertyDesc::new(
    "Top Post-machining",
    POST_MACHINING,
    CLASS,
    PropType::Choice,
    get_top_mode,
)
.with_set(set_top_mode)
.with_choices(POST_MACHINING_MODES)
.with_writable(can_have_hole)
.with_available(is_round_hole, ROUND_HOLE);
pub static TOP_POST_MACHINING_SIZE: PropertyDesc = PropertyDesc::new(
    "Top Post-machining Size",
    POST_MACHINING,
    CLASS,
    PropType::Length,
    get_top_size,
)
.with_set(set_top_size)
.with_writable(can_have_hole)
.with_available(front_machined, FRONT_MACHINED);
pub static TOP_COUNTERBORE_DEPTH: PropertyDesc = PropertyDesc::new(
    "Top Counterbore Depth",
    POST_MACHINING,
    CLASS,
    PropType::Length,
    get_top_depth,
)
.with_set(set_top_depth)
.with_writable(can_have_hole)
.with_available(front_counterbore, FRONT_COUNTERBORE);
pub static TOP_COUNTERSINK_ANGLE: PropertyDesc = PropertyDesc::new(
    "Top Countersink Angle",
    POST_MACHINING,
    CLASS,
    PropType::Angle,
    get_top_angle,
)
.with_set(set_top_angle)
.with_writable(can_have_hole)
.with_available(front_countersink, FRONT_COUNTERSINK);
pub static BOTTOM_POST_MACHINING: PropertyDesc = PropertyDesc::new(
    "Bottom Post-machining",
    POST_MACHINING,
    CLASS,
    PropType::Choice,
    get_bottom_mode,
)
.with_set(set_bottom_mode)
.with_choices(POST_MACHINING_MODES)
.with_writable(can_have_hole)
.with_available(is_round_hole, ROUND_HOLE);
pub static BOTTOM_POST_MACHINING_SIZE: PropertyDesc = PropertyDesc::new(
    "Bottom Post-machining Size",
    POST_MACHINING,
    CLASS,
    PropType::Length,
    get_bottom_size,
)
.with_set(set_bottom_size)
.with_writable(can_have_hole)
.with_available(back_machined, BACK_MACHINED);
pub static BOTTOM_COUNTERBORE_DEPTH: PropertyDesc = PropertyDesc::new(
    "Bottom Counterbore Depth",
    POST_MACHINING,
    CLASS,
    PropType::Length,
    get_bottom_depth,
)
.with_set(set_bottom_depth)
.with_writable(can_have_hole)
.with_available(back_counterbore, BACK_COUNTERBORE);
pub static BOTTOM_COUNTERSINK_ANGLE: PropertyDesc = PropertyDesc::new(
    "Bottom Countersink Angle",
    POST_MACHINING,
    CLASS,
    PropType::Angle,
    get_bottom_angle,
)
.with_set(set_bottom_angle)
.with_writable(can_have_hole)
.with_available(back_countersink, BACK_COUNTERSINK);
pub static BACKDRILL_MODE: PropertyDesc = PropertyDesc::new(
    "Backdrill Mode",
    BACKDRILL_GROUP,
    CLASS,
    PropType::Choice,
    backdrill::get_mode,
)
.with_set(backdrill::set_mode)
.with_choices(backdrill::BACKDRILL_MODES);
pub static BOTTOM_BACKDRILL_SIZE: PropertyDesc = PropertyDesc::new(
    "Bottom Backdrill Size",
    BACKDRILL_GROUP,
    CLASS,
    PropType::Length,
    backdrill::get_bottom_size,
)
.with_set(backdrill::set_bottom_size)
.with_available(has_bottom_backdrill, BOTTOM_BACKDRILL);
pub static BOTTOM_BACKDRILL_LAYER: PropertyDesc = PropertyDesc::new(
    "Bottom Backdrill Must-Cut",
    BACKDRILL_GROUP,
    CLASS,
    PropType::Layer,
    backdrill::get_bottom_layer,
)
.with_set(backdrill::set_bottom_layer)
.with_copper_layers()
.with_available(has_bottom_backdrill, BOTTOM_BACKDRILL);
pub static TOP_BACKDRILL_SIZE: PropertyDesc = PropertyDesc::new(
    "Top Backdrill Size",
    BACKDRILL_GROUP,
    CLASS,
    PropType::Length,
    backdrill::get_top_size,
)
.with_set(backdrill::set_top_size)
.with_available(has_top_backdrill, TOP_BACKDRILL);
pub static TOP_BACKDRILL_LAYER: PropertyDesc = PropertyDesc::new(
    "Top Backdrill Must-Cut",
    BACKDRILL_GROUP,
    CLASS,
    PropType::Layer,
    backdrill::get_top_layer,
)
.with_set(backdrill::set_top_layer)
.with_copper_layers()
.with_available(has_top_backdrill, TOP_BACKDRILL);
pub static FABRICATION_PROPERTY: PropertyDesc = PropertyDesc::new(
    "Fabrication Property",
    PAD_GROUP,
    CLASS,
    PropType::Choice,
    get_fabrication,
)
.with_set(set_fabrication)
.with_choices(FABRICATION_PROPERTIES);
pub static COPPER_LAYERS: PropertyDesc = PropertyDesc::new(
    "Copper Layers",
    PAD_GROUP,
    CLASS,
    PropType::Choice,
    get_copper_layers,
)
.with_set(set_copper_layers)
.with_choices(COPPER_LAYER_MODES);
pub static PAD_TO_DIE_LENGTH: PropertyDesc = PropertyDesc::new(
    "Pad To Die Length",
    PAD_GROUP,
    CLASS,
    PropType::Length,
    get_die_length,
)
.with_set(set_die_length)
.with_available(is_copper_pad, COPPER_PAD);
pub static CLEARANCE: PropertyDesc = PropertyDesc::new(
    "Clearance Override",
    OVERRIDES,
    CLASS,
    PropType::Length,
    get_clearance,
)
.with_set(set_clearance);
pub static SOLDERMASK_MARGIN: PropertyDesc = PropertyDesc::new(
    "Soldermask Margin Override",
    OVERRIDES,
    CLASS,
    PropType::Length,
    get_mask_margin,
)
.with_set(set_mask_margin);
pub static SOLDERPASTE_MARGIN: PropertyDesc = PropertyDesc::new(
    "Solderpaste Margin Override",
    OVERRIDES,
    CLASS,
    PropType::Length,
    get_paste_margin,
)
.with_set(set_paste_margin);
pub static SOLDERPASTE_RATIO: PropertyDesc = PropertyDesc::new(
    "Solderpaste Margin Ratio Override",
    OVERRIDES,
    CLASS,
    PropType::Ratio,
    get_paste_ratio,
)
.with_set(set_paste_ratio);
pub static ZONE_CONNECTION: PropertyDesc = PropertyDesc::new(
    "Zone Connection Style",
    OVERRIDES,
    CLASS,
    PropType::Choice,
    get_zone_connection,
)
.with_set(set_zone_connection)
.with_choices(ZONE_CONNECTIONS);
pub static THERMAL_SPOKE_WIDTH: PropertyDesc = PropertyDesc::new(
    "Thermal Relief Spoke Width",
    OVERRIDES,
    CLASS,
    PropType::Length,
    get_spoke_width,
)
.with_set(set_spoke_width);
pub static THERMAL_SPOKE_ANGLE: PropertyDesc = PropertyDesc::new(
    "Thermal Relief Spoke Angle",
    OVERRIDES,
    CLASS,
    PropType::Angle,
    get_spoke_angle,
)
.with_set(set_spoke_angle);
pub static THERMAL_GAP: PropertyDesc = PropertyDesc::new(
    "Thermal Relief Gap",
    OVERRIDES,
    CLASS,
    PropType::Length,
    get_thermal_gap,
)
.with_set(set_thermal_gap);

/// `BOARD_CONNECTED_ITEM`'s `Net`, as `PAD_DESC` overrides it: an unplated pad has none.
pub static NET: PropertyDesc = board_connected_item::NET.with_available(is_copper_pad, COPPER_PAD);

/// The properties `PAD_DESC` registers that are ported, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[
    &ORIENTATION,
    &PAD_TYPE,
    &PAD_SHAPE,
    &PAD_NUMBER,
    &PIN_NAME,
    &PIN_TYPE,
    &SIM_TYPE,
    &SIZE_X,
    &SIZE_Y,
    &CORNER_RADIUS_RATIO,
    &CORNER_RADIUS_SIZE,
    &HOLE_SHAPE,
    &HOLE_SIZE_X,
    &HOLE_SIZE_Y,
    &TOP_POST_MACHINING,
    &TOP_POST_MACHINING_SIZE,
    &TOP_COUNTERBORE_DEPTH,
    &TOP_COUNTERSINK_ANGLE,
    &BOTTOM_POST_MACHINING,
    &BOTTOM_POST_MACHINING_SIZE,
    &BOTTOM_COUNTERBORE_DEPTH,
    &BOTTOM_COUNTERSINK_ANGLE,
    &BACKDRILL_MODE,
    &BOTTOM_BACKDRILL_SIZE,
    &BOTTOM_BACKDRILL_LAYER,
    &TOP_BACKDRILL_SIZE,
    &TOP_BACKDRILL_LAYER,
    &FABRICATION_PROPERTY,
    &COPPER_LAYERS,
    &PAD_TO_DIE_LENGTH,
    &CLEARANCE,
    &SOLDERMASK_MARGIN,
    &SOLDERPASTE_MARGIN,
    &SOLDERPASTE_RATIO,
    &ZONE_CONNECTION,
    &THERMAL_SPOKE_WIDTH,
    &THERMAL_SPOKE_ANGLE,
    &THERMAL_GAP,
];

/// A pad's properties: `BOARD_ITEM`'s position, `BOARD_CONNECTED_ITEM`'s net (both classes'
/// `Layer` and `BOARD_ITEM`'s `Locked` are masked), then `PAD`'s own.
pub static TABLE: &[&PropertyDesc] = &[
    &board_item::POSITION_X,
    &board_item::POSITION_Y,
    &NET,
    &ORIENTATION,
    &PAD_TYPE,
    &PAD_SHAPE,
    &PAD_NUMBER,
    &PIN_NAME,
    &PIN_TYPE,
    &SIM_TYPE,
    &SIZE_X,
    &SIZE_Y,
    &CORNER_RADIUS_RATIO,
    &CORNER_RADIUS_SIZE,
    &HOLE_SHAPE,
    &HOLE_SIZE_X,
    &HOLE_SIZE_Y,
    &FABRICATION_PROPERTY,
    &COPPER_LAYERS,
    &PAD_TO_DIE_LENGTH,
    &TOP_POST_MACHINING,
    &TOP_POST_MACHINING_SIZE,
    &TOP_COUNTERBORE_DEPTH,
    &TOP_COUNTERSINK_ANGLE,
    &BOTTOM_POST_MACHINING,
    &BOTTOM_POST_MACHINING_SIZE,
    &BOTTOM_COUNTERBORE_DEPTH,
    &BOTTOM_COUNTERSINK_ANGLE,
    &BACKDRILL_MODE,
    &BOTTOM_BACKDRILL_SIZE,
    &BOTTOM_BACKDRILL_LAYER,
    &TOP_BACKDRILL_SIZE,
    &TOP_BACKDRILL_LAYER,
    &CLEARANCE,
    &SOLDERMASK_MARGIN,
    &SOLDERPASTE_MARGIN,
    &SOLDERPASTE_RATIO,
    &ZONE_CONNECTION,
    &THERMAL_SPOKE_WIDTH,
    &THERMAL_SPOKE_ANGLE,
    &THERMAL_GAP,
];

// `PAD_UTILS::CheckPad`.

/// `PAD_UTILS::GetPadAttributeString`.
fn attribute_string(attribute: PadAttrib) -> &'static str {
    match attribute {
        PadAttrib::Pth => "Through-hole",
        PadAttrib::Smd => "SMD",
        PadAttrib::Npth => "NPTH",
        PadAttrib::Conn => "Connector",
        PadAttrib::NonComponent => "Non-component",
    }
}

/// The errors of `checkPadLayer` for one of the padstack's layers.
fn check_pad_layer(p: &Pad, layer: PcbLayerId, t: Option<&TransformTrs>, errors: &mut Vec<String>) {
    let shape = p.shape(layer);
    let size = p.size(layer, t);
    // A custom pad's size is its bounding box, which a pad always has.
    if shape != PadShape::Custom && (size.x <= 0 || (size.y <= 0 && shape != PadShape::Circle)) {
        errors.push("Pad must have a positive size".into());
    }
    let drill = p.drill_size(t);
    // `IsOnCopperLayer`.
    let on_copper = p.layer_set().0 & LayerSet::all_cu_mask().0 != 0;
    if on_copper && drill.x > 0 {
        // The smallest hole a polygon can be built from: 4 IU.
        const MIN_DRILL_SIZE: i32 = 4;
        if drill.x <= MIN_DRILL_SIZE || drill.y <= MIN_DRILL_SIZE {
            errors.push(format!(
                "PTH pad hole size must be larger than {} mm",
                crate::value::number(f64::from(MIN_DRILL_SIZE) / lf_geom::IU_PER_MM)
            ));
        }
    }
    match shape {
        PadShape::RoundRect if p.padstack.round_rect_radius_ratio(layer) < 0.0 => {
            errors.push("negative corner radius is not allowed".into());
        }
        PadShape::ChamferedRect => {
            let ratio = p.padstack.chamfer_ratio(layer);
            if ratio < 0.0 {
                errors.push("negative corner chamfer is not allowed".into());
            } else if ratio > 50.0 {
                errors.push("corner chamfer is too large".into());
            }
        }
        PadShape::Trapezoid => {
            let delta = p.padstack.trapezoid_delta_size(layer);
            let size = p.padstack.size(layer);
            if (delta.x < 0 && delta.x < -size.y)
                || (delta.x > 0 && delta.x > size.y)
                || (delta.y < 0 && delta.y < -size.x)
                || (delta.y > 0 && delta.y > size.x)
            {
                errors.push("trapezoid delta is too large".into());
            }
        }
        _ => {}
    }
}

/// `PAD_UTILS::CheckPad` as the pad dialog runs it on OK: the checks it counts as errors
/// (`DRCE_PADSTACK_INVALID` and `DRCE_PAD_TH_WITH_NO_HOLE`) refuse the pad with KiCad's
/// message, several joined by `; `. Its warnings (`DRCE_PADSTACK`: a hole that leaves no
/// copper, mask or paste on the wrong side, a fabrication property that doesn't suit the type,
/// and the like) never refuse, and aren't checked.
///
/// The property setters don't call it, as KiCad's panel doesn't. A command calls it once per
/// pad, after it has set all of that pad's properties, so that a change that needs several
/// properties (`Pad Type` to through-hole, then `Hole Shape` and `Hole Size X`) is checked as
/// a whole.
pub fn check_pad(board: &Board, id: &ItemId, item: &BoardItem) -> Result<(), PropError> {
    let Some(p) = pad(item) else {
        return Ok(());
    };
    let t = transform(board, id);
    let t = t.as_ref();
    let mut errors = Vec::new();
    for layer in p.padstack.unique_layers() {
        check_pad_layer(p, layer, t, &mut errors);
    }
    let layers = p.layer_set();
    let drill = p.drill_size(t);
    let kind = attribute_string(p.attribute());
    match p.attribute() {
        PadAttrib::Npth | PadAttrib::Pth => {
            if drill.x <= 0 || (drill.y <= 0 && p.padstack.drill.shape == DrillShape::Oblong) {
                errors.push("Through hole pad has no hole.".into());
            }
        }
        PadAttrib::Conn | PadAttrib::Smd => {
            if drill.x > 0 || drill.y > 0 {
                errors.push(format!("{kind} pad has a hole"));
            }
        }
        PadAttrib::NonComponent => {
            if drill.x > 0 || drill.y > 0 {
                errors.push(format!("{kind} pad has a hole"));
            }
            let copper = LayerSet(layers.0 & LayerSet::all_cu_mask().0);
            if copper.count() == 0 {
                errors.push(format!("{kind} pad has no copper layers"));
            } else {
                let outer = copper.contains(PcbLayerId::F_CU) || copper.contains(PcbLayerId::B_CU);
                let tech = [
                    PcbLayerId::F_MASK,
                    PcbLayerId::B_MASK,
                    PcbLayerId::F_PASTE,
                    PcbLayerId::B_PASTE,
                ]
                .into_iter()
                .any(|l| layers.contains(l));
                if !outer && tech {
                    errors.push(format!(
                        "{kind} pad on an inner layer cannot have mask or paste layers"
                    ));
                }
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(PropError::BadValue(errors.join("; ")))
    }
}
