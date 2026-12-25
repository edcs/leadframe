// Ported from KiCad: common/settings/json_settings.cpp (JSON_SETTINGS::Migrate), common/project/project_file.cpp (PROJECT_FILE::migrateSchema1To2, migrateSchema2To3, migrateSchema3To4), common/project/board_project_settings.cpp (PARAM_LAYER_PRESET::MigrateToV9Layers, MigrateToNamedRenderLayers), common/layer_id.cpp (BoardLayerFromLegacyId), common/project/net_settings.cpp (NET_SETTINGS::migrateSchema0to1 to migrateSchema4to5), common/project/tuning_profiles.cpp (TUNING_PROFILES::migrateSchema0to1, migrateSchema1to2), pcbnew/board_design_settings.cpp (BOARD_DESIGN_SETTINGS::migrateSchema0to1, the 1 to 2 migration, migrateSchema2to3, migrateSchema3to4) @ 717864d
// Deliberate differences: a migration step that would make nlohmann throw fails the migration (KiCad catches the throw for nested settings; for the project file itself it escapes the load).
// SPDX-License-Identifier: GPL-3.0-or-later

//! Schema migrations of the project file and its nested settings.

use serde_json::{Value, json};

use crate::drc::Exclusion;
use crate::json::{self, get_int};
use crate::lambdas::visibility_name;
use lf_board::net_bus::convert_to_new_overbar_notation;

/// A migration step: `false` when it fails.
type Step = fn(&mut Value) -> bool;

/// `JSON_SETTINGS::Migrate`: the steps from the file's version to `schema`, each setting
/// `meta.version` as it succeeds. `false` when a step is missing or fails.
fn run(doc: &mut Value, schema: i64, steps: &[(i64, Step)]) -> bool {
    let Some(mut version) = json::get(doc, "meta.version")
        .and_then(get_int)
        .map(i64::from)
    else {
        return false;
    };
    while version < schema {
        let Some((_, step)) = steps.iter().find(|(from, _)| *from == version) else {
            return false;
        };
        if !step(doc) {
            return false;
        }
        version += 1;
        json::set(doc, "meta.version", json!(version));
    }
    true
}

/// The project file itself, schema 4.
pub(crate) fn project(doc: &mut Value) -> bool {
    run(
        doc,
        4,
        &[
            (1, project_1_to_2),
            (2, project_2_to_3),
            (3, project_3_to_4),
        ],
    )
}

/// `BoardLayerFromLegacyId`.
fn board_layer_from_legacy_id(id: i32) -> i32 {
    match id {
        0 => 0,
        31 => 2,
        -2 | -1 => id,
        i32::MIN..=-3 => -1,
        1..=30 => 4 + (id - 1) * 2,
        32 => 11,
        33 => 9,
        34 => 15,
        35 => 13,
        36 => 7,
        37 => 5,
        38 => 3,
        39 => 1,
        40 => 17,
        41 => 19,
        42 => 21,
        43 => 23,
        44 => 25,
        45 => 27,
        46 => 29,
        47 => 31,
        48 => 33,
        49 => 35,
        50..=58 => 39 + (id - 50) * 2,
        59 => 37,
        _ => -1,
    }
}

fn is_integer(v: &Value) -> bool {
    v.is_i64() || v.is_u64()
}

fn each_preset(doc: &mut Value, f: fn(&mut Value)) -> bool {
    if let Some(Value::Array(presets)) = json::get_mut(doc, "board.layer_presets") {
        for entry in presets {
            f(entry);
        }
    }
    true
}

/// `PARAM_LAYER_PRESET::MigrateToV9Layers`.
fn v9_layers(entry: &mut Value) {
    let Some(obj) = entry.as_object_mut() else {
        return;
    };
    let Some(layers) = obj.get("layers") else {
        return;
    };
    let migrated: Vec<Value> = layers
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .filter(|l| is_integer(l))
        .filter_map(get_int)
        .map(|l| json!(board_layer_from_legacy_id(l)))
        .collect();
    obj.insert("layers".into(), Value::Array(migrated));
    if let Some(active) = obj.get("activeLayer").and_then(get_int) {
        obj.insert(
            "activeLayer".into(),
            json!(board_layer_from_legacy_id(active)),
        );
    }
}

/// `PARAM_LAYER_PRESET::MigrateToNamedRenderLayers`.
fn named_render_layers(entry: &mut Value) {
    const V8_GAL_LAYER_ID_START: i64 = 125;
    let Some(obj) = entry.as_object_mut() else {
        return;
    };
    let Some(layers) = obj.get("renderLayers") else {
        return;
    };
    let migrated: Vec<Value> = layers
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or_default()
        .iter()
        .filter(|l| is_integer(l))
        .filter_map(|l| l.as_i64())
        .filter_map(|l| visibility_name(l - V8_GAL_LAYER_ID_START))
        .map(|n| json!(n))
        .collect();
    obj.insert("renderLayers".into(), Value::Array(migrated));
}

fn project_1_to_2(doc: &mut Value) -> bool {
    each_preset(doc, v9_layers)
}

fn project_2_to_3(doc: &mut Value) -> bool {
    each_preset(doc, named_render_layers)
}

/// Older saves wrote an empty alias table before importing a schematic's aliases.
fn project_3_to_4(doc: &mut Value) -> bool {
    if let Some(Value::Object(aliases)) = json::get(doc, "schematic.bus_aliases")
        && aliases.is_empty()
    {
        json::set(doc, "schematic.bus_aliases", Value::Null);
    }
    true
}

/// `net_settings`, schema 5.
pub(crate) fn net_settings(doc: &mut Value) -> bool {
    run(
        doc,
        5,
        &[
            (0, net_0_to_1),
            (1, |_| true),
            (2, net_2_to_3),
            (3, net_3_to_4),
            (4, net_4_to_5),
        ],
    )
}

fn classes(doc: &mut Value) -> Option<&mut Vec<Value>> {
    doc.get_mut("classes")?.as_array_mut()
}

/// New overbar notation in the nets of each class.
fn net_0_to_1(doc: &mut Value) -> bool {
    let Some(classes) = classes(doc) else {
        return true;
    };
    for class in classes {
        if let Some(Value::Array(nets)) = class.get_mut("nets") {
            for net in nets.iter_mut() {
                let Some(name) = net.as_str() else {
                    return false;
                };
                *net = json!(convert_to_new_overbar_notation(name));
            }
        }
    }
    true
}

/// Each class's nets become patterns.
fn net_2_to_3(doc: &mut Value) -> bool {
    let Some(list) = classes(doc) else {
        return true;
    };
    let mut patterns = Vec::new();
    for class in list.iter() {
        let (Some(name), Some(Value::Array(nets))) = (class.get("name"), class.get("nets")) else {
            continue;
        };
        let Some(name) = name.as_str() else {
            return false;
        };
        for net in nets {
            let Some(net) = net.as_str() else {
                return false;
            };
            patterns.push(json!({"pattern": net, "netclass": name}));
        }
    }
    json::set(doc, "netclass_patterns", Value::Array(patterns));
    true
}

/// Priorities for the classes, and lists of classes for the assignments.
fn net_3_to_4(doc: &mut Value) -> bool {
    if let Some(classes) = classes(doc) {
        let mut priority = 0;
        for class in classes {
            let Some(obj) = class.as_object_mut() else {
                return false;
            };
            let Some(name) = obj.entry("name").or_insert(Value::Null).as_str() else {
                return false;
            };
            let p = if name == "Default" {
                i64::from(i32::MAX)
            } else {
                priority += 1;
                priority - 1
            };
            obj.insert("priority".into(), json!(p));
        }
    }
    if let Some(Value::Object(map)) = doc.get("netclass_assignments") {
        let mut migrated = serde_json::Map::new();
        for (net, class) in map {
            let Some(class) = class.as_str() else {
                return false;
            };
            let list = if class.is_empty() {
                json!([])
            } else {
                json!([class])
            };
            migrated.insert(net.clone(), list);
        }
        json::set(doc, "netclass_assignments", Value::Object(migrated));
    }
    true
}

/// An empty tuning profile name for each class.
fn net_4_to_5(doc: &mut Value) -> bool {
    let Some(classes) = classes(doc) else {
        return true;
    };
    for class in classes {
        let Some(obj) = class.as_object_mut() else {
            return false;
        };
        obj.insert("tuning_profile".into(), json!(""));
    }
    true
}

/// `tuning_profiles`, schema 2.
pub(crate) fn tuning_profiles(doc: &mut Value) -> bool {
    fn each(doc: &mut Value, f: fn(&mut serde_json::Map<String, Value>)) -> bool {
        let Some(Value::Array(profiles)) = doc.get_mut("tuning_profiles_impedance_geometric")
        else {
            return true;
        };
        for profile in profiles {
            let Some(obj) = profile.as_object_mut() else {
                return false;
            };
            f(obj);
        }
        true
    }
    run(
        doc,
        2,
        &[
            (0, |doc| {
                each(doc, |p| {
                    p.insert("frequency".into(), json!(1e9));
                    p.insert("model_solder_mask".into(), json!(false));
                })
            }),
            (1, |doc| {
                each(doc, |p| {
                    p.insert("net_chain_bridge_prop_delay".into(), json!(0));
                })
            }),
        ],
    )
}

/// `component_class_settings`, schema 0: nothing to migrate from.
pub(crate) fn component_class_settings(doc: &mut Value) -> bool {
    run(doc, 0, &[])
}

/// `board.design_settings`, schema 4.
pub(crate) fn board_design_settings(doc: &mut Value) -> bool {
    run(
        doc,
        4,
        &[
            (0, bds_0_to_1),
            (1, bds_1_to_2),
            (2, bds_2_to_3),
            (3, bds_3_to_4),
        ],
    )
}

/// The dimension precision became a count of decimal places.
fn bds_0_to_1(doc: &mut Value) -> bool {
    let units = json::get(doc, "defaults.dimension_units").filter(|v| is_integer(v));
    let precision = json::get(doc, "defaults.dimension_precision").filter(|v| is_integer(v));
    let (Some(units), Some(precision)) = (units.and_then(get_int), precision.and_then(get_int))
    else {
        return true;
    };
    let extra = match units {
        0 => 3,
        2 => 2,
        _ => 0,
    };
    json::set(
        doc,
        "defaults.dimension_precision",
        json!(precision + extra),
    );
    true
}

/// The mask and paste margins moved to the board file.
fn bds_1_to_2(doc: &mut Value) -> bool {
    for key in [
        "solder_mask_clearance",
        "solder_mask_min_width",
        "solder_paste_clearance",
        "solder_paste_margin_ratio",
    ] {
        if let Some(Value::Object(rules)) = doc.get_mut("rules") {
            rules.remove(key);
        }
    }
    true
}

/// DRC exclusions in object form.
fn bds_2_to_3(doc: &mut Value) -> bool {
    let Some(exclusions) = json::get(doc, "drc_exclusions") else {
        return true;
    };
    let entries: Vec<&Value> = match exclusions {
        Value::Array(a) => a.iter().collect(),
        Value::Object(o) => o.values().collect(),
        Value::Null => Vec::new(),
        v => vec![v],
    };
    let mut migrated = Vec::new();
    for entry in entries {
        let exclusion = match entry {
            Value::Object(_) => {
                migrated.push(entry.clone());
                continue;
            }
            Value::Array(a) if !a.is_empty() => {
                let Some(data) = a[0].as_str() else {
                    return false;
                };
                let comment = match a.get(1) {
                    Some(c) => match c.as_str() {
                        Some(c) => c,
                        None => return false,
                    },
                    None => "",
                };
                Exclusion::from_legacy(data, comment)
            }
            Value::String(data) => Exclusion::from_legacy(data, ""),
            _ => continue,
        };
        if exclusion.sort_key().is_some_and(|k| !k.is_empty()) {
            migrated.push(exclusion.to_json());
        }
    }
    json::set(doc, "drc_exclusions", Value::Array(migrated));
    true
}

/// `text_thickness` became `line_width`, which also checks silkscreen graphics.
fn bds_3_to_4(doc: &mut Value) -> bool {
    fn rename(doc: &mut Value, parent: &str, old: &str, new: &str) {
        let Some(Value::Object(obj)) = doc.get_mut(parent) else {
            return;
        };
        let Some(value) = obj.remove(old) else { return };
        // A key already written by a newer build wins.
        obj.entry(new.to_string()).or_insert(value);
    }
    rename(doc, "rule_severities", "text_thickness", "line_width");
    rename(doc, "rules", "min_text_thickness", "min_silk_line_width");
    true
}
