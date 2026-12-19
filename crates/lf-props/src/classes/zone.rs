// Ported from KiCad: pcbnew/zone.cpp (ZONE_DESC, SetLayer, SetFillMode), pcbnew/zone.h (SetAssignedPriority, SetZoneName, SetLocalClearance, GetLocalClearance, SetMinThickness, SetPadConnection, SetThermalReliefGap, SetThermalReliefSpokeWidth, SetHatchThickness, SetHatchGap, SetHatchOrientation, SetHatchSmoothingLevel, SetHatchSmoothingValue, SetHatchHoleMinArea, SetThievingPattern, SetThievingElementSize, SetThievingGap, SetThievingLineWidth, SetThievingStagger, SetThievingOrientation, SetIslandRemovalMode, SetMinIslandArea, SetDoNotAllow*, SetPlacementArea*), common/properties/property_validators.h (RangeIntValidator, PositiveIntValidator, PositiveRatioValidator) @ 2608f6001b
// Deliberate differences: a change that the fill depends on keeps the stored fill and marks it stale (`Zone::fill_stale`), as KiCad keeps it with automatic refill off and flags it (`SetNeedRefill`); `Locked`, `Name`, the keep-outs and the placement settings leave the fill as it is. Changing the layer of a thieving zone empties its fill, as `SetLayerSet` does. `Position X` and `Position Y` are hidden from KiCad's panel, so they wait with the other hidden properties (see desc_pending.toml), as do the teardrop properties. `Minimum Island Area` is an area in square millimetres.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `ZONE`'s properties, and the zone table.

use lf_board::{
    Board, BoardItem, IslandRemovalMode, ItemId, PlacementSource, ThievingPattern, Zone,
    ZoneConnection, ZoneFillMode,
};
use lf_geom::{EdaAngle, IU_PER_MM, mm_to_iu};

use crate::classes::board_connected_item;
use crate::classes::board_item::{self, BASIC, layer_value, parse_layer};
use crate::desc::{PropError, PropType, PropertyDesc};
use crate::frame::ResolvedFrame;
use crate::value::{
    PropValue, angle, area, area_iu, as_angle, as_bool, as_number, as_text, choice, choice_name,
    length, length_iu, optional_length, optional_length_iu,
};

const CLASS: &str = "ZONE";
const KEEPOUT: &str = "Keepout";
const PLACEMENT: &str = "Placement";
const FILL: &str = "Fill Style";
const ELECTRICAL: &str = "Electrical";

/// `ZONE_CLEARANCE_MAX_VALUE_MM`.
const CLEARANCE_MAX_MM: f64 = 100.0;
/// `ZONE_THICKNESS_MIN_VALUE_MM`.
const THICKNESS_MIN_MM: f64 = 0.025;

/// `ENUM_MAP<ZONE_FILL_MODE>`.
pub const FILL_MODES: &[&str] = &["Solid fill", "Hatch pattern", "Copper thieving"];
const FILL_MODE_VALUES: &[ZoneFillMode] = &[
    ZoneFillMode::Polygons,
    ZoneFillMode::HatchPattern,
    ZoneFillMode::CopperThieving,
];
/// `ENUM_MAP<THIEVING_PATTERN>`.
pub const THIEVING_PATTERNS: &[&str] = &["Dots", "Squares", "Hatch"];
const THIEVING_PATTERN_VALUES: &[ThievingPattern] = &[
    ThievingPattern::Dots,
    ThievingPattern::Squares,
    ThievingPattern::Hatch,
];
/// `ENUM_MAP<ISLAND_REMOVAL_MODE>`.
pub const ISLAND_MODES: &[&str] = &["Always", "Never", "Below area limit"];
const ISLAND_MODE_VALUES: &[IslandRemovalMode] = &[
    IslandRemovalMode::Always,
    IslandRemovalMode::Never,
    IslandRemovalMode::Area,
];
/// `ENUM_MAP<PLACEMENT_SOURCE_T>`.
pub const PLACEMENT_SOURCES: &[&str] = &["Sheet Name", "Component Class", "Group", "Design Block"];
const PLACEMENT_SOURCE_VALUES: &[PlacementSource] = &[
    PlacementSource::Sheetname,
    PlacementSource::ComponentClass,
    PlacementSource::GroupPlacement,
    PlacementSource::DesignBlock,
];
/// `ENUM_MAP<ZONE_CONNECTION>`. A zone can't take `Inherited`.
pub const PAD_CONNECTIONS: &[&str] = &[
    "Inherited",
    "None",
    "Thermal reliefs",
    "Solid",
    "Thermal reliefs for PTH",
];
const PAD_CONNECTION_VALUES: &[Option<ZoneConnection>] = &[
    None,
    Some(ZoneConnection::None),
    Some(ZoneConnection::Thermal),
    Some(ZoneConnection::Full),
    Some(ZoneConnection::ThtThermal),
];

fn zone(item: &BoardItem) -> Option<&Zone> {
    match item {
        BoardItem::Zone(z) => Some(z),
        _ => None,
    }
}

fn read(item: &BoardItem, f: impl FnOnce(&Zone) -> PropValue) -> PropValue {
    zone(item).map_or(PropValue::Unset, f)
}

fn zone_mut(item: &mut BoardItem) -> Result<&mut Zone, PropError> {
    match item {
        BoardItem::Zone(z) => Ok(z),
        _ => Err(board_item::unported(item)),
    }
}

/// A setter of a setting the fill depends on: a change keeps the fill and marks it stale, as
/// KiCad's setters flag a refill only when the value changes.
macro_rules! fill_setter {
    ($name:ident, |$z:ident, $v:ident, $frame:ident| $body:block) => {
        #[allow(unused_variables)]
        fn $name(
            _: &Board,
            _: &ItemId,
            item: &mut BoardItem,
            $v: PropValue,
            $frame: &ResolvedFrame,
        ) -> Result<(), PropError> {
            let $z = zone_mut(item)?;
            let before = $z.clone();
            $body
            mark_stale($z, &before);
            Ok(())
        }
    };
}

/// Marks the fill stale when the zone changed.
fn mark_stale(z: &mut Zone, before: &Zone) {
    if *z != *before {
        z.fill_stale = true;
    }
}

/// A setter of a setting the fill doesn't depend on.
macro_rules! plain_setter {
    ($name:ident, |$z:ident, $v:ident| $body:block) => {
        fn $name(
            _: &Board,
            _: &ItemId,
            item: &mut BoardItem,
            $v: PropValue,
            _: &ResolvedFrame,
        ) -> Result<(), PropError> {
            let $z = zone_mut(item)?;
            $body
            Ok(())
        }
    };
}

macro_rules! getter {
    ($name:ident, |$z:ident, $frame:ident| $body:expr) => {
        #[allow(unused_variables)]
        fn $name(_: &Board, _: &ItemId, item: &BoardItem, $frame: &ResolvedFrame) -> PropValue {
            read(item, |$z| $body)
        }
    };
}

fn too_small(desc: &PropertyDesc, min_iu: i32) -> PropError {
    PropError::BadValue(format!(
        "{}: Value must be greater than or equal to {} mm",
        desc.name,
        crate::value::number(f64::from(min_iu) / IU_PER_MM)
    ))
}

fn too_large(desc: &PropertyDesc, max_iu: i32) -> PropError {
    PropError::BadValue(format!(
        "{}: Value must be less than or equal to {} mm",
        desc.name,
        crate::value::number(f64::from(max_iu) / IU_PER_MM)
    ))
}

/// `PositiveIntValidator`.
fn positive(desc: &PropertyDesc, v: &PropValue) -> Result<i32, PropError> {
    let iu = length_iu(desc, v)?;
    if iu < 0 {
        return Err(too_small(desc, 0));
    }
    Ok(iu)
}

/// `atLeastMinWidthValidator`.
fn at_least_min_width(desc: &PropertyDesc, z: &Zone, v: &PropValue) -> Result<i32, PropError> {
    let iu = length_iu(desc, v)?;
    if iu < z.min_thickness {
        return Err(PropError::BadValue(format!(
            "{}: Cannot be less than zone minimum width",
            desc.name
        )));
    }
    Ok(iu)
}

/// A whole number for an integer property.
fn integer(desc: &PropertyDesc, v: &PropValue, min: f64, max: f64) -> Result<f64, PropError> {
    let n = as_number(desc, v)?;
    if n.fract() != 0.0 || !(min..=max).contains(&n) {
        return Err(PropError::BadValue(format!(
            "{} takes an integer from {min} to {max}",
            desc.name
        )));
    }
    Ok(n)
}

// Availability and writeability.

/// `isCopperZone`.
fn is_copper_zone(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    zone(item).is_some_and(|z| !z.is_rule_area && z.first_layer().is_copper())
}

/// `isNonThievingCopperZone`.
fn is_non_thieving_copper_zone(b: &Board, id: &ItemId, item: &BoardItem) -> bool {
    is_copper_zone(b, id, item) && zone(item).is_some_and(|z| !z.is_copper_thieving())
}

/// `isRuleArea`.
fn is_rule_area(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    zone(item).is_some_and(|z| z.is_rule_area)
}

fn is_placement_area(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    zone(item).is_some_and(|z| z.is_rule_area && z.placement_area_enabled)
}

/// `isHatchedFill`.
fn is_hatched_fill(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    zone(item).is_some_and(|z| z.fill_mode() == ZoneFillMode::HatchPattern)
}

/// `isThievingFill`.
fn is_thieving_fill(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    zone(item).is_some_and(Zone::is_copper_thieving)
}

/// `isThievingHatch`.
fn is_thieving_hatch(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    zone(item)
        .is_some_and(|z| z.is_copper_thieving() && z.thieving.pattern == ThievingPattern::Hatch)
}

/// `isThievingNonHatch`.
fn is_thieving_non_hatch(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    zone(item)
        .is_some_and(|z| z.is_copper_thieving() && z.thieving.pattern != ThievingPattern::Hatch)
}

/// `isAreaBasedIslandRemoval`.
fn is_area_based_island_removal(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    zone(item).is_some_and(|z| z.island_removal_mode == IslandRemovalMode::Area)
}

// The basic properties.

getter!(get_layer, |z, _f| layer_value(Some(z.layer())));

/// `ZONE::SetLayer`: a change empties the fill, as `SetLayerSet` does.
fn set_layer(
    board: &Board,
    _: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    _: &ResolvedFrame,
) -> Result<(), PropError> {
    let layer = parse_layer(&LAYER, board, &v, false, board_item::layer(item))?;
    let z = zone_mut(item)?;
    let before = z.clone();
    z.set_layer(layer);
    mark_stale(z, &before);
    Ok(())
}

/// `BOARD_CONNECTED_ITEM`'s net setter, then the fill is stale.
fn set_net(
    board: &Board,
    id: &ItemId,
    item: &mut BoardItem,
    v: PropValue,
    frame: &ResolvedFrame,
) -> Result<(), PropError> {
    let before = zone_mut(item)?.clone();
    (board_connected_item::NET.set.expect("Net has a setter"))(board, id, item, v, frame)?;
    mark_stale(zone_mut(item)?, &before);
    Ok(())
}

getter!(get_priority, |z, _f| PropValue::Number(f64::from(
    z.priority
)));
fill_setter!(set_priority, |z, v, _f| {
    z.priority = integer(&PRIORITY, &v, 0.0, f64::from(u32::MAX))? as u32;
});

getter!(get_name, |z, _f| PropValue::Text(z.name.clone()));
plain_setter!(set_name, |z, v| {
    z.name = as_text(&NAME, &v)?.to_string();
});

// Keep-outs.

macro_rules! keepout {
    ($get:ident, $set:ident, $desc:ident, $field:ident) => {
        getter!($get, |z, _f| PropValue::Bool(z.$field));
        plain_setter!($set, |z, v| {
            z.$field = as_bool(&$desc, &v)?;
        });
    };
}

keepout!(get_kt, set_kt, KEEP_OUT_TRACKS, do_not_allow_tracks);
keepout!(get_kv, set_kv, KEEP_OUT_VIAS, do_not_allow_vias);
keepout!(get_kp, set_kp, KEEP_OUT_PADS, do_not_allow_pads);
keepout!(get_kz, set_kz, KEEP_OUT_ZONE_FILLS, do_not_allow_zone_fills);
keepout!(get_kf, set_kf, KEEP_OUT_FOOTPRINTS, do_not_allow_footprints);

// Placement.

getter!(get_enable, |z, _f| PropValue::Bool(
    z.placement_area_enabled
));
plain_setter!(set_enable, |z, v| {
    z.placement_area_enabled = as_bool(&ENABLE, &v)?;
});
getter!(get_source_type, |z, _f| choice_name(
    PLACEMENT_SOURCES,
    PLACEMENT_SOURCE_VALUES,
    &z.placement_area_source_type
));
plain_setter!(set_source_type, |z, v| {
    z.placement_area_source_type = choice(&SOURCE_TYPE, PLACEMENT_SOURCE_VALUES, &v)?;
});
getter!(get_source_name, |z, _f| PropValue::Text(
    z.placement_area_source.clone()
));
plain_setter!(set_source_name, |z, v| {
    z.placement_area_source = as_text(&SOURCE_NAME, &v)?.to_string();
});

// The fill style.

getter!(get_fill_mode, |z, _f| choice_name(
    FILL_MODES,
    FILL_MODE_VALUES,
    &z.fill_mode()
));
// `SetFillMode`: a thieving zone drops its net and keeps one layer.
fill_setter!(set_fill_mode, |z, v, _f| {
    z.set_fill_mode(choice(&FILL_MODE, FILL_MODE_VALUES, &v)?);
});

getter!(get_hatch_orientation, |z, frame| angle(
    frame,
    z.hatch_orientation
));
fill_setter!(set_hatch_orientation, |z, v, frame| {
    z.hatch_orientation = as_angle(&HATCH_ORIENTATION, frame, &v)?;
});

getter!(get_hatch_width, |z, _f| length(z.hatch_thickness));
fill_setter!(set_hatch_width, |z, v, _f| {
    z.hatch_thickness = at_least_min_width(&HATCH_WIDTH, z, &v)?;
});

getter!(get_hatch_gap, |z, _f| length(z.hatch_gap));
fill_setter!(set_hatch_gap, |z, v, _f| {
    z.hatch_gap = at_least_min_width(&HATCH_GAP, z, &v)?;
});

getter!(get_hatch_hole_ratio, |z, _f| PropValue::Number(
    z.hatch_hole_min_area
));
// `PositiveRatioValidator`.
fill_setter!(set_hatch_hole_ratio, |z, v, _f| {
    let ratio = as_number(&HATCH_HOLE_RATIO, &v)?;
    if !(0.0..=1.0).contains(&ratio) {
        return Err(PropError::BadValue(format!(
            "{}: Value must be between 0 and 1",
            HATCH_HOLE_RATIO.name
        )));
    }
    z.hatch_hole_min_area = ratio;
});

getter!(get_smoothing_effort, |z, _f| PropValue::Number(f64::from(
    z.hatch_smoothing_level
)));
fill_setter!(set_smoothing_effort, |z, v, _f| {
    z.hatch_smoothing_level = integer(
        &SMOOTHING_EFFORT,
        &v,
        f64::from(i32::MIN),
        f64::from(i32::MAX),
    )? as i32;
});

getter!(get_smoothing_amount, |z, _f| PropValue::Number(
    z.hatch_smoothing_value
));
fill_setter!(set_smoothing_amount, |z, v, _f| {
    let n = as_number(&SMOOTHING_AMOUNT, &v)?;
    if !n.is_finite() {
        return Err(PropError::BadValue(
            "Smoothing Amount takes a finite number".into(),
        ));
    }
    z.hatch_smoothing_value = n;
});

getter!(get_thieving_pattern, |z, _f| choice_name(
    THIEVING_PATTERNS,
    THIEVING_PATTERN_VALUES,
    &z.thieving.pattern
));
fill_setter!(set_thieving_pattern, |z, v, _f| {
    z.thieving.pattern = choice(&THIEVING_PATTERN, THIEVING_PATTERN_VALUES, &v)?;
});

getter!(get_thieving_element_size, |z, _f| length(
    z.thieving.element_size
));
fill_setter!(set_thieving_element_size, |z, v, _f| {
    z.thieving.element_size = positive(&THIEVING_ELEMENT_SIZE, &v)?;
});

getter!(get_thieving_gap, |z, _f| length(z.thieving.gap));
fill_setter!(set_thieving_gap, |z, v, _f| {
    z.thieving.gap = positive(&THIEVING_GAP, &v)?;
});

getter!(get_thieving_line_width, |z, _f| length(
    z.thieving.line_width
));
fill_setter!(set_thieving_line_width, |z, v, _f| {
    z.thieving.line_width = positive(&THIEVING_LINE_WIDTH, &v)?;
});

getter!(get_thieving_stagger, |z, _f| PropValue::Bool(
    z.thieving.stagger
));
fill_setter!(set_thieving_stagger, |z, v, _f| {
    z.thieving.stagger = as_bool(&THIEVING_STAGGER, &v)?;
});

getter!(get_thieving_orientation, |z, frame| angle(
    frame,
    z.thieving.orientation
));
// `EDA_ORIENTATION`: normalised, and never `-0`.
fill_setter!(set_thieving_orientation, |z, v, frame| {
    let mut a = as_angle(&THIEVING_ORIENTATION, frame, &v)?.normalized();
    if a.0 == 0.0 {
        a = EdaAngle::ANGLE_0;
    }
    z.thieving.orientation = a;
});

getter!(get_remove_islands, |z, _f| choice_name(
    ISLAND_MODES,
    ISLAND_MODE_VALUES,
    &z.island_removal_mode
));
fill_setter!(set_remove_islands, |z, v, _f| {
    z.island_removal_mode = choice(&REMOVE_ISLANDS, ISLAND_MODE_VALUES, &v)?;
});

getter!(get_min_island_area, |z, _f| area(z.min_island_area));
fill_setter!(set_min_island_area, |z, v, _f| {
    z.min_island_area = area_iu(&MIN_ISLAND_AREA, &v)?;
});

// The electrical properties.

// `GetLocalClearance()`: none for a rule area.
getter!(get_clearance, |z, _f| optional_length(
    (!z.is_rule_area).then_some(z.zone_clearance)
));
// `RangeIntValidator< 0, ZONE_CLEARANCE_MAX >`, then `SetLocalClearance`: none is zero.
fill_setter!(set_clearance, |z, v, _f| {
    let clearance = optional_length_iu(&CLEARANCE, &v)?.unwrap_or(0);
    let max = mm_to_iu(CLEARANCE_MAX_MM);
    if clearance > max {
        return Err(too_large(&CLEARANCE, max));
    }
    if clearance < 0 {
        return Err(too_small(&CLEARANCE, 0));
    }
    z.zone_clearance = clearance;
});

getter!(get_min_width, |z, _f| length(z.min_thickness));
// `RangeIntValidator< ZONE_THICKNESS_MIN, INT_MAX >`, then `SetMinThickness`, which keeps
// the hatch and the thieving lines at least as wide.
fill_setter!(set_min_width, |z, v, _f| {
    let width = length_iu(&MIN_WIDTH, &v)?;
    let min = mm_to_iu(THICKNESS_MIN_MM);
    if width < min {
        return Err(too_small(&MIN_WIDTH, min));
    }
    z.min_thickness = width;
    z.hatch_thickness = z.hatch_thickness.max(width);
    z.hatch_gap = z.hatch_gap.max(width);
    z.thieving.line_width = z.thieving.line_width.max(width);
});

getter!(get_pad_connections, |z, _f| choice_name(
    PAD_CONNECTIONS,
    PAD_CONNECTION_VALUES,
    &Some(z.pad_connection)
));
fill_setter!(set_pad_connections, |z, v, _f| {
    match choice(&PAD_CONNECTIONS_PROP, PAD_CONNECTION_VALUES, &v)? {
        Some(c) => z.pad_connection = c,
        None => {
            return Err(PropError::BadValue(
                "Pad Connections: a zone can't inherit its pad connection".into(),
            ));
        }
    }
});

getter!(get_relief_gap, |z, _f| length(z.thermal_relief_gap));
fill_setter!(set_relief_gap, |z, v, _f| {
    z.thermal_relief_gap = positive(&THERMAL_RELIEF_GAP, &v)?;
});

getter!(get_spoke_width, |z, _f| length(
    z.thermal_relief_spoke_width
));
fill_setter!(set_spoke_width, |z, v, _f| {
    z.thermal_relief_spoke_width = at_least_min_width(&THERMAL_RELIEF_SPOKE_WIDTH, z, &v)?;
});

/// Replaces `BOARD_CONNECTED_ITEM`'s `Layer`: shown for a thieving zone only, as any other
/// zone has a layer set.
pub static LAYER: PropertyDesc =
    PropertyDesc::new("Layer", BASIC, CLASS, PropType::Layer, get_layer)
        .with_set(set_layer)
        .with_available(is_thieving_fill, "the zone is a copper thieving zone");
/// `BOARD_CONNECTED_ITEM`'s `Net`, shown for a copper zone that isn't a thieving one.
pub static NET: PropertyDesc = PropertyDesc {
    available: is_non_thieving_copper_zone,
    shown_when: Some("the zone is a copper zone that isn't a thieving one"),
    set: Some(set_net),
    ..board_connected_item::NET
};
pub static PRIORITY: PropertyDesc =
    PropertyDesc::new("Priority", BASIC, CLASS, PropType::Int, get_priority)
        .with_set(set_priority)
        .with_available(is_copper_zone, "the zone is a copper zone");
pub static NAME: PropertyDesc =
    PropertyDesc::new("Name", BASIC, CLASS, PropType::Text, get_name).with_set(set_name);

pub static KEEP_OUT_TRACKS: PropertyDesc =
    PropertyDesc::new("Keep Out Tracks", KEEPOUT, CLASS, PropType::Bool, get_kt)
        .with_set(set_kt)
        .with_available(is_rule_area, "the zone is a rule area");
pub static KEEP_OUT_VIAS: PropertyDesc =
    PropertyDesc::new("Keep Out Vias", KEEPOUT, CLASS, PropType::Bool, get_kv)
        .with_set(set_kv)
        .with_available(is_rule_area, "the zone is a rule area");
pub static KEEP_OUT_PADS: PropertyDesc =
    PropertyDesc::new("Keep Out Pads", KEEPOUT, CLASS, PropType::Bool, get_kp)
        .with_set(set_kp)
        .with_available(is_rule_area, "the zone is a rule area");
pub static KEEP_OUT_ZONE_FILLS: PropertyDesc = PropertyDesc::new(
    "Keep Out Zone Fills",
    KEEPOUT,
    CLASS,
    PropType::Bool,
    get_kz,
)
.with_set(set_kz)
.with_available(is_rule_area, "the zone is a rule area");
pub static KEEP_OUT_FOOTPRINTS: PropertyDesc = PropertyDesc::new(
    "Keep Out Footprints",
    KEEPOUT,
    CLASS,
    PropType::Bool,
    get_kf,
)
.with_set(set_kf)
.with_available(is_rule_area, "the zone is a rule area");

pub static ENABLE: PropertyDesc =
    PropertyDesc::new("Enable", PLACEMENT, CLASS, PropType::Bool, get_enable)
        .with_set(set_enable)
        .with_available(is_rule_area, "the zone is a rule area");
pub static SOURCE_TYPE: PropertyDesc = PropertyDesc::new(
    "Source Type",
    PLACEMENT,
    CLASS,
    PropType::Choice,
    get_source_type,
)
.with_set(set_source_type)
.with_choices(PLACEMENT_SOURCES)
.with_available(
    is_placement_area,
    "the zone is a rule area with placement on",
);
pub static SOURCE_NAME: PropertyDesc = PropertyDesc::new(
    "Source Name",
    PLACEMENT,
    CLASS,
    PropType::Text,
    get_source_name,
)
.with_set(set_source_name)
.with_available(
    is_placement_area,
    "the zone is a rule area with placement on",
);

pub static FILL_MODE: PropertyDesc =
    PropertyDesc::new("Fill Mode", FILL, CLASS, PropType::Choice, get_fill_mode)
        .with_set(set_fill_mode)
        .with_choices(FILL_MODES)
        .with_available(is_copper_zone, "the zone is a copper zone");
pub static HATCH_ORIENTATION: PropertyDesc = PropertyDesc::new(
    "Hatch Orientation",
    FILL,
    CLASS,
    PropType::Angle,
    get_hatch_orientation,
)
.with_set(set_hatch_orientation)
.with_available(is_non_thieving_copper_zone, NON_THIEVING)
.with_writable(is_hatched_fill);
pub static HATCH_WIDTH: PropertyDesc = PropertyDesc::new(
    "Hatch Width",
    FILL,
    CLASS,
    PropType::Length,
    get_hatch_width,
)
.with_set(set_hatch_width)
.with_available(is_non_thieving_copper_zone, NON_THIEVING)
.with_writable(is_hatched_fill);
pub static HATCH_GAP: PropertyDesc =
    PropertyDesc::new("Hatch Gap", FILL, CLASS, PropType::Length, get_hatch_gap)
        .with_set(set_hatch_gap)
        .with_available(is_non_thieving_copper_zone, NON_THIEVING)
        .with_writable(is_hatched_fill);
pub static HATCH_HOLE_RATIO: PropertyDesc = PropertyDesc::new(
    "Hatch Minimum Hole Ratio",
    FILL,
    CLASS,
    PropType::Float,
    get_hatch_hole_ratio,
)
.with_set(set_hatch_hole_ratio)
.with_available(is_non_thieving_copper_zone, NON_THIEVING)
.with_writable(is_hatched_fill);
pub static SMOOTHING_EFFORT: PropertyDesc = PropertyDesc::new(
    "Smoothing Effort",
    FILL,
    CLASS,
    PropType::Int,
    get_smoothing_effort,
)
.with_set(set_smoothing_effort)
.with_available(is_non_thieving_copper_zone, NON_THIEVING)
.with_writable(is_hatched_fill);
pub static SMOOTHING_AMOUNT: PropertyDesc = PropertyDesc::new(
    "Smoothing Amount",
    FILL,
    CLASS,
    PropType::Float,
    get_smoothing_amount,
)
.with_set(set_smoothing_amount)
.with_available(is_non_thieving_copper_zone, NON_THIEVING)
.with_writable(is_hatched_fill);
pub static THIEVING_PATTERN: PropertyDesc = PropertyDesc::new(
    "Thieving Pattern",
    FILL,
    CLASS,
    PropType::Choice,
    get_thieving_pattern,
)
.with_set(set_thieving_pattern)
.with_choices(THIEVING_PATTERNS)
.with_available(is_thieving_fill, THIEVING);
pub static THIEVING_ELEMENT_SIZE: PropertyDesc = PropertyDesc::new(
    "Thieving Element Size",
    FILL,
    CLASS,
    PropType::Length,
    get_thieving_element_size,
)
.with_set(set_thieving_element_size)
.with_available(is_thieving_fill, THIEVING)
.with_writable(is_thieving_non_hatch);
pub static THIEVING_GAP: PropertyDesc = PropertyDesc::new(
    "Thieving Gap",
    FILL,
    CLASS,
    PropType::Length,
    get_thieving_gap,
)
.with_set(set_thieving_gap)
.with_available(is_thieving_fill, THIEVING);
pub static THIEVING_LINE_WIDTH: PropertyDesc = PropertyDesc::new(
    "Thieving Line Width",
    FILL,
    CLASS,
    PropType::Length,
    get_thieving_line_width,
)
.with_set(set_thieving_line_width)
.with_available(is_thieving_fill, THIEVING)
.with_writable(is_thieving_hatch);
pub static THIEVING_STAGGER: PropertyDesc = PropertyDesc::new(
    "Thieving Stagger",
    FILL,
    CLASS,
    PropType::Bool,
    get_thieving_stagger,
)
.with_set(set_thieving_stagger)
.with_available(is_thieving_fill, THIEVING);
pub static THIEVING_ORIENTATION: PropertyDesc = PropertyDesc::new(
    "Thieving Orientation",
    FILL,
    CLASS,
    PropType::Angle,
    get_thieving_orientation,
)
.with_set(set_thieving_orientation)
.with_available(is_thieving_fill, THIEVING);
pub static REMOVE_ISLANDS: PropertyDesc = PropertyDesc::new(
    "Remove Islands",
    FILL,
    CLASS,
    PropType::Choice,
    get_remove_islands,
)
.with_set(set_remove_islands)
.with_choices(ISLAND_MODES)
.with_available(is_non_thieving_copper_zone, NON_THIEVING);
pub static MIN_ISLAND_AREA: PropertyDesc = PropertyDesc::new(
    "Minimum Island Area",
    FILL,
    CLASS,
    PropType::Area,
    get_min_island_area,
)
.with_set(set_min_island_area)
.with_available(is_non_thieving_copper_zone, NON_THIEVING)
.with_writable(is_area_based_island_removal);

pub static CLEARANCE: PropertyDesc = PropertyDesc::new(
    "Clearance",
    ELECTRICAL,
    CLASS,
    PropType::Length,
    get_clearance,
)
.with_set(set_clearance)
.with_available(is_copper_zone, "the zone is a copper zone");
pub static MIN_WIDTH: PropertyDesc = PropertyDesc::new(
    "Minimum Width",
    ELECTRICAL,
    CLASS,
    PropType::Length,
    get_min_width,
)
.with_set(set_min_width)
.with_available(is_copper_zone, "the zone is a copper zone");
pub static PAD_CONNECTIONS_PROP: PropertyDesc = PropertyDesc::new(
    "Pad Connections",
    ELECTRICAL,
    CLASS,
    PropType::Choice,
    get_pad_connections,
)
.with_set(set_pad_connections)
.with_choices(PAD_CONNECTIONS)
.with_available(is_non_thieving_copper_zone, NON_THIEVING);
pub static THERMAL_RELIEF_GAP: PropertyDesc = PropertyDesc::new(
    "Thermal Relief Gap",
    ELECTRICAL,
    CLASS,
    PropType::Length,
    get_relief_gap,
)
.with_set(set_relief_gap)
.with_available(is_non_thieving_copper_zone, NON_THIEVING);
pub static THERMAL_RELIEF_SPOKE_WIDTH: PropertyDesc = PropertyDesc::new(
    "Thermal Relief Spoke Width",
    ELECTRICAL,
    CLASS,
    PropType::Length,
    get_spoke_width,
)
.with_set(set_spoke_width)
.with_available(is_non_thieving_copper_zone, NON_THIEVING);

const NON_THIEVING: &str = "the zone is a copper zone that isn't a thieving one";
const THIEVING: &str = "the zone is a copper thieving zone";

/// The properties `ZONE_DESC` registers that are ported, in its order.
pub static PROPERTIES: &[&PropertyDesc] = &[
    &LAYER,
    &PRIORITY,
    &NAME,
    &KEEP_OUT_TRACKS,
    &KEEP_OUT_VIAS,
    &KEEP_OUT_PADS,
    &KEEP_OUT_ZONE_FILLS,
    &KEEP_OUT_FOOTPRINTS,
    &ENABLE,
    &SOURCE_TYPE,
    &SOURCE_NAME,
    &FILL_MODE,
    &HATCH_ORIENTATION,
    &HATCH_WIDTH,
    &HATCH_GAP,
    &HATCH_HOLE_RATIO,
    &SMOOTHING_EFFORT,
    &SMOOTHING_AMOUNT,
    &THIEVING_PATTERN,
    &THIEVING_ELEMENT_SIZE,
    &THIEVING_GAP,
    &THIEVING_LINE_WIDTH,
    &THIEVING_STAGGER,
    &THIEVING_ORIENTATION,
    &REMOVE_ISLANDS,
    &MIN_ISLAND_AREA,
    &CLEARANCE,
    &MIN_WIDTH,
    &PAD_CONNECTIONS_PROP,
    &THERMAL_RELIEF_GAP,
    &THERMAL_RELIEF_SPOKE_WIDTH,
];

/// A zone's properties, in KiCad's panel order.
pub static TABLE: &[&PropertyDesc] = &[
    &board_item::LOCKED,
    &NET,
    &LAYER,
    &PRIORITY,
    &NAME,
    &KEEP_OUT_TRACKS,
    &KEEP_OUT_VIAS,
    &KEEP_OUT_PADS,
    &KEEP_OUT_ZONE_FILLS,
    &KEEP_OUT_FOOTPRINTS,
    &ENABLE,
    &SOURCE_TYPE,
    &SOURCE_NAME,
    &FILL_MODE,
    &HATCH_ORIENTATION,
    &HATCH_WIDTH,
    &HATCH_GAP,
    &HATCH_HOLE_RATIO,
    &SMOOTHING_EFFORT,
    &SMOOTHING_AMOUNT,
    &THIEVING_PATTERN,
    &THIEVING_ELEMENT_SIZE,
    &THIEVING_GAP,
    &THIEVING_LINE_WIDTH,
    &THIEVING_STAGGER,
    &THIEVING_ORIENTATION,
    &REMOVE_ISLANDS,
    &MIN_ISLAND_AREA,
    &CLEARANCE,
    &MIN_WIDTH,
    &PAD_CONNECTIONS_PROP,
    &THERMAL_RELIEF_GAP,
    &THERMAL_RELIEF_SPOKE_WIDTH,
];
