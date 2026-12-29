// Ported from KiCad: none (reading a board's project through lf-project)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading a project file: a `.kicad_pro` through lf-project, or a legacy `.pro`.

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
        let bytes = std::fs::read(&legacy)
            .map_err(|e| ReadError::Io(format!("{}: {e}", legacy.display())))?;
        let folder = board_path.parent().unwrap_or(board_path).to_string_lossy();
        let config = lf_project::LegacyConfig::parse_bytes(&bytes).with_project_dir(&folder);
        let mut project = lf_project::ProjectFile::new("project.kicad_pro");
        project.migrate_from_legacy(&config);
        return Ok(Some(project.view()));
    }
    Ok(None)
}
