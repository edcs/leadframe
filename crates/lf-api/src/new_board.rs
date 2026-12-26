// Ported from KiCad: kicad/tools/kicad_manager_control.cpp (KICAD_MANAGER_CONTROL::NewProject), kicad/kicad_manager_frame.cpp (KICAD_MANAGER_FRAME::CreateNewProject) @ 717864d
// Deliberate differences: New Project asks for a folder and a project name, and offers templates; here the board's path names both, and the project is always the default template's. The project is written first, then the board, as KiCad writes them, but no schematic stub, no `.kicad_prl` and no template files are written: Leadframe edits the board. A board or a project already there is refused, where KiCad asks before writing over files and keeps an existing project file (and board) it finds. Only the board's own folder is made, as New Project's `Mkdir` makes it; a deeper missing folder is refused. The copper layer count, which New Project leaves at two, can be set in the same command, as a change after the board is opened.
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
use crate::error::ApiError;

/// The board stub `CreateNewProject` writes, which pcbnew opens as an empty board.
pub fn board_stub() -> String {
    format!(
        "(kicad_pcb (version {SEXPR_BOARD_FILE_VERSION}) (generator \"{GENERATOR}\") \
         (generator_version \"{GENERATOR_VERSION}\")\n)"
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
    let name = project
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let written = write_new(&project, &ProjectFile::new_project_text(&name)).and_then(|()| {
        write_new(&place.board, &board_stub()).inspect_err(|_| {
            let _ = std::fs::remove_file(&project);
        })
    });
    if written.is_err()
        && let Some(folder) = &place.make_folder
    {
        let _ = std::fs::remove_dir(folder);
    }
    written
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
