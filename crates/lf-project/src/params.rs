// Ported from KiCad: include/settings/parameters.h (PARAM::Load/Store, PARAM_PATH, PARAM_ENUM, PARAM_LAMBDA, PARAM_SCALED, PARAM_LIST, PARAM_PATH_LIST, PARAM_WXSTRING_MAP), common/settings/parameters.cpp, common/project/project_file.cpp (PROJECT_FILE::PROJECT_FILE, to_json/from_json for FILE_INFO_PAIR and TOP_LEVEL_SHEET_INFO), common/project/net_settings.cpp (NET_SETTINGS::NET_SETTINGS), common/project/component_class_settings.cpp (COMPONENT_CLASS_SETTINGS::COMPONENT_CLASS_SETTINGS), common/project/tuning_profiles.cpp (TUNING_PROFILES::TUNING_PROFILES), pcbnew/board_design_settings.cpp (BOARD_DESIGN_SETTINGS::BOARD_DESIGN_SETTINGS), common/settings/bom_settings.cpp (to_json/from_json), include/base_units.h (mmToIU, IUTomm, MilsToIU, IUToMils), include/math/util.h (KiROUND), common/kiid.cpp (KIID::KIID( std::string )) @ 717864d
// Deliberate differences: KiCad loads each parameter into a C++ member and stores the member back; this goes straight from the JSON a parameter reads to the JSON it stores, with the member's value carried in its stored form. A KIID that doesn't parse is kept as written, where KiCad makes a random one (as it does for a sheet or file entry with no id).
// SPDX-License-Identifier: GPL-3.0-or-later

//! The registered parameters of the project file and its nested settings, and what loading a
//! value and storing it back does to it.

use serde_json::{Map, Value, json};

use crate::json::{self, float, get_bool, get_double, get_int, get_str};
use crate::lambdas;

/// `pcbIUScale.mmToIU`.
pub(crate) fn mm_to_iu(mm: f64) -> i32 {
    (if mm < 0.0 {
        mm * 1e6 - 0.5
    } else {
        mm * 1e6 + 0.5
    }) as i32
}

/// `pcbIUScale.IUTomm`.
pub(crate) fn iu_to_mm(iu: i64) -> f64 {
    iu as f64 / 1e6
}

/// `schIUScale.IU_PER_MILS`.
const SCH_IU_PER_MILS: f64 = 1e4 * 0.0254;

/// `schIUScale.MilsToIU`.
pub(crate) fn sch_mils_to_iu(mils: i32) -> i32 {
    let x = f64::from(mils) * SCH_IU_PER_MILS;
    (if x < 0.0 { x - 0.5 } else { x + 0.5 }) as i32
}

/// `schIUScale.IUToMils`.
pub(crate) fn sch_iu_to_mils(iu: i32) -> i32 {
    let mils = f64::from(iu) / SCH_IU_PER_MILS;
    (if mils < 0.0 { mils - 0.5 } else { mils + 0.5 }) as i32
}

/// `KiROUND<double, int>`: rounded half away from zero, saturating, NaN as 0.
pub(crate) fn ki_round(v: f64, min: i64, max: i64) -> i64 {
    if v.is_nan() {
        return 0;
    }
    if v >= max as f64 {
        return max;
    }
    if v <= min as f64 {
        return min;
    }
    v.round() as i64
}

/// `1.0 / pcbIUScale.MM_PER_IU`, the inverse scale of a `PARAM_SCALED` in millimetres.
pub(crate) fn inv_scale() -> f64 {
    1.0 / (1.0 / 1e6)
}

/// An element type a `PARAM_LIST` or `PARAM` reads through nlohmann's `from_json`.
#[derive(Clone, Copy)]
pub(crate) enum Item {
    /// `wxString`.
    Str,
    /// `PARAM_PATH_LIST`'s element: a string whose backslashes are stored as slashes.
    Path,
    /// `FILE_INFO_PAIR`: `[uuid, file]`.
    FileInfo,
    /// `TOP_LEVEL_SHEET_INFO`.
    Sheet,
    /// `BOM_PRESET`.
    Bom,
    /// `BOM_FMT_PRESET`.
    BomFmt,
}

/// A parameter's normaliser: the value it stores, given the value its setter last left
/// (`current`, in stored form), what the file holds at its path (`None` when nothing), and the
/// whole settings object it reads from (for the few setters that read a sibling's state).
pub(crate) type LambdaFn = fn(current: &Value, input: Option<&Value>, section: &Value) -> Value;

#[derive(Clone, Copy)]
pub(crate) enum Kind {
    /// `PARAM<int>`, with an optional range and a default that differs from the constructor's.
    Int {
        range: Option<(i64, i64)>,
        default: Option<i64>,
    },
    /// `PARAM<double>`.
    Double { range: Option<(f64, f64)> },
    /// `PARAM<bool>`, with a default that differs from the constructor's.
    Bool { default: Option<bool> },
    /// `PARAM<wxString>`.
    Str,
    /// `PARAM_PATH`.
    Path,
    /// `PARAM_ENUM`.
    Enum { min: i64, max: i64 },
    /// `PARAM_SCALED<int>` (or `<long>` when `long`) in millimetres, its range and a default
    /// that differs from the constructor's in internal units.
    Scaled {
        min: i64,
        max: i64,
        default: Option<i64>,
        long: bool,
    },
    /// `PARAM_LIST<T>`.
    List(Item),
    /// `PARAM<T>` of a structured `T`.
    Typed(Item),
    /// `PARAM_WXSTRING_MAP`.
    StrMap,
    /// `PARAM_LAMBDA`.
    Lambda(LambdaFn),
}

#[derive(Clone, Copy)]
pub(crate) struct Param {
    pub path: &'static str,
    pub kind: Kind,
    /// `ClearUnknownKeys`: a save replaces the file's object at the path rather than merging
    /// into it.
    pub clear_unknown: bool,
}

const fn p(path: &'static str, kind: Kind) -> Param {
    Param {
        path,
        kind,
        clear_unknown: false,
    }
}

const fn cuk(path: &'static str, kind: Kind) -> Param {
    Param {
        path,
        kind,
        clear_unknown: true,
    }
}

const INT: Kind = Kind::Int {
    range: None,
    default: None,
};
const DOUBLE: Kind = Kind::Double { range: None };
const BOOL: Kind = Kind::Bool { default: None };

const fn scaled(min_mm: f64, max_mm: f64) -> Kind {
    Kind::Scaled {
        min: mm_const(min_mm),
        max: mm_const(max_mm),
        default: None,
        long: false,
    }
}

/// `mmToIU` usable in a constant.
const fn mm_const(mm: f64) -> i64 {
    (if mm < 0.0 {
        mm * 1e6 - 0.5
    } else {
        mm * 1e6 + 0.5
    }) as i64
}

/// One settings object: `PROJECT_FILE` itself (at the root) or one of its nested settings.
pub(crate) struct Section {
    /// The dotted path in the project file; empty for the root.
    pub path: &'static str,
    pub schema: i64,
    /// `m_resetParamsIfMissing`.
    pub reset: bool,
    pub params: &'static [Param],
}

pub(crate) const ROOT: Section = Section {
    path: "",
    schema: 4,
    reset: true,
    params: &[
        p("sheets", Kind::List(Item::FileInfo)),
        p("workspace.backend", Kind::Str),
        p("workspace.workspace_id", Kind::Str),
        p("workspace.binding", Kind::Str),
        p(
            "workspace.library_sources",
            Kind::Lambda(lambdas::library_sources),
        ),
        p("schematic.top_level_sheets", Kind::List(Item::Sheet)),
        p("boards", Kind::List(Item::FileInfo)),
        cuk("text_variables", Kind::StrMap),
        p(
            "schematic.drawing.field_names",
            Kind::Lambda(lambdas::field_names),
        ),
        p("libraries.pinned_symbol_libs", Kind::List(Item::Str)),
        p("libraries.pinned_footprint_libs", Kind::List(Item::Str)),
        p("libraries.pinned_design_block_libs", Kind::List(Item::Str)),
        p(
            "pcbnew.find_by_properties.recent_queries",
            Kind::List(Item::Str),
        ),
        p("cvpcb.equivalence_files", Kind::List(Item::Path)),
        p("pcbnew.page_layout_descr_file", Kind::Path),
        p("pcbnew.last_paths.netlist", Kind::Path),
        p("pcbnew.last_paths.idf", Kind::Path),
        p("pcbnew.last_paths.vrml", Kind::Path),
        p("pcbnew.last_paths.specctra_dsn", Kind::Path),
        p("pcbnew.last_paths.plot", Kind::Path),
        p("pcbnew.last_paths.step", Kind::Path),
        p("schematic.legacy_lib_dir", Kind::Str),
        p(
            "schematic.legacy_lib_list",
            Kind::Lambda(lambdas::legacy_lib_list),
        ),
        cuk("schematic.bus_aliases", Kind::Lambda(lambdas::bus_aliases)),
        p("board.layer_presets", Kind::Lambda(lambdas::layer_presets)),
        p("board.viewports", Kind::Lambda(lambdas::viewports)),
        p("board.3dviewports", Kind::Lambda(lambdas::viewports_3d)),
        p("board.layer_pairs", Kind::Lambda(lambdas::layer_pairs)),
        p("board.ipc2581.internal_id", Kind::Str),
        p("board.ipc2581.mpn", Kind::Str),
        p("board.ipc2581.mfg", Kind::Str),
        p("board.ipc2581.distpn", Kind::Str),
        p("board.ipc2581.dist", Kind::Str),
        p("board.ipc2581.bom_rev", Kind::Str),
        p("board.ipc2581.sch_revision", Kind::Str),
        p("board.ipc2581.mode", Kind::Str),
        p(
            "board.ipc2581.sections",
            Kind::Lambda(lambdas::ipc2581_sections),
        ),
        p(
            "board.ipc2581.custom_sections",
            Kind::Lambda(lambdas::ipc2581_custom_sections),
        ),
        p("board.ipc2581.net_names", Kind::Str),
        p("board.ipc2581.ref_des", Kind::Str),
        p("board.idf_export.units", Kind::Enum { min: 0, max: 1 }),
        p(
            "board.idf_export.origin_mode",
            Kind::Enum { min: 0, max: 3 },
        ),
        p("board.idf_export.user_origin_x", DOUBLE),
        p("board.idf_export.user_origin_y", DOUBLE),
        p("board.idf_export.include_unspecified", BOOL),
        p("board.idf_export.include_dnp", BOOL),
        p("board.idf_export.calculate_height_from_models", BOOL),
        p("board.idf_export.part_number_field", Kind::Str),
    ],
};

pub(crate) const NET_SETTINGS: Section = Section {
    path: "net_settings",
    schema: 5,
    reset: true,
    params: &[
        p("classes", Kind::Lambda(lambdas::net_classes)),
        cuk("net_colors", Kind::Lambda(lambdas::net_colors)),
        cuk("net_chain_classes", Kind::Lambda(lambdas::string_map)),
        cuk("net_chain_netclasses", Kind::Lambda(lambdas::string_map)),
        cuk(
            "netclass_assignments",
            Kind::Lambda(lambdas::netclass_assignments),
        ),
        p(
            "netclass_patterns",
            Kind::Lambda(lambdas::netclass_patterns),
        ),
    ],
};

pub(crate) const COMPONENT_CLASS_SETTINGS: Section = Section {
    path: "component_class_settings",
    schema: 0,
    reset: true,
    params: &[
        p(
            "sheet_component_classes",
            Kind::Lambda(lambdas::sheet_component_classes),
        ),
        p(
            "assignments",
            Kind::Lambda(lambdas::component_class_assignments),
        ),
    ],
};

pub(crate) const TUNING_PROFILES: Section = Section {
    path: "tuning_profiles",
    schema: 2,
    reset: true,
    params: &[p(
        "tuning_profiles_impedance_geometric",
        Kind::Lambda(lambdas::tuning_profiles),
    )],
};

const TEXT_UPRIGHT: Kind = Kind::Bool {
    default: Some(true),
};
const STROKE: Kind = Kind::Scaled {
    min: 1,
    max: mm_const(100.0),
    default: None,
    long: false,
};
const TEXT_SIZE: Kind = scaled(0.001, 250.0);

pub(crate) const BOARD_DESIGN_SETTINGS: Section = Section {
    path: "board.design_settings",
    schema: 4,
    reset: false,
    params: &[
        p("bom_export_filename", Kind::Str),
        p("bom_settings", Kind::Typed(Item::Bom)),
        p("bom_presets", Kind::List(Item::Bom)),
        p("bom_fmt_settings", Kind::Typed(Item::BomFmt)),
        p("bom_fmt_presets", Kind::List(Item::BomFmt)),
        p("rules.use_height_for_length_calcs", BOOL),
        p("rules.min_clearance", scaled(0.0, 25.0)),
        p("rules.min_connection", scaled(0.0, 100.0)),
        p("rules.min_track_width", scaled(0.0, 25.0)),
        p(
            "rules.min_via_annular_width",
            Kind::Scaled {
                min: 0,
                max: mm_const(25.0),
                default: Some(mm_const(0.5)),
                long: false,
            },
        ),
        p("rules.min_via_diameter", scaled(0.0, 25.0)),
        p("rules.min_through_hole_diameter", scaled(0.0, 25.0)),
        p("rules.min_microvia_diameter", scaled(0.0, 10.0)),
        p("rules.min_microvia_drill", scaled(0.0, 10.0)),
        p("rules.min_hole_to_hole", scaled(0.0, 10.0)),
        p("rules.min_hole_clearance", scaled(0.0, 100.0)),
        p("rules.min_silk_clearance", scaled(-10.0, 100.0)),
        p("rules.min_groove_width", scaled(0.0, 25.0)),
        p(
            "rules.min_resolved_spokes",
            Kind::Int {
                range: Some((0, 99)),
                default: None,
            },
        ),
        p("rules.min_text_height", scaled(0.0, 100.0)),
        p("rules.min_silk_line_width", scaled(0.0, 25.0)),
        p("rules.min_copper_edge_clearance", scaled(-0.01, 25.0)),
        p("rule_severities", Kind::Lambda(lambdas::rule_severities)),
        p("drc_exclusions", Kind::Lambda(lambdas::drc_exclusions)),
        p("track_widths", Kind::Lambda(lambdas::track_widths)),
        p("via_dimensions", Kind::Lambda(lambdas::via_dimensions)),
        p(
            "via_stack_presets",
            Kind::Lambda(lambdas::via_stack_presets),
        ),
        p(
            "diff_pair_dimensions",
            Kind::Lambda(lambdas::diff_pair_dimensions),
        ),
        p("teardrop_options", Kind::Lambda(lambdas::teardrop_options)),
        p(
            "teardrop_parameters",
            Kind::Lambda(lambdas::teardrop_parameters),
        ),
        p(
            "tuning_pattern_settings",
            Kind::Lambda(lambdas::tuning_pattern_settings),
        ),
        p("defaults.silk_line_width", STROKE),
        p("defaults.silk_text_size_v", TEXT_SIZE),
        p("defaults.silk_text_size_h", TEXT_SIZE),
        p("defaults.silk_text_thickness", STROKE),
        p("defaults.silk_text_italic", BOOL),
        p("defaults.silk_text_upright", TEXT_UPRIGHT),
        p("defaults.copper_line_width", STROKE),
        p("defaults.copper_text_size_v", TEXT_SIZE),
        p("defaults.copper_text_size_h", TEXT_SIZE),
        p("defaults.copper_text_thickness", STROKE),
        p("defaults.copper_text_italic", BOOL),
        p("defaults.copper_text_upright", TEXT_UPRIGHT),
        p("defaults.board_outline_line_width", STROKE),
        p("defaults.courtyard_line_width", STROKE),
        p("defaults.fab_line_width", STROKE),
        p("defaults.fab_text_size_v", TEXT_SIZE),
        p("defaults.fab_text_size_h", TEXT_SIZE),
        p("defaults.fab_text_thickness", STROKE),
        p("defaults.fab_text_italic", BOOL),
        p("defaults.fab_text_upright", TEXT_UPRIGHT),
        p("defaults.other_line_width", STROKE),
        p("defaults.other_text_size_v", TEXT_SIZE),
        p("defaults.other_text_size_h", TEXT_SIZE),
        p("defaults.other_text_thickness", STROKE),
        p("defaults.other_text_italic", BOOL),
        p("defaults.other_text_upright", TEXT_UPRIGHT),
        p("defaults.dimension_units", Kind::Enum { min: 0, max: 3 }),
        p(
            "defaults.dimension_precision",
            Kind::Enum { min: 0, max: 5 },
        ),
        p(
            "defaults.dimensions.units_format",
            Kind::Enum { min: 0, max: 2 },
        ),
        p("defaults.dimensions.suppress_zeroes", BOOL),
        p(
            "defaults.dimensions.text_position",
            Kind::Enum { min: 0, max: 1 },
        ),
        p("defaults.dimensions.keep_text_aligned", BOOL),
        p("defaults.dimensions.arrow_length", INT),
        p("defaults.dimensions.extension_offset", INT),
        p("defaults.apply_defaults_to_fp_fields", BOOL),
        p("defaults.apply_defaults_to_fp_text", BOOL),
        p("defaults.apply_defaults_to_fp_shapes", BOOL),
        p("defaults.apply_defaults_to_fp_dimensions", BOOL),
        p("defaults.apply_defaults_to_fp_barcodes", BOOL),
        p("defaults.zones.min_clearance", scaled(0.0, 25.0)),
        p("defaults.zones.min_thickness", scaled(0.025, 25.0)),
        p("defaults.zones.fill_mode", Kind::Enum { min: 0, max: 2 }),
        p("defaults.zones.hatch_thickness", scaled(0.0, 25.0)),
        p("defaults.zones.hatch_gap", scaled(0.0, 25.0)),
        p(
            "defaults.zones.hatch_orientation",
            Kind::Lambda(lambdas::zone_hatch_orientation),
        ),
        p(
            "defaults.zones.hatch_smoothing_level",
            Kind::Int {
                range: Some((0, 3)),
                default: None,
            },
        ),
        p(
            "defaults.zones.hatch_smoothing_value",
            Kind::Double {
                range: Some((0.0, 1.0)),
            },
        ),
        p(
            "defaults.zones.border_display_style",
            Kind::Enum { min: 0, max: 3 },
        ),
        p("defaults.zones.border_hatch_pitch", scaled(0.1, 2.0)),
        p(
            "defaults.zones.thermal_relief_gap",
            Kind::Scaled {
                min: 0,
                max: mm_const(25.0),
                default: None,
                long: true,
            },
        ),
        p(
            "defaults.zones.thermal_relief_spoke_width",
            Kind::Scaled {
                min: 0,
                max: mm_const(25.0),
                default: None,
                long: true,
            },
        ),
        p(
            "defaults.zones.pad_connection",
            Kind::Lambda(lambdas::zone_pad_connection),
        ),
        p(
            "defaults.zones.corner_smoothing",
            Kind::Lambda(lambdas::zone_corner_smoothing),
        ),
        p(
            "defaults.zones.corner_radius",
            Kind::Lambda(lambdas::zone_corner_radius),
        ),
        p(
            "defaults.zones.remove_islands",
            Kind::Lambda(lambdas::zone_remove_islands),
        ),
        p(
            "defaults.zones.min_island_area",
            Kind::Lambda(lambdas::zone_min_island_area),
        ),
        p("rules.max_error", scaled(0.0001, 1.0)),
        p("rules.solder_mask_to_copper_clearance", scaled(0.0, 25.0)),
        p("zones_allow_external_fillets", BOOL),
    ],
};

/// What loading the settings object `input` (as stored in the file, after migration) and
/// storing it back writes for each parameter, given what its settings held before
/// (`current`, in stored form) and the defaults (`defaults`, in stored form). The result holds
/// every parameter's path, plus `meta.version`, set on a copy of `input`.
///
/// `bom_mismatch` is set when a structured BOM setting couldn't be read, which leaves KiCad
/// holding a value that never matches what it stores (see [`crate::file`]).
pub(crate) fn load_and_store(
    section: &Section,
    input: &Value,
    current: &Value,
    defaults: &Value,
    bom_mismatch: &mut bool,
) -> Value {
    let mut out = input.clone();
    for param in section.params {
        let read = json::get(input, param.path);
        let cur = json::get(current, param.path).unwrap_or(&Value::Null);
        let def = json::get(defaults, param.path).unwrap_or(&Value::Null);
        if let Some(value) = load_param(param, read, cur, def, section.reset, input, bom_mismatch) {
            set_if_reachable(&mut out, param.path, value);
        }
    }
    set_if_reachable(&mut out, "meta.version", json!(section.schema));
    out
}

/// `Set` through `operator[]`: a value on the way that is neither an object nor `null` makes
/// nlohmann throw, and KiCad's `Store` skips the parameter.
fn set_if_reachable(root: &mut Value, path: &str, value: Value) {
    if !root.is_object() && !root.is_null() {
        return;
    }
    if let Some(slot) = json::entry(root, path) {
        *slot = value;
    }
}

/// `Load` then `Store` for one parameter. `None` when the parameter stores nothing.
fn load_param(
    param: &Param,
    read: Option<&Value>,
    current: &Value,
    default: &Value,
    reset: bool,
    section: &Value,
    bom_mismatch: &mut bool,
) -> Option<Value> {
    let keep = |cur: &Value| Some(cur.clone());
    let missing = || {
        if reset {
            default.clone()
        } else {
            current.clone()
        }
    };
    match param.kind {
        Kind::Int { range, default: d } => {
            let def = d.map_or_else(|| default.clone(), |d| json!(d));
            match read.and_then(get_int) {
                Some(v) => {
                    let v = i64::from(v);
                    if range.is_some_and(|(lo, hi)| v < lo || v > hi) {
                        Some(def)
                    } else {
                        Some(json!(v))
                    }
                }
                None if reset => Some(def),
                None => keep(current),
            }
        }
        Kind::Double { range } => match read.and_then(get_double) {
            Some(v) => {
                if range.is_some_and(|(lo, hi)| v < lo || v > hi) {
                    Some(default.clone())
                } else {
                    Some(float(v))
                }
            }
            None => Some(missing()),
        },
        Kind::Bool { default: d } => {
            let def = d.map_or_else(|| default.clone(), Value::Bool);
            match read.and_then(get_bool) {
                Some(v) => Some(Value::Bool(v)),
                None if reset => Some(def),
                None => keep(current),
            }
        }
        Kind::Str => match read.and_then(get_str) {
            Some(s) => Some(json!(s)),
            None => Some(missing()),
        },
        Kind::Path => match read.and_then(get_str) {
            Some(s) => Some(json!(s.replace('\\', "/"))),
            None => Some(missing()),
        },
        Kind::Enum { min, max } => match read.and_then(get_int) {
            Some(v) if (min..=max).contains(&i64::from(v)) => Some(json!(v)),
            _ => Some(missing()),
        },
        Kind::Scaled {
            min,
            max,
            default: d,
            long,
        } => {
            let inv = inv_scale();
            let def_iu = d.unwrap_or_else(|| {
                let mm = get_double(default).unwrap_or(0.0);
                ki_round(mm * inv, i64::MIN, i64::MAX)
            });
            let dval = match read.and_then(get_double) {
                Some(v) => v,
                None if !reset => return keep(current),
                None => def_iu as f64 / inv,
            };
            let (lo, hi) = if long {
                (i64::MIN, i64::MAX)
            } else {
                (i64::from(i32::MIN), i64::from(i32::MAX))
            };
            let mut val = ki_round(dval * inv, lo, hi);
            if val > max || val < min {
                val = def_iu;
            }
            Some(float(val as f64 / inv))
        }
        Kind::List(item) => match read {
            Some(Value::Array(items)) => {
                let mut out = Vec::new();
                for el in items {
                    match read_item(item, el) {
                        Some(v) => out.push(v),
                        // nlohmann throws, and the list keeps what it held.
                        None => return keep(current),
                    }
                }
                Some(Value::Array(out))
            }
            Some(_) => Some(Value::Array(Vec::new())),
            None => Some(missing()),
        },
        Kind::Typed(item) => match read.and_then(|v| read_item(item, v)) {
            Some(v) => Some(v),
            None => {
                *bom_mismatch = true;
                Some(missing())
            }
        },
        Kind::StrMap => match read {
            Some(Value::Object(map)) => {
                let mut out = Map::new();
                for (key, value) in map {
                    match value.as_str() {
                        Some(s) => {
                            out.insert(key.clone(), json!(s));
                        }
                        // A throw part way leaves what was read so far.
                        None => break,
                    }
                }
                Some(Value::Object(out))
            }
            Some(_) => keep(current),
            None => Some(missing()),
        },
        Kind::Lambda(f) => Some(f(current, read, section)),
    }
}

/// An element read through its `from_json` and written back through its `to_json`; `None`
/// when `from_json` throws.
pub(crate) fn read_item(item: Item, v: &Value) -> Option<Value> {
    match item {
        Item::Str => v.as_str().map(|s| json!(s)),
        Item::Path => v.as_str().map(|s| json!(s.replace('\\', "/"))),
        Item::FileInfo => {
            // `wxCHECK` returns early from a malformed entry, leaving a fresh id and no file.
            match v.as_array().map(Vec::as_slice) {
                Some([id, file]) => Some(json!([kiid(id.as_str()?), file.as_str()?])),
                _ => Some(json!([lambdas::nil_uuid(), ""])),
            }
        }
        Item::Sheet => {
            let mut uuid = lambdas::nil_uuid();
            let mut name = String::new();
            let mut filename = String::new();
            if let Some(obj) = v.as_object() {
                if let Some(u) = obj.get("uuid") {
                    uuid = kiid(u.as_str()?);
                }
                if let Some(n) = obj.get("name") {
                    name = n.as_str()?.to_string();
                }
                if let Some(f) = obj.get("filename") {
                    filename = f.as_str()?.to_string();
                }
            }
            Some(json!({"uuid": uuid, "name": name, "filename": filename}))
        }
        Item::Bom => read_bom(v),
        Item::BomFmt => read_bom_fmt(v),
    }
}

/// `KIID( std::string ).AsString()`: a UUID in lower case, or a legacy timestamp of up to
/// eight hex digits in the last four bytes.
pub(crate) fn kiid(s: &str) -> String {
    if !s.is_empty() && s.len() <= 8 && s.chars().all(|c| c.is_ascii_hexdigit()) {
        return format!("00000000-0000-0000-0000-{:0>12}", s.to_ascii_lowercase());
    }
    let hex: String = s
        .trim_start_matches('{')
        .trim_end_matches('}')
        .chars()
        .filter(|&c| c != '-')
        .collect();
    if hex.len() == 32 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        let h = hex.to_ascii_lowercase();
        return format!(
            "{}-{}-{}-{}-{}",
            &h[0..8],
            &h[8..12],
            &h[12..16],
            &h[16..20],
            &h[20..32]
        );
    }
    s.to_string()
}

/// `j.at( key ).get_to( string )`.
fn req_str<'a>(obj: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    obj.get(key)?.as_str()
}

fn req_bool(obj: &Map<String, Value>, key: &str) -> Option<bool> {
    obj.get(key)?.as_bool()
}

/// `j.value( key, default )` for a boolean: the default when absent, a throw when present
/// with another type.
fn opt_bool(obj: &Map<String, Value>, key: &str, default: bool) -> Option<bool> {
    match obj.get(key) {
        None => Some(default),
        Some(v) => v.as_bool(),
    }
}

/// `from_json( BOM_PRESET )` then `to_json`.
fn read_bom(v: &Value) -> Option<Value> {
    let obj = v.as_object()?;
    let name = req_str(obj, "name")?;
    let fields = match obj.get("fields_ordered") {
        None => Vec::new(),
        Some(Value::Array(items)) => items.iter().map(read_bom_field).collect::<Option<_>>()?,
        Some(_) => return None,
    };
    let sort_field = req_str(obj, "sort_field")?;
    let sort_asc = req_bool(obj, "sort_asc")?;
    let filter_string = req_str(obj, "filter_string")?;
    // NLOHMANN_JSON_SERIALIZE_ENUM: an unknown value is the first, `reference`.
    let filter_scope = match obj.get("filter_scope") {
        Some(Value::String(s)) if s == "visible" || s == "all" => s.as_str(),
        _ => "reference",
    };
    let group_symbols = req_bool(obj, "group_symbols")?;
    let exclude_dnp = req_bool(obj, "exclude_dnp")?;
    let include_excluded = opt_bool(obj, "include_excluded_from_bom", false)?;
    Some(json!({
        "name": name,
        "fields_ordered": fields,
        "sort_field": sort_field,
        "sort_asc": sort_asc,
        "filter_string": filter_string,
        "filter_scope": filter_scope,
        "group_symbols": group_symbols,
        "exclude_dnp": exclude_dnp,
        "include_excluded_from_bom": include_excluded,
    }))
}

fn read_bom_field(v: &Value) -> Option<Value> {
    let obj = v.as_object()?;
    Some(json!({
        "name": req_str(obj, "name")?,
        "label": req_str(obj, "label")?,
        "show": req_bool(obj, "show")?,
        "group_by": req_bool(obj, "group_by")?,
    }))
}

/// `from_json( BOM_FMT_PRESET )` then `to_json`.
fn read_bom_fmt(v: &Value) -> Option<Value> {
    let obj = v.as_object()?;
    Some(json!({
        "name": req_str(obj, "name")?,
        "field_delimiter": req_str(obj, "field_delimiter")?,
        "string_delimiter": req_str(obj, "string_delimiter")?,
        "ref_delimiter": req_str(obj, "ref_delimiter")?,
        "ref_range_delimiter": req_str(obj, "ref_range_delimiter")?,
        "keep_tabs": req_bool(obj, "keep_tabs")?,
        "keep_line_breaks": req_bool(obj, "keep_line_breaks")?,
        "include_byte_order_mark": opt_bool(obj, "include_byte_order_mark", false)?,
    }))
}
