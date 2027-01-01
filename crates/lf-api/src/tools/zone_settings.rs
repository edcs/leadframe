// Ported from KiCad: pcbnew/zone_settings.cpp (ZONE_SETTINGS::operator<<, ExportSetting), pcbnew/dialogs/panel_zone_properties.cpp (PANEL_ZONE_PROPERTIES::AcceptOptions: the limits), pcbnew/dialogs/dialog_non_copper_zones_properties.cpp and dialog_rule_area_properties.cpp (TransferDataFromWindow) and pcbnew/edit_zone_helpers.cpp (PCB_EDIT_FRAME::Edit_Zone_Params: one commit) @ 97647cd
// Deliberate differences: the settings are one message, of which only what is given changes, where KiCad exports the whole of its `ZONE_SETTINGS`. A limit is checked only on a value that changes, so a zone whose file is outside one can still be edited. The priority, the thieving settings, the hatch border algorithm and the minimum hole ratio stay zone properties. A copper thieving zone is refused, as KiCad's Properties dialog refuses it. A name is taken as given: KiCad's dialogs make it unique, which is the caller's.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `set_zone_settings`: what a zone's properties dialog edits, set as one change.

use lf_board::{
    Board, BoardItem, CornerSmoothing, IslandRemovalMode, LayerSet, PcbLayerId, PlacementSource,
    Zone, ZoneBorderDisplayStyle, ZoneConnection, ZoneFillMode,
};
use lf_commit::Change;
use lf_geom::{EdaAngle, IU_PER_MM, ki_round, mm_to_iu};
use lf_inspect::ResolvedFrame;

use crate::command::Command;
use crate::dispatch::resolve;
use crate::edit::{is_locked, locked_refusal};
use crate::error::ApiError;
use crate::result::{
    ZoneCornerSmoothing, ZoneFill, ZoneHatchOffset, ZoneIslandRemoval, ZoneKeepOut,
    ZoneOutlineDisplay, ZonePadConnection, ZonePlacement, ZonePlacementSource, ZoneSettings,
};

/// `ZONE_CLEARANCE_MAX_VALUE_MM`.
const CLEARANCE_MAX_MM: f64 = 100.0;
/// `ZONE_THICKNESS_MIN_VALUE_MM`.
const THICKNESS_MIN_MM: f64 = 0.025;
/// `ZONE_BORDER_HATCH_MINDIST_MM` and `ZONE_BORDER_HATCH_MAXDIST_MM`.
const PITCH_MM: (f64, f64) = (0.1, 2.0);

const OUTLINES: [(ZoneBorderDisplayStyle, ZoneOutlineDisplay); 4] = [
    (ZoneBorderDisplayStyle::NoHatch, ZoneOutlineDisplay::Line),
    (
        ZoneBorderDisplayStyle::DiagonalEdge,
        ZoneOutlineDisplay::Hatched,
    ),
    (
        ZoneBorderDisplayStyle::DiagonalFull,
        ZoneOutlineDisplay::FullyHatched,
    ),
    (
        ZoneBorderDisplayStyle::InvisibleBorder,
        ZoneOutlineDisplay::Invisible,
    ),
];
const SMOOTHING: [(CornerSmoothing, ZoneCornerSmoothing); 3] = [
    (CornerSmoothing::NoSmoothing, ZoneCornerSmoothing::None),
    (CornerSmoothing::Chamfer, ZoneCornerSmoothing::Chamfer),
    (CornerSmoothing::Fillet, ZoneCornerSmoothing::Fillet),
];
const CONNECTIONS: [(ZoneConnection, ZonePadConnection); 4] = [
    (ZoneConnection::Full, ZonePadConnection::Solid),
    (ZoneConnection::Thermal, ZonePadConnection::ThermalReliefs),
    (
        ZoneConnection::ThtThermal,
        ZonePadConnection::ThermalReliefsPth,
    ),
    (ZoneConnection::None, ZonePadConnection::None),
];
const ISLANDS: [(IslandRemovalMode, ZoneIslandRemoval); 3] = [
    (IslandRemovalMode::Always, ZoneIslandRemoval::Always),
    (IslandRemovalMode::Never, ZoneIslandRemoval::Never),
    (IslandRemovalMode::Area, ZoneIslandRemoval::BelowAreaLimit),
];
const SOURCES: [(PlacementSource, ZonePlacementSource); 4] = [
    (PlacementSource::Sheetname, ZonePlacementSource::SheetName),
    (
        PlacementSource::ComponentClass,
        ZonePlacementSource::ComponentClass,
    ),
    (PlacementSource::GroupPlacement, ZonePlacementSource::Group),
    (
        PlacementSource::DesignBlock,
        ZonePlacementSource::DesignBlock,
    ),
];

fn out<A: PartialEq + Copy, B: Copy>(table: &[(A, B)], value: A) -> Option<B> {
    table.iter().find(|(a, _)| *a == value).map(|(_, b)| *b)
}

fn into<A: Copy, B: PartialEq + Copy>(table: &[(A, B)], value: B) -> Option<A> {
    table.iter().find(|(_, b)| *b == value).map(|(a, _)| *a)
}

fn mm(iu: i32) -> f64 {
    f64::from(iu) / IU_PER_MM
}

/// What kind of zone the dialogs tell apart.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Copper,
    Graphic,
    RuleArea,
}

fn kind(zone: &Zone) -> Kind {
    if zone.is_rule_area {
        Kind::RuleArea
    } else if zone.first_layer().is_copper() {
        Kind::Copper
    } else {
        Kind::Graphic
    }
}

/// The zone's settings, those its dialog shows; none for a copper thieving zone, which has
/// no dialog.
pub fn zone_settings(zone: &Zone) -> Option<ZoneSettings> {
    if zone.is_copper_thieving() {
        return None;
    }
    let kind = kind(zone);
    let mut s = ZoneSettings {
        layers: Some(
            zone.layer_set()
                .seq()
                .into_iter()
                .map(PcbLayerId::name)
                .collect(),
        ),
        name: Some(zone.name.clone()),
        locked: Some(zone.locked),
        outline_display: out(&OUTLINES, zone.border_style),
        hatch_pitch_mm: Some(mm(zone.border_hatch_pitch)),
        ..ZoneSettings::default()
    };
    if kind == Kind::RuleArea {
        s.keep_out = Some(ZoneKeepOut {
            tracks: zone.do_not_allow_tracks,
            vias: zone.do_not_allow_vias,
            pads: zone.do_not_allow_pads,
            zone_fills: zone.do_not_allow_zone_fills,
            footprints: zone.do_not_allow_footprints,
        });
        s.placement =
            out(&SOURCES, zone.placement_area_source_type).map(|source_type| ZonePlacement {
                enabled: zone.placement_area_enabled,
                source_type,
                source: zone.placement_area_source.clone(),
            });
        return Some(s);
    }
    s.corner_smoothing = out(&SMOOTHING, zone.corner_smoothing);
    s.corner_radius_mm = Some(mm(zone.corner_radius));
    s.min_width_mm = Some(mm(zone.min_thickness));
    s.fill_mode = Some(match zone.fill_mode() {
        ZoneFillMode::HatchPattern => ZoneFill::Hatch,
        _ => ZoneFill::Solid,
    });
    s.hatch_orientation_deg = Some(zone.hatch_orientation.0);
    s.hatch_width_mm = Some(mm(zone.hatch_thickness));
    s.hatch_gap_mm = Some(mm(zone.hatch_gap));
    s.hatch_smoothing_level = Some(zone.hatch_smoothing_level);
    s.hatch_smoothing_amount = Some(zone.hatch_smoothing_value);
    if kind == Kind::Copper {
        s.net = Some(zone.net.clone().unwrap_or_default());
        s.clearance_mm = Some(mm(zone.zone_clearance));
        s.pad_connection = out(&CONNECTIONS, zone.pad_connection);
        s.thermal_gap_mm = Some(mm(zone.thermal_relief_gap));
        s.spoke_width_mm = Some(mm(zone.thermal_relief_spoke_width));
        s.island_removal = out(&ISLANDS, zone.island_removal_mode);
        s.min_island_area_mm2 = Some(zone.min_island_area as f64 / (IU_PER_MM * IU_PER_MM));
        s.hatch_offsets = Some(
            zone.layer_properties
                .iter()
                .filter_map(|(layer, p)| {
                    p.hatching_offset.map(|(x, y)| ZoneHatchOffset {
                        layer: layer.name(),
                        x_mm: mm(x),
                        y_mm: mm(y),
                    })
                })
                .collect(),
        );
    }
    Some(s)
}

/// A length in internal units, or the refusal of one the board can't hold.
fn iu(what: &str, v: f64) -> Result<i32, ApiError> {
    let v = v * IU_PER_MM;
    if !(f64::from(i32::MIN)..=f64::from(i32::MAX)).contains(&v) {
        return Err(ApiError::invalid(format!("{what} is out of range")));
    }
    Ok(ki_round(v))
}

/// `field` set from `given` when it differs from what it is, if it is at least `min`.
fn length(what: &str, field: &mut i32, given: Option<f64>, min: f64) -> Result<(), ApiError> {
    let Some(given) = given else { return Ok(()) };
    let value = iu(what, given)?;
    if value != *field && value < mm_to_iu(min) {
        return Err(ApiError::invalid(format!(
            "{what} must be at least {min} mm"
        )));
    }
    *field = value;
    Ok(())
}

/// The names of the settings given that only other kinds of zone have.
fn foreign(kind: Kind, s: &ZoneSettings) -> Option<&'static str> {
    let filled = [
        ("corner_smoothing", s.corner_smoothing.is_some()),
        ("corner_radius_mm", s.corner_radius_mm.is_some()),
        ("min_width_mm", s.min_width_mm.is_some()),
        ("fill_mode", s.fill_mode.is_some()),
        ("hatch_orientation_deg", s.hatch_orientation_deg.is_some()),
        ("hatch_width_mm", s.hatch_width_mm.is_some()),
        ("hatch_gap_mm", s.hatch_gap_mm.is_some()),
        ("hatch_smoothing_level", s.hatch_smoothing_level.is_some()),
        ("hatch_smoothing_amount", s.hatch_smoothing_amount.is_some()),
    ];
    let copper = [
        ("net", s.net.is_some()),
        ("clearance_mm", s.clearance_mm.is_some()),
        ("pad_connection", s.pad_connection.is_some()),
        ("thermal_gap_mm", s.thermal_gap_mm.is_some()),
        ("spoke_width_mm", s.spoke_width_mm.is_some()),
        ("island_removal", s.island_removal.is_some()),
        ("min_island_area_mm2", s.min_island_area_mm2.is_some()),
        ("hatch_offsets", s.hatch_offsets.is_some()),
    ];
    let rule = [
        ("keep_out", s.keep_out.is_some()),
        ("placement", s.placement.is_some()),
    ];
    let refused: Vec<&[(&'static str, bool)]> = match kind {
        Kind::Copper => vec![&rule],
        Kind::Graphic => vec![&copper, &rule],
        Kind::RuleArea => vec![&filled, &copper],
    };
    refused
        .into_iter()
        .flatten()
        .find(|(_, given)| *given)
        .map(|(name, _)| *name)
}

/// The layers named, each one the board or the zone has.
fn layer_set(board: &Board, zone: &Zone, names: &[String]) -> Result<LayerSet, ApiError> {
    let kind = kind(zone);
    let mut layers = LayerSet::new();
    for name in names {
        let layer = PcbLayerId::from_name(name)
            .ok_or_else(|| ApiError::invalid(format!("no layer is named {name:?}")))?;
        if !board.layers.is_enabled(layer) && !zone.layer_set().contains(layer) {
            return Err(ApiError::invalid(format!("the board has no layer {name}")));
        }
        if (kind == Kind::Copper && !layer.is_copper())
            || (kind == Kind::Graphic && layer.is_copper())
        {
            let which = if kind == Kind::Copper {
                "copper"
            } else {
                "non-copper"
            };
            return Err(ApiError::invalid(format!(
                "this zone takes {which} layers, not {name}"
            )));
        }
        layers.set(layer);
    }
    if layers.count() == 0 {
        return Err(ApiError::invalid("No layer selected."));
    }
    Ok(layers)
}

/// The zone with `s` set.
fn with_settings(board: &Board, zone: &Zone, s: &ZoneSettings) -> Result<Zone, ApiError> {
    let kind = kind(zone);
    if let Some(name) = foreign(kind, s) {
        return Err(ApiError::invalid(format!("this zone has no {name}")));
    }
    let mut z = zone.clone();
    if kind == Kind::RuleArea {
        // The priority means nothing to a rule area, and KiCad's OK clears it.
        z.priority = 0;
    }
    if let Some(fill) = s.fill_mode {
        z.set_fill_mode(match fill {
            ZoneFill::Solid => ZoneFillMode::Polygons,
            ZoneFill::Hatch => ZoneFillMode::HatchPattern,
        });
    }
    if let Some(names) = &s.layers {
        z.set_layer_set(layer_set(board, zone, names)?);
    }
    if let Some(name) = &s.name {
        z.name.clone_from(name);
    }
    if let Some(locked) = s.locked {
        z.locked = locked;
    }
    if let Some(style) = s.outline_display.and_then(|v| into(&OUTLINES, v)) {
        z.border_style = style;
    }
    if let Some(pitch) = s.hatch_pitch_mm {
        let value = iu("hatch_pitch_mm", pitch)?;
        let range = mm_to_iu(PITCH_MM.0)..=mm_to_iu(PITCH_MM.1);
        if value != z.border_hatch_pitch && !range.contains(&value) {
            return Err(ApiError::invalid(format!(
                "hatch_pitch_mm goes from {} to {}",
                PITCH_MM.0, PITCH_MM.1
            )));
        }
        z.border_hatch_pitch = value;
    }
    if let Some(smoothing) = s.corner_smoothing.and_then(|v| into(&SMOOTHING, v)) {
        z.corner_smoothing = smoothing;
    }
    length(
        "corner_radius_mm",
        &mut z.corner_radius,
        s.corner_radius_mm,
        0.0,
    )?;
    // Only the copper zone dialog has a least width.
    let least = if kind == Kind::Copper {
        THICKNESS_MIN_MM
    } else {
        0.0
    };
    length("min_width_mm", &mut z.min_thickness, s.min_width_mm, least)?;
    if let Some(degrees) = s.hatch_orientation_deg {
        if !degrees.is_finite() {
            return Err(ApiError::invalid(
                "hatch_orientation_deg takes a finite number",
            ));
        }
        z.hatch_orientation = EdaAngle(degrees);
    }
    length(
        "hatch_width_mm",
        &mut z.hatch_thickness,
        s.hatch_width_mm,
        0.0,
    )?;
    length("hatch_gap_mm", &mut z.hatch_gap, s.hatch_gap_mm, 0.0)?;
    if let Some(level) = s.hatch_smoothing_level {
        if level != z.hatch_smoothing_level && !(0..=3).contains(&level) {
            return Err(ApiError::invalid("hatch_smoothing_level goes from 0 to 3"));
        }
        z.hatch_smoothing_level = level;
    }
    if let Some(amount) = s.hatch_smoothing_amount {
        if amount != z.hatch_smoothing_value && !(0.0..=1.0).contains(&amount) {
            return Err(ApiError::invalid("hatch_smoothing_amount goes from 0 to 1"));
        }
        z.hatch_smoothing_value = amount;
    }
    let hatching_changed = z.fill_mode() != zone.fill_mode()
        || z.min_thickness != zone.min_thickness
        || z.hatch_thickness != zone.hatch_thickness
        || z.hatch_gap != zone.hatch_gap;
    if z.fill_mode() == ZoneFillMode::HatchPattern
        && hatching_changed
        && (z.hatch_thickness < z.min_thickness || z.hatch_gap < z.min_thickness)
    {
        return Err(ApiError::invalid(
            "hatch_width_mm and hatch_gap_mm can't be less than the zone's minimum width",
        ));
    }

    if let Some(net) = &s.net {
        if !net.is_empty() && board.find_net(net).is_none() && zone.net.as_deref() != Some(net) {
            return Err(ApiError::invalid(format!("the board has no net {net:?}")));
        }
        z.set_net((!net.is_empty()).then(|| net.clone()));
    }
    if let Some(clearance) = s.clearance_mm {
        let value = iu("clearance_mm", clearance)?;
        if value != z.zone_clearance && !(0..=mm_to_iu(CLEARANCE_MAX_MM)).contains(&value) {
            return Err(ApiError::invalid(format!(
                "clearance_mm goes from 0 to {CLEARANCE_MAX_MM}"
            )));
        }
        z.zone_clearance = value;
    }
    if let Some(connection) = s.pad_connection.and_then(|v| into(&CONNECTIONS, v)) {
        z.pad_connection = connection;
    }
    length(
        "thermal_gap_mm",
        &mut z.thermal_relief_gap,
        s.thermal_gap_mm,
        0.0,
    )?;
    length(
        "spoke_width_mm",
        &mut z.thermal_relief_spoke_width,
        s.spoke_width_mm,
        0.0,
    )?;
    let spoke_changed = z.min_thickness != zone.min_thickness
        || z.thermal_relief_spoke_width != zone.thermal_relief_spoke_width;
    if kind == Kind::Copper && spoke_changed && z.thermal_relief_spoke_width < z.min_thickness {
        return Err(ApiError::invalid(
            "Thermal spoke width cannot be smaller than the minimum width.",
        ));
    }
    if let Some(mode) = s.island_removal.and_then(|v| into(&ISLANDS, v)) {
        z.island_removal_mode = mode;
    }
    if let Some(area) = s.min_island_area_mm2 {
        let value = area * IU_PER_MM * IU_PER_MM;
        if !(0.0..=9.0e18).contains(&value) {
            return Err(ApiError::invalid("min_island_area_mm2 is out of range"));
        }
        z.min_island_area = value.round() as i64;
    }
    if let Some(offsets) = &s.hatch_offsets {
        for properties in z.layer_properties.values_mut() {
            properties.hatching_offset = None;
        }
        for offset in offsets {
            let layer = PcbLayerId::from_name(&offset.layer)
                .filter(|l| l.is_copper() && z.layer_set().contains(*l))
                .ok_or_else(|| {
                    ApiError::invalid(format!(
                        "{:?} isn't a copper layer of the zone",
                        offset.layer
                    ))
                })?;
            let properties = z.layer_properties.entry(layer).or_default();
            properties.hatching_offset = Some((
                iu("hatch_offsets x_mm", offset.x_mm)?,
                iu("hatch_offsets y_mm", offset.y_mm)?,
            ));
        }
    }

    if let Some(keep_out) = &s.keep_out {
        z.do_not_allow_tracks = keep_out.tracks;
        z.do_not_allow_vias = keep_out.vias;
        z.do_not_allow_pads = keep_out.pads;
        z.do_not_allow_zone_fills = keep_out.zone_fills;
        z.do_not_allow_footprints = keep_out.footprints;
    }
    if let Some(placement) = &s.placement {
        z.placement_area_enabled = placement.enabled;
        if let Some(source) = into(&SOURCES, placement.source_type) {
            z.placement_area_source_type = source;
        }
        z.placement_area_source.clone_from(&placement.source);
    }
    Ok(z)
}

/// Whether the change is one the fill depends on: anything but the name, the lock, the
/// outline's look, the keep-outs and the placement.
fn fill_changed(before: &Zone, after: &Zone) -> bool {
    let mut same = after.clone();
    same.name.clone_from(&before.name);
    if before.is_rule_area {
        same.priority = before.priority;
    }
    same.locked = before.locked;
    same.border_style = before.border_style;
    same.border_hatch_pitch = before.border_hatch_pitch;
    same.do_not_allow_tracks = before.do_not_allow_tracks;
    same.do_not_allow_vias = before.do_not_allow_vias;
    same.do_not_allow_pads = before.do_not_allow_pads;
    same.do_not_allow_zone_fills = before.do_not_allow_zone_fills;
    same.do_not_allow_footprints = before.do_not_allow_footprints;
    same.placement_area_enabled = before.placement_area_enabled;
    same.placement_area_source_type = before.placement_area_source_type;
    same.placement_area_source
        .clone_from(&before.placement_area_source);
    same != *before
}

/// The change `set_zone_settings` makes, staged off the board; none when the settings are the
/// zone's already.
pub fn stage_set_zone_settings(
    board: &Board,
    command: &Command,
    frame: &ResolvedFrame,
) -> Result<Vec<Change>, ApiError> {
    let Command::SetZoneSettings {
        id,
        settings,
        include_locked,
    } = command
    else {
        return Err(ApiError::internal("not set_zone_settings"));
    };
    let key = resolve(board, id)?;
    let Some(before @ BoardItem::Zone(zone)) = board.item(&key) else {
        return Err(ApiError::invalid(format!("{id} isn't a zone")));
    };
    if zone.is_copper_thieving() {
        return Err(ApiError::invalid(format!(
            "{id} is a copper thieving zone: set its properties with set_properties"
        )));
    }
    let mut after = with_settings(board, zone, settings)?;
    if after == **zone {
        return Ok(Vec::new());
    }
    // Unlocking is always allowed, as for the `Locked` property.
    let mut unlocked = (**zone).clone();
    unlocked.locked = after.locked;
    if unlocked.is_rule_area {
        // Cleared on every call, so it isn't a change the lock holds back.
        unlocked.priority = after.priority;
    }
    if after != unlocked
        && !include_locked.unwrap_or(false)
        && is_locked(board, &key, before, frame)
    {
        return Err(locked_refusal(id, "its settings can't change"));
    }
    after.fill_stale |= fill_changed(zone, &after);
    Ok(vec![Change {
        id: key,
        before: Some(before.clone()),
        after: Some(BoardItem::Zone(Box::new(after))),
    }])
}
