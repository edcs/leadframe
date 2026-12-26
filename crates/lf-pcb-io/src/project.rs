// Ported from KiCad: common/project/project_file.cpp (MigrateFromLegacy's text_variables) @ 717864d
// Deliberate differences: a `.kicad_pro` is read by lf-project, which ports KiCad's JSON settings framework. Of a legacy `.pro` file only the text variables are migrated; its net classes and design rules aren't. The class and assignment rules are read by `NetSettings::from_json` in lf-board.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading a project file: a `.kicad_pro` through lf-project, or a legacy `.pro`.

use std::collections::BTreeMap;
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;

use lf_board::ProjectSettings;

use crate::reader::ReadError;

/// Reads the project file at `path`.
#[cfg(not(target_arch = "wasm32"))]
pub fn read_project(path: &Path) -> Result<ProjectSettings, ReadError> {
    let text = std::fs::read_to_string(path)
        .map_err(|e| ReadError::Io(format!("{}: {e}", path.display())))?;
    parse_project(&text)
}

/// Reads project settings from the text of a `.kicad_pro` file, as KiCad's `PROJECT_FILE`
/// reads it: migrated, with every setting KiCad registers loaded (a missing one at its default).
pub fn parse_project(text: &str) -> Result<ProjectSettings, ReadError> {
    let file = lf_project::ProjectFile::parse(text, "project.kicad_pro")
        .map_err(|e| ReadError::Json(e.message))?;
    Ok(file.view())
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
