// Ported from KiCad: none (Leadframe's own tests)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `new_board`: the files KiCad's New Project writes, the board opened, and its refusals.

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_api::{ApiError, ChangeSet, Envelope, ErrorCode, Workspace};
use lf_commit::Origin;
use serde_json::{Value, json};

fn corpus() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/edits")
}

/// An empty workspace of its own.
fn workspace(name: &str) -> (Workspace, PathBuf) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-new-board")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    (Workspace::new(&dir), dir)
}

fn execute(ws: &mut Workspace, command: Value) -> Result<(Value, Option<ChangeSet>), ApiError> {
    let envelope: Envelope = serde_json::from_value(command).unwrap();
    ws.execute(
        envelope,
        Origin::Agent {
            client: "test".into(),
        },
    )
}

fn run(ws: &mut Workspace, command: Value) -> Result<Value, ApiError> {
    execute(ws, command).map(|(v, _)| v)
}

fn ok(ws: &mut Workspace, command: Value) -> Value {
    run(ws, command).unwrap_or_else(|e| panic!("{e:?}"))
}

/// The files in `dir` and its folders, relative to it, sorted.
fn files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path.clone());
            }
            out.push(
                path.strip_prefix(dir)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned(),
            );
        }
    }
    out.sort();
    out
}

#[test]
fn a_new_board_is_kicads_new_project() {
    let (mut ws, dir) = workspace("files");
    let info = ok(
        &mut ws,
        json!({"command": "new_board", "path": "new-board.kicad_pcb"}),
    );
    assert_eq!(info["board"], "new-board.kicad_pcb");
    assert_eq!(info["revision"], 0);
    assert_eq!(info["dirty"], false);
    assert_eq!(info["project_loaded"], true);
    assert_eq!(info["lossless_save"], true);
    assert_eq!(
        files(&dir),
        [
            "new-board.kicad_pcb",
            "new-board.kicad_pro",
            "new-board.kicad_sch"
        ]
    );

    // The project and the stubs are the bytes KiCad's New Project writes.
    let kicad_project = std::fs::read(corpus().join("new-board.kicad_pro")).unwrap();
    assert_eq!(
        String::from_utf8(std::fs::read(dir.join("new-board.kicad_pro")).unwrap()).unwrap(),
        String::from_utf8(kicad_project).unwrap()
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("new-board.kicad_pcb")).unwrap(),
        std::fs::read_to_string(corpus().join("new-board.kicad_pcb")).unwrap()
    );

    // It is open, and commands go to it.
    let open = ok(&mut ws, json!({"command": "list_open"}));
    assert_eq!(open["boards"].as_array().unwrap().len(), 1);
    let summary = ok(&mut ws, json!({"command": "board_summary"}));
    assert_eq!(summary["counts"], json!({}));
    let layers = ok(
        &mut ws,
        json!({"command": "get_board_setup", "page": "board_editor_layers"}),
    );
    assert_eq!(layers["fields"]["copper_layers"], 2);
}

#[test]
fn the_project_is_named_for_the_board() {
    let (mut ws, dir) = workspace("named");
    ok(
        &mut ws,
        json!({"command": "new_board", "path": "amp.kicad_pcb"}),
    );
    let project: Value =
        serde_json::from_slice(&std::fs::read(dir.join("amp.kicad_pro")).unwrap()).unwrap();
    assert_eq!(project["meta"]["filename"], "amp.kicad_pro");
    assert_eq!(
        project["schematic"]["top_level_sheets"],
        json!([{"filename": "amp.kicad_sch", "name": "amp",
                "uuid": "00000000-0000-0000-0000-000000000000"}])
    );
}

#[test]
fn copper_layers_are_set_in_the_first_revision() {
    let (mut ws, dir) = workspace("layers");
    let (info, set) = execute(
        &mut ws,
        json!({"command": "new_board", "path": "four.kicad_pcb", "copper_layers": 4}),
    )
    .unwrap();
    assert_eq!(info["revision"], 1);
    assert_eq!(info["dirty"], true);
    assert!(set.is_none(), "no client has the board yet: {set:?}");
    // The files on disk are still New Project's: the change waits for a save.
    assert_eq!(
        std::fs::read_to_string(dir.join("four.kicad_pcb")).unwrap(),
        std::fs::read_to_string(corpus().join("new-board.kicad_pcb")).unwrap()
    );
    let layers = ok(
        &mut ws,
        json!({"command": "get_board_setup", "page": "board_editor_layers"}),
    );
    assert_eq!(layers["fields"]["copper_layers"], 4);
    // The Physical Stackup page made a stackup, as it does for a board without one.
    let stackup = ok(
        &mut ws,
        json!({"command": "get_board_setup", "page": "physical_stackup"}),
    );
    let rows = stackup["fields"]["layers"].as_array().unwrap();
    assert!(rows.iter().any(|r| r["layer"] == "In2.Cu"), "{rows:?}");
    // It is one undo step.
    ok(&mut ws, json!({"command": "undo"}));
    let layers = ok(
        &mut ws,
        json!({"command": "get_board_setup", "page": "board_editor_layers"}),
    );
    assert_eq!(layers["fields"]["copper_layers"], 2);
}

/// The page runs for a count the board already has too, as OK in Board Setup marks the board
/// changed, and the save is the plain one.
#[test]
fn two_copper_layers_save_as_the_plain_board() {
    let (mut ws, dir) = workspace("two");
    let info = ok(
        &mut ws,
        json!({"command": "new_board", "path": "two.kicad_pcb", "copper_layers": 2}),
    );
    assert_eq!(info["revision"], 1);
    assert_eq!(info["dirty"], true);
    ok(&mut ws, json!({"command": "save"}));
    let two = std::fs::read_to_string(dir.join("two.kicad_pcb")).unwrap();
    ok(
        &mut ws,
        json!({"command": "new_board", "path": "plain.kicad_pcb"}),
    );
    ok(
        &mut ws,
        json!({"board": "plain.kicad_pcb", "command": "save"}),
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("plain.kicad_pcb")).unwrap(),
        two
    );
}

#[test]
fn a_missing_folder_is_made_as_new_project_makes_it() {
    let (mut ws, dir) = workspace("folder");
    let info = ok(
        &mut ws,
        json!({"command": "new_board", "path": "amp/amp.kicad_pcb"}),
    );
    assert_eq!(info["board"], "amp/amp.kicad_pcb");
    assert!(dir.join("amp/amp.kicad_pro").is_file());

    // Only the last folder is made, as New Project's `Mkdir` makes it.
    let e = run(
        &mut ws,
        json!({"command": "new_board", "path": "a/b/c.kicad_pcb"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound, "{e:?}");
    assert!(!dir.join("a").exists());
}

/// Each refusal leaves the workspace as it was.
fn refused(ws: &mut Workspace, dir: &Path, command: Value, code: ErrorCode, says: &str) {
    let before = files(dir);
    let e = run(ws, command.clone()).unwrap_err();
    assert_eq!(e.code, code, "{command}: {e:?}");
    assert!(e.message.contains(says), "{command}: {}", e.message);
    assert_eq!(files(dir), before, "{command} changed the workspace");
}

#[test]
fn new_board_refuses_what_new_project_would_not_make() {
    let (mut ws, dir) = workspace("refusals");
    std::fs::write(dir.join("taken.kicad_pcb"), "x").unwrap();
    std::fs::write(dir.join("project.kicad_pro"), "{}").unwrap();
    let invalid = ErrorCode::InvalidArgument;
    for (command, code, says) in [
        (
            json!({"command": "new_board", "path": "taken.kicad_pcb"}),
            invalid,
            "already exists",
        ),
        (
            json!({"command": "new_board", "path": "project.kicad_pcb"}),
            invalid,
            "project.kicad_pro already exists",
        ),
        (
            json!({"command": "new_board", "path": "../out.kicad_pcb"}),
            invalid,
            "outside the workspace",
        ),
        (
            json!({"command": "new_board", "path": "/elsewhere/out.kicad_pcb"}),
            invalid,
            "outside the workspace",
        ),
        (
            json!({"command": "new_board", "path": "board.kicad_sch"}),
            invalid,
            "not a .kicad_pcb file",
        ),
        (
            json!({"command": "new_board", "path": "board"}),
            invalid,
            "not a .kicad_pcb file",
        ),
        (
            json!({"command": "new_board", "path": "odd.kicad_pcb", "copper_layers": 3}),
            invalid,
            "copper_layers must be an even number",
        ),
        (
            json!({"command": "new_board", "path": "zero.kicad_pcb", "copper_layers": 0}),
            invalid,
            "copper_layers must be an even number",
        ),
        (
            json!({"command": "new_board", "path": "many.kicad_pcb", "copper_layers": 34}),
            invalid,
            "copper_layers must be an even number",
        ),
    ] {
        refused(&mut ws, &dir, command, code, says);
    }
    assert!(ws.documents().is_empty());
}

#[cfg(unix)]
#[test]
fn new_board_follows_no_link_out_of_the_workspace() {
    let (mut ws, dir) = workspace("links");
    let outside = dir.with_file_name("links-outside");
    let _ = std::fs::remove_dir_all(&outside);
    std::fs::create_dir_all(&outside).unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("out")).unwrap();
    std::os::unix::fs::symlink(
        outside.join("gone.kicad_pcb"),
        dir.join("dangling.kicad_pcb"),
    )
    .unwrap();
    for path in [
        "out/board.kicad_pcb",
        "out/new/board.kicad_pcb",
        "dangling.kicad_pcb",
    ] {
        refused(
            &mut ws,
            &dir,
            json!({"command": "new_board", "path": path}),
            ErrorCode::InvalidArgument,
            "outside the workspace",
        );
    }
    assert_eq!(
        std::fs::read_dir(&outside).unwrap().count(),
        0,
        "something was written outside the workspace"
    );
    let _ = std::fs::remove_dir_all(&outside);
}

#[test]
fn new_board_cant_go_in_a_batch() {
    let (mut ws, _) = workspace("batch");
    ok(
        &mut ws,
        json!({"command": "new_board", "path": "a.kicad_pcb"}),
    );
    let e = run(
        &mut ws,
        json!({"command": "batch", "commands": [
            {"command": "new_board", "path": "b.kicad_pcb"}
        ]}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::BatchFailed, "{e:?}");
    assert!(e.message.contains("new_board can't go in a batch"), "{e:?}");
}

#[test]
fn a_new_board_saves() {
    let (mut ws, dir) = workspace("save");
    ok(
        &mut ws,
        json!({"command": "new_board", "path": "s.kicad_pcb", "copper_layers": 4}),
    );
    ok(&mut ws, json!({"command": "save"}));
    let text = std::fs::read_to_string(dir.join("s.kicad_pcb")).unwrap();
    assert!(text.contains("\"In2.Cu\""), "{text}");
    let info = ok(&mut ws, json!({"command": "list_open"}));
    assert_eq!(info["boards"][0]["dirty"], false);
}

/// A board whose file was taken away while it is open isn't made again beside it.
#[test]
fn an_open_board_whose_file_went_isnt_made_again() {
    let (mut ws, dir) = workspace("reopen");
    ok(
        &mut ws,
        json!({"command": "new_board", "path": "gone.kicad_pcb"}),
    );
    std::fs::remove_file(dir.join("gone.kicad_pcb")).unwrap();
    std::fs::remove_file(dir.join("gone.kicad_pro")).unwrap();
    refused(
        &mut ws,
        &dir,
        json!({"command": "new_board", "path": "gone.kicad_pcb"}),
        ErrorCode::InvalidArgument,
        "gone.kicad_pcb is open",
    );
    assert_eq!(ws.documents().len(), 1);
}

/// The schematic stub's text with its `(uuid ...)` value replaced by `U`, and the uuid.
fn stub_with_uuid_hidden(path: &Path) -> (String, String) {
    let text = std::fs::read_to_string(path).unwrap();
    let start = text.find("(uuid ").unwrap() + "(uuid ".len();
    let end = start + text[start..].find(')').unwrap();
    let uuid = text[start..end].to_string();
    (format!("{}U{}", &text[..start], &text[end..]), uuid)
}

fn is_v4_kiid(text: &str) -> bool {
    let parts: Vec<&str> = text.split('-').collect();
    let lengths: Vec<usize> = parts.iter().map(|p| p.len()).collect();
    lengths == [8, 4, 4, 4, 12]
        && text
            .chars()
            .all(|c| c == '-' || c.is_ascii_digit() || ('a'..='f').contains(&c))
        && parts[2].starts_with('4')
        && parts[3].starts_with(['8', '9', 'a', 'b'])
}

#[test]
fn the_schematic_stub_is_kicads() {
    let (mut ws, dir) = workspace("sch-stub");
    ok(
        &mut ws,
        json!({"command": "new_board", "path": "a.kicad_pcb"}),
    );
    ok(
        &mut ws,
        json!({"command": "new_board", "path": "b.kicad_pcb"}),
    );
    let (text, first) = stub_with_uuid_hidden(&dir.join("a.kicad_sch"));
    assert_eq!(
        text,
        "(kicad_sch\n\t(version 20261130)\n\t(generator \"eeschema\")\n\t(generator_version \"11.0\")\n\t(uuid U)\n\t(paper \"A4\")\n\t(lib_symbols)\n\t(sheet_instances\n\t\t(path \"/\"\n\t\t\t(page \"1\")\n\t\t)\n\t)\n\t(embedded_fonts no)\n)"
    );
    assert!(is_v4_kiid(&first), "{first}");
    let (_, second) = stub_with_uuid_hidden(&dir.join("b.kicad_sch"));
    assert!(is_v4_kiid(&second), "{second}");
    assert_ne!(first, second);
}

#[test]
fn a_schematic_already_there_is_left_alone() {
    let (mut ws, dir) = workspace("sch-there");
    std::fs::write(dir.join("x.kicad_sch"), "keep").unwrap();
    ok(
        &mut ws,
        json!({"command": "new_board", "path": "x.kicad_pcb"}),
    );
    assert!(dir.join("x.kicad_pcb").is_file());
    assert!(dir.join("x.kicad_pro").is_file());
    assert_eq!(
        std::fs::read_to_string(dir.join("x.kicad_sch")).unwrap(),
        "keep"
    );
}

/// KiCad would write through a dangling link; Leadframe leaves any link alone, as the write
/// could land outside the workspace (a deliberate difference).
#[cfg(unix)]
#[test]
fn a_dangling_schematic_link_is_not_written_through() {
    let (mut ws, dir) = workspace("sch-link");
    std::os::unix::fs::symlink("gone.kicad_sch", dir.join("x.kicad_sch")).unwrap();
    ok(
        &mut ws,
        json!({"command": "new_board", "path": "x.kicad_pcb"}),
    );
    assert!(!dir.join("gone.kicad_sch").exists());
    assert!(
        std::fs::symlink_metadata(dir.join("x.kicad_sch"))
            .unwrap()
            .is_symlink()
    );
}

/// KiCad loads the stub: a netlist export reads the schematic.
#[test]
fn kicad_opens_the_schematic_stub() {
    use lf_conformance::oracle::{REQUIRE_ORACLE_VAR, find_cli_from_env, require_oracle_from_env};
    let Some(cli) = find_cli_from_env() else {
        assert!(
            !require_oracle_from_env(),
            "no kicad-cli found and {REQUIRE_ORACLE_VAR} is set"
        );
        println!("skipped: no kicad-cli (set LEADFRAME_KICAD_CLI or install kicad-nightly)");
        return;
    };
    let (mut ws, dir) = workspace("sch-kicad");
    ok(
        &mut ws,
        json!({"command": "new_board", "path": "s.kicad_pcb"}),
    );
    let out = std::process::Command::new(cli)
        .args(["sch", "export", "netlist", "--output"])
        .arg(dir.join("s.net"))
        .arg(dir.join("s.kicad_sch"))
        .output()
        .unwrap();
    assert!(
        out.status.success() && dir.join("s.net").is_file(),
        "kicad-cli sch export netlist failed ({}): {}{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
