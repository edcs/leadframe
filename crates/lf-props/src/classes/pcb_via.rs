// Ported from KiCad: pcbnew/pcb_track.cpp (TRACK_VIA_DESC: the PCB_VIA part with its validators, PCB_VIA::ValidateViaParameters, SetTopLayer, SetBottomLayer, TopLayer, BottomLayer, the tenting, covering, plugging, capping and filling accessors, SanitizeLayers), pcbnew/pcb_track.h (PCB_VIA::SetViaType, SetFrontWidth, GetFrontWidth, SetDrill, SetIsNotFree, GetIsNotFree, the post-machining accessors) @ 97647cd
// Deliberate differences: A validator's refusal is the setter's `BadValue`, with KiCad's message. The net class's drill is the via's net's effective class's, from the project's classes once the board has them (see `net_class_drills`). A post-machining mode the file leaves unknown reads as unset. The backdrill properties are shared with pads (see backdrill.rs), and `Bottom Backdrill Must-Cut` and `Top Backdrill Must-Cut` don't take `null`.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PCB_VIA`'s properties, and the via table.

use lf_board::padstack::{DrillProps, PostMachiningMode, PostMachiningProps};
use lf_board::{Board, BoardItem, ItemId, PcbLayerId, Via, ViaType};

use crate::classes::pad::{PM_MODES, POST_MACHINING_MODES, as_decidegrees, decidegrees};
use crate::classes::{backdrill, board_connected_item, board_item};
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{PropValue, as_bool, as_text, choice, choice_name, length, size_iu};

const CLASS: &str = "PCB_VIA";
const BASIC: &str = board_item::BASIC;
const VIA_GROUP: &str = "Via Properties";
const BACKDRILL_GROUP: &str = "Backdrill";
const POST_MACHINING_GROUP: &str = "Post-machining";

/// `GEOMETRY_MIN_SIZE`: 0.001 mm.
const GEOMETRY_MIN_SIZE: i32 = 1_000;

/// `ENUM_MAP<VIATYPE>`.
pub const VIA_TYPES: &[&str] = &["Through", "Blind", "Buried", "Micro"];

fn via(item: &BoardItem) -> Option<&Via> {
    match item {
        BoardItem::Via(v) => Some(v),
        _ => None,
    }
}

fn via_mut(item: &mut BoardItem) -> Result<&mut Via, PropError> {
    match item {
        BoardItem::Via(v) => Ok(v),
        _ => Err(PropError::Unsupported("not a via".into())),
    }
}

fn read(item: &BoardItem, f: impl FnOnce(&Via) -> PropValue) -> PropValue {
    via(item).map_or(PropValue::Unset, f)
}

/// `PCB_VIA::GetDrillValue`, with the via's net's effective class.
fn drill_value(board: &Board, via: &Via) -> i32 {
    lf_board::effective_shape::via_drill_value(board, via, via.net.as_deref())
}

/// A layer as the validators pass it: none when it is undefined.
fn defined(layer: PcbLayerId) -> Option<PcbLayerId> {
    (layer != PcbLayerId::UNDEFINED).then_some(layer)
}

/// A backdrill as `ValidateViaParameters` takes it: its size, and the layers it starts and ends
/// on, each none when undefined.
type Backdrill = (i32, Option<PcbLayerId>, Option<PcbLayerId>);

/// The secondary or tertiary drill as the validators pass it: none when it has no size.
fn backdrill_of(drill: &DrillProps) -> Option<Backdrill> {
    (drill.size.x > 0).then_some((drill.size.x, defined(drill.start), defined(drill.end)))
}

/// `PCB_VIA::ValidateViaParameters`: KiCad's message when the diameter, drill, layers or
/// backdrills don't make a via. A layer that is none isn't checked, so the "must be defined"
/// messages only come from a layer passed as `UNDEFINED`. `secondary` and `tertiary` are the
/// backdrills a validator passes; the diameter's validator passes neither.
fn validate(
    board: &Board,
    diameter: i32,
    drill: i32,
    (start, end): (Option<PcbLayerId>, Option<PcbLayerId>),
    secondary: Option<Backdrill>,
    tertiary: Option<Backdrill>,
) -> Result<(), PropError> {
    let refuse = |m: &str| Err(PropError::BadValue(m.to_string()));
    if diameter < GEOMETRY_MIN_SIZE {
        return refuse("Via diameter is too small.");
    }
    if drill < GEOMETRY_MIN_SIZE {
        return refuse("Via drill is too small.");
    }
    if diameter <= drill {
        return refuse("Via hole size must be smaller than via diameter");
    }
    let count = board.layers.copper_layer_count();
    let check_layer = |layer: Option<PcbLayerId>, required: Option<&str>| {
        let Some(layer) = layer else {
            return Ok(());
        };
        if layer == PcbLayerId::UNDEFINED {
            return match required {
                Some(message) => refuse(message),
                None => Ok(()),
            };
        }
        if !layer.is_copper() {
            return refuse("Via layer must be a copper layer.");
        }
        if count > 0 && !layer.in_copper_stack(count) {
            return refuse("Via layer is outside the board stack.");
        }
        Ok(())
    };
    check_layer(start, Some("Via start layer must be defined."))?;
    check_layer(end, Some("Via end layer must be defined."))?;
    if start.is_some() && start == end {
        return refuse("Via start layer and end layer cannot be the same");
    }
    const FRONT: &str = "Front backdrill must-cut layer must be defined.";
    const BACK: &str = "Back backdrill must-cut layer must be defined.";
    if let Some((size, backdrill_start, backdrill_end)) = secondary {
        if size < drill {
            return refuse("Backdrill diameter is too small.");
        }
        check_layer(backdrill_start, None)?;
        let must_cut = if backdrill_start == Some(PcbLayerId::B_CU) {
            BACK
        } else {
            FRONT
        };
        check_layer(backdrill_end, Some(must_cut))?;
    }
    if let Some((size, backdrill_start, backdrill_end)) = tertiary {
        if size < drill {
            return refuse("Tertiary backdrill diameter is too small.");
        }
        check_layer(backdrill_start, None)?;
        let must_cut = if backdrill_start == Some(PcbLayerId::F_CU) {
            FRONT
        } else {
            BACK
        };
        check_layer(backdrill_end, Some(must_cut))?;
    }
    Ok(())
}

/// The check `viaDiameterPropertyValidator` makes of a diameter, which the via dialog makes
/// of each shape it edits.
pub fn check_via_diameter(board: &Board, via: &Via, diameter: i32) -> Result<(), PropError> {
    validate(
        board,
        diameter,
        drill_value(board, via),
        (
            defined(via.padstack.drill.start),
            defined(via.padstack.drill.end),
        ),
        None,
        None,
    )
}

fn get_auto_net(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |v| PropValue::Bool(!v.is_free))
}

/// `SetIsNotFree`.
fn set_auto_net(
    _: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let not_free = as_bool(&AUTO_NET, &v)?;
    via_mut(item)?.is_free = !not_free;
    Ok(())
}

/// `GetFrontWidth`.
fn get_diameter(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |v| length(v.width(PcbLayerId::F_CU)))
}

/// `viaDiameterPropertyValidator`, then `SetFrontWidth`.
fn set_diameter(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let diameter = size_iu(&DIAMETER, &v)?;
    let via = via_mut(item)?;
    let drill = drill_value(board, via);
    validate(
        board,
        diameter,
        drill,
        (
            defined(via.padstack.drill.start),
            defined(via.padstack.drill.end),
        ),
        None,
        None,
    )?;
    via.set_width(PcbLayerId::F_CU, diameter);
    Ok(())
}

/// `GetDrillValue`.
fn get_hole(board: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |v| length(drill_value(board, v)))
}

/// `viaDrillPropertyValidator`, then `SetDrill`.
fn set_hole(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let drill = size_iu(&HOLE, &v)?;
    let via = via_mut(item)?;
    validate(
        board,
        via.width(PcbLayerId::F_CU),
        drill,
        (
            defined(via.padstack.drill.start),
            defined(via.padstack.drill.end),
        ),
        backdrill_of(&via.padstack.secondary_drill),
        backdrill_of(&via.padstack.tertiary_drill),
    )?;
    via.set_drill(drill);
    Ok(())
}

/// `GetLayer`: the drill's start layer.
fn get_top(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |v| PropValue::Text(v.padstack.drill.start.name()))
}

/// `BottomLayer`: the drill's end layer.
fn get_bottom(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |v| PropValue::Text(v.padstack.drill.end.name()))
}

/// `viaStartLayerPropertyValidator`, then `SetTopLayer`, which keeps a via whose ends would
/// be one layer as it is.
fn set_top(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let layer = board_item::parse_layer(&LAYER_TOP, board, &v, board_item::layer(item))?;
    let via = via_mut(item)?;
    let end = via.padstack.drill.end;
    validate(
        board,
        via.width(PcbLayerId::F_CU),
        drill_value(board, via),
        (Some(layer), defined(end)),
        backdrill_of(&via.padstack.secondary_drill),
        None,
    )?;
    // `SetTopLayer`'s own refusal; `validate` has already refused equal ends, so this mirrors
    // KiCad rather than ever stopping anything.
    if layer != end {
        via.padstack.drill.start = layer;
        via.sanitize_layers(board.layers.copper_layer_count());
    }
    Ok(())
}

/// `viaEndLayerPropertyValidator`, then `SetBottomLayer`.
fn set_bottom(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let layer = board_item::parse_layer(
        &LAYER_BOTTOM,
        board,
        &v,
        via(item).map(|v| v.padstack.drill.end),
    )?;
    let via = via_mut(item)?;
    let start = via.padstack.drill.start;
    validate(
        board,
        via.width(PcbLayerId::F_CU),
        drill_value(board, via),
        (defined(start), Some(layer)),
        backdrill_of(&via.padstack.secondary_drill),
        None,
    )?;
    // `SetBottomLayer`'s own refusal, mirrored as `set_top`'s is.
    if layer != start {
        via.padstack.drill.end = layer;
        via.sanitize_layers(board.layers.copper_layer_count());
    }
    Ok(())
}

fn type_name(t: ViaType) -> &'static str {
    match t {
        ViaType::Through => VIA_TYPES[0],
        ViaType::Blind => VIA_TYPES[1],
        ViaType::Buried => VIA_TYPES[2],
        ViaType::Microvia => VIA_TYPES[3],
    }
}

fn get_type(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
    read(item, |v| PropValue::Text(type_name(v.via_type).into()))
}

/// `SetViaType`, which sanitizes the layers: a through via goes from F.Cu to B.Cu.
fn set_type(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let name = as_text(&VIA_TYPE, &v)?;
    let via_type = [
        ViaType::Through,
        ViaType::Blind,
        ViaType::Buried,
        ViaType::Microvia,
    ]
    .into_iter()
    .find(|t| type_name(*t) == name)
    .ok_or_else(|| {
        PropError::BadValue(format!("Via Type takes one of {}", VIA_TYPES.join(", ")))
    })?;
    let via = via_mut(item)?;
    via.via_type = via_type;
    via.sanitize_layers(board.layers.copper_layer_count());
    Ok(())
}

// Tenting, covering, plugging, capping and filling: each is a choice between the board's
// setting and a yes or a no, kept as an optional flag in the padstack.

/// `ENUM_MAP<TENTING_MODE>`.
pub const TENTING_MODES: &[&str] = &["From board stackup", "Tented", "Not tented"];
/// `ENUM_MAP<COVERING_MODE>`.
pub const COVERING_MODES: &[&str] = &["From board stackup", "Covered", "Not covered"];
/// `ENUM_MAP<PLUGGING_MODE>`.
pub const PLUGGING_MODES: &[&str] = &["From board stackup", "Plugged", "Not plugged"];
/// `ENUM_MAP<CAPPING_MODE>`.
pub const CAPPING_MODES: &[&str] = &["From board stackup", "Capped", "Not capped"];
/// `ENUM_MAP<FILLING_MODE>`.
pub const FILLING_MODES: &[&str] = &["From board stackup", "Filled", "Not filled"];
const FLAGS: [Option<bool>; 3] = [None, Some(true), Some(false)];

/// A getter and a setter for one of the padstack's optional flags, by its path.
macro_rules! flag_accessors {
    ($get:ident, $set:ident, $desc:ident, $names:ident, $($path:ident).+) => {
        fn $get(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
            via(item).map_or(PropValue::Unset, |v| {
                choice_name($names, &FLAGS, &v.padstack.$($path).+)
            })
        }

        fn $set(
            _: &Board,
            _: &ItemId,
            item: &mut BoardItem,
            v: PropValue,
            _: &ResolvedFrame,
        ) -> Result<(), PropError> {
            let value = choice(&$desc, &FLAGS, &v)?;
            via_mut(item)?.padstack.$($path).+ = value;
            Ok(())
        }
    };
}

flag_accessors!(
    get_front_tenting,
    set_front_tenting,
    FRONT_TENTING,
    TENTING_MODES,
    front_outer.has_solder_mask
);
flag_accessors!(
    get_back_tenting,
    set_back_tenting,
    BACK_TENTING,
    TENTING_MODES,
    back_outer.has_solder_mask
);
flag_accessors!(
    get_front_covering,
    set_front_covering,
    FRONT_COVERING,
    COVERING_MODES,
    front_outer.has_covering
);
flag_accessors!(
    get_back_covering,
    set_back_covering,
    BACK_COVERING,
    COVERING_MODES,
    back_outer.has_covering
);
flag_accessors!(
    get_front_plugging,
    set_front_plugging,
    FRONT_PLUGGING,
    PLUGGING_MODES,
    front_outer.has_plugging
);
flag_accessors!(
    get_back_plugging,
    set_back_plugging,
    BACK_PLUGGING,
    PLUGGING_MODES,
    back_outer.has_plugging
);
flag_accessors!(
    get_capping,
    set_capping,
    CAPPING,
    CAPPING_MODES,
    drill.is_capped
);
flag_accessors!(
    get_filling,
    set_filling,
    FILLING,
    FILLING_MODES,
    drill.is_filled
);

// Backdrill: the properties are shared with pads (see backdrill.rs); the rules are the via's.

/// `Backdrill Mode`'s rule: a through via, or any via that has a backdrill.
fn has_backdrill_mode(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    via(item).is_some_and(|v| {
        v.via_type == ViaType::Through
            || v.padstack.backdrill_mode() != lf_board::BackdrillMode::NoBackdrill
    })
}

fn has_bottom_backdrill(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    backdrill::has_side(item, false)
}

fn has_top_backdrill(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    backdrill::has_side(item, true)
}

// Post-machining of the front and the back.

fn machining(v: &Via, front: bool) -> &PostMachiningProps {
    if front {
        &v.padstack.front_post_machining
    } else {
        &v.padstack.back_post_machining
    }
}

fn machining_mut(item: &mut BoardItem, front: bool) -> Result<&mut PostMachiningProps, PropError> {
    let v = via_mut(item)?;
    Ok(if front {
        &mut v.padstack.front_post_machining
    } else {
        &mut v.padstack.back_post_machining
    })
}

fn machined(v: &Via, front: bool) -> Option<PostMachiningMode> {
    machining(v, front).mode
}

fn machined_with_size(item: &BoardItem, front: bool) -> bool {
    via(item).is_some_and(|v| {
        matches!(
            machined(v, front),
            Some(PostMachiningMode::Counterbore | PostMachiningMode::Countersink)
        )
    })
}

fn machined_as(item: &BoardItem, front: bool, mode: PostMachiningMode) -> bool {
    via(item).is_some_and(|v| machined(v, front) == Some(mode))
}

fn has_front_size(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    machined_with_size(item, true)
}
fn has_front_depth(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    machined_as(item, true, PostMachiningMode::Counterbore)
}
fn has_front_angle(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    machined_as(item, true, PostMachiningMode::Countersink)
}
fn has_back_size(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    machined_with_size(item, false)
}
fn has_back_depth(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    machined_as(item, false, PostMachiningMode::Counterbore)
}
fn has_back_angle(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    machined_as(item, false, PostMachiningMode::Countersink)
}

/// `GetFrontPostMachiningMode`, `GetBackPostMachiningMode`: none set is not post-machined.
fn read_mode(item: &BoardItem, front: bool) -> PropValue {
    via(item).map_or(PropValue::Unset, |v| {
        let mode = machining(v, front)
            .mode
            .unwrap_or(PostMachiningMode::NotPostMachined);
        choice_name(POST_MACHINING_MODES, &PM_MODES, &mode)
    })
}

fn write_mode(
    desc: &PropertyDesc,
    item: &mut BoardItem,
    v: &PropValue,
    front: bool,
) -> Result<(), PropError> {
    let mode = choice(desc, &PM_MODES, v)?;
    machining_mut(item, front)?.mode = Some(mode);
    Ok(())
}

/// A getter and a setter for one of a side's post-machining values.
macro_rules! machining_accessors {
    ($get:ident, $set:ident, $desc:ident, $front:expr, mode) => {
        fn $get(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
            read_mode(item, $front)
        }

        fn $set(
            _: &Board,
            _: &ItemId,
            item: &mut BoardItem,
            v: PropValue,
            _: &ResolvedFrame,
        ) -> Result<(), PropError> {
            write_mode(&$desc, item, &v, $front)
        }
    };
    ($get:ident, $set:ident, $desc:ident, $front:expr, angle) => {
        fn $get(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
            via(item).map_or(PropValue::Unset, |v| {
                decidegrees(machining(v, $front).angle)
            })
        }

        fn $set(
            _: &Board,
            _: &ItemId,
            item: &mut BoardItem,
            v: PropValue,
            _: &ResolvedFrame,
        ) -> Result<(), PropError> {
            let angle = as_decidegrees(&$desc, &v)?;
            machining_mut(item, $front)?.angle = angle;
            Ok(())
        }
    };
    ($get:ident, $set:ident, $desc:ident, $front:expr, $field:ident) => {
        fn $get(_: &Board, _: &ItemId, item: &BoardItem, _: &ResolvedFrame) -> PropValue {
            via(item).map_or(PropValue::Unset, |v| length(machining(v, $front).$field))
        }

        fn $set(
            _: &Board,
            _: &ItemId,
            item: &mut BoardItem,
            v: PropValue,
            _: &ResolvedFrame,
        ) -> Result<(), PropError> {
            let size = size_iu(&$desc, &v)?;
            machining_mut(item, $front)?.$field = size;
            Ok(())
        }
    };
}

machining_accessors!(
    get_front_mode,
    set_front_mode,
    FRONT_POST_MACHINING,
    true,
    mode
);
machining_accessors!(
    get_front_size,
    set_front_size,
    FRONT_POST_MACHINING_SIZE,
    true,
    size
);
machining_accessors!(
    get_front_depth,
    set_front_depth,
    FRONT_POST_MACHINING_DEPTH,
    true,
    depth
);
machining_accessors!(
    get_front_angle,
    set_front_angle,
    FRONT_POST_MACHINING_ANGLE,
    true,
    angle
);
machining_accessors!(
    get_back_mode,
    set_back_mode,
    BACK_POST_MACHINING,
    false,
    mode
);
machining_accessors!(
    get_back_size,
    set_back_size,
    BACK_POST_MACHINING_SIZE,
    false,
    size
);
machining_accessors!(
    get_back_depth,
    set_back_depth,
    BACK_POST_MACHINING_DEPTH,
    false,
    depth
);
machining_accessors!(
    get_back_angle,
    set_back_angle,
    BACK_POST_MACHINING_ANGLE,
    false,
    angle
);

pub static AUTO_NET: PropertyDesc = PropertyDesc::new(
    "Automatically Update Net",
    BASIC,
    CLASS,
    PropType::Bool,
    get_auto_net,
)
.with_set(set_auto_net);
pub static DIAMETER: PropertyDesc =
    PropertyDesc::new("Diameter", VIA_GROUP, CLASS, PropType::Length, get_diameter)
        .with_set(set_diameter);
pub static HOLE: PropertyDesc =
    PropertyDesc::new("Hole", VIA_GROUP, CLASS, PropType::Length, get_hole).with_set(set_hole);
pub static LAYER_TOP: PropertyDesc =
    PropertyDesc::new("Layer Top", VIA_GROUP, CLASS, PropType::Layer, get_top)
        .with_set(set_top)
        .with_copper_layers();
pub static LAYER_BOTTOM: PropertyDesc = PropertyDesc::new(
    "Layer Bottom",
    VIA_GROUP,
    CLASS,
    PropType::Layer,
    get_bottom,
)
.with_set(set_bottom)
.with_copper_layers();
pub static VIA_TYPE: PropertyDesc =
    PropertyDesc::new("Via Type", VIA_GROUP, CLASS, PropType::Choice, get_type)
        .with_set(set_type)
        .with_choices(VIA_TYPES);

macro_rules! flag_desc {
    ($name:ident, $title:literal, $get:ident, $set:ident, $names:ident) => {
        pub static $name: PropertyDesc =
            PropertyDesc::new($title, VIA_GROUP, CLASS, PropType::Choice, $get)
                .with_set($set)
                .with_choices($names);
    };
}

flag_desc!(
    FRONT_TENTING,
    "Front Tenting",
    get_front_tenting,
    set_front_tenting,
    TENTING_MODES
);
flag_desc!(
    BACK_TENTING,
    "Back Tenting",
    get_back_tenting,
    set_back_tenting,
    TENTING_MODES
);
flag_desc!(
    FRONT_COVERING,
    "Front Covering",
    get_front_covering,
    set_front_covering,
    COVERING_MODES
);
flag_desc!(
    BACK_COVERING,
    "Back Covering",
    get_back_covering,
    set_back_covering,
    COVERING_MODES
);
flag_desc!(
    FRONT_PLUGGING,
    "Front Plugging",
    get_front_plugging,
    set_front_plugging,
    PLUGGING_MODES
);
flag_desc!(
    BACK_PLUGGING,
    "Back Plugging",
    get_back_plugging,
    set_back_plugging,
    PLUGGING_MODES
);
flag_desc!(CAPPING, "Capping", get_capping, set_capping, CAPPING_MODES);
flag_desc!(FILLING, "Filling", get_filling, set_filling, FILLING_MODES);

const BACKDRILL_MODE_RULE: &str = "the via is a through via, or has a backdrill";
const BOTTOM_BACKDRILL_RULE: &str = "the backdrill mode includes the bottom";
const TOP_BACKDRILL_RULE: &str = "the backdrill mode includes the top";

pub static BACKDRILL_MODE: PropertyDesc = PropertyDesc {
    group: BACKDRILL_GROUP,
    class: CLASS,
    ..backdrill::MODE
}
.with_available(has_backdrill_mode, BACKDRILL_MODE_RULE);
pub static BOTTOM_BACKDRILL_SIZE: PropertyDesc = PropertyDesc {
    group: BACKDRILL_GROUP,
    class: CLASS,
    ..backdrill::BOTTOM_SIZE
}
.with_available(has_bottom_backdrill, BOTTOM_BACKDRILL_RULE);
pub static BOTTOM_BACKDRILL_LAYER: PropertyDesc = PropertyDesc {
    group: BACKDRILL_GROUP,
    class: CLASS,
    ..backdrill::BOTTOM_LAYER
}
.with_available(has_bottom_backdrill, BOTTOM_BACKDRILL_RULE);
pub static TOP_BACKDRILL_SIZE: PropertyDesc = PropertyDesc {
    group: BACKDRILL_GROUP,
    class: CLASS,
    ..backdrill::TOP_SIZE
}
.with_available(has_top_backdrill, TOP_BACKDRILL_RULE);
pub static TOP_BACKDRILL_LAYER: PropertyDesc = PropertyDesc {
    group: BACKDRILL_GROUP,
    class: CLASS,
    ..backdrill::TOP_LAYER
}
.with_available(has_top_backdrill, TOP_BACKDRILL_RULE);

const FRONT_SIZE_RULE: &str = "the front is counterbored or countersunk";
const FRONT_DEPTH_RULE: &str = "the front is counterbored";
const FRONT_ANGLE_RULE: &str = "the front is countersunk";
const BACK_SIZE_RULE: &str = "the back is counterbored or countersunk";
const BACK_DEPTH_RULE: &str = "the back is counterbored";
const BACK_ANGLE_RULE: &str = "the back is countersunk";

pub static FRONT_POST_MACHINING: PropertyDesc = PropertyDesc::new(
    "Front Post-machining",
    POST_MACHINING_GROUP,
    CLASS,
    PropType::Choice,
    get_front_mode,
)
.with_set(set_front_mode)
.with_choices(POST_MACHINING_MODES);
pub static FRONT_POST_MACHINING_SIZE: PropertyDesc = PropertyDesc::new(
    "Front Post-machining Size",
    POST_MACHINING_GROUP,
    CLASS,
    PropType::Length,
    get_front_size,
)
.with_set(set_front_size)
.with_available(has_front_size, FRONT_SIZE_RULE);
pub static FRONT_POST_MACHINING_DEPTH: PropertyDesc = PropertyDesc::new(
    "Front Post-machining Depth",
    POST_MACHINING_GROUP,
    CLASS,
    PropType::Length,
    get_front_depth,
)
.with_set(set_front_depth)
.with_available(has_front_depth, FRONT_DEPTH_RULE);
pub static FRONT_POST_MACHINING_ANGLE: PropertyDesc = PropertyDesc::new(
    "Front Post-machining Angle",
    POST_MACHINING_GROUP,
    CLASS,
    PropType::Angle,
    get_front_angle,
)
.with_set(set_front_angle)
.with_available(has_front_angle, FRONT_ANGLE_RULE);
pub static BACK_POST_MACHINING: PropertyDesc = PropertyDesc::new(
    "Back Post-machining",
    POST_MACHINING_GROUP,
    CLASS,
    PropType::Choice,
    get_back_mode,
)
.with_set(set_back_mode)
.with_choices(POST_MACHINING_MODES);
pub static BACK_POST_MACHINING_SIZE: PropertyDesc = PropertyDesc::new(
    "Back Post-machining Size",
    POST_MACHINING_GROUP,
    CLASS,
    PropType::Length,
    get_back_size,
)
.with_set(set_back_size)
.with_available(has_back_size, BACK_SIZE_RULE);
pub static BACK_POST_MACHINING_DEPTH: PropertyDesc = PropertyDesc::new(
    "Back Post-machining Depth",
    POST_MACHINING_GROUP,
    CLASS,
    PropType::Length,
    get_back_depth,
)
.with_set(set_back_depth)
.with_available(has_back_depth, BACK_DEPTH_RULE);
pub static BACK_POST_MACHINING_ANGLE: PropertyDesc = PropertyDesc::new(
    "Back Post-machining Angle",
    POST_MACHINING_GROUP,
    CLASS,
    PropType::Angle,
    get_back_angle,
)
.with_set(set_back_angle)
.with_available(has_back_angle, BACK_ANGLE_RULE);

/// The properties `TRACK_VIA_DESC` registers for `PCB_VIA` that are ported, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[
    &AUTO_NET,
    &DIAMETER,
    &HOLE,
    &LAYER_TOP,
    &LAYER_BOTTOM,
    &VIA_TYPE,
    &FRONT_TENTING,
    &BACK_TENTING,
    &FRONT_COVERING,
    &BACK_COVERING,
    &FRONT_PLUGGING,
    &BACK_PLUGGING,
    &CAPPING,
    &FILLING,
    &BACKDRILL_MODE,
    &BOTTOM_BACKDRILL_SIZE,
    &BOTTOM_BACKDRILL_LAYER,
    &TOP_BACKDRILL_SIZE,
    &TOP_BACKDRILL_LAYER,
    &FRONT_POST_MACHINING,
    &FRONT_POST_MACHINING_SIZE,
    &FRONT_POST_MACHINING_DEPTH,
    &FRONT_POST_MACHINING_ANGLE,
    &BACK_POST_MACHINING,
    &BACK_POST_MACHINING_SIZE,
    &BACK_POST_MACHINING_DEPTH,
    &BACK_POST_MACHINING_ANGLE,
];

/// A via's properties. `BOARD_CONNECTED_ITEM`'s `Layer` is masked: a via names its two ends.
pub static TABLE: &[&PropertyDesc] = &[
    &board_item::POSITION_X,
    &board_item::POSITION_Y,
    &board_item::LOCKED,
    &board_connected_item::NET,
    &AUTO_NET,
    &DIAMETER,
    &HOLE,
    &LAYER_TOP,
    &LAYER_BOTTOM,
    &VIA_TYPE,
    &FRONT_TENTING,
    &BACK_TENTING,
    &FRONT_COVERING,
    &BACK_COVERING,
    &FRONT_PLUGGING,
    &BACK_PLUGGING,
    &CAPPING,
    &FILLING,
    &BACKDRILL_MODE,
    &BOTTOM_BACKDRILL_SIZE,
    &BOTTOM_BACKDRILL_LAYER,
    &TOP_BACKDRILL_SIZE,
    &TOP_BACKDRILL_LAYER,
    &FRONT_POST_MACHINING,
    &FRONT_POST_MACHINING_SIZE,
    &FRONT_POST_MACHINING_DEPTH,
    &FRONT_POST_MACHINING_ANGLE,
    &BACK_POST_MACHINING,
    &BACK_POST_MACHINING_SIZE,
    &BACK_POST_MACHINING_DEPTH,
    &BACK_POST_MACHINING_ANGLE,
];
