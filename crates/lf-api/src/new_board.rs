// Ported from KiCad: kicad/tools/kicad_manager_control.cpp (KICAD_MANAGER_CONTROL::NewProject), kicad/kicad_manager_frame.cpp (KICAD_MANAGER_FRAME::CreateNewProject) @ 97647cd
// Deliberate differences: New Project asks for a folder and a project name, and offers templates; here the board's path names both, and the project is always the default template's. The project is written first, then the schematic stub, then the board, as KiCad writes them; the stub is left alone when anything is at its path, a link included (KiCad's `FileExists` follows a link, so it writes through a dangling one, which can land outside the workspace), and a stub that can't be written is skipped, as KiCad skips a file it can't open, but no `.kicad_prl` and no template files are written: Leadframe edits the board. A board or a project already there is refused, where KiCad asks before writing over files and keeps an existing project file (and board) it finds. Only the board's own folder is made, as New Project's `Mkdir` makes it; a deeper missing folder is refused. The copper layer count, which New Project leaves at two, can be set in the same command, as a change after the board is opened.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `new_board`: the files KiCad's New Project writes, and the board opened from them.

use std::io::Write;
use std::path::Path;

use lf_commit::Origin;
use lf_pcb_io::{GENERATOR, GENERATOR_VERSION, SEXPR_BOARD_FILE_VERSION};
use lf_project::ProjectFile;
use serde_json::json;

use crate::command::{Command, Envelope};
use crate::dispatch::{NewBoardPlace, locate_new_board};
use crate::document::{Document, file_error};
use crate::edit::fresh_kiid;
use crate::error::ApiError;

/// The board stub `CreateNewProject` writes, which pcbnew opens as an empty board.
pub fn board_stub() -> String {
    format!(
        "(kicad_pcb (version {SEXPR_BOARD_FILE_VERSION}) (generator \"{GENERATOR}\") \
         (generator_version \"{GENERATOR_VERSION}\")\n)"
    )
}

/// `SEXPR_SCHEMATIC_FILE_VERSION` (`eeschema/sch_file_versions.h`), the version the stub
/// carries.
const SEXPR_SCHEMATIC_FILE_VERSION: u32 = 20261130;

/// The schematic stub `CreateNewProject` writes, with `uuid` as its root sheet's KIID.
pub fn schematic_stub(uuid: &str) -> String {
    format!(
        "(kicad_sch\n\t(version {SEXPR_SCHEMATIC_FILE_VERSION})\n\t(generator \"eeschema\")\n\t\
         (generator_version \"{GENERATOR_VERSION}\")\n\t(uuid {uuid})\n\t(paper \"A4\")\n\t\
         (lib_symbols)\n\t(sheet_instances\n\t\t(path \"/\"\n\t\t\t(page \"1\")\n\t\t)\n\t)\n\t\
         (embedded_fonts no)\n)"
    )
}

/// The checks `copper_layers` gets before anything is written: the `board_editor_layers`
/// page's own, with its message.
fn check_copper_layers(count: Option<u32>) -> Result<(), ApiError> {
    match count {
        Some(n) if !(2..=32).contains(&n) || n % 2 != 0 => Err(ApiError::invalid(
            "copper_layers must be an even number of copper layers, 2 to 32",
        )),
        _ => Ok(()),
    }
}

/// Writes the new board `path` (in the workspace `root`) and its project as New Project
/// writes them, opens it, and sets its copper layer count when `copper_layers` is given, as
/// the `board_editor_layers` page sets it: one commit by `origin`, so the board is unsaved
/// until a save. `is_open` says whether a board at a path is open already, as one whose file
/// was taken away since can be. A refusal writes nothing.
pub fn new_board(
    root: &Path,
    path: &str,
    copper_layers: Option<u32>,
    origin: Origin,
    is_open: impl Fn(&Path) -> bool,
) -> Result<Document, ApiError> {
    check_copper_layers(copper_layers)?;
    let place = locate_new_board(root, path)?;
    if is_open(&place.board) {
        return Err(ApiError::invalid(format!(
            "{} is open, though its file is gone; save it or open another",
            place.key
        )));
    }
    write_files(&place)?;
    let mut document = Document::open(&place.board, place.key)?;
    if let Some(count) = copper_layers {
        let page = Command::SetBoardSetup {
            page: "board_editor_layers".to_string(),
            fields: json!({ "copper_layers": count }),
        };
        // No client has the board yet, so there is nobody to send the change set to.
        document.execute(Envelope::new(page), origin)?;
    }
    Ok(document)
}

/// The board's folder when it is missing, then the project and the board, each made new: a
/// file that appeared meanwhile is never written over. If one can't be written, what was
/// made is taken away again.
fn write_files(place: &NewBoardPlace) -> Result<(), ApiError> {
    if let Some(folder) = &place.make_folder {
        std::fs::create_dir(folder).map_err(|e| file_error(folder, &e))?;
    }
    let project = place.board.with_extension("kicad_pro");
    let schematic = place.board.with_extension("kicad_sch");
    let written = write_files_in(&project, &schematic, &place.board);
    if written.is_err()
        && let Some(folder) = &place.make_folder
    {
        let _ = std::fs::remove_dir(folder);
    }
    written
}

/// The project, the schematic stub unless something is at its path or it can't be written,
/// then the board. If the project or the board can't be written, what this call wrote is
/// taken away again.
fn write_files_in(project: &Path, schematic: &Path, board: &Path) -> Result<(), ApiError> {
    let name = project
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    // Made before anything is written, so a failure leaves no file behind.
    let uuid = fresh_kiid()?.to_string();
    write_new(project, &ProjectFile::new_project_text(&name))?;
    // KiCad's `FileExists` follows links, so a dangling link reads as absent and KiCad writes
    // through it. Here anything at the path, a link included, stays: writing through a link
    // can land outside the workspace. KiCad also goes on when the stub can't be opened.
    let stub_written = std::fs::symlink_metadata(schematic).is_err()
        && write_new(schematic, &schematic_stub(&uuid)).is_ok();
    write_new(board, &board_stub()).inspect_err(|_| {
        let _ = std::fs::remove_file(project);
        if stub_written {
            let _ = std::fs::remove_file(schematic);
        }
    })
}

/// Writes `text` to `path`, which must not exist yet (nor be a link).
fn write_new(path: &Path, text: &str) -> Result<(), ApiError> {
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|e| file_error(path, &e))?;
    file.write_all(text.as_bytes()).map_err(|e| {
        let _ = std::fs::remove_file(path);
        file_error(path, &e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// KiCad goes on without the stub when it can't open it.
    #[test]
    fn an_unwritable_schematic_stub_is_skipped() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp/lf-api-new-board-unit/stub-unwritable");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let missing = dir.join("no-such-folder").join("x.kicad_sch");
        write_files_in(&dir.join("x.kicad_pro"), &missing, &dir.join("x.kicad_pcb")).unwrap();
        assert!(dir.join("x.kicad_pro").is_file());
        assert!(dir.join("x.kicad_pcb").is_file());
        assert!(!missing.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A board path that is a folder can't be written, so the board is the step that fails.
    fn failing_board(name: &str) -> std::path::PathBuf {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/tmp/lf-api-new-board-unit")
            .join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("x.kicad_pcb")).unwrap();
        dir
    }

    #[test]
    fn a_failed_board_write_takes_the_stub_away() {
        let dir = failing_board("stub-removed");
        let place = |p: &str| dir.join(p);
        write_files_in(
            &place("x.kicad_pro"),
            &place("x.kicad_sch"),
            &place("x.kicad_pcb"),
        )
        .unwrap_err();
        assert!(!place("x.kicad_pro").exists());
        assert!(!place("x.kicad_sch").exists());
    }

    #[test]
    fn a_failed_board_write_keeps_a_stub_that_was_there() {
        let dir = failing_board("stub-kept");
        std::fs::write(dir.join("x.kicad_sch"), "keep").unwrap();
        write_files_in(
            &dir.join("x.kicad_pro"),
            &dir.join("x.kicad_sch"),
            &dir.join("x.kicad_pcb"),
        )
        .unwrap_err();
        assert!(!dir.join("x.kicad_pro").exists());
        assert_eq!(
            std::fs::read_to_string(dir.join("x.kicad_sch")).unwrap(),
            "keep"
        );
    }
}
