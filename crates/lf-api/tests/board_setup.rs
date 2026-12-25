// Ported from KiCad: none (Leadframe's own tests)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `get_board_setup` and `set_board_setup`, and the text variables page.

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_api::{ApiError, ChangeSet, Command, Envelope, ErrorCode, Workspace};
use lf_commit::Origin;
use serde_json::{Value, json};

/// A fresh copy of a corpus edit board (`empty` has no project, `empty-styled` has one),
/// opened.
fn opened(board: &str, name: &str) -> (Workspace, PathBuf) {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/edits");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-board-setup")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for ext in ["kicad_pcb", "kicad_pro"] {
        let file = format!("{board}.{ext}");
        if src.join(&file).exists() {
            std::fs::copy(src.join(&file), dir.join(&file)).unwrap();
        }
    }
    let mut ws = Workspace::new(&dir);
    run(
        &mut ws,
        json!({"command": "open_board", "path": format!("{board}.kicad_pcb")}),
    )
    .unwrap();
    (ws, dir)
}

fn execute(ws: &mut Workspace, command: Value) -> Result<(Value, Option<ChangeSet>), ApiError> {
    let command: Command = serde_json::from_value(command).unwrap();
    ws.execute(
        Envelope::new(command),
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

fn variables(ws: &mut Workspace) -> Value {
    ok(
        ws,
        json!({"command": "get_board_setup", "page": "text_variables"}),
    )["fields"]["variables"]
        .clone()
}

fn set_variables(ws: &mut Workspace, variables: Value) -> Result<Value, ApiError> {
    run(
        ws,
        json!({"command": "set_board_setup", "page": "text_variables",
               "fields": {"variables": variables}}),
    )
}

#[test]
fn text_variables_round_trip_through_the_page() {
    let (mut ws, _) = opened("empty-styled", "round_trip");
    assert_eq!(variables(&mut ws), json!([]));
    let (r, set) = execute(
        &mut ws,
        json!({"command":"set_board_setup","page":"text_variables",
               "fields":{"variables":[{"name":"REV","value":"A"}]}}),
    )
    .unwrap();
    assert_eq!(r["revision"], 1);
    assert_eq!(r["removed"], json!([]));
    let g = ok(
        &mut ws,
        json!({"command":"get_board_setup","page":"text_variables"}),
    );
    assert_eq!(g["page"], "text_variables");
    assert_eq!(
        g["fields"]["variables"][0],
        json!({"name":"REV","value":"A"})
    );

    // Every client hears of it: the new project tree, and the board's header, whose
    // properties KiCad copies from the project's text variables.
    let set = set.expect("a change set");
    let setup = set.setup.expect("the change set carries the setup");
    assert_eq!(
        setup.project.as_ref().unwrap()["text_variables"],
        json!({"REV": "A"})
    );
    assert!(
        setup
            .board
            .as_deref()
            .unwrap()
            .contains("(property \"REV\" \"A\")"),
        "{:?}",
        setup.board
    );
    assert_eq!(ws.documents()[0].board.properties.len(), 1);

    let (_, undone) = execute(&mut ws, json!({"command": "undo"})).unwrap();
    assert_eq!(variables(&mut ws), json!([]));
    assert!(ws.documents()[0].board.properties.is_empty());
    let undone = undone.unwrap().setup.expect("the undo carries the setup");
    assert_eq!(
        undone.project.unwrap()["text_variables"],
        json!({}),
        "the undo's change set gives the old tree"
    );
    ok(&mut ws, json!({"command": "redo"}));
    assert_eq!(variables(&mut ws)[0]["value"], "A");
}

#[test]
fn variables_come_back_sorted_by_name_and_a_given_grid_replaces_the_list() {
    let (mut ws, _) = opened("empty-styled", "sorted");
    set_variables(
        &mut ws,
        json!([{"name": "ZED", "value": "1"}, {"name": "ALPHA", "value": "2"}]),
    )
    .unwrap();
    assert_eq!(
        variables(&mut ws),
        json!([{"name": "ALPHA", "value": "2"}, {"name": "ZED", "value": "1"}])
    );
    set_variables(&mut ws, json!([{"name": "ONLY", "value": ""}])).unwrap();
    assert_eq!(variables(&mut ws), json!([{"name": "ONLY", "value": ""}]));
    // No fields keep every value: nothing changes, so no revision.
    let r = ok(
        &mut ws,
        json!({"command": "set_board_setup", "page": "text_variables", "fields": {}}),
    );
    assert_eq!(r["revision"], 2);
    assert_eq!(ws.documents()[0].revision(), 2);
}

/// The width of the box around every point of a text's geometry.
fn text_width(ws: &mut Workspace, id: &str) -> f64 {
    let detail = ok(ws, json!({"command": "get_item", "id": id}));
    let mut xs = Vec::new();
    fn walk(v: &Value, xs: &mut Vec<f64>) {
        match v {
            Value::Object(map) => {
                if let (Some(x), Some(_)) = (map.get("x").and_then(Value::as_f64), map.get("y")) {
                    xs.push(x);
                }
                map.values().for_each(|v| walk(v, xs));
            }
            Value::Array(items) => items.iter().for_each(|v| walk(v, xs)),
            _ => {}
        }
    }
    walk(&detail["geometry"]["polygon"], &mut xs);
    assert!(!xs.is_empty(), "{detail}");
    let max = xs.iter().copied().fold(f64::MIN, f64::max);
    let min = xs.iter().copied().fold(f64::MAX, f64::min);
    max - min
}

#[test]
fn text_using_a_variable_follows_it() {
    let (mut ws, _) = opened("empty-styled", "follows");
    let added = ok(
        &mut ws,
        json!({"command": "add_items", "items": [
            {"kind": "text", "properties": {"Text": "${REV}", "Position X": 100, "Position Y": 100}},
            {"kind": "text", "properties": {"Text": "AB", "Position X": 100, "Position Y": 120}}
        ]}),
    );
    let (uses, literal) = (
        added["added"][0].as_str().unwrap().to_string(),
        added["added"][1].as_str().unwrap().to_string(),
    );
    let before = text_width(&mut ws, &uses);
    assert!(
        (before - text_width(&mut ws, &literal)).abs() > 0.1,
        "an unset variable shows as written"
    );
    set_variables(&mut ws, json!([{"name": "REV", "value": "AB"}])).unwrap();
    let after = text_width(&mut ws, &uses);
    assert!(
        (after - text_width(&mut ws, &literal)).abs() < 1e-6,
        "the text shows the variable's value: {after} vs {}",
        text_width(&mut ws, &literal)
    );
    ok(&mut ws, json!({"command": "undo"}));
    assert!((text_width(&mut ws, &uses) - before).abs() < 1e-6);
}

#[test]
fn an_out_of_scope_page_says_which_project_owns_it() {
    let (mut ws, _) = opened("empty-styled", "out_of_scope");
    for (page, owner) in [
        ("constraints", "design rule checks"),
        ("clearance", "design rule checks"),
        ("custom_rules", "design rule checks"),
        ("violation_severity", "design rule checks"),
        ("zones", "zones"),
        ("teardrops", "zones"),
        ("length_tuning_patterns", "routing"),
        ("tuning_profiles", "routing"),
        ("embedded_files", "browser"),
    ] {
        for command in ["get_board_setup", "set_board_setup"] {
            let e = run(
                &mut ws,
                json!({"command": command, "page": page, "fields": {}}),
            )
            .unwrap_err();
            assert_eq!(e.code, ErrorCode::InvalidArgument, "{page}");
            assert!(e.message.contains(page), "{page}: {}", e.message);
            assert!(e.message.contains(owner), "{page}: {}", e.message);
        }
    }
    let e = run(
        &mut ws,
        json!({"command": "get_board_setup", "page": "no_such_page"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(e.message.contains("no_such_page"), "{}", e.message);
    assert!(e.message.contains("text_variables"), "{}", e.message);
}

#[test]
fn kicads_variable_name_checks_apply() {
    let (mut ws, _) = opened("empty-styled", "checks");
    let e = set_variables(&mut ws, json!([{"name": "", "value": "A"}])).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(
        e.message.contains("Variable name cannot be empty."),
        "{}",
        e.message
    );
    // The name cell's validator keeps these characters out.
    let e = set_variables(&mut ws, json!([{"name": "A.B", "value": "1"}])).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(e.message.contains("A.B"), "{}", e.message);
    // Fields the page doesn't have, and values of the wrong shape.
    for fields in [
        json!({"colour": 1}),
        json!({"variables": "REV=A"}),
        json!({"variables": [{"name": "REV"}]}),
        json!({"variables": [{"name": "REV", "value": 1}]}),
        json!({"variables": [{"name": "REV", "value": "A", "extra": 1}]}),
    ] {
        let e = run(
            &mut ws,
            json!({"command": "set_board_setup", "page": "text_variables", "fields": fields}),
        )
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{fields}");
    }
    assert_eq!(ws.documents()[0].revision(), 0, "a refusal changes nothing");
    // KiCad keeps one value per name, the last row's.
    set_variables(
        &mut ws,
        json!([{"name": "REV", "value": "A"}, {"name": "REV", "value": "B"}]),
    )
    .unwrap();
    assert_eq!(variables(&mut ws), json!([{"name": "REV", "value": "B"}]));
}

#[test]
fn a_board_without_a_project_gets_one_on_the_first_save_after_a_project_change() {
    let (mut ws, dir) = opened("empty", "no_project");
    let project = dir.join("empty.kicad_pro");
    ok(&mut ws, json!({"command": "save"}));
    assert!(!project.exists(), "a plain save makes no project");

    // A change taken back is no change, as KiCad counts it.
    set_variables(&mut ws, json!([{"name": "REV", "value": "A"}])).unwrap();
    ok(&mut ws, json!({"command": "undo"}));
    let saved = ok(&mut ws, json!({"command": "save"}));
    assert!(saved.get("project_path").is_none(), "{saved}");
    assert!(!project.exists());

    ok(&mut ws, json!({"command": "redo"}));
    let saved = ok(&mut ws, json!({"command": "save"}));
    assert!(saved["project_path"].is_string(), "{saved}");
    let text = std::fs::read_to_string(&project).unwrap();
    let tree: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(tree["text_variables"], json!({"REV": "A"}));
    assert_eq!(tree["meta"]["filename"], "empty.kicad_pro");
    // KiCad's full tree: the sections KiCad writes for a project it saves whole.
    let kicad: Value = serde_json::from_str(
        &std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../corpus/edits/text-variable-add/after.kicad_pro"),
        )
        .unwrap(),
    )
    .unwrap();
    let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(keys(&tree), keys(&kicad));
    let board = std::fs::read_to_string(dir.join("empty.kicad_pcb")).unwrap();
    assert!(board.contains("(property \"REV\" \"A\")"), "{board}");
}

/// A legacy `.pro`'s text variables move into the project as the board opens, as KiCad's
/// migration moves them: the page lists them, a change keeps them unless the grid drops them,
/// and a save writes a project only once a setting changed.
#[test]
fn a_legacy_project_s_variables_are_the_page_s() {
    let (_, dir) = opened("empty", "legacy_pro");
    std::fs::write(dir.join("empty.pro"), "[text_variables]\n1=BOARD:Mine\n").unwrap();
    // Opened again, with the `.pro` beside it.
    let mut ws = Workspace::new(&dir);
    ok(
        &mut ws,
        json!({"command": "open_board", "path": "empty.kicad_pcb"}),
    );
    assert_eq!(
        variables(&mut ws),
        json!([{"name": "BOARD", "value": "Mine"}])
    );
    let project = dir.join("empty.kicad_pro");
    let saved = ok(&mut ws, json!({"command": "save"}));
    assert!(saved.get("project_path").is_none(), "{saved}");
    assert!(
        !project.exists(),
        "the migrated project is the project as loaded"
    );

    set_variables(
        &mut ws,
        json!([{"name": "BOARD", "value": "Mine"}, {"name": "REV", "value": "A"}]),
    )
    .unwrap();
    ok(&mut ws, json!({"command": "save"}));
    let tree: Value = serde_json::from_str(&std::fs::read_to_string(&project).unwrap()).unwrap();
    assert_eq!(tree["text_variables"], json!({"BOARD": "Mine", "REV": "A"}));
}

#[test]
fn set_board_setup_goes_in_a_batch_as_one_step() {
    let (mut ws, _) = opened("empty-styled", "batch");
    let r = ok(
        &mut ws,
        json!({"command": "batch", "commands": [
            {"command": "set_board_setup", "page": "text_variables",
             "fields": {"variables": [{"name": "REV", "value": "A"}]}},
            {"command": "add_items", "items": [
                {"kind": "text", "properties": {"Text": "${REV}", "Position X": 10, "Position Y": 10}}
            ]},
            {"command": "set_board_setup", "page": "text_variables",
             "fields": {"variables": [{"name": "REV", "value": "B"}]}}
        ]}),
    );
    assert_eq!(r["revision"], 1);
    assert_eq!(variables(&mut ws)[0]["value"], "B");
    assert_eq!(
        ws.documents()[0]
            .board
            .properties
            .get("REV")
            .map(String::as_str),
        Some("B")
    );
    ok(&mut ws, json!({"command": "undo"}));
    assert_eq!(variables(&mut ws), json!([]));
    assert!(ws.documents()[0].board.properties.is_empty());
    assert_eq!(ws.documents()[0].board.children.len(), 0);

    // A failing step leaves the project as it was.
    let e = run(
        &mut ws,
        json!({"command": "batch", "commands": [
            {"command": "set_board_setup", "page": "text_variables",
             "fields": {"variables": [{"name": "REV", "value": "A"}]}},
            {"command": "set_board_setup", "page": "text_variables",
             "fields": {"variables": [{"name": "", "value": "A"}]}}
        ]}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::BatchFailed);
    assert_eq!(e.failed_index, Some(1));
    assert_eq!(variables(&mut ws), json!([]));
    assert!(ws.documents()[0].board.properties.is_empty());
}
