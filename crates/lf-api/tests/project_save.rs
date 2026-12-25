// Ported from KiCad: none (tests of how Leadframe saves a board's project file)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! A save writes the board's `.kicad_pro` when KiCad's save would, checks it for outside
//! changes, and never writes a project from a newer KiCad.
//!
//! The upgrade tests compare with the project oracle's cache (`cargo xtask project-oracle`):
//! KiCad's own resave of each corpus project. With no cached resave they are skipped, and
//! `LEADFRAME_REQUIRE_ORACLE` turns the skip into a failure.

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use lf_api::{Command, Document, Envelope, ErrorCode, Workspace};
use lf_commit::Origin;
use lf_geom::mm_to_iu;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A fresh directory under `target/tmp` holding copies of the board and project at `source`
/// (a `.kicad_pro` path relative to the workspace root), with their own names.
fn scratch(name: &str, source: &str) -> (PathBuf, String) {
    let dir = workspace_root()
        .join("target/tmp/lf-api/project-save")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let project = workspace_root().join(source);
    let stem = project.file_stem().unwrap().to_string_lossy().into_owned();
    for ext in ["kicad_pcb", "kicad_pro"] {
        std::fs::copy(
            project.with_extension(ext),
            dir.join(format!("{stem}.{ext}")),
        )
        .unwrap();
    }
    (dir, stem)
}

fn open(dir: &Path, stem: &str) -> Document {
    let path = dir
        .join(format!("{stem}.kicad_pcb"))
        .canonicalize()
        .unwrap();
    Document::open(&path, format!("{stem}.kicad_pcb")).unwrap()
}

/// KiCad's resave of the corpus project at `source`, from the oracle's cache: keyed by the
/// project's file name and a NUL, then its bytes followed by its board's.
fn kicad_resave(source: &str) -> Option<String> {
    let project = std::fs::read(workspace_root().join(source)).unwrap();
    let board = std::fs::read(workspace_root().join(source).with_extension("kicad_pcb")).unwrap();
    let name = Path::new(source).file_name().unwrap().to_string_lossy();
    let mut hash = Sha256::new();
    hash.update(name.as_bytes());
    hash.update([0]);
    hash.update(&project);
    hash.update(&board);
    let key: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let cached = workspace_root()
        .join("target/oracle/projects")
        .join(format!("{key}.kicad_pro"));
    match std::fs::read_to_string(cached) {
        Ok(text) => Some(text),
        Err(_) => {
            let required =
                std::env::var("LEADFRAME_REQUIRE_ORACLE").is_ok_and(|v| !v.is_empty() && v != "0");
            assert!(
                !required,
                "{source} has no cached resave and LEADFRAME_REQUIRE_ORACLE is set"
            );
            println!("{source}: skipped: no cached resave; run `cargo xtask project-oracle`");
            None
        }
    }
}

fn agent() -> Origin {
    Origin::Agent {
        client: "test".into(),
    }
}

fn save(ws: &mut Workspace, force: bool) -> Result<Value, lf_api::ApiError> {
    ws.execute(Envelope::new(Command::Save { force }), agent())
        .map(|(v, _)| v)
}

/// A move of a footprint, so the board has an edit to save.
fn edit(ws: &mut Workspace) {
    let reference = ws.documents()[0]
        .board
        .items()
        .find_map(|(id, item)| match item {
            lf_board::BoardItem::Footprint(_) => Some(id.to_string()),
            _ => None,
        })
        .expect("a footprint");
    ws.execute(
        Envelope::new(Command::MoveFootprint {
            id: reference,
            x: 10.0,
            y: 20.0,
        }),
        agent(),
    )
    .unwrap();
}

fn opened(dir: &Path, stem: &str) -> Workspace {
    let mut ws = Workspace::new(dir);
    ws.execute(
        Envelope::new(Command::OpenBoard {
            path: format!("{stem}.kicad_pcb"),
        }),
        agent(),
    )
    .unwrap();
    ws
}

fn set_old_mtime(path: &Path) -> SystemTime {
    let then = SystemTime::now() - Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(then)
        .unwrap();
    std::fs::metadata(path).unwrap().modified().unwrap()
}

/// `padvia` is one of the projects KiCad's plain save leaves alone, and it is already the
/// text KiCad writes: a save with a board edit writes the board and not the project.
#[test]
fn a_save_of_a_current_project_leaves_it_untouched() {
    let (dir, stem) = scratch("current", "vendor/kicad/qa/data/pcbnew/padvia.kicad_pro");
    let project = dir.join(format!("{stem}.kicad_pro"));
    let before = std::fs::read(&project).unwrap();
    let mtime = set_old_mtime(&project);
    let mut ws = opened(&dir, &stem);
    edit(&mut ws);
    let saved = save(&mut ws, false).unwrap();
    assert!(saved.get("project_path").is_none(), "{saved}");
    assert_eq!(std::fs::read(&project).unwrap(), before);
    assert_eq!(
        std::fs::metadata(&project).unwrap().modified().unwrap(),
        mtime
    );
}

/// `via_dangling` is one of the projects KiCad's plain save rewrites: a save that changes no
/// setting writes what KiCad's `SaveDocument` writes, and a second save writes nothing more.
#[test]
fn a_save_upgrades_an_older_project_as_kicad_does() {
    let source = "vendor/kicad/qa/data/pcbnew/via_dangling.kicad_pro";
    let Some(expected) = kicad_resave(source) else {
        return;
    };
    let (dir, stem) = scratch("upgrade", source);
    let project = dir.join(format!("{stem}.kicad_pro"));
    assert_ne!(std::fs::read_to_string(&project).unwrap(), expected);
    let mut ws = opened(&dir, &stem);
    let saved = save(&mut ws, false).unwrap();
    assert_eq!(
        saved["project_path"],
        json!(project.canonicalize().unwrap().display().to_string()),
        "{saved}"
    );
    assert_eq!(std::fs::read_to_string(&project).unwrap(), expected);

    let mtime = set_old_mtime(&project);
    let again = save(&mut ws, false).unwrap();
    assert!(again.get("project_path").is_none(), "{again}");
    assert_eq!(
        std::fs::metadata(&project).unwrap().modified().unwrap(),
        mtime
    );
}

/// Boards from before KiCad 6 hold their net classes; KiCad moves them into the project as the
/// board loads (giving the default class the priority a new class has), so the first save
/// writes them there, as KiCad's resave does.
#[test]
fn a_board_files_net_classes_move_into_the_project() {
    for source in [
        "vendor/kicad/qa/data/pcbnew/issue18839.kicad_pro",
        "vendor/kicad/qa/data/pcbnew/line_ending_drc/line_ending_drc_fail.kicad_pro",
        "vendor/kicad/qa/data/pcbnew/line_ending_drc/line_ending_drc_pass.kicad_pro",
        "vendor/kicad/qa/data/pcbnew/line_ending_zone_flood/line_ending_zone_flood.kicad_pro",
    ] {
        let Some(expected) = kicad_resave(source) else {
            continue;
        };
        let name = Path::new(source).file_stem().unwrap().to_string_lossy();
        let (dir, stem) = scratch(&format!("board-classes-{name}"), source);
        let mut doc = open(&dir, &stem);
        let classes = &doc.project_settings().unwrap().net_settings.classes;
        assert_eq!(classes[0].priority, Some(-1), "{source}");
        // The classes the board file drops on save are kept in the project.
        assert_eq!(doc.lossy, None, "{source}");
        let saved = doc.save(false).unwrap();
        assert!(saved.project_written, "{source}");
        let written = std::fs::read_to_string(dir.join(format!("{stem}.kicad_pro"))).unwrap();
        assert_eq!(written, expected, "{source}");
    }
}

/// A project from a newer KiCad is read, but a save that would write it is refused, and
/// nothing is written, the board included.
#[test]
fn saving_a_future_format_project_is_invalid_argument() {
    let (dir, stem) = scratch("future", "vendor/kicad/qa/data/pcbnew/padvia.kicad_pro");
    let project = dir.join(format!("{stem}.kicad_pro"));
    let mut tree: Value = serde_json::from_slice(&std::fs::read(&project).unwrap()).unwrap();
    tree["meta"]["version"] = json!(99);
    let text = serde_json::to_string_pretty(&tree).unwrap();
    std::fs::write(&project, &text).unwrap();
    let board = dir.join(format!("{stem}.kicad_pcb"));
    let board_before = std::fs::read(&board).unwrap();

    let mut doc = open(&dir, &stem);
    assert!(doc.project().is_future_format());
    // A save that writes nothing to the project goes ahead.
    doc.save(false).unwrap();
    let board_saved = std::fs::read(&board).unwrap();
    assert_eq!(std::fs::read_to_string(&project).unwrap(), text);

    doc.edit_project(|settings| settings["text_variables"]["REV"] = json!("B"));
    doc.dirty = true;
    let err = doc.save(false).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument, "{err}");
    assert!(err.message.contains("newer version of KiCad"), "{err}");
    assert_eq!(
        err.file.as_deref(),
        Some(format!("{stem}.kicad_pro").as_str())
    );
    assert_eq!(std::fs::read_to_string(&project).unwrap(), text);
    assert_eq!(std::fs::read(&board).unwrap(), board_saved);
    let err = doc.save(true).unwrap_err();
    assert_eq!(
        err.code,
        ErrorCode::InvalidArgument,
        "force doesn't help: {err}"
    );
    drop(board_before);
}

/// Another program edits the project of a board whose save would write it: the save is a
/// conflict naming the project, and writes neither file; `force` writes both.
#[test]
fn an_outside_change_to_the_project_is_a_save_conflict_naming_it() {
    let (dir, stem) = scratch(
        "conflict",
        "vendor/kicad/qa/data/pcbnew/soldermask_track_to_pad.kicad_pro",
    );
    let project = dir.join(format!("{stem}.kicad_pro"));
    let board = dir.join(format!("{stem}.kicad_pcb"));
    let mut ws = opened(&dir, &stem);
    edit(&mut ws);
    let board_before = std::fs::read(&board).unwrap();
    let theirs = std::fs::read_to_string(&project)
        .unwrap()
        .replace("\n", "\n ");
    std::fs::write(&project, &theirs).unwrap();

    let err = save(&mut ws, false).unwrap_err();
    assert_eq!(err.code, ErrorCode::SaveConflict, "{err}");
    assert_eq!(
        err.file.as_deref(),
        Some(format!("{stem}.kicad_pro").as_str())
    );
    assert_eq!(std::fs::read_to_string(&project).unwrap(), theirs);
    assert_eq!(
        std::fs::read(&board).unwrap(),
        board_before,
        "the board isn't written"
    );
    assert!(ws.documents()[0].dirty);

    let saved = save(&mut ws, true).unwrap();
    assert!(saved.get("project_path").is_some(), "{saved}");
    assert_eq!(
        std::fs::read_to_string(&project).unwrap(),
        ws.documents()[0].project().to_text()
    );
    assert_ne!(std::fs::read(&board).unwrap(), board_before);
    // Both files are now the ones the document knows.
    edit(&mut ws);
    save(&mut ws, false).unwrap();
}

/// When the board and the project both changed, the conflict names both and nothing is
/// written; `force` writes over both.
#[test]
fn an_outside_change_to_both_files_is_a_save_conflict_naming_both() {
    let (dir, stem) = scratch(
        "both-conflict",
        "vendor/kicad/qa/data/pcbnew/soldermask_track_to_pad.kicad_pro",
    );
    let project = dir.join(format!("{stem}.kicad_pro"));
    let board = dir.join(format!("{stem}.kicad_pcb"));
    let mut ws = opened(&dir, &stem);
    edit(&mut ws);
    let theirs_project = std::fs::read_to_string(&project)
        .unwrap()
        .replace("\n", "\n ");
    std::fs::write(&project, &theirs_project).unwrap();
    let mut theirs_board = std::fs::read_to_string(&board).unwrap();
    theirs_board.push('\n');
    std::fs::write(&board, &theirs_board).unwrap();

    let err = save(&mut ws, false).unwrap_err();
    assert_eq!(err.code, ErrorCode::SaveConflict, "{err}");
    let (board_key, project_key) = (format!("{stem}.kicad_pcb"), format!("{stem}.kicad_pro"));
    assert_eq!(err.file.as_deref(), Some(board_key.as_str()));
    assert_eq!(&*err.files, [board_key.clone(), project_key.clone()]);
    let json = serde_json::to_value(&err).unwrap();
    assert_eq!(json["files"], json!([board_key, project_key]));
    assert_eq!(std::fs::read_to_string(&project).unwrap(), theirs_project);
    assert_eq!(std::fs::read_to_string(&board).unwrap(), theirs_board);

    let saved = save(&mut ws, true).unwrap();
    assert!(saved.get("project_path").is_some(), "{saved}");
    assert_ne!(std::fs::read_to_string(&project).unwrap(), theirs_project);
    assert_ne!(std::fs::read_to_string(&board).unwrap(), theirs_board);
}

/// A changed board file is a conflict naming the board.
#[test]
fn an_outside_change_to_the_board_is_a_save_conflict_naming_it() {
    let (dir, stem) = scratch(
        "board-conflict",
        "vendor/kicad/qa/data/pcbnew/padvia.kicad_pro",
    );
    let board = dir.join(format!("{stem}.kicad_pcb"));
    let mut ws = opened(&dir, &stem);
    edit(&mut ws);
    let mut text = std::fs::read_to_string(&board).unwrap();
    text.push('\n');
    std::fs::write(&board, &text).unwrap();
    let err = save(&mut ws, false).unwrap_err();
    assert_eq!(err.code, ErrorCode::SaveConflict);
    assert_eq!(
        err.file.as_deref(),
        Some(format!("{stem}.kicad_pcb").as_str())
    );
}

/// With no project file, a save writes none until a project setting changes.
#[test]
fn a_board_without_a_project_gets_one_when_a_setting_changes() {
    let (dir, stem) = scratch("no-project", "vendor/kicad/qa/data/pcbnew/padvia.kicad_pro");
    let project = dir.join(format!("{stem}.kicad_pro"));
    std::fs::remove_file(&project).unwrap();
    let mut doc = open(&dir, &stem);
    assert!(doc.project_settings().is_none());
    doc.save(false).unwrap();
    assert!(!project.exists());

    doc.edit_project(|settings| settings["text_variables"]["REV"] = json!("A"));
    let saved = doc.save(false).unwrap();
    assert!(saved.project_written);
    let written: Value = serde_json::from_slice(&std::fs::read(&project).unwrap()).unwrap();
    assert_eq!(written["text_variables"]["REV"], "A");
    assert_eq!(written["meta"]["filename"], format!("{stem}.kicad_pro"));
    assert_eq!(
        doc.project_settings().unwrap().text_variables.get("REV"),
        Some(&"A".to_string())
    );
}

/// Shapes take the project's maximum error (`board.design_settings.rules.max_error`), and the
/// board's own when the project sets none.
#[test]
fn max_error_comes_from_the_project() {
    let (dir, stem) = scratch("max-error", "vendor/kicad/qa/data/pcbnew/padvia.kicad_pro");
    let project = dir.join(format!("{stem}.kicad_pro"));
    let mut tree: Value = serde_json::from_slice(&std::fs::read(&project).unwrap()).unwrap();
    tree["board"]["design_settings"]["rules"]["max_error"] = json!(0.01);
    std::fs::write(&project, serde_json::to_string_pretty(&tree).unwrap()).unwrap();

    let doc = open(&dir, &stem);
    let max_error = doc.board.design_settings.legacy.max_error;
    assert_eq!(max_error, mm_to_iu(0.01));
    assert!(doc.lossy.is_none(), "{:?}", doc.lossy);
    // A 1 mm circle takes as many segments as KiCad gives it at that error.
    let radius = mm_to_iu(1.0);
    assert_eq!(
        lf_geom::shape_polygon::get_arc_to_segment_count(radius, max_error, 360.0),
        lf_geom::shape_polygon::get_arc_to_segment_count(radius, mm_to_iu(0.01), 360.0)
    );
    assert_ne!(
        lf_geom::shape_polygon::get_arc_to_segment_count(radius, max_error, 360.0),
        lf_geom::shape_polygon::get_arc_to_segment_count(radius, mm_to_iu(0.005), 360.0)
    );

    std::fs::remove_file(&project).unwrap();
    let doc = open(&dir, &stem);
    assert_eq!(doc.board.design_settings.legacy.max_error, mm_to_iu(0.005));
}
