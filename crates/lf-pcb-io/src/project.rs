// Ported from KiCad: common/project/project_file.cpp (text_variables), common/project/net_settings.cpp (classes, getInPcbUnits), pcbnew/board_design_settings.cpp (the `rules` object under board.design_settings) @ 2608f6001b
// Deliberate differences: KiCad reads these through its JSON settings framework, which also migrates old schema versions and writes the file back; this reads the keys it needs from the JSON as stored and has no writer. A class is taken as long as it has a name, and a value of the wrong JSON type is left unset, as `readNetClass` does. Colours and line styles of a class aren't read. The class and assignment rules are read by `NetSettings::from_json` in lf-board.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading a `.kicad_pro` project file, read-only.

use std::collections::BTreeMap;
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;

use lf_board::ProjectSettings;
use lf_board::net_settings::NetSettings;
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

    // `net_settings`: the classes and the rules that give each net its classes.
    let net_settings = root
        .get("net_settings")
        .map(NetSettings::from_json)
        .unwrap_or_default();
    let net_classes = net_settings.classes.clone();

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
        net_settings,
    })
}
