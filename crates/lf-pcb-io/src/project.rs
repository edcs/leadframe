// Ported from KiCad: common/project/project_file.cpp (text_variables), common/project/net_settings.cpp (classes, getInPcbUnits), pcbnew/board_design_settings.cpp (the `rules` object under board.design_settings) @ 2608f6001b
// Deliberate differences: KiCad reads these through its JSON settings framework, which also migrates old schema versions and writes the file back; this reads the keys it needs from the JSON as stored and has no writer. A class is taken as long as it has a name, and a value of the wrong JSON type is left unset, as `readNetClass` does. Colours, line styles and the schematic widths of a class aren't read.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading a `.kicad_pro` project file, read-only.

use std::collections::BTreeMap;
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;

use lf_board::{NetClass, ProjectSettings};
use lf_geom::mm_to_iu;
use serde_json::Value;

use crate::reader::ReadError;

/// Reads the project file at `path`.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_project(path: &Path) -> Result<ProjectSettings, ReadError> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| ReadError::Io(format!("{}: {e}", path.display())))?;
    parse_project(&text)
}

/// Reads project settings from the text of a `.kicad_pro` file.
pub fn parse_project(text: &str) -> Result<ProjectSettings, ReadError> {
    let root: Value = serde_json::from_str(text).map_err(|e| ReadError::Json(e.to_string()))?;

    // `text_variables`: a map of strings.
    let mut text_variables = BTreeMap::new();
    if let Some(vars) = root.get("text_variables").and_then(Value::as_object) {
        for (name, value) in vars {
            if let Some(s) = value.as_str() {
                text_variables.insert(name.clone(), s.to_string());
            }
        }
    }

    // `net_settings.classes`: an array of objects, each with a name.
    let mut net_classes = Vec::new();
    if let Some(classes) = root
        .get("net_settings")
        .and_then(|n| n.get("classes"))
        .and_then(Value::as_array)
    {
        for entry in classes {
            if let Some(nc) = read_net_class(entry) {
                net_classes.push(nc);
            }
        }
    }

    let design_rules = root
        .get("board")
        .and_then(|b| b.get("design_settings"))
        .and_then(|d| d.get("rules"))
        .cloned()
        .unwrap_or(Value::Null);

    Ok(ProjectSettings {
        text_variables,
        net_classes,
        design_rules,
    })
}

/// `readNetClass`: an entry must be an object with a name.
fn read_net_class(entry: &Value) -> Option<NetClass> {
    let obj = entry.as_object()?;
    let name = obj.get("name")?.as_str()?;
    let mut nc = NetClass::new(name);
    // `getInPcbUnits`: a number in millimetres.
    let length = |key: &str| -> Option<i32> {
        obj.get(key)
            .filter(|v| v.is_number())
            .and_then(Value::as_f64)
            .map(mm_to_iu)
    };
    nc.priority = obj
        .get("priority")
        .filter(|v| v.is_number())
        .and_then(Value::as_i64)
        .map(|p| p as i32);
    nc.clearance = length("clearance");
    nc.track_width = length("track_width");
    nc.via_diameter = length("via_diameter");
    nc.via_drill = length("via_drill");
    nc.microvia_diameter = length("microvia_diameter");
    nc.microvia_drill = length("microvia_drill");
    nc.diff_pair_width = length("diff_pair_width");
    nc.diff_pair_gap = length("diff_pair_gap");
    nc.diff_pair_via_gap = length("diff_pair_via_gap");
    Some(nc)
}
