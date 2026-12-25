// Ported from KiCad: none (checks `new_board` against KiCad's New Project, its save and its Board Setup)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `new_board` against KiCad. The files it writes are KiCad's New Project's
//! (`corpus/edits/new-board.*`, from `cargo xtask new-project`, and the stub as KiCad's
//! sources format it). Saving the new board unchanged gives KiCad's resave of the stub
//! (`kicad-cli pcb upgrade --force`) and of the project (the project oracle, which equals
//! KiCad's first plain save of a New Project board); these skip when kicad-cli or the project
//! oracle's cache isn't there, unless `LEADFRAME_REQUIRE_ORACLE` is set. With four copper
//! layers, the save is what KiCad saves after setting four layers in Board Setup on a New
//! Project board (the `setup-new-board-4` pair).

use std::path::Path;

use lf_api::{Envelope, Workspace};
use lf_commit::Origin;
use lf_conformance::compare::{Outcome, diff};
use lf_conformance::manifest::workspace_root;
use lf_conformance::oracle::{find_cli_from_env, require_oracle_from_env, upgrade_bytes};
use lf_conformance::project::{expected_project, kicad_board_stub};
use lf_conformance::scratch::scratch_dir;
use serde_json::{Value, json};

fn run(ws: &mut Workspace, command: Value) -> Value {
    let envelope: Envelope = serde_json::from_value(command.clone()).unwrap();
    ws.execute(envelope, Origin::Server)
        .unwrap_or_else(|e| panic!("{command}: {e:?}"))
        .0
}

fn same(what: &str, kicad: &str, ours: &str) {
    if let Outcome::Fail {
        first_diff_line,
        expected,
        actual,
    } = diff(kicad, ours)
    {
        panic!(
            "{what}: first difference at line {first_diff_line}\n--- KiCad\n{expected}--- Leadframe\n{actual}"
        );
    }
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

/// A skip, which `LEADFRAME_REQUIRE_ORACLE` turns into a failure.
fn skip(why: &str) {
    assert!(
        !require_oracle_from_env(),
        "{why} and LEADFRAME_REQUIRE_ORACLE is set"
    );
    println!("skipped: {why}");
}

#[test]
fn new_board_writes_kicads_new_project() {
    let root = workspace_root();
    let dir = scratch_dir("new-board-files");
    let mut ws = Workspace::new(dir.path());
    run(
        &mut ws,
        json!({"command": "new_board", "path": "new-board.kicad_pcb"}),
    );
    same(
        "the board stub",
        &kicad_board_stub(&root).unwrap(),
        &read(&dir.path().join("new-board.kicad_pcb")),
    );
    same(
        "the project",
        &read(&root.join("corpus/edits/new-board.kicad_pro")),
        &read(&dir.path().join("new-board.kicad_pro")),
    );
}

#[test]
fn saving_a_new_board_gives_kicads_resave() {
    let root = workspace_root();
    let dir = scratch_dir("new-board-save");
    let mut ws = Workspace::new(dir.path());
    run(
        &mut ws,
        json!({"command": "new_board", "path": "new-board.kicad_pcb"}),
    );
    let saved = run(&mut ws, json!({"command": "save"}));
    // KiCad's first save of a New Project board writes the project too: its design settings
    // weren't in it.
    assert!(saved["project_path"].is_string(), "{saved}");

    let stub = kicad_board_stub(&root).unwrap();
    match find_cli_from_env() {
        Some(cli) => same(
            "the saved board",
            &upgrade_bytes(&root, stub.as_bytes(), &cli).unwrap(),
            &read(&dir.path().join("new-board.kicad_pcb")),
        ),
        None => skip("kicad-cli not found"),
    }
    match expected_project(&root.join("corpus/edits/new-board.kicad_pro")) {
        Some(kicad) => same(
            "the saved project",
            &String::from_utf8(kicad).unwrap(),
            &read(&dir.path().join("new-board.kicad_pro")),
        ),
        None => skip("the project oracle hasn't resaved corpus/edits/new-board.kicad_pro"),
    }
}

#[test]
fn four_copper_layers_save_as_kicads_board_setup() {
    let pair = workspace_root().join("corpus/edits/setup-new-board-4");
    let dir = scratch_dir("new-board-four");
    let mut ws = Workspace::new(dir.path());
    let info = run(
        &mut ws,
        json!({"command": "new_board", "path": "new-board.kicad_pcb", "copper_layers": 4}),
    );
    assert_eq!(info["revision"], 1);
    run(&mut ws, json!({"command": "save"}));
    same(
        "the board",
        &read(&pair.join("after.kicad_pcb")),
        &read(&dir.path().join("new-board.kicad_pcb")),
    );
    // KiCad saved the pair's copy, `before`, which names the project file for itself.
    let kicad = read(&pair.join("after.kicad_pro")).replace(
        "\"filename\": \"before.kicad_pro\"",
        "\"filename\": \"new-board.kicad_pro\"",
    );
    same(
        "the project",
        &kicad,
        &read(&dir.path().join("new-board.kicad_pro")),
    );
}
