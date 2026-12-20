// Ported from KiCad: common/project/project_file.cpp (text_variables; MigrateFromLegacy's text_variables), common/project/net_settings.cpp (classes, getInPcbUnits), pcbnew/board_design_settings.cpp (the `rules` object under board.design_settings) @ 2608f6001b
// Deliberate differences: KiCad reads these through its JSON settings framework, which also migrates old schema versions and writes the file back; this reads the keys it needs from the JSON as stored and has no writer. A class is taken as long as it has a name, and a value of the wrong JSON type is left unset, as `readNetClass` does. Colours and line styles of a class aren't read. Of a legacy `.pro` file only the text variables are migrated; its net classes and design rules aren't. The class and assignment rules are read by `NetSettings::from_json` in lf-board.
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

    let design_settings = root.get("board").and_then(|b| b.get("design_settings"));
    let design_rules = design_settings
        .and_then(|d| d.get("rules"))
        .cloned()
        .unwrap_or(Value::Null);
    let design_defaults = design_settings
        .and_then(|d| d.get("defaults"))
        .cloned()
        .unwrap_or(Value::Null);

    Ok(ProjectSettings {
        text_variables,
        net_classes,
        design_rules,
        design_defaults,
        net_settings,
    })
}

/// Reads project settings from the text of a legacy (KiCad 5) `.pro` file:
/// `PROJECT_FILE::MigrateFromLegacy`'s text variables, `[text_variables]` keys `1`, `2`, ... in
/// turn, each `name:value`, a value with a second colon being skipped as `wxSplit` leaves it in
/// three tokens.
pub fn parse_legacy_project(text: &str) -> ProjectSettings {
    let mut section = String::new();
    let mut entries: BTreeMap<String, String> = BTreeMap::new();
    for line in text.lines() {
        let line = line.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.trim().to_string();
        } else if section == "text_variables"
            && let Some((key, value)) = line.split_once('=')
        {
            entries.insert(key.trim().to_string(), value.to_string());
        }
    }
    let mut text_variables = BTreeMap::new();
    for index in 1.. {
        let Some(entry) = entries.get(&index.to_string()) else {
            break;
        };
        let tokens: Vec<&str> = entry.split(':').collect();
        if let [name, value] = tokens[..] {
            text_variables.insert(name.to_string(), value.to_string());
        }
    }
    ProjectSettings {
        text_variables,
        ..ProjectSettings::default()
    }
}

/// The project of the board at `board_path`: its sibling `.kicad_pro`, else a legacy `.pro`
/// migrated as KiCad migrates it, else `None`.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_board_project(board_path: &Path) -> Result<Option<ProjectSettings>, ReadError> {
    let pro = board_path.with_extension("kicad_pro");
    if pro.is_file() {
        return read_project(&pro).map(Some);
    }
    let legacy = board_path.with_extension("pro");
    if legacy.is_file() {
        let text = std::fs::read_to_string(&legacy)
            .map_err(|e| ReadError::Io(format!("{}: {e}", legacy.display())))?;
        return Ok(Some(parse_legacy_project(&text)));
    }
    Ok(None)
}

#[cfg(test)]
mod legacy_tests {
    use super::*;

    #[test]
    fn a_legacy_project_gives_its_text_variables() {
        let text = "update=x\n[text_variables]\n1=plot:plot_files/\n2=stuff:whatever you want\n3=a:b:c\n5=late:no\n[other]\n4=x:y\n";
        let p = parse_legacy_project(text);
        assert_eq!(
            p.text_variables,
            BTreeMap::from([
                ("plot".to_string(), "plot_files/".to_string()),
                ("stuff".to_string(), "whatever you want".to_string()),
            ])
        );
    }
}
