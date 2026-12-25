// Ported from KiCad: common/dialogs/panel_setup_netclasses.cpp (PANEL_SETUP_NETCLASSES constructor's line style names, loadNetclasses, TransferDataFromWindow, validateNetclassName, validateNetclassClearance, OnRemoveNetclassClick, Validate), common/dialogs/panel_setup_netclasses_base.cpp (the grids' column labels), common/api/api_handler_common.cpp (API_HANDLER_COMMON::handleSetNetClassAssignments's messages), common/gal/color4d.cpp (COLOR4D::ToCSSString) @ 717864d
// Deliberate differences: the panel's two grids are lists given whole: `classes` (one row a class, the Default class's row included) and `patterns`. A row may leave cells out: a class already in the project keeps those values, and a new one has them unset. The panel makes every class other than Default anew, so it drops a value no cell shows (the diff-pair via gap); here a class the rows keep keeps it, as KiCad's API keeps it. A rename is a class taken out and one put in: the patterns of the old name move to Default unless `patterns` is given too, where the panel renames them. The explicit assignments and net colours, which KiCad edits in the schematic and the Appearance panel rather than here, are the `assignments` and `net_colors` fields of this page; they are checked with the messages of KiCad's API. A Default row that changes a read-only cell (its name, PCB colour, colour or line style) or empties a cell (the panel's editors don't let it) is refused, where the panel's cells can't be changed. Lengths are millimetres; the schematic thicknesses are millimetres too and are stored in whole mils, as the project file holds them.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Board Setup > Design Rules > Net Classes: the project's net classes, the patterns that assign
//! them to nets, the nets assigned them by name, and the nets' colours.

use std::collections::{BTreeMap, BTreeSet};

use lf_board::css_color::{Rgba, UNSPECIFIED, css, parse_colour};
use lf_board::net_settings::NetSettings;
use lf_board::project::NetClass;
use lf_geom::{iu_to_mm, mm_to_iu};
use serde_json::{Map, Value, json};

use super::{SetupPage, StagedSetup, fields_of};
use crate::document::Document;
use crate::error::ApiError;

/// The page.
pub struct NetClasses;

const NAME: &str = "net_classes";

/// The page's fields.
const FIELDS: &[&str] = &["classes", "patterns", "assignments", "net_colors"];

/// The class grid's columns, by their labels in snake case.
const COLUMNS: &[&str] = &[
    "name",
    "clearance",
    "track_width",
    "via_size",
    "via_hole",
    "microvia_size",
    "microvia_hole",
    "dp_width",
    "dp_gap",
    "tuning_profile",
    "pcb_color",
    "wire_thickness",
    "bus_thickness",
    "color",
    "line_style",
];

/// The pattern grid's columns.
const PATTERN_COLUMNS: &[&str] = &["pattern", "net_class"];

/// `g_lineStyleNames`: the line style cell's choices; a class's style is its index less one.
const LINE_STYLES: &[&str] = &[
    "<Not defined>",
    "Solid",
    "Dashed",
    "Dotted",
    "Dash-Dot",
    "Dash-Dot-Dot",
];

/// `MAXIMUM_CLEARANCE`: 500 mm.
const MAXIMUM_CLEARANCE_MM: f64 = 500.0;

/// The PCB length columns, with the class value each stands for.
type Length = (&'static str, fn(&mut NetClass) -> &mut Option<i32>);
const LENGTHS: &[Length] = &[
    ("clearance", |c| &mut c.clearance),
    ("track_width", |c| &mut c.track_width),
    ("via_size", |c| &mut c.via_diameter),
    ("via_hole", |c| &mut c.via_drill),
    ("microvia_size", |c| &mut c.microvia_diameter),
    ("microvia_hole", |c| &mut c.microvia_drill),
    ("dp_width", |c| &mut c.diff_pair_width),
    ("dp_gap", |c| &mut c.diff_pair_gap),
];

/// The schematic thickness columns, kept in mils.
const THICKNESSES: &[Length] = &[
    ("wire_thickness", |c| &mut c.wire_width),
    ("bus_thickness", |c| &mut c.bus_width),
];

impl SetupPage for NetClasses {
    const NAME: &'static str = NAME;

    /// `loadNetclasses`: the classes by priority with the Default class last, the patterns in
    /// order; then the explicit assignments and the net colours, by net name.
    fn get(doc: &Document) -> Value {
        let nets = settings_of(doc);
        let mut classes: Vec<&NetClass> = nets.net_classes().collect();
        // A stable sort, as the classes come by name.
        classes.sort_by_key(|c| c.priority.unwrap_or(-1));
        let mut rows: Vec<Value> = classes.into_iter().map(row_of).collect();
        rows.push(row_of(nets.default_netclass()));
        let patterns: Vec<Value> = nets
            .patterns
            .iter()
            .map(|(class, pattern)| json!({"pattern": pattern, "net_class": class}))
            .collect();
        let colours: Map<String, Value> = nets
            .net_colors
            .iter()
            .map(|(net, c)| (net.clone(), json!(css(*c))))
            .collect();
        json!({
            "classes": rows,
            "patterns": patterns,
            "assignments": nets.assignments,
            "net_colors": colours,
        })
    }

    /// `TransferDataFromWindow`, with the panel's checks: the rows replace the classes, the
    /// pattern rows the patterns; the assignments and net colours, when given, replace theirs.
    fn stage(doc: &Document, fields: &Value) -> Result<StagedSetup, ApiError> {
        let fields = fields_of(NAME, fields, FIELDS)?;
        let before = settings_of(doc);
        let mut nets = before.clone();
        if let Some(rows) = fields.get("classes") {
            set_classes(&mut nets, rows)?;
            if fields.get("patterns").is_none() {
                // `OnRemoveNetclassClick`: a pattern naming a class that went names Default.
                let kept: BTreeSet<String> = class_names(&nets);
                for (class, _) in &mut nets.patterns {
                    if !kept.contains(class.as_str()) {
                        *class = NetClass::DEFAULT_NAME.to_string();
                    }
                }
            }
        }
        if let Some(rows) = fields.get("patterns") {
            set_patterns(&mut nets, rows)?;
        }
        if let Some(map) = fields.get("assignments") {
            set_assignments(&mut nets, map)?;
        }
        if let Some(map) = fields.get("net_colors") {
            set_colours(&mut nets, map)?;
        }
        if nets == before {
            return Ok(StagedSetup::default());
        }
        let mut tree = doc.project().settings().clone();
        if let Value::Object(root) = &mut tree {
            let section = root
                .entry("net_settings")
                .or_insert_with(|| Value::Object(Map::new()));
            if !section.is_object() {
                *section = Value::Object(Map::new());
            }
            if let (Value::Object(section), Value::Object(stored)) = (section, nets.to_json()) {
                section.extend(stored);
            }
        }
        Ok(StagedSetup {
            project: Some(tree),
            ..StagedSetup::default()
        })
    }
}

/// The project's net settings, as the page edits them.
fn settings_of(doc: &Document) -> NetSettings {
    doc.project()
        .settings()
        .get("net_settings")
        .map(NetSettings::from_json)
        .unwrap_or_default()
}

/// The names a pattern or assignment may give: the classes and Default.
fn class_names(nets: &NetSettings) -> BTreeSet<String> {
    nets.net_classes()
        .map(|c| c.name.clone())
        .chain([NetClass::DEFAULT_NAME.to_string()])
        .collect()
}

/// `netclassToGridRow`.
fn row_of(class: &NetClass) -> Value {
    let mut row = Map::new();
    row.insert("name".into(), json!(class.name));
    let mut class = class.clone();
    for (column, value) in LENGTHS {
        row.insert((*column).into(), json!(value(&mut class).map(iu_to_mm)));
    }
    row.insert("tuning_profile".into(), json!(class.tuning_profile));
    row.insert("pcb_color".into(), json!(css(class.pcb_color)));
    for (column, value) in THICKNESSES {
        row.insert((*column).into(), json!(value(&mut class).map(mils_to_mm)));
    }
    row.insert("color".into(), json!(css(class.schematic_color)));
    let style = class.line_style.map_or(0, |s| s + 1) as usize;
    row.insert(
        "line_style".into(),
        json!(LINE_STYLES.get(style).copied().unwrap_or(LINE_STYLES[0])),
    );
    Value::Object(row)
}

/// Mils as millimetres, through the schematic's internal units (`schIUScale`) so a whole
/// number of mils reads as the millimetres it is.
fn mils_to_mm(mils: i32) -> f64 {
    (mils as f64 * 254.0) / 10_000.0
}

/// Millimetres as the whole mils the project file keeps: `schIUScale.mmToIU` then
/// `IUToMils`.
fn mm_to_mils(mm: f64) -> i32 {
    let iu = (mm * 10_000.0).round();
    (iu / 254.0).round() as i32
}

fn invalid(message: impl std::fmt::Display) -> ApiError {
    ApiError::invalid(format!("{NAME}: {message}"))
}

/// The class rows: each a class, Default's among them.
fn set_classes(nets: &mut NetSettings, rows: &Value) -> Result<(), ApiError> {
    let rows = rows
        .as_array()
        .ok_or_else(|| invalid("classes is a list of rows, one a class"))?;
    let mut names: Vec<(usize, String)> = Vec::new();
    for (n, row) in rows.iter().enumerate() {
        let row = row
            .as_object()
            .ok_or_else(|| invalid(format!("classes[{n}] must be an object of its cells")))?;
        if let Some(key) = row.keys().find(|k| !COLUMNS.contains(&k.as_str())) {
            return Err(invalid(format!(
                "classes[{n}] has no cell {key:?}; the columns are {}",
                COLUMNS.join(", ")
            )));
        }
        let name = row
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| invalid(format!("classes[{n}] needs its name")))?;
        // `validateNetclassName`.
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err(invalid("Netclass must have a name."));
        }
        if names
            .iter()
            .any(|(_, other)| other.trim().to_lowercase() == trimmed.to_lowercase())
        {
            return Err(invalid("Netclass name already in use."));
        }
        names.push((n, name.to_string()));
    }
    if !names.iter().any(|(_, n)| n == NetClass::DEFAULT_NAME) {
        return Err(invalid("The default net class is required."));
    }

    let mut classes = Vec::new();
    let mut priority = 0;
    for (n, name) in names {
        let row = rows[n].as_object().unwrap();
        let is_default = name == NetClass::DEFAULT_NAME;
        let mut class = nets
            .net_class(&name)
            .cloned()
            .unwrap_or_else(|| NetClass::new(name.clone()));
        apply_row(&mut class, row, n, is_default)?;
        if is_default {
            class.priority = Some(i32::MAX);
            nets.set_default_netclass(class);
        } else {
            // `gridRowToNetclass`: a class's priority is its row among the classes.
            class.priority = Some(priority);
            priority += 1;
            classes.push(class);
        }
    }
    nets.set_net_classes(classes);
    Ok(())
}

/// One row's cells onto its class.
fn apply_row(
    class: &mut NetClass,
    row: &Map<String, Value>,
    n: usize,
    is_default: bool,
) -> Result<(), ApiError> {
    let cell = |column: &str| row.get(column);
    let number = |column: &str, value: &Value| -> Result<Option<f64>, ApiError> {
        match value {
            Value::Null if is_default => Err(invalid(format!(
                "the Default class needs a {column}: KiCad's panel doesn't let its cells be \
                 empty"
            ))),
            Value::Null => Ok(None),
            v => v.as_f64().map(Some).ok_or_else(|| {
                invalid(format!(
                    "classes[{n}].{column} must be millimetres, or null for none"
                ))
            }),
        }
    };
    for (column, value) in LENGTHS {
        if let Some(raw) = cell(column) {
            let mm = number(column, raw)?;
            // `validateNetclassClearance`.
            if *column == "clearance" && mm.is_some_and(|mm| mm > MAXIMUM_CLEARANCE_MM) {
                return Err(invalid(
                    "Clearance was too large.  It has been clipped to 500 mm.",
                ));
            }
            *value(class) = mm.map(mm_to_iu);
        }
    }
    for (column, value) in THICKNESSES {
        if let Some(raw) = cell(column) {
            *value(class) = number(column, raw)?.map(mm_to_mils);
        }
    }
    if let Some(raw) = cell("tuning_profile") {
        class.tuning_profile = raw
            .as_str()
            .ok_or_else(|| invalid(format!("classes[{n}].tuning_profile must be text")))?
            .to_string();
    }
    let read_only = |column: &str, changed: bool| {
        if is_default && changed {
            Err(invalid(format!(
                "the Default class's {column} can't be changed: KiCad's panel keeps that cell \
                 read-only"
            )))
        } else {
            Ok(())
        }
    };
    for (column, slot) in [
        ("pcb_color", &mut class.pcb_color),
        ("color", &mut class.schematic_color),
    ] {
        if let Some(raw) = cell(column) {
            let colour = colour_of(raw, &format!("classes[{n}].{column}"))?;
            read_only(column, colour != *slot)?;
            *slot = colour;
        }
    }
    if let Some(raw) = cell("line_style") {
        let index = raw
            .as_str()
            .and_then(|s| LINE_STYLES.iter().position(|n| *n == s))
            .ok_or_else(|| {
                invalid(format!(
                    "classes[{n}].line_style must be one of {}",
                    LINE_STYLES.join(", ")
                ))
            })?;
        let style = (index > 0).then(|| index as i32 - 1);
        read_only("line_style", style != class.line_style)?;
        class.line_style = style;
    }
    Ok(())
}

/// A colour cell: CSS text as KiCad writes colours, or null for none.
fn colour_of(raw: &Value, at: &str) -> Result<Rgba, ApiError> {
    match raw {
        Value::Null => Ok(UNSPECIFIED),
        Value::String(text) => parse_colour(text).ok_or_else(|| {
            invalid(format!(
                "{at}: {text:?} isn't a colour; give rgb(r, g, b), rgba(r, g, b, a) or #rrggbb"
            ))
        }),
        _ => Err(invalid(format!("{at} must be a colour as text, or null"))),
    }
}

/// The pattern rows, which replace the patterns: `SetNetclassPatternAssignment` for each.
fn set_patterns(nets: &mut NetSettings, rows: &Value) -> Result<(), ApiError> {
    let rows = rows
        .as_array()
        .ok_or_else(|| invalid("patterns is a list of {\"pattern\": ..., \"net_class\": ...}"))?;
    let known = class_names(nets);
    let mut patterns = Vec::new();
    for (n, row) in rows.iter().enumerate() {
        let row = row
            .as_object()
            .filter(|r| r.keys().all(|k| PATTERN_COLUMNS.contains(&k.as_str())))
            .ok_or_else(|| {
                invalid(format!(
                    "patterns[{n}] must be {{\"pattern\": ..., \"net_class\": ...}}"
                ))
            })?;
        let text = |key: &str| row.get(key).and_then(Value::as_str).unwrap_or("");
        let (pattern, class) = (text("pattern"), text("net_class"));
        if pattern.is_empty() {
            return Err(invalid(
                "pattern cannot be empty in a netclass pattern assignment",
            ));
        }
        if !known.contains(class) {
            return Err(invalid(format!(
                "unknown netclass '{class}' in pattern assignment"
            )));
        }
        patterns.push((pattern.to_string(), class.to_string()));
    }
    nets.clear_netclass_pattern_assignments();
    for (pattern, class) in patterns {
        nets.set_netclass_pattern_assignment(&pattern, &class);
    }
    Ok(())
}

/// The explicit assignments, which replace them: a net to its classes; an empty list takes
/// the net out.
fn set_assignments(nets: &mut NetSettings, map: &Value) -> Result<(), ApiError> {
    let map = map
        .as_object()
        .ok_or_else(|| invalid("assignments is an object of net names to lists of classes"))?;
    let known = class_names(nets);
    let mut assignments: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (net, classes) in map {
        if net.is_empty() {
            return Err(invalid("net name cannot be empty in a netclass assignment"));
        }
        let classes = classes
            .as_array()
            .and_then(|list| list.iter().map(Value::as_str).collect::<Option<Vec<_>>>())
            .ok_or_else(|| invalid(format!("assignments.{net} must be a list of class names")))?;
        if let Some(class) = classes.iter().find(|c| !known.contains(**c)) {
            return Err(invalid(format!(
                "unknown netclass '{class}' in net assignment"
            )));
        }
        if !classes.is_empty() {
            let set: BTreeSet<String> = classes.iter().map(|c| c.to_string()).collect();
            assignments.insert(net.clone(), set.into_iter().collect());
        }
    }
    nets.assignments = assignments;
    Ok(())
}

/// The net colours, which replace them: a net to its colour; null takes it out.
fn set_colours(nets: &mut NetSettings, map: &Value) -> Result<(), ApiError> {
    let map = map
        .as_object()
        .ok_or_else(|| invalid("net_colors is an object of net names to colours"))?;
    let mut colours = BTreeMap::new();
    for (net, raw) in map {
        if raw.is_null() {
            continue;
        }
        colours.insert(net.clone(), colour_of(raw, &format!("net_colors.{net}"))?);
    }
    nets.net_colors = colours;
    Ok(())
}
