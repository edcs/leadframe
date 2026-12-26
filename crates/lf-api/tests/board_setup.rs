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

/// With no project file, every save writes one, as KiCad's does: the plain save writes the
/// default project, a change taken back writes nothing new, and a save after a change writes
/// it.
#[test]
fn a_board_without_a_project_gets_one_on_every_save() {
    let (mut ws, dir) = opened("empty", "no_project");
    let project = dir.join("empty.kicad_pro");
    let saved = ok(&mut ws, json!({"command": "save"}));
    assert!(saved["project_path"].is_string(), "{saved}");
    let plain = std::fs::read_to_string(&project).unwrap();
    assert_eq!(
        plain,
        lf_project::ProjectFile::new("empty.kicad_pro").to_text(),
        "a plain save writes the default project"
    );

    // A change taken back is no change, as KiCad counts it.
    set_variables(&mut ws, json!([{"name": "REV", "value": "A"}])).unwrap();
    ok(&mut ws, json!({"command": "undo"}));
    let saved = ok(&mut ws, json!({"command": "save"}));
    assert!(saved.get("project_path").is_none(), "{saved}");
    assert_eq!(std::fs::read_to_string(&project).unwrap(), plain);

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
/// and every save writes them into the project.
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
    assert!(saved["project_path"].is_string(), "{saved}");
    let tree: Value = serde_json::from_str(&std::fs::read_to_string(&project).unwrap()).unwrap();
    assert_eq!(tree["text_variables"], json!({"BOARD": "Mine"}));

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

// ---------------------------------------------------------------------------------------------
// The net classes page

/// A fresh copy of a KiCad demo board and its project, opened.
fn opened_demo(demo: &str, stem: &str, name: &str) -> (Workspace, PathBuf) {
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos")
        .join(demo);
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-board-setup")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for ext in ["kicad_pcb", "kicad_pro"] {
        let file = format!("{stem}.{ext}");
        std::fs::copy(src.join(&file), dir.join(&file)).unwrap();
    }
    let mut ws = Workspace::new(&dir);
    ok(
        &mut ws,
        json!({"command": "open_board", "path": format!("{stem}.kicad_pcb")}),
    );
    (ws, dir)
}

fn hierarchy(name: &str) -> (Workspace, PathBuf) {
    opened_demo("complex_hierarchy", "complex_hierarchy", name)
}

fn net_classes(ws: &mut Workspace) -> Value {
    ok(
        ws,
        json!({"command": "get_board_setup", "page": "net_classes"}),
    )["fields"]
        .clone()
}

fn set_net_classes(ws: &mut Workspace, fields: Value) -> Result<Value, ApiError> {
    run(
        ws,
        json!({"command": "set_board_setup", "page": "net_classes", "fields": fields}),
    )
}

/// The `list_nets` entry of one net.
fn net_entry(ws: &mut Workspace, net: &str) -> Value {
    ok(ws, json!({"command": "list_nets", "net": net}))["nets"][0].clone()
}

fn property(ws: &mut Workspace, id: &str, name: &str) -> String {
    let detail = ok(ws, json!({"command": "get_item", "id": id}));
    detail["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .unwrap_or_else(|| panic!("no property {name}: {detail}"))["value"]
        .as_str()
        .unwrap()
        .to_string()
}

/// A version 3 project's classes, as KiCad reads them: the panel's rows, by priority with the
/// Default class last, its patterns in order, and no explicit assignments.
#[test]
fn the_page_lists_a_version_3_project_s_classes_as_the_panel_does() {
    let (mut ws, _) = hierarchy("hierarchy_rows");
    let fields = net_classes(&mut ws);
    let classes = fields["classes"].as_array().unwrap();
    assert_eq!(classes.len(), 2, "{fields}");
    assert_eq!(
        classes[0],
        json!({
            "name": "power", "clearance": 0.3, "track_width": 0.6, "via_size": 1.651,
            "via_hole": 0.6, "microvia_size": 0.508, "microvia_hole": 0.2032,
            "dp_width": 0.4, "dp_gap": 0.35, "tuning_profile": "",
            "pcb_color": "rgba(0, 0, 0, 0.000)", "wire_thickness": 0.1524,
            "bus_thickness": 0.3048, "color": "rgba(0, 0, 0, 0.000)", "line_style": "Solid"
        })
    );
    assert_eq!(classes[1]["name"], "Default");
    assert_eq!(classes[1]["track_width"], 0.4);
    assert_eq!(
        fields["patterns"][2],
        json!({"pattern": "GND", "net_class": "power"})
    );
    assert_eq!(fields["patterns"].as_array().unwrap().len(), 5);
    assert_eq!(fields["assignments"], json!({}));
    assert_eq!(fields["net_colors"], json!({}));
    assert_eq!(net_entry(&mut ws, "GND")["classes"], json!(["power"]));
}

#[test]
fn a_class_a_pattern_an_assignment_and_a_net_colour_reach_list_nets() {
    let (mut ws, dir) = hierarchy("hierarchy_edit");
    let (r, set) = execute(
        &mut ws,
        json!({"command": "set_board_setup", "page": "net_classes", "fields": {
            "classes": [
                {"name": "Fast", "clearance": 0.15, "track_width": 0.3,
                 "pcb_color": "rgb(255, 0, 0)"},
                {"name": "power"},
                {"name": "Default"}
            ],
            "patterns": [
                {"pattern": "GND", "net_class": "power"},
                {"pattern": "^/ampli_ht_.*/PIEZO_IN$", "net_class": "Fast"}
            ],
            "assignments": {"HT": ["Fast"]},
            "net_colors": {"GND": "#00ff00"}
        }}),
    )
    .unwrap();
    assert_eq!(r["revision"], 1);
    let fields = net_classes(&mut ws);
    let names: Vec<&str> = fields["classes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Fast", "power", "Default"]);
    // A row given only by name keeps its class's values.
    assert_eq!(fields["classes"][1]["track_width"], 0.6);
    assert_eq!(fields["classes"][0]["via_size"], Value::Null);
    assert_eq!(fields["net_colors"], json!({"GND": "rgb(0, 255, 0)"}));
    assert_eq!(fields["assignments"], json!({"HT": ["Fast"]}));

    let piezo = net_entry(&mut ws, "/ampli_ht_vertical/PIEZO_IN");
    assert_eq!(piezo["classes"], json!(["Fast", "Default"]));
    assert_eq!(piezo["class_color"], "rgb(255, 0, 0)");
    assert_eq!(piezo["color"], Value::Null);
    let gnd = net_entry(&mut ws, "GND");
    assert_eq!(gnd["classes"], json!(["power"]));
    assert_eq!(gnd["color"], "rgb(0, 255, 0)");
    assert_eq!(gnd["class_color"], Value::Null);
    // HT lost its pattern: only its assignment gives it a class now.
    assert_eq!(
        net_entry(&mut ws, "HT")["classes"],
        json!(["Fast", "Default"])
    );

    // The change set carries the net settings the browser reads.
    let setup = set.unwrap().setup.unwrap();
    let nets = setup.net_settings.unwrap();
    assert_eq!(nets["net_colors"], json!({"GND": "rgb(0, 255, 0)"}));

    // Saved, the project holds KiCad's form: classes by name after Default, priorities from
    // the rows.
    ok(&mut ws, json!({"command": "save"}));
    let tree: Value = serde_json::from_str(
        &std::fs::read_to_string(dir.join("complex_hierarchy.kicad_pro")).unwrap(),
    )
    .unwrap();
    let classes = &tree["net_settings"]["classes"];
    assert_eq!(classes[0]["name"], "Default");
    assert_eq!(classes[1]["name"], "Fast");
    assert_eq!(classes[1]["priority"], 0);
    assert_eq!(classes[1]["pcb_color"], "rgb(255, 0, 0)");
    assert_eq!(classes[2]["name"], "power");
    assert_eq!(classes[2]["priority"], 1);
    assert_eq!(
        tree["net_settings"]["netclass_assignments"],
        json!({"HT": ["Fast"]})
    );

    // Undo puts every net back.
    ok(&mut ws, json!({"command": "undo"}));
    assert_eq!(net_entry(&mut ws, "HT")["classes"], json!(["power"]));
    assert_eq!(net_entry(&mut ws, "GND")["color"], Value::Null);
}

#[test]
fn the_panel_s_checks_give_kicad_s_messages() {
    let (mut ws, _) = hierarchy("hierarchy_checks");
    let before = net_classes(&mut ws);
    let refused = |ws: &mut Workspace, fields: Value| {
        let e = set_net_classes(ws, fields).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument);
        e.message
    };
    let m = refused(
        &mut ws,
        json!({"classes": [{"name": "  "}, {"name": "Default"}]}),
    );
    assert!(m.contains("Netclass must have a name."), "{m}");
    let m = refused(
        &mut ws,
        json!({"classes": [{"name": "Power"}, {"name": "power"}, {"name": "Default"}]}),
    );
    assert!(m.contains("Netclass name already in use."), "{m}");
    let m = refused(&mut ws, json!({"classes": [{"name": "power"}]}));
    assert!(m.contains("The default net class is required."), "{m}");
    let m = refused(
        &mut ws,
        json!({"classes": [{"name": "power", "clearance": 600}, {"name": "Default"}]}),
    );
    assert!(
        m.contains("Clearance was too large.  It has been clipped to 500 mm."),
        "{m}"
    );
    let m = refused(
        &mut ws,
        json!({"patterns": [{"pattern": "GND", "net_class": "Ghost"}]}),
    );
    assert!(
        m.contains("unknown netclass 'Ghost' in pattern assignment"),
        "{m}"
    );
    let m = refused(&mut ws, json!({"assignments": {"GND": ["Ghost"]}}));
    assert!(
        m.contains("unknown netclass 'Ghost' in net assignment"),
        "{m}"
    );
    let m = refused(
        &mut ws,
        json!({"classes": [{"name": "Default", "pcb_color": "rgb(255, 0, 0)"}]}),
    );
    assert!(m.contains("Default"), "{m}");
    let m = refused(
        &mut ws,
        json!({"classes": [{"name": "Default", "track_width": null}]}),
    );
    assert!(m.contains("Default"), "{m}");
    let m = refused(&mut ws, json!({"net_colors": {"GND": "greenish"}}));
    assert!(m.contains("greenish"), "{m}");
    // Nothing changed.
    assert_eq!(net_classes(&mut ws), before);

    // Removing a class moves its patterns to Default, as the panel's delete does.
    set_net_classes(&mut ws, json!({"classes": [{"name": "Default"}]})).unwrap();
    let fields = net_classes(&mut ws);
    assert_eq!(fields["patterns"][0]["net_class"], "Default");
}

/// Review: a net in an explicit assignment and two patterns takes each value from the
/// highest-priority class that sets it, and a new track on it takes the composite's width.
#[test]
fn a_new_track_takes_its_net_s_composite_width() {
    let (mut ws, _) = hierarchy("hierarchy_composite");
    set_net_classes(
        &mut ws,
        json!({
            "classes": [
                {"name": "Wide", "track_width": 0.8},
                {"name": "Fast", "clearance": 0.15},
                {"name": "Supply", "track_width": 0.5, "clearance": 0.3},
                {"name": "power"},
                {"name": "Default"}
            ],
            "patterns": [
                {"pattern": "H*", "net_class": "Wide"},
                {"pattern": "^HT$", "net_class": "Fast"}
            ],
            "assignments": {"HT": ["Supply"]}
        }),
    )
    .unwrap();
    assert_eq!(
        net_entry(&mut ws, "HT")["classes"],
        json!(["Wide", "Fast", "Supply", "Default"])
    );
    let added = ok(
        &mut ws,
        json!({"command": "add_items", "items": [{"kind": "track", "properties": {
            "Start X": 10, "Start Y": 10, "End X": 20, "End Y": 10, "Net": "HT"}}]}),
    );
    let id = added["added"][0].as_str().unwrap().to_string();
    assert_eq!(property(&mut ws, &id, "Width"), "0.8");
    // A track with no net takes the Default class's width.
    let added = ok(
        &mut ws,
        json!({"command": "add_items", "items": [{"kind": "track", "properties": {
            "Start X": 10, "Start Y": 20, "End X": 20, "End Y": 20}}]}),
    );
    let id = added["added"][0].as_str().unwrap().to_string();
    assert_eq!(property(&mut ws, &id, "Width"), "0.4");
}

/// A new via on a net takes its net's class's via size, or its microvia size for a microvia,
/// as KiCad's router places it, for whichever of the diameter and hole isn't given.
#[test]
fn a_new_via_takes_its_net_s_class_via_size() {
    let (mut ws, _) = hierarchy("hierarchy_via_size");
    set_net_classes(
        &mut ws,
        json!({
            "classes": [
                {"name": "Supply", "via_size": 1.1, "via_hole": 0.55,
                 "microvia_size": 0.65, "microvia_hole": 0.25},
                {"name": "power"},
                {"name": "Default"}
            ],
            "patterns": [{"pattern": "HT", "net_class": "Supply"}]
        }),
    )
    .unwrap();
    let via = |ws: &mut Workspace, properties: Value| {
        let added = ok(
            ws,
            json!({"command": "add_items", "items": [{"kind": "via", "properties": properties}]}),
        );
        let id = added["added"][0].as_str().unwrap().to_string();
        (property(ws, &id, "Diameter"), property(ws, &id, "Hole"))
    };
    let on_ht = via(
        &mut ws,
        json!({"Position X": 10, "Position Y": 10, "Net": "HT"}),
    );
    assert_eq!(on_ht, ("1.1".into(), "0.55".into()));
    let given = via(
        &mut ws,
        json!({"Position X": 12, "Position Y": 10, "Net": "HT", "Diameter": 1.4}),
    );
    assert_eq!(
        given,
        ("1.4".into(), "0.55".into()),
        "a given diameter stays"
    );
    let micro = via(
        &mut ws,
        json!({"Position X": 14, "Position Y": 10, "Net": "HT", "Via Type": "Micro"}),
    );
    assert_eq!(micro, ("0.65".into(), "0.25".into()));
    // A via on no net takes the Default class's size, as KiCad's via tool places it.
    let default = via(&mut ws, json!({"Position X": 16, "Position Y": 10}));
    let defaults = net_classes(&mut ws);
    let class = defaults["classes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "Default")
        .unwrap()
        .clone();
    assert_eq!(default.0, class["via_size"].to_string());
}

/// A via with no drill of its own takes its net's class's drill, from the project.
#[test]
fn a_via_without_a_drill_takes_the_drill_of_a_class_only_the_project_holds() {
    let (mut ws, _) = hierarchy("hierarchy_via_drill");
    let added = ok(
        &mut ws,
        json!({"command": "add_items", "items": [{"sexpr":
            "(via (at 10 10) (size 1.2) (layers \"F.Cu\" \"B.Cu\") (net \"HT\") \
             (uuid \"5b1c0e4e-0a7d-4b8e-9d1f-2c3b4a5d6e7f\"))"}]}),
    );
    let id = added["added"][0].as_str().unwrap().to_string();
    // HT is in `power`, whose via hole is 0.6 mm.
    assert_eq!(property(&mut ws, &id, "Hole"), "0.6");
    set_net_classes(
        &mut ws,
        json!({
            "classes": [{"name": "Big", "via_hole": 0.9}, {"name": "power"}, {"name": "Default"}],
            "patterns": [{"pattern": "HT", "net_class": "Big"}]
        }),
    )
    .unwrap();
    assert_eq!(property(&mut ws, &id, "Hole"), "0.9");
    ok(&mut ws, json!({"command": "undo"}));
    assert_eq!(property(&mut ws, &id, "Hole"), "0.6");
}

/// A class's clearance reaches the zone fills: those of its nets and those near their copper
/// go stale, as an edit of that copper leaves them. A colour reaches none.
#[test]
fn a_clearance_change_leaves_the_zones_near_its_nets_stale() {
    let (mut ws, _) = hierarchy("hierarchy_zones");
    let zones_of = |ws: &Workspace, net: &str| -> Vec<lf_board::ItemId> {
        let board = &ws.documents()[0].board;
        board
            .children
            .iter()
            .filter_map(|c| match c {
                lf_board::BoardChild::Item(id) => match board.item(id) {
                    Some(lf_board::BoardItem::Zone(z)) if z.net.as_deref() == Some(net) => {
                        Some(*id)
                    }
                    _ => None,
                },
                _ => None,
            })
            .collect()
    };
    let ht = zones_of(&ws, "HT");
    assert!(!ht.is_empty());
    set_net_classes(
        &mut ws,
        json!({"classes": [{"name": "power", "pcb_color": "rgb(0, 0, 255)"}, {"name": "Default"}]}),
    )
    .unwrap();
    assert!(ws.documents()[0].stale_zones.is_empty());
    set_net_classes(
        &mut ws,
        json!({"classes": [{"name": "power", "clearance": 0.5}, {"name": "Default"}]}),
    )
    .unwrap();
    let stale = &ws.documents()[0].stale_zones;
    assert!(ht.iter().all(|z| stale.contains(z)), "{stale:?}");
}

/// An old board with net classes of its own and no project file, opened.
fn legacy_opened(name: &str) -> Workspace {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-board-setup")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("legacy.kicad_pcb"), LEGACY_BOARD).unwrap();
    let mut ws = Workspace::new(&dir);
    ok(
        &mut ws,
        json!({"command": "open_board", "path": "legacy.kicad_pcb"}),
    );
    ws
}

/// A board with its own net classes, as only an old file has, and a via with no drill of its
/// own on a net of the `Wide` class.
const LEGACY_BOARD: &str = "(kicad_pcb (version 20260206) (generator \"pcbnew\") \
    (generator_version \"10.0\") (general (thickness 1.6)) (paper \"A4\")
    (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))
    (net_class \"Default\" \"\" (via_dia 0.8) (via_drill 0.4))
    (net_class \"Wide\" \"wide\" (clearance 0.3) (via_dia 1.6) (via_drill 1.0) (add_net \"POWER\"))
    (via (at 10 10) (size 1.6) (layers \"F.Cu\" \"B.Cu\") (net \"POWER\")
      (uuid \"00000000-0000-4000-8000-000000000001\")))";

/// An old board with net classes of its own and a legacy `.pro` beside it reads its own
/// classes, as KiCad's migrated project holds them, and the `.pro`'s text variables: a via with
/// no drill takes its net's class's, and the net lists its class.
#[test]
fn an_old_board_with_a_legacy_pro_reads_its_own_classes() {
    let ws = legacy_opened("legacy_pro_classes");
    let dir = ws.documents()[0].path.parent().unwrap().to_path_buf();
    std::fs::write(dir.join("legacy.pro"), "[text_variables]\n1=BOARD:Mine\n").unwrap();
    let mut ws = Workspace::new(&dir);
    ok(
        &mut ws,
        json!({"command": "open_board", "path": "legacy.kicad_pcb"}),
    );
    let via = "00000000-0000-4000-8000-000000000001";
    assert_eq!(property(&mut ws, via, "Hole"), "1");
    assert_eq!(net_entry(&mut ws, "POWER")["classes"], json!(["Wide"]));
    assert_eq!(
        variables(&mut ws),
        json!([{"name": "BOARD", "value": "Mine"}])
    );
    // The first save writes the classes into the project.
    ok(&mut ws, json!({"command": "save"}));
    let tree: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("legacy.kicad_pro")).unwrap())
            .unwrap();
    let names: Vec<&str> = tree["net_settings"]["classes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Default", "Wide"]);
    assert_eq!(tree["text_variables"], json!({"BOARD": "Mine"}));
}

/// An old board with design settings of its own beside a project file, as KiCad's New Project
/// writes one, reads its own settings, as KiCad does (`BOARD::SetProject` doesn't load the
/// design settings from the project when the board file held them): the pages list the
/// board's sizes, and its rules are the project's. The first save writes them into the project
/// as KiCad's resave of the pair does, and the next save leaves it.
#[test]
fn an_old_board_keeps_its_design_settings_beside_a_project_file() {
    let source =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/edits/old-board-setup.kicad_pro");
    assert_eq!(
        std::fs::read_to_string(&source).unwrap(),
        lf_project::ProjectFile::new_project_text("old-board-setup.kicad_pro"),
        "the pair's project is the one KiCad's New Project writes"
    );
    let (mut ws, dir) = opened("old-board-setup", "old_board_beside_project");
    let sizes = page(&mut ws, "pre_defined_sizes");
    assert_eq!(sizes["tracks"], json!([{"width": 0.3}, {"width": 0.5}]));
    assert_eq!(sizes["vias"], json!([{"diameter": 0.6, "hole": 0.3}]));
    let rules = ws.documents()[0].project().settings()["board"]["design_settings"]["rules"].clone();
    assert_eq!(rules["min_clearance"], json!(0.15));
    assert_eq!(rules["min_track_width"], json!(0.2));
    assert!(ws.documents()[0].project().needs_write());

    let saved = ok(&mut ws, json!({"command": "save"}));
    assert!(saved["project_path"].is_string(), "{saved}");
    let written = std::fs::read_to_string(dir.join("old-board-setup.kicad_pro")).unwrap();
    let tree: Value = serde_json::from_str(&written).unwrap();
    assert_eq!(
        tree["board"]["design_settings"]["rules"]["min_clearance"],
        json!(0.15)
    );
    match lf_conformance::project::expected_project(&source) {
        Some(expected) => assert!(
            written.as_bytes() == expected.as_slice(),
            "the project written differs from KiCad's resave"
        ),
        None => {
            assert!(
                !lf_conformance::oracle::require_oracle_from_env(),
                "old-board-setup has no cached resave and LEADFRAME_REQUIRE_ORACLE is set"
            );
            println!(
                "old-board-setup: skipped: no cached resave; run `cargo xtask project-oracle`"
            );
        }
    }
    let saved = ok(&mut ws, json!({"command": "save"}));
    assert!(saved.get("project_path").is_none(), "{saved}");
}

/// The realistic old-board case: KiCad's project manager migrated the legacy `.pro` into a
/// `.kicad_pro`, whose design settings are the `.pro`'s, and the board was never resaved. The
/// board's own settings replace that section when it opens, as KiCad's do, and the first save
/// writes what KiCad's resave of the pair writes.
#[test]
fn an_old_board_keeps_its_design_settings_beside_a_migrated_project_file() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/edits/old-board-migrated.kicad_pro");
    let file: Value = serde_json::from_str(&std::fs::read_to_string(&source).unwrap()).unwrap();
    let bds = &file["board"]["design_settings"];
    assert_eq!(bds["zones_allow_external_fillets"], json!(true));
    assert_eq!(bds["track_widths"], json!([0.25, 1.0]));
    let (mut ws, dir) = opened("old-board-migrated", "old_board_beside_migrated_project");
    let bds = ws.documents()[0].project().settings()["board"]["design_settings"].clone();
    assert_eq!(bds["zones_allow_external_fillets"], json!(false));
    assert_eq!(bds["track_widths"], json!([0.0, 1.0]));
    assert!(ws.documents()[0].project().needs_write());

    let saved = ok(&mut ws, json!({"command": "save"}));
    assert!(saved["project_path"].is_string(), "{saved}");
    let written = std::fs::read_to_string(dir.join("old-board-migrated.kicad_pro")).unwrap();
    match lf_conformance::project::expected_project(&source) {
        Some(expected) => assert!(
            written.as_bytes() == expected.as_slice(),
            "the project written differs from KiCad's resave"
        ),
        None => {
            assert!(
                !lf_conformance::oracle::require_oracle_from_env(),
                "old-board-migrated has no cached resave and LEADFRAME_REQUIRE_ORACLE is set"
            );
            println!(
                "old-board-migrated: skipped: no cached resave; run `cargo xtask project-oracle`"
            );
        }
    }
}

/// KiCad sets `KIPRJMOD` to the project's folder before it migrates a legacy `.pro`, so a value
/// that names it is the board's folder in the project.
#[test]
fn a_legacy_pro_s_kiprjmod_is_the_board_s_folder() {
    let (_, dir) = opened("empty", "legacy_pro_kiprjmod");
    std::fs::write(
        dir.join("empty.pro"),
        "[eeschema]\nLibDir=${KIPRJMOD}/lib\n",
    )
    .unwrap();
    let mut ws = Workspace::new(&dir);
    ok(
        &mut ws,
        json!({"command": "open_board", "path": "empty.kicad_pcb"}),
    );
    let doc = &ws.documents()[0];
    let folder = doc.path.parent().unwrap().to_string_lossy().into_owned();
    assert_eq!(
        doc.project().settings()["schematic"]["legacy_lib_dir"],
        json!(format!("{folder}/lib"))
    );
}

/// The kitchen sink with its vias' drills taken out, so each takes its class's, opened.
fn kitchen_sink_with_class_drills(name: &str) -> Workspace {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/qa/data/pcbnew");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-board-setup")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let text = std::fs::read_to_string(data.join("api_kitchen_sink.kicad_pcb")).unwrap();
    let text = text.replace("(size 0.6)\n\t\t(drill 0.3)", "(size 0.6)");
    assert!(
        !text.contains("(size 0.6)\n\t\t(drill"),
        "every via loses its drill"
    );
    std::fs::write(dir.join("sink.kicad_pcb"), text).unwrap();
    std::fs::copy(
        data.join("api_kitchen_sink.kicad_pro"),
        dir.join("sink.kicad_pro"),
    )
    .unwrap();
    let mut ws = Workspace::new(&dir);
    ok(
        &mut ws,
        json!({"command": "open_board", "path": "sink.kicad_pcb"}),
    );
    ws
}

/// The texts of the board's drill chart's cells.
fn drill_chart_cells(ws: &Workspace) -> Vec<String> {
    ws.documents()[0]
        .board
        .items()
        .find_map(|(_, item)| match item {
            lf_board::BoardItem::DrillChart(chart) => Some(
                chart
                    .table
                    .cells
                    .iter()
                    .map(|c| c.text_box.text.text.clone())
                    .collect(),
            ),
            _ => None,
        })
        .expect("a drill chart")
}

/// A drill chart lists a via with no drill of its own at its class's hole: after a class
/// change, its undo and its redo, the chart is rebuilt with the classes the board then has.
#[test]
fn a_drill_chart_follows_a_class_change_and_its_undo() {
    let mut ws = kitchen_sink_with_class_drills("drill_chart_classes");
    let classes = |hole: f64| json!({"classes": [{"name": "Default", "via_hole": hole}]});
    let lists = |ws: &Workspace, hole: &str| drill_chart_cells(ws).iter().any(|c| c == hole);
    set_net_classes(&mut ws, classes(0.45)).unwrap();
    assert!(lists(&ws, "0.45 mm"), "{:?}", drill_chart_cells(&ws));
    ok(&mut ws, json!({"command": "undo"}));
    assert!(!lists(&ws, "0.45 mm"), "{:?}", drill_chart_cells(&ws));
    assert!(lists(&ws, "0.30 mm"), "{:?}", drill_chart_cells(&ws));
    ok(&mut ws, json!({"command": "redo"}));
    assert!(lists(&ws, "0.45 mm"), "{:?}", drill_chart_cells(&ws));
}

/// Undoing a class change on a board with no project file gives the board its own classes
/// back: a via's drill and the net's classes are as they were opened.
#[test]
fn undoing_a_class_change_on_a_board_without_a_project_restores_its_own_classes() {
    let mut ws = legacy_opened("legacy_undo");
    let via = "00000000-0000-4000-8000-000000000001";
    let classes = |ws: &mut Workspace| net_entry(ws, "POWER")["classes"].clone();
    let opened = classes(&mut ws);
    assert_eq!(property(&mut ws, via, "Hole"), "1");
    set_net_classes(
        &mut ws,
        json!({
            "classes": [{"name": "Big", "via_hole": 0.9}, {"name": "Wide"}, {"name": "Default"}],
            "patterns": [{"pattern": "POWER", "net_class": "Big"}]
        }),
    )
    .unwrap();
    assert_eq!(property(&mut ws, via, "Hole"), "0.9");
    assert!(classes(&mut ws).as_array().unwrap().contains(&json!("Big")));
    ok(&mut ws, json!({"command": "undo"}));
    assert!(ws.documents()[0].board.project_net_settings().is_none());
    assert_eq!(property(&mut ws, via, "Hole"), "1");
    assert_eq!(classes(&mut ws), opened);
    ok(&mut ws, json!({"command": "redo"}));
    assert_eq!(property(&mut ws, via, "Hole"), "0.9");
}

// ---------------------------------------------------------------------------------------------
// The defaults and formatting pages

fn page(ws: &mut Workspace, page: &str) -> Value {
    ok(ws, json!({"command": "get_board_setup", "page": page}))["fields"].clone()
}

fn set_page(ws: &mut Workspace, page: &str, fields: Value) -> Result<Value, ApiError> {
    run(
        ws,
        json!({"command": "set_board_setup", "page": page, "fields": fields}),
    )
}

/// The saved project, read back.
fn saved_project(ws: &mut Workspace, path: &Path) -> Value {
    ok(ws, json!({"command": "save"}));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn the_defaults_page_reads_kicads_defaults_and_round_trips() {
    let (mut ws, dir) = opened("empty-styled", "defaults_round_trip");
    let fields = page(&mut ws, "defaults");
    // The short project sets none of them, so they are the `BOARD_DESIGN_SETTINGS`
    // constructor's, which keeps nothing upright (KiCad leaves a parameter the project lacks
    // as it was).
    assert_eq!(
        fields["silk_layers"],
        json!({"line_thickness": 0.1, "text_width": 1.0, "text_height": 1.0,
               "text_thickness": 0.1, "italic": false, "keep_upright": false})
    );
    assert_eq!(
        fields["copper_layers"],
        json!({"line_thickness": 0.2, "text_width": 1.5, "text_height": 1.5,
               "text_thickness": 0.3, "italic": false, "keep_upright": false})
    );
    // The panel's Edge Cuts and Courtyards rows have a line thickness only.
    assert_eq!(fields["edge_cuts"], json!({"line_thickness": 0.05}));
    assert_eq!(fields["courtyards"], json!({"line_thickness": 0.05}));
    assert_eq!(fields["fab_layers"]["text_thickness"], 0.15);
    assert_eq!(fields["other_layers"]["line_thickness"], 0.1);
    assert_eq!(fields["units"], "Automatic");
    assert_eq!(fields["units_format"], "1234");
    assert_eq!(fields["precision"], "0.0000");
    assert_eq!(fields["text_position"], "Outside");
    assert_eq!(fields["keep_text_aligned"], true);
    assert_eq!(fields["suppress_trailing_zeroes"], true);
    assert_eq!(fields["arrow_length"], 1.27);
    assert_eq!(fields["extension_line_offset"], 0.5);

    set_page(
        &mut ws,
        "defaults",
        json!({
            "silk_layers": {"text_height": 1.5, "italic": true},
            "edge_cuts": {"line_thickness": 0.15},
            "units": "Millimeters",
            "units_format": "1234 (mm)",
            "precision": "0.00",
            "text_position": "Inline",
            "keep_text_aligned": false,
            "suppress_trailing_zeroes": false,
            "arrow_length": 1.5,
            "extension_line_offset": 0.25
        }),
    )
    .unwrap();
    let after = page(&mut ws, "defaults");
    assert_eq!(after["silk_layers"]["text_height"], 1.5);
    assert_eq!(
        after["silk_layers"]["text_width"], 1.0,
        "a cell left out keeps its value"
    );
    assert_eq!(after["silk_layers"]["italic"], true);
    assert_eq!(after["edge_cuts"], json!({"line_thickness": 0.15}));
    assert_eq!(after["units"], "Millimeters");
    assert_eq!(after["units_format"], "1234 (mm)");
    assert_eq!(after["precision"], "0.00");
    assert_eq!(after["text_position"], "Inline");
    assert_eq!(after["keep_text_aligned"], false);
    assert_eq!(after["suppress_trailing_zeroes"], false);
    assert_eq!(after["arrow_length"], 1.5);
    assert_eq!(after["extension_line_offset"], 0.25);
    assert_eq!(after["copper_layers"], fields["copper_layers"]);

    // The same values again change nothing.
    let r = set_page(&mut ws, "defaults", json!({"units": "Millimeters"})).unwrap();
    assert_eq!(r["revision"], 1);

    // The file holds the lengths as KiCad stores them: the grid's in millimetres, the arrow
    // length and extension offset as whole internal units.
    let tree = saved_project(&mut ws, &dir.join("empty-styled.kicad_pro"));
    let defaults = &tree["board"]["design_settings"]["defaults"];
    assert_eq!(defaults["silk_text_size_v"], json!(1.5));
    assert_eq!(defaults["silk_text_italic"], json!(true));
    assert_eq!(defaults["board_outline_line_width"], json!(0.15));
    assert_eq!(defaults["dimension_units"], json!(2));
    assert_eq!(defaults["dimension_precision"], json!(2));
    assert_eq!(defaults["dimensions"]["units_format"], json!(2));
    assert_eq!(defaults["dimensions"]["text_position"], json!(1));
    assert_eq!(defaults["dimensions"]["arrow_length"], json!(1500000));
    assert_eq!(defaults["dimensions"]["extension_offset"], json!(250000));

    ok(&mut ws, json!({"command": "undo"}));
    assert_eq!(page(&mut ws, "defaults"), fields);
    ok(&mut ws, json!({"command": "redo"}));
    assert_eq!(page(&mut ws, "defaults"), after);
}

/// A stored length outside what its parameter may hold reads as the parameter's default, as
/// KiCad's `PARAM_SCALED` loads it (the project file's load does this), so it neither shows on
/// the page nor blocks a change. One inside that range but outside the panel's still has to be
/// given a good value.
#[test]
fn a_stored_default_out_of_its_range_reads_as_kicads_default() {
    let (mut ws, _) = opened_with_design_settings("defaults_ranges", |settings| {
        let defaults = &mut settings["defaults"];
        defaults["silk_line_width"] = json!(200.0);
        defaults["copper_text_size_h"] = json!(0.0);
        defaults["fab_text_thickness"] = json!(-1.0);
    });
    let fields = page(&mut ws, "defaults");
    assert_eq!(fields["silk_layers"]["line_thickness"], 0.1);
    assert_eq!(fields["copper_layers"]["text_width"], 1.5);
    assert_eq!(fields["fab_layers"]["text_thickness"], 0.15);
    set_page(&mut ws, "defaults", json!({"units": "Millimeters"})).unwrap();

    let (mut ws, _) = opened_with_design_settings("defaults_ranges_panel", |settings| {
        settings["defaults"]["silk_line_width"] = json!(0.001);
    });
    assert_eq!(
        page(&mut ws, "defaults")["silk_layers"]["line_thickness"],
        0.001
    );
    let e = set_page(&mut ws, "defaults", json!({"units": "Millimeters"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
}

#[test]
fn the_defaults_panel_s_checks_give_kicads_messages() {
    let (mut ws, _) = opened("empty-styled", "defaults_checks");
    let refused = |ws: &mut Workspace, fields: Value| {
        let e = set_page(ws, "defaults", fields.clone()).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{fields}");
        e.message
    };
    assert_eq!(
        refused(&mut ws, json!({"silk_layers": {"line_thickness": 0.001}})),
        "defaults: Silk Layers: Incorrect line width.\nIt must be between 0.005 mm and 100 mm"
    );
    assert_eq!(
        refused(&mut ws, json!({"copper_layers": {"text_height": 300}})),
        "defaults: Copper Layers: Text size is incorrect.\nSize must be between 0.001 mm and 250 mm"
    );
    assert_eq!(
        refused(&mut ws, json!({"fab_layers": {"text_thickness": 0.3}})),
        "defaults: Fab Layers: Text thickness is too large.\nIt will be truncated to 0.25 mm"
    );
    assert_eq!(
        refused(&mut ws, json!({"other_layers": {"text_thickness": 0.001}})),
        "defaults: Other Layers: Text thickness is too small.\nIt will be truncated to 0.005 mm"
    );
    // Every row's errors, in the grid's order, as the panel lists them.
    assert_eq!(
        refused(
            &mut ws,
            json!({"courtyards": {"line_thickness": 200}, "silk_layers": {"text_width": 0}})
        ),
        "defaults: Silk Layers: Text size is incorrect.\nSize must be between 0.001 mm and 250 mm\
         \n\nCourtyards: Incorrect line width.\nIt must be between 0.005 mm and 100 mm"
    );
    // The disabled cells, the choices and the shapes.
    for fields in [
        json!({"edge_cuts": {"text_height": 1}}),
        json!({"courtyards": {"italic": true}}),
        json!({"units": "Feet"}),
        json!({"precision": 3}),
        json!({"silk_layers": {"text_height": "big"}}),
        json!({"silk_layers": 1}),
        json!({"silk_layers": {"colour": 1}}),
        json!({"arrow_length": "long"}),
        json!({"keep_aligned_with_dimension": true}),
    ] {
        refused(&mut ws, fields);
    }
    assert_eq!(ws.documents()[0].revision(), 0, "a refusal changes nothing");
}

#[test]
fn the_formatting_page_round_trips_through_the_board_and_the_project() {
    let (mut ws, dir) = opened("empty-styled", "formatting_round_trip");
    let fields = page(&mut ws, "formatting");
    assert_eq!(
        fields,
        json!({
            "dash_length": 12.0,
            "gap_length": 3.0,
            "apply_board_defaults_to_footprint_fields": true,
            "apply_board_defaults_to_footprint_text": true,
            "apply_board_defaults_to_non_copper_footprint_shapes": true,
            "apply_board_defaults_to_footprint_dimensions": false,
            "apply_board_defaults_to_footprint_barcodes": false
        })
    );
    let (_, set) = execute(
        &mut ws,
        json!({"command": "set_board_setup", "page": "formatting", "fields": {
            "dash_length": 10.5,
            "gap_length": 2.0,
            "apply_board_defaults_to_footprint_fields": false,
            "apply_board_defaults_to_footprint_barcodes": true
        }}),
    )
    .unwrap();
    let setup = set
        .unwrap()
        .setup
        .expect("the change set carries the setup");
    assert!(
        setup
            .board
            .as_deref()
            .is_some_and(|b| b.contains("(dashed_line_dash_ratio 10.5")),
        "{:?}",
        setup.board
    );
    assert_eq!(
        setup.project.as_ref().unwrap()["board"]["design_settings"]["defaults"]["apply_defaults_to_fp_barcodes"],
        true
    );
    let after = page(&mut ws, "formatting");
    assert_eq!(after["dash_length"], 10.5);
    assert_eq!(after["gap_length"], 2.0);
    assert_eq!(after["apply_board_defaults_to_footprint_fields"], false);
    assert_eq!(after["apply_board_defaults_to_footprint_text"], true);
    assert_eq!(after["apply_board_defaults_to_footprint_barcodes"], true);

    let tree = saved_project(&mut ws, &dir.join("empty-styled.kicad_pro"));
    let defaults = &tree["board"]["design_settings"]["defaults"];
    assert_eq!(defaults["apply_defaults_to_fp_fields"], json!(false));
    assert_eq!(defaults["apply_defaults_to_fp_barcodes"], json!(true));
    let board = std::fs::read_to_string(dir.join("empty-styled.kicad_pcb")).unwrap();
    assert!(board.contains("(dashed_line_dash_ratio 10.5)"), "{board}");
    assert!(board.contains("(dashed_line_gap_ratio 2)"), "{board}");

    ok(&mut ws, json!({"command": "undo"}));
    assert_eq!(page(&mut ws, "formatting"), fields);
    ok(&mut ws, json!({"command": "redo"}));
    assert_eq!(page(&mut ws, "formatting"), after);

    for fields in [
        json!({"dash_length": "long"}),
        json!({"apply_board_defaults_to_footprint_text": 1}),
        json!({"apply_defaults_to_fp_text": true}),
    ] {
        let e = set_page(&mut ws, "formatting", fields.clone()).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{fields}");
    }
}

/// `empty-styled` with the `Resistor_SMD` fixture library in its project's table.
fn opened_with_library(name: &str) -> (Workspace, PathBuf) {
    let (mut ws, dir) = opened("empty-styled", name);
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/Resistor_SMD.pretty");
    std::fs::write(
        dir.join("fp-lib-table"),
        format!(
            "(fp_lib_table\n\t(version 7)\n\t(lib (name \"Resistor_SMD\") (type \"KiCad\") \
             (uri \"{}\") (options \"\") (descr \"\"))\n)\n",
            data.display()
        ),
    )
    .unwrap();
    ws.set_libraries(std::sync::Arc::new(lf_library::Libraries::new(
        lf_library::LibraryConfig {
            settings_dir: None,
            install_footprint_dir: None,
            template_dir: None,
            env: Default::default(),
            notice: None,
        },
    )));
    (ws, dir)
}

/// The text sizes of a placed footprint's Reference field and of its `${REFERENCE}` text, in
/// internal units.
fn placed_text_heights(ws: &Workspace) -> (i32, i32) {
    use lf_board::BoardItem;
    let board = &ws.documents()[0].board;
    let (_, fp) = board.footprints().next().expect("a footprint");
    let reference = fp
        .fields
        .iter()
        .find_map(|f| match board.item(f) {
            Some(BoardItem::Field(f)) if f.name() == "Reference" => {
                Some(f.text.text.attributes.size.y)
            }
            _ => None,
        })
        .unwrap();
    let text = fp
        .drawings
        .iter()
        .find_map(|d| match board.item(d) {
            Some(BoardItem::Text(t)) => Some(t.text.attributes.size.y),
            _ => None,
        })
        .unwrap();
    (reference, text)
}

/// With footprint fields and text taking the board's defaults, a footprint placed after the
/// defaults change takes the new silk and fab text heights.
#[test]
fn a_placed_footprint_takes_the_pages_text_heights() {
    let (mut ws, _) = opened_with_library("defaults_place");
    set_page(
        &mut ws,
        "formatting",
        json!({"apply_board_defaults_to_footprint_fields": true,
               "apply_board_defaults_to_footprint_text": true}),
    )
    .unwrap();
    set_page(
        &mut ws,
        "defaults",
        json!({"silk_layers": {"text_height": 1.5}, "fab_layers": {"text_height": 0.8}}),
    )
    .unwrap();
    ok(
        &mut ws,
        json!({"command": "place_footprint", "library": "Resistor_SMD",
               "name": "R_0603_1608Metric", "x": 10.0, "y": 10.0}),
    );
    assert_eq!(placed_text_heights(&ws), (1_500_000, 800_000));
}

// ---------------------------------------------------------------------------------------------
// The pre-defined sizes and microvia stacks pages

/// `empty-styled` with `edit` applied to its project's `board.design_settings`, opened.
fn opened_with_design_settings(name: &str, edit: impl FnOnce(&mut Value)) -> (Workspace, PathBuf) {
    let (_, dir) = opened("empty-styled", name);
    let path = dir.join("empty-styled.kicad_pro");
    let mut tree: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    edit(&mut tree["board"]["design_settings"]);
    std::fs::write(&path, serde_json::to_string_pretty(&tree).unwrap()).unwrap();
    let mut ws = Workspace::new(&dir);
    ok(
        &mut ws,
        json!({"command": "open_board", "path": "empty-styled.kicad_pcb"}),
    );
    (ws, dir)
}

#[test]
fn the_pre_defined_sizes_page_round_trips_sorted_as_the_panel_stores_it() {
    let (mut ws, dir) = opened("empty-styled", "sizes_round_trip");
    let before = page(&mut ws, "pre_defined_sizes");
    assert_eq!(
        before,
        json!({"tracks": [], "vias": [], "differential_pairs": []})
    );

    // The panel sorts each list by increasing value; two equal rows both stay.
    set_page(
        &mut ws,
        "pre_defined_sizes",
        json!({
            "tracks": [{"width": 0.3}, {"width": 0.15}, {"width": 0.3}, {"width": null}],
            "vias": [{"diameter": 0.8, "hole": 0.4}, {"diameter": 0.6, "hole": 0.3},
                     {"diameter": 0.6, "hole": 0.25}, {"diameter": null, "hole": null}],
            "differential_pairs": [{"width": 0.2, "gap": 0.15, "via_gap": null},
                                   {"width": 0.1, "gap": 0.1, "via_gap": 0.2}]
        }),
    )
    .unwrap();
    let after = page(&mut ws, "pre_defined_sizes");
    assert_eq!(
        after,
        json!({
            "tracks": [{"width": 0.15}, {"width": 0.3}, {"width": 0.3}],
            "vias": [{"diameter": 0.6, "hole": 0.25}, {"diameter": 0.6, "hole": 0.3},
                     {"diameter": 0.8, "hole": 0.4}],
            "differential_pairs": [{"width": 0.1, "gap": 0.1, "via_gap": 0.2},
                                   {"width": 0.2, "gap": 0.15, "via_gap": null}]
        })
    );

    // The same rows in another order change nothing.
    let r = set_page(
        &mut ws,
        "pre_defined_sizes",
        json!({"tracks": [{"width": 0.3}, {"width": 0.3}, {"width": 0.15}]}),
    )
    .unwrap();
    assert_eq!(r["revision"], 1);

    // A list left out keeps its rows.
    set_page(
        &mut ws,
        "pre_defined_sizes",
        json!({"tracks": [{"width": 0.25}]}),
    )
    .unwrap();
    let partial = page(&mut ws, "pre_defined_sizes");
    assert_eq!(partial["tracks"], json!([{"width": 0.25}]));
    assert_eq!(partial["vias"], after["vias"]);

    // The project holds each list behind the "use net class" slot, a zero entry, in mm.
    let tree = saved_project(&mut ws, &dir.join("empty-styled.kicad_pro"));
    let bds = &tree["board"]["design_settings"];
    assert_eq!(bds["track_widths"], json!([0.0, 0.25]));
    assert_eq!(
        bds["via_dimensions"],
        json!([{"diameter": 0.0, "drill": 0.0}, {"diameter": 0.6, "drill": 0.25},
               {"diameter": 0.6, "drill": 0.3}, {"diameter": 0.8, "drill": 0.4}])
    );
    assert_eq!(
        bds["diff_pair_dimensions"],
        json!([{"width": 0.0, "gap": 0.0, "via_gap": 0.0},
               {"width": 0.1, "gap": 0.1, "via_gap": 0.2},
               {"width": 0.2, "gap": 0.15, "via_gap": 0.0}])
    );

    ok(&mut ws, json!({"command": "undo"}));
    assert_eq!(page(&mut ws, "pre_defined_sizes"), after);
    ok(&mut ws, json!({"command": "undo"}));
    assert_eq!(page(&mut ws, "pre_defined_sizes"), before);
    ok(&mut ws, json!({"command": "redo"}));
    assert_eq!(page(&mut ws, "pre_defined_sizes"), after);
}

#[test]
fn the_pre_defined_sizes_panel_s_checks_give_kicads_messages() {
    let (mut ws, _) = opened("empty-styled", "sizes_checks");
    let refused = |ws: &mut Workspace, fields: Value| {
        let e = set_page(ws, "pre_defined_sizes", fields.clone()).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{fields}");
        e.message
    };
    assert_eq!(
        refused(
            &mut ws,
            json!({"vias": [{"diameter": 0.6, "hole": 0.3}, {"diameter": 0.4, "hole": 0.4}]})
        ),
        "pre_defined_sizes: vias[1].hole: Via hole size must be smaller than via diameter"
    );
    assert_eq!(
        refused(&mut ws, json!({"vias": [{"diameter": 0.6}]})),
        "pre_defined_sizes: vias[0].hole: No via hole size defined."
    );
    assert_eq!(
        refused(&mut ws, json!({"vias": [{"diameter": null, "hole": 0.3}]})),
        "pre_defined_sizes: vias[0].diameter: No via diameter defined."
    );
    assert_eq!(
        refused(
            &mut ws,
            json!({"vias": [{"diameter": 0.0004, "hole": 0.3}]})
        ),
        "pre_defined_sizes: vias[0].diameter: Via diameter is too small."
    );
    assert_eq!(
        refused(&mut ws, json!({"vias": [{"diameter": 0.6, "hole": 0.0}]})),
        "pre_defined_sizes: vias[0].hole: Via drill is too small."
    );
    assert_eq!(
        refused(
            &mut ws,
            json!({"differential_pairs": [{"width": 0.2, "gap": 0.2}, {"width": 0.2}]})
        ),
        "pre_defined_sizes: differential_pairs[1].gap: No differential pair gap defined."
    );
    // The vias are checked before the pairs, as the panel checks them.
    let m = refused(
        &mut ws,
        json!({"differential_pairs": [{"width": 0.2}], "vias": [{"diameter": 0.6}]}),
    );
    assert!(m.contains("No via hole size defined."), "{m}");
    for fields in [
        json!({"tracks": [0.2]}),
        json!({"tracks": [{"width": "wide"}]}),
        json!({"tracks": [{"width": 0.2, "gap": 0.1}]}),
        json!({"tracks": {"width": 0.2}}),
        json!({"vias": [{"diameter": 0.6, "drill": 0.3}]}),
        json!({"track_widths": []}),
        json!({"tracks": [{"width": 1e9}]}),
    ] {
        refused(&mut ws, fields);
    }
    assert_eq!(ws.documents()[0].revision(), 0, "a refusal changes nothing");

    // The panel tests only for malformed data, leaving design rules to DRC: a width below the
    // board's minimum is taken, and a pair with no width is kept as it is.
    set_page(
        &mut ws,
        "pre_defined_sizes",
        json!({"tracks": [{"width": 0.001}], "differential_pairs": [{"width": 0.0}]}),
    )
    .unwrap();
    let fields = page(&mut ws, "pre_defined_sizes");
    assert_eq!(fields["tracks"], json!([{"width": 0.001}]));
    assert_eq!(
        fields["differential_pairs"],
        json!([{"width": 0.0, "gap": null, "via_gap": null}])
    );
}

/// The first entry of each list is the "use net class" slot, whatever it holds: the panel
/// skips it, and stores a zero there.
#[test]
fn the_use_net_class_slot_is_skipped_and_stored_as_zero() {
    let (mut ws, dir) = opened_with_design_settings("sizes_slot", |bds| {
        bds["track_widths"] = json!([0.25, 0.3, 0.2]);
        bds["via_dimensions"] = json!([{"diameter": 0.8, "drill": 0.4},
                                       {"diameter": 0.6, "drill": 0.3}]);
        bds["diff_pair_dimensions"] = json!([]);
    });
    let fields = page(&mut ws, "pre_defined_sizes");
    assert_eq!(fields["tracks"], json!([{"width": 0.3}, {"width": 0.2}]));
    assert_eq!(fields["vias"], json!([{"diameter": 0.6, "hole": 0.3}]));
    assert_eq!(fields["differential_pairs"], json!([]));

    set_page(
        &mut ws,
        "pre_defined_sizes",
        json!({"tracks": [{"width": 0.3}, {"width": 0.2}]}),
    )
    .unwrap();
    let tree = saved_project(&mut ws, &dir.join("empty-styled.kicad_pro"));
    let bds = &tree["board"]["design_settings"];
    assert_eq!(bds["track_widths"], json!([0.0, 0.2, 0.3]));
    // The panel stores all three lists, so the others' slots become zero too.
    assert_eq!(
        bds["via_dimensions"],
        json!([{"diameter": 0.0, "drill": 0.0}, {"diameter": 0.6, "drill": 0.3}])
    );
}

/// Ported from the project file test `one_malformed_preset_does_not_drop_the_rest`, through
/// the pages: an entry KiCad's loader can't read is skipped or falls back, and the rest stay.
#[test]
fn a_malformed_preset_does_not_drop_the_rest() {
    let (mut ws, _) = opened_with_design_settings("sizes_malformed", |bds| {
        bds["via_stack_presets"] = json!([
            {"name": "preset0", "start_layer": "F.Cu", "end_layer": "B.Cu", "via_size": 0.25,
             "via_drill": 0.1},
            {"name": "preset1", "start_layer": "F.Cu", "end_layer": "B.Cu", "via_size": "0.25",
             "via_drill": 0.1},
            {"name": "preset2", "start_layer": "F.Cu", "end_layer": "B.Cu", "via_size": 0.25,
             "via_drill": 0.1}
        ]);
        bds["via_dimensions"] = json!([{"diameter": 0.0, "drill": 0.0},
                                       {"diameter": 0.6},
                                       {"diameter": 0.8, "drill": 0.4}]);
    });
    let stacks = page(&mut ws, "microvia_stacks")["presets"].clone();
    assert_eq!(stacks.as_array().unwrap().len(), 3);
    assert_eq!(stacks[2]["name"], "preset2");
    // The unreadable size falls back rather than carrying a garbage value.
    assert_eq!(stacks[1]["via_diameter"], 0.0);
    assert_eq!(stacks[2]["via_diameter"], 0.25);

    let sizes = page(&mut ws, "pre_defined_sizes");
    assert_eq!(sizes["vias"], json!([{"diameter": 0.8, "hole": 0.4}]));

    // A preset read back unchanged is given back unchecked, as the panel only checks the
    // presets its dialog edits: preset1's zero size passes.
    let mut presets = stacks.clone();
    presets[0]["capped"] = json!(true);
    set_page(&mut ws, "microvia_stacks", json!({"presets": presets})).unwrap();
    let after = page(&mut ws, "microvia_stacks")["presets"].clone();
    assert_eq!(after[0]["capped"], true);
    assert_eq!(after[1], stacks[1]);
}

#[test]
fn the_microvia_stacks_page_round_trips() {
    let (mut ws, dir) = opened("empty-styled", "stacks_round_trip");
    assert_eq!(page(&mut ws, "microvia_stacks"), json!({"presets": []}));

    set_page(
        &mut ws,
        "microvia_stacks",
        json!({"presets": [
            {"name": " Stacked uVia ", "type": "Stacked", "start_layer": "F.Cu",
             "end_layer": "B.Cu", "via_diameter": 0.3, "via_hole": 0.15,
             "copper_filled": false, "capped": true},
            {"name": "Staggered", "type": "Staggered", "start_layer": "B.Cu",
             "end_layer": "F.Cu", "via_diameter": 0.25, "via_hole": 0.1, "pitch": 0.5,
             "copper_filled": false},
            {"name": "From class", "start_layer": "F.Cu", "end_layer": "B.Cu",
             "use_netclass_values": true, "via_diameter": 0.4, "via_hole": 0.2}
        ]}),
    )
    .unwrap();
    let after = page(&mut ws, "microvia_stacks");
    assert_eq!(
        after["presets"],
        json!([
            // The name is trimmed, and a stacked stack is always copper-filled.
            {"name": "Stacked uVia", "type": "Stacked", "start_layer": "F.Cu",
             "end_layer": "B.Cu", "via_diameter": 0.3, "via_hole": 0.15,
             "use_netclass_values": false, "copper_filled": true, "capped": true,
             "pitch": 0.0},
            {"name": "Staggered", "type": "Staggered", "start_layer": "B.Cu",
             "end_layer": "F.Cu", "via_diameter": 0.25, "via_hole": 0.1,
             "use_netclass_values": false, "copper_filled": false, "capped": false,
             "pitch": 0.5},
            // The net class's sizes are used, so the preset's are zero.
            {"name": "From class", "type": "Stacked", "start_layer": "F.Cu",
             "end_layer": "B.Cu", "via_diameter": 0.0, "via_hole": 0.0,
             "use_netclass_values": true, "copper_filled": true, "capped": false,
             "pitch": 0.0}
        ])
    );

    // The same presets again change nothing.
    let r = set_page(&mut ws, "microvia_stacks", after.clone()).unwrap();
    assert_eq!(r["revision"], 1);

    let tree = saved_project(&mut ws, &dir.join("empty-styled.kicad_pro"));
    assert_eq!(
        tree["board"]["design_settings"]["via_stack_presets"][1],
        json!({"name": "Staggered", "start_layer": "B.Cu", "end_layer": "F.Cu",
               "staggered": true, "via_size": 0.25, "via_drill": 0.1, "use_netclass": false,
               "filled": false, "capped": false, "pitch": 0.5})
    );

    ok(&mut ws, json!({"command": "undo"}));
    assert_eq!(page(&mut ws, "microvia_stacks"), json!({"presets": []}));
    ok(&mut ws, json!({"command": "redo"}));
    assert_eq!(page(&mut ws, "microvia_stacks"), after);
}

#[test]
fn the_microvia_stacks_checks_give_kicads_messages() {
    let (mut ws, _) = opened("empty-styled", "stacks_checks");
    let refused = |ws: &mut Workspace, presets: Value| {
        let e = set_page(ws, "microvia_stacks", json!({"presets": presets.clone()})).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{presets}");
        e.message
    };
    let good = json!({"name": "A", "start_layer": "F.Cu", "end_layer": "B.Cu",
                      "via_diameter": 0.3, "via_hole": 0.1});
    let with = |changes: Value| {
        let mut row = good.clone();
        for (k, v) in changes.as_object().unwrap() {
            row[k] = v.clone();
        }
        row
    };
    assert_eq!(
        refused(&mut ws, json!([good, with(json!({"name": "a "}))])),
        "microvia_stacks: A preset named \"a\" already exists."
    );
    let m = refused(&mut ws, json!([with(json!({"name": "  "}))]));
    assert!(m.contains("presets[0]"), "{m}");
    assert_eq!(
        refused(&mut ws, json!([with(json!({"end_layer": "F.Cu"}))])),
        "microvia_stacks: A: Via start layer and end layer cannot be the same"
    );
    assert_eq!(
        refused(&mut ws, json!([with(json!({"end_layer": "F.SilkS"}))])),
        "microvia_stacks: A: Via layer must be a copper layer."
    );
    assert_eq!(
        refused(&mut ws, json!([with(json!({"end_layer": "In1.Cu"}))])),
        "microvia_stacks: A: Via layer is outside the board stack."
    );
    assert_eq!(
        refused(&mut ws, json!([with(json!({"via_hole": 0.3}))])),
        "microvia_stacks: A: Via hole size must be smaller than via diameter"
    );
    assert_eq!(
        refused(&mut ws, json!([with(json!({"via_diameter": 0.0}))])),
        "microvia_stacks: A: Via diameter is too small."
    );
    assert_eq!(
        refused(&mut ws, json!([with(json!({"type": "Staggered"}))])),
        "microvia_stacks: A: Staggered stacks need a pitch greater than zero."
    );
    assert_eq!(
        refused(
            &mut ws,
            json!([with(json!({"type": "Staggered", "pitch": 30}))])
        ),
        "microvia_stacks: A: The pitch must be 25.0000 mm or less."
    );
    for presets in [
        json!([with(json!({"type": "Through"}))]),
        json!([with(json!({"filled": true}))]),
        json!([with(json!({"start_layer": "Top"}))]),
        json!([with(json!({"capped": "yes"}))]),
        json!({"name": "A"}),
    ] {
        refused(&mut ws, presets);
    }
    assert_eq!(ws.documents()[0].revision(), 0, "a refusal changes nothing");

    // With the net class's values, only the layers are checked.
    set_page(
        &mut ws,
        "microvia_stacks",
        json!({"presets": [with(json!({"use_netclass_values": true, "via_hole": 0.5}))]}),
    )
    .unwrap();
}

// ---------------------------------------------------------------------------------------------
// The board editor layers page

/// A fresh copy of one of this crate's test boards, opened.
fn opened_fixture(stem: &str, name: &str) -> (Workspace, PathBuf) {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-board-setup")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = format!("{stem}.kicad_pcb");
    std::fs::copy(src.join(&file), dir.join(&file)).unwrap();
    let mut ws = Workspace::new(&dir);
    ok(&mut ws, json!({"command": "open_board", "path": file}));
    (ws, dir)
}

/// A four-layer board with a stackup: net A's two through vias joined only by a track on
/// In1.Cu, a track and a text on In2.Cu, a blind via F.Cu to In1.Cu, a filled zone on F.Cu and
/// In1.Cu, a footprint with a line on In1.Cu and one with a line on F.Adhes.
fn inner(name: &str) -> Workspace {
    opened_fixture("inner_layers", name).0
}

fn layers_page(ws: &mut Workspace) -> Value {
    ok(
        ws,
        json!({"command": "get_board_setup", "page": "board_editor_layers"}),
    )["fields"]
        .clone()
}

fn set_layers(ws: &mut Workspace, fields: Value) -> Result<Value, ApiError> {
    set_page(ws, "board_editor_layers", fields)
}

/// The row of `layer` in the page's grid.
fn row(page: &Value, layer: &str) -> Value {
    page["layers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["layer"] == layer)
        .cloned()
        .unwrap_or(Value::Null)
}

/// The UUID of each item on the board, by kind, as `find_items` names them.
fn ids_on_board(ws: &Workspace) -> Vec<String> {
    ws.documents()[0]
        .board
        .items()
        .filter_map(|(_, item)| item.file_uuid().map(|u| u.to_string()))
        .collect()
}

/// The stackup's layers, by name as the file writes them, with their thickness in mm.
fn stackup(ws: &Workspace) -> Vec<(String, f64)> {
    let board = &ws.documents()[0].board;
    board
        .design_settings
        .stackup
        .items
        .iter()
        .map(|item| {
            let name = if item.layer_id == lf_board::PcbLayerId::UNDEFINED {
                format!("dielectric {}", item.dielectric_layer_id)
            } else {
                item.layer_id.name()
            };
            (name, f64::from(item.thickness(0)) / 1e6)
        })
        .collect()
}

/// Whether `net` misses a connection between the items `a` and `b`, by UUID.
fn misses(ws: &mut Workspace, net: &str, a: &str, b: &str) -> bool {
    let r = ok(ws, json!({"command": "list_unconnected", "net": net}));
    r["items"].as_array().unwrap().iter().any(|line| {
        let ends = [line["from"]["id"].as_str(), line["to"]["id"].as_str()];
        ends.contains(&Some(a)) && ends.contains(&Some(b))
    })
}

/// Net A's two through vias, joined only by the track on In1.Cu.
const VIA_1: &str = "00000000-0000-4000-8000-000000000001";
const VIA_2: &str = "00000000-0000-4000-8000-000000000002";

#[test]
fn the_board_editor_layers_page_lists_the_panel_s_rows() {
    let mut ws = inner("layers_get");
    let page = layers_page(&mut ws);
    assert_eq!(page["copper_layers"], 4);
    assert_eq!(page["user_defined_layers"], 1);
    let layers: Vec<&str> = page["layers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["layer"].as_str().unwrap())
        .collect();
    // The panel's rows: front technical layers, the copper stack, back technical layers, the
    // fixed user layers, then the user-defined layers the board has.
    assert_eq!(
        layers,
        [
            "F.CrtYd",
            "F.Fab",
            "F.Adhes",
            "F.Paste",
            "F.SilkS",
            "F.Mask",
            "F.Cu",
            "In1.Cu",
            "In2.Cu",
            "B.Cu",
            "B.Mask",
            "B.SilkS",
            "B.Paste",
            "B.Adhes",
            "B.Fab",
            "B.CrtYd",
            "Edge.Cuts",
            "Margin",
            "Eco1.User",
            "Eco2.User",
            "Cmts.User",
            "Dwgs.User",
            "User.1"
        ]
    );
    assert_eq!(
        row(&page, "F.CrtYd"),
        json!({"layer": "F.CrtYd", "name": "F.Courtyard", "enabled": true})
    );
    assert_eq!(
        row(&page, "B.Paste"),
        json!({"layer": "B.Paste", "name": "B.Paste", "enabled": false})
    );
    assert_eq!(
        row(&page, "In1.Cu"),
        json!({"layer": "In1.Cu", "name": "GND", "type": "power plane", "enabled": true})
    );
    assert_eq!(
        row(&page, "User.1"),
        json!({"layer": "User.1", "name": "User.1", "type": "Auxiliary", "enabled": true})
    );
}

/// Dropping to two copper layers removes the items on In1.Cu and In2.Cu in the same commit, as
/// `PANEL_SETUP_LAYERS::TransferDataFromWindow` removes them, keeps the footprints whole, and
/// takes the zone off In1.Cu. The undo brings back the layers, the items and the stackup.
#[test]
fn dropping_to_two_copper_layers_removes_the_inner_items_and_undo_brings_them_back() {
    let mut ws = inner("layers_drop");
    let before_ids = ids_on_board(&ws);
    let before_stackup = stackup(&ws);
    assert!(!misses(&mut ws, "A", VIA_1, VIA_2));

    let (r, set) = execute(
        &mut ws,
        json!({"command": "set_board_setup", "page": "board_editor_layers",
               "fields": {"copper_layers": 2}}),
    )
    .unwrap();
    assert_eq!(r["revision"], 1);
    let mut removed: Vec<String> = r["removed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect();
    removed.sort();
    assert_eq!(
        removed,
        [
            "00000000-0000-4000-8000-000000000003",
            "00000000-0000-4000-8000-000000000005",
            "00000000-0000-4000-8000-000000000006",
            "00000000-0000-4000-8000-000000000007",
        ]
    );
    let doc = &ws.documents()[0];
    assert_eq!(doc.board.layers.copper_layer_count(), 2);
    let zone = doc
        .board
        .items()
        .find_map(|(id, item)| match item {
            lf_board::BoardItem::Zone(z)
                if item.file_uuid().map(|u| u.to_string()).as_deref()
                    == Some("00000000-0000-4000-8000-000000000008") =>
            {
                Some((*id, z.clone()))
            }
            _ => None,
        })
        .expect("the zone stays, on F.Cu alone");
    assert_eq!(
        zone.1.layer_set(),
        lf_board::LayerSet::from_layers(&[lf_board::PcbLayerId::F_CU])
    );
    assert!(
        !zone.1.is_filled,
        "a zone whose layers change loses its fill"
    );
    assert!(doc.stale_zones.contains(&zone.0), "{:?}", doc.stale_zones);
    // The footprint keeps its line on In1.Cu, as KiCad leaves a footprint's items alone.
    assert!(
        ids_on_board(&ws).contains(&"00000000-0000-4000-8000-000000000115".to_string()),
        "J1's line on In1.Cu stays"
    );
    // The stackup follows the layers, as the Physical Stackup page shows the new count and
    // stores it at OK.
    assert_eq!(
        stackup(&ws)
            .iter()
            .map(|(n, _)| n.as_str())
            .collect::<Vec<_>>(),
        [
            "F.SilkS",
            "F.Paste",
            "F.Mask",
            "F.Cu",
            "dielectric 1",
            "B.Cu",
            "B.Mask"
        ]
    );
    // Net A's vias were joined on In1.Cu alone.
    assert!(misses(&mut ws, "A", VIA_1, VIA_2));
    let set = set.expect("a change set");
    let setup = set.setup.expect("the setup goes with it");
    assert!(!setup.board.unwrap().contains("In1.Cu"));
    assert!(set.items.iter().filter(|i| i.deleted).count() >= 4);

    let (_, undone) = execute(&mut ws, json!({"command": "undo"})).unwrap();
    assert!(undone.unwrap().setup.is_some());
    let page = layers_page(&mut ws);
    assert_eq!(page["copper_layers"], 4);
    assert_eq!(row(&page, "In1.Cu")["name"], "GND");
    let mut after_undo = ids_on_board(&ws);
    after_undo.sort();
    let mut expected = before_ids.clone();
    expected.sort();
    assert_eq!(after_undo, expected);
    assert_eq!(stackup(&ws), before_stackup);
    assert!(
        !misses(&mut ws, "A", VIA_1, VIA_2),
        "the undo joins net A again"
    );

    execute(&mut ws, json!({"command": "redo"})).unwrap();
    assert_eq!(ws.documents()[0].board.layers.copper_layer_count(), 2);
    assert!(misses(&mut ws, "A", VIA_1, VIA_2));
}

/// Raising the count adds In1.Cu and In2.Cu with their standard names, and their stackup
/// layers, as the Physical Stackup page shows the new count and stores it at OK: the page
/// spreads the board's thickness over the dielectric layers again. A board without a stackup
/// gets the one the page stores.
#[test]
fn raising_the_copper_count_adds_the_inner_layers_and_their_stackup_layers() {
    let mut ws = inner("layers_raise");
    set_layers(&mut ws, json!({"copper_layers": 2})).unwrap();
    set_layers(&mut ws, json!({"copper_layers": 4})).unwrap();
    let page = layers_page(&mut ws);
    assert_eq!(
        row(&page, "In1.Cu"),
        json!({"layer": "In1.Cu", "name": "In1.Cu", "type": "signal", "enabled": true})
    );
    // The stackup page spreads the board's thickness, its stackup's 1.56 mm, over the
    // dielectric layers: on two layers one core, on four a core between two 0.1 mm prepregs.
    let names = |kinds: &[(&str, f64)]| -> Vec<(String, f64)> {
        kinds.iter().map(|(n, t)| (n.to_string(), *t)).collect()
    };
    assert_eq!(
        stackup(&ws),
        names(&[
            ("F.SilkS", 0.0),
            ("F.Paste", 0.0),
            ("F.Mask", 0.01),
            ("F.Cu", 0.035),
            ("dielectric 1", 0.1),
            ("In1.Cu", 0.035),
            ("dielectric 2", 1.2),
            ("In2.Cu", 0.035),
            ("dielectric 3", 0.1),
            ("B.Cu", 0.035),
            ("B.Mask", 0.01),
        ])
    );
    let bds = &ws.documents()[0].board.design_settings;
    assert_eq!(bds.board_thickness, 1_560_000);
    let types: Vec<&str> = bds
        .stackup
        .items
        .iter()
        .filter(|i| i.layer_id == lf_board::PcbLayerId::UNDEFINED)
        .map(|i| i.type_name.as_str())
        .collect();
    assert_eq!(types, ["prepreg", "core", "prepreg"]);

    // A board with no stackup gets one, as the stackup page stores one: 1.6 mm over six layers.
    let (mut ws, _) = opened("empty", "layers_raise_no_stackup");
    set_layers(&mut ws, json!({"copper_layers": 6})).unwrap();
    let board = &ws.documents()[0].board;
    assert_eq!(board.layers.copper_layer_count(), 6);
    assert!(board.design_settings.has_stackup);
    assert_eq!(board.design_settings.board_thickness, 1_600_000);
    let dielectrics: Vec<f64> = stackup(&ws)
        .into_iter()
        .filter(|(n, _)| n.starts_with("dielectric"))
        .map(|(_, t)| t)
        .collect();
    assert_eq!(dielectrics, [0.1, 0.535, 0.1, 0.535, 0.1]);
}

/// The board as KiCad saved it in the reference edit `pair`.
fn kicad_board(pair: &str, file: &str) -> lf_board::Board {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../corpus/edits")
        .join(pair)
        .join(file);
    lf_pcb_io::read_board(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Two copper layers to four and back on a board with a stackup give the stackups and board
/// thicknesses KiCad's Physical Stackup page gives (the `setup-layers-stackup-*` pairs), and the
/// board's thickness is kept: the way back gives the stackup it started from.
#[test]
fn two_layers_to_four_and_back_keep_the_board_thickness_and_give_kicad_s_stackups() {
    let (mut ws, _) = opened("stackup-2", "layers_stackup_round_trip");
    let start = ws.documents()[0].board.design_settings.clone();
    assert!(start.has_stackup);
    assert_eq!(start.board_thickness, 1_560_000);

    set_layers(&mut ws, json!({"copper_layers": 4})).unwrap();
    let four = kicad_board("setup-layers-stackup-4", "after.kicad_pcb");
    let bds = &ws.documents()[0].board.design_settings;
    assert_eq!(bds.stackup, four.design_settings.stackup);
    assert_eq!(bds.board_thickness, four.design_settings.board_thickness);
    assert_eq!(bds.board_thickness, 1_560_000);

    set_layers(&mut ws, json!({"copper_layers": 2})).unwrap();
    let bds = &ws.documents()[0].board.design_settings;
    assert_eq!(bds.stackup, start.stackup);
    assert_eq!(bds.board_thickness, start.board_thickness);

    // And four to two, from KiCad's four-layer board.
    let (mut ws, _) = opened("stackup-4", "layers_stackup_drop");
    set_layers(&mut ws, json!({"copper_layers": 2})).unwrap();
    let two = kicad_board("setup-layers-stackup-2", "after.kicad_pcb");
    let bds = &ws.documents()[0].board.design_settings;
    assert_eq!(bds.stackup, two.design_settings.stackup);
    assert_eq!(bds.board_thickness, two.design_settings.board_thickness);
}

#[test]
fn layers_are_renamed_retyped_and_enabled_through_the_grid() {
    let mut ws = inner("layers_edit");
    set_layers(
        &mut ws,
        json!({"layers": [
            {"layer": "In2.Cu", "name": "PWR", "type": "mixed"},
            {"layer": "B.Paste", "enabled": true},
            {"layer": "User.2", "enabled": true, "type": "Off-board, back", "name": "Notes"},
            {"layer": "F.SilkS", "name": "Top silk"},
        ]}),
    )
    .unwrap();
    let page = layers_page(&mut ws);
    assert_eq!(
        row(&page, "In2.Cu"),
        json!({"layer": "In2.Cu", "name": "PWR", "type": "mixed", "enabled": true})
    );
    assert_eq!(row(&page, "B.Paste")["enabled"], true);
    assert_eq!(
        row(&page, "User.2"),
        json!({"layer": "User.2", "name": "Notes", "type": "Off-board, back", "enabled": true})
    );
    assert_eq!(row(&page, "F.SilkS")["name"], "Top silk");
    assert_eq!(page["user_defined_layers"], 2);
    let layers = &ws.documents()[0].board.layers;
    assert_eq!(
        layers.layer_type(lf_board::PcbLayerId::IN1_CU),
        lf_board::LayerType::Power,
        "a row left out keeps its values"
    );

    // The same values again change nothing.
    let r = set_layers(
        &mut ws,
        json!({"layers": [{"layer": "In2.Cu", "name": "PWR"}]}),
    )
    .unwrap();
    assert_eq!(r["revision"], 1);

    // Turning a user layer off drops its row, and the count follows.
    set_layers(
        &mut ws,
        json!({"layers": [{"layer": "User.2", "enabled": false}]}),
    )
    .unwrap();
    let page = layers_page(&mut ws);
    assert_eq!(row(&page, "User.2"), Value::Null);
    assert_eq!(page["user_defined_layers"], 1);

    // `user_defined_layers` enables the first user layers, as `SetUserDefinedLayerCount` does.
    set_layers(&mut ws, json!({"user_defined_layers": 3})).unwrap();
    let page = layers_page(&mut ws);
    assert_eq!(row(&page, "User.3")["enabled"], true);
    assert_eq!(page["user_defined_layers"], 3);

    execute(&mut ws, json!({"command": "undo"})).unwrap();
    execute(&mut ws, json!({"command": "undo"})).unwrap();
    execute(&mut ws, json!({"command": "undo"})).unwrap();
    let page = layers_page(&mut ws);
    assert_eq!(row(&page, "In2.Cu")["name"], "In2.Cu");
    assert_eq!(row(&page, "User.2"), Value::Null);
}

/// User layers can leave gaps, and the page reads only how many there are: given back, that
/// number changes nothing, so the page read is given back as it is and the layers stay.
#[test]
fn a_user_layer_count_read_with_gaps_changes_nothing_given_back() {
    let mut ws = inner("layers_user_gaps");
    set_layers(
        &mut ws,
        json!({"layers": [
            {"layer": "User.1", "enabled": false},
            {"layer": "User.3", "enabled": true},
            {"layer": "User.5", "enabled": true}
        ]}),
    )
    .unwrap();
    let line = ok(
        &mut ws,
        json!({"command": "add_items", "items": [{"kind": "shape", "properties": {
            "Layer": "User.5", "Start X": 100, "Start Y": 80, "End X": 110, "End Y": 80}}]}),
    );
    let line = line["added"][0].as_str().unwrap().to_string();
    let page = layers_page(&mut ws);
    assert_eq!(page["user_defined_layers"], 2);
    let revision = ws.documents()[0].revision();

    let r = set_layers(&mut ws, page.clone()).unwrap();
    assert_eq!(r["revision"], revision, "the page read, given back");
    let r = set_layers(&mut ws, json!({"user_defined_layers": 2})).unwrap();
    assert_eq!(r["revision"], revision, "the count read, given back");
    assert_eq!(layers_page(&mut ws), page);
    assert!(
        ids_on_board(&ws).contains(&line),
        "the line on User.5 stays"
    );

    // Another count gives the board User.1 to that number.
    set_layers(&mut ws, json!({"user_defined_layers": 1})).unwrap();
    let after = layers_page(&mut ws);
    assert_eq!(row(&after, "User.1")["enabled"], true);
    assert_eq!(row(&after, "User.3"), Value::Null);
    assert_eq!(row(&after, "User.5"), Value::Null);
    assert!(!ids_on_board(&ws).contains(&line));
    execute(&mut ws, json!({"command": "undo"})).unwrap();
    assert_eq!(layers_page(&mut ws), page);
    assert!(ids_on_board(&ws).contains(&line));
}

#[test]
fn the_layers_panel_s_checks_give_kicads_messages() {
    let mut ws = inner("layers_checks");
    let refused = |ws: &mut Workspace, fields: Value| -> String {
        let e = set_layers(ws, fields).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
        e.message
    };
    let rename = |layer: &str, name: &str| json!({"layers": [{"layer": layer, "name": name}]});
    assert_eq!(
        refused(&mut ws, rename("In2.Cu", "")),
        "board_editor_layers: In2.Cu: Layer names cannot be blank."
    );
    assert_eq!(
        refused(&mut ws, rename("In2.Cu", "a/b")),
        "board_editor_layers: In2.Cu: 'a/b' contains '/'. Forbidden characters are: \
         *?\\/:\"<>|%"
    );
    assert_eq!(
        refused(&mut ws, rename("In2.Cu", "signal")),
        "board_editor_layers: In2.Cu: Layer name 'signal' is reserved."
    );
    assert_eq!(
        refused(&mut ws, rename("In2.Cu", "GND")),
        "board_editor_layers: In2.Cu: Layer name 'GND' already in use."
    );
    assert_eq!(
        refused(
            &mut ws,
            json!({"layers": [{"layer": "F.CrtYd", "enabled": false}]})
        ),
        "board_editor_layers: F.CrtYd: This layer is required and cannot be disabled"
    );
    for count in [3, 0, 34, -2] {
        let m = refused(&mut ws, json!({"copper_layers": count}));
        assert!(m.contains("copper_layers"), "{m}");
    }
    for fields in [
        json!({"layers": [{"layer": "In3.Cu", "name": "X"}]}),
        json!({"layers": [{"layer": "In1.Cu", "enabled": false}]}),
        json!({"layers": [{"layer": "F.SilkS", "type": "signal"}]}),
        json!({"layers": [{"layer": "In1.Cu", "type": "Auxiliary"}]}),
        json!({"layers": [{"layer": "User.1", "type": "signal"}]}),
        json!({"layers": [{"layer": "Nope", "name": "X"}]}),
        json!({"layers": [{"layer": "Rescue", "enabled": true}]}),
        json!({"layers": [{"layer": "F.Fab"}, {"layer": "F.Fab"}]}),
        json!({"layers": [{"layer": "F.Fab", "colour": "red"}]}),
        json!({"user_defined_layers": 46}),
        json!({"stackup": true}),
    ] {
        refused(&mut ws, fields);
    }
    assert_eq!(ws.documents()[0].revision(), 0, "a refusal changes nothing");
}

/// A footprint whose items sit on a removed layer keeps them, as KiCad does
/// (`RemoveAllItemsOnLayer` skips a footprint's items); a board item there goes.
#[test]
fn footprints_keep_their_items_on_a_removed_layer() {
    let mut ws = inner("layers_footprints");
    let r = set_layers(
        &mut ws,
        json!({"layers": [{"layer": "F.Adhes", "enabled": false}]}),
    )
    .unwrap();
    assert_eq!(r["removed"], json!([]));
    assert_eq!(r["revision"], 1);
    assert!(ids_on_board(&ws).contains(&"00000000-0000-4000-8000-000000000125".to_string()));
    assert!(
        !ws.documents()[0]
            .board
            .layers
            .is_enabled(lf_board::PcbLayerId::F_ADHES)
    );
}

/// Taking F.Mask off closes the mask openings of the track, arc and shape on F.Cu that had
/// one: `PCB_TRACK::SetLayerSet` and `PCB_SHAPE::SetLayerSet` clear the flag unless a mask
/// layer is left.
#[test]
fn removing_a_mask_layer_closes_copper_openings() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-board-setup/mask_openings");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad/qa/data/pcbnew/api_kitchen_sink.kicad_pcb"),
        dir.join("board.kicad_pcb"),
    )
    .unwrap();
    let mut ws = Workspace::new(&dir);
    ok(
        &mut ws,
        json!({"command": "open_board", "path": "board.kicad_pcb"}),
    );
    let exposed = [
        "f0d13343-ad3f-4a47-aba7-e70711c71e3f",
        "a5054360-9a44-42b3-8994-84b572b6d18c",
        "0c07eb2c-c5db-4f8e-8275-48f152e9e126",
    ];
    let layers = |ws: &Workspace, uuid: &str| {
        let board = &ws.documents()[0].board;
        let (_, item) = board
            .items()
            .find(|(_, item)| item.file_uuid().is_some_and(|u| u.to_string() == uuid))
            .unwrap();
        board.layer_set_of(item)
    };
    let (f_cu, f_mask) = (lf_board::PcbLayerId::F_CU, lf_board::PcbLayerId::F_MASK);
    for uuid in exposed {
        assert_eq!(
            layers(&ws, uuid),
            lf_board::LayerSet::from_layers(&[f_cu, f_mask])
        );
    }
    set_layers(
        &mut ws,
        json!({"layers": [{"layer": "F.Mask", "enabled": false}]}),
    )
    .unwrap();
    for uuid in exposed {
        assert_eq!(
            layers(&ws, uuid),
            lf_board::LayerSet::from_layers(&[f_cu]),
            "{uuid}"
        );
    }
}

/// The page's refusal message for `fields`.
fn refused(ws: &mut Workspace, page: &str, fields: Value) -> String {
    let e = set_page(ws, page, fields.clone()).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{fields}");
    e.message
}

/// The revision a set leaves.
fn revision(ws: &mut Workspace) -> u64 {
    ws.documents()[0].revision()
}

#[test]
fn the_physical_stackup_page_lists_the_panel_s_rows() {
    let (mut ws, _) = opened("stackup-4", "stackup_rows");
    let fields = page(&mut ws, "physical_stackup");
    assert_eq!(fields["impedance_controlled"], false);
    assert_eq!(fields["board_thickness"], 1.56);
    let rows = fields["layers"].as_array().unwrap();
    let names: Vec<&str> = rows.iter().map(|r| r["layer"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "F.SilkS",
            "F.Paste",
            "F.Mask",
            "F.Cu",
            "Dielectric 1",
            "In1.Cu",
            "Dielectric 2",
            "In2.Cu",
            "Dielectric 3",
            "B.Cu",
            "B.Mask"
        ]
    );
    assert_eq!(
        row(&fields, "F.SilkS"),
        json!({"layer": "F.SilkS", "type": "Top Silk Screen", "material": "Not specified",
               "color": "Not specified"})
    );
    assert_eq!(
        row(&fields, "F.Paste"),
        json!({"layer": "F.Paste", "type": "Top Solder Paste"})
    );
    assert_eq!(
        row(&fields, "F.Mask"),
        json!({"layer": "F.Mask", "type": "Top Solder Mask", "material": "Not specified",
               "thickness": 0.01, "color": "Not specified", "epsilon_r": 3.3, "loss_tan": 0.0})
    );
    assert_eq!(
        row(&fields, "F.Cu"),
        json!({"layer": "F.Cu", "type": "Copper", "thickness": 0.035})
    );
    assert_eq!(
        row(&fields, "Dielectric 2"),
        json!({"layer": "Dielectric 2", "type": "Core", "material": "FR4", "thickness": 1.0,
               "locked": false, "color": "Not specified", "epsilon_r": 4.5, "loss_tan": 0.02,
               "spec_freq": 1e9, "dielectric_model": "Constant", "sublayers": []})
    );
    assert_eq!(row(&fields, "Dielectric 1")["type"], "PrePreg");
}

#[test]
fn a_board_without_a_stackup_gets_kicad_s_default_when_the_page_is_first_set() {
    let (mut ws, _) = opened("layers-2", "stackup_first_set");
    let board = &ws.documents()[0].board;
    assert!(!board.design_settings.has_stackup);
    let default = board.stackup_or_default();
    let shown = page(&mut ws, "physical_stackup");
    assert_eq!(shown["board_thickness"], 1.6);

    set_page(
        &mut ws,
        "physical_stackup",
        json!({"impedance_controlled": true}),
    )
    .unwrap();
    let bds = ws.documents()[0].board.design_settings.clone();
    assert!(bds.has_stackup);
    assert_eq!(bds.stackup.items, default.items);
    assert!(bds.stackup.has_dielectric_constraints);
    assert_eq!(bds.board_thickness, 1_600_000);
    assert_eq!(
        page(&mut ws, "physical_stackup")["impedance_controlled"],
        true
    );

    ok(&mut ws, json!({"command": "undo"}));
    assert!(!ws.documents()[0].board.design_settings.has_stackup);
    assert_eq!(page(&mut ws, "physical_stackup"), shown);
}

#[test]
fn the_board_thickness_follows_the_stackup_s_layers() {
    let (mut ws, _) = opened("stackup-4", "stackup_thickness");
    set_page(
        &mut ws,
        "physical_stackup",
        json!({"layers": [
            {"layer": "Dielectric 2", "thickness": 1.2, "material": "FR408HR",
             "color": "FR4 natural", "epsilon_r": 3.66, "loss_tan": 0.0091, "locked": true},
            {"layer": "F.Mask", "color": "Black", "material": "LPI"},
            {"layer": "F.SilkS", "color": "#ff0000"},
            {"layer": "In1.Cu", "thickness": 0.018}
        ]}),
    )
    .unwrap();
    let fields = page(&mut ws, "physical_stackup");
    assert_eq!(fields["board_thickness"], 1.743);
    assert_eq!(
        ws.documents()[0].board.design_settings.board_thickness,
        1_743_000
    );
    let d2 = row(&fields, "Dielectric 2");
    assert_eq!(d2["material"], "FR408HR");
    assert_eq!(d2["thickness"], 1.2);
    assert_eq!(d2["locked"], true);
    assert_eq!(d2["color"], "FR4 natural");
    assert_eq!(d2["epsilon_r"], 3.66);
    assert_eq!(d2["loss_tan"], 0.0091);
    assert_eq!(row(&fields, "F.Mask")["color"], "Black");
    assert_eq!(row(&fields, "F.Mask")["material"], "LPI");
    // A colour of one's own is kept as KiCad's colour picker gives it.
    assert_eq!(row(&fields, "F.SilkS")["color"], "#FF0000FF");

    // A second sub-layer adds its thickness; the board's thickness is read-only.
    set_page(
        &mut ws,
        "physical_stackup",
        json!({"layers": [{"layer": "Dielectric 2",
                           "sublayers": [{"thickness": 0.1, "material": "FR4"}]}]}),
    )
    .unwrap();
    let fields = page(&mut ws, "physical_stackup");
    assert_eq!(fields["board_thickness"], 1.843);
    let sub = &row(&fields, "Dielectric 2")["sublayers"][0];
    assert_eq!(sub["thickness"], 0.1);
    assert_eq!(sub["material"], "FR4");
    assert_eq!(sub["epsilon_r"], 1.0);
    assert!(
        refused(&mut ws, "physical_stackup", json!({"board_thickness": 2.0}))
            .contains("board_thickness")
    );
    // The thickness given with a change may be the sum before it, as the page read it, or the
    // sum after it.
    for (sum, thickness) in [(1.843, 0.019), (1.845, 0.02)] {
        set_page(
            &mut ws,
            "physical_stackup",
            json!({"board_thickness": sum,
                   "layers": [{"layer": "In1.Cu", "thickness": thickness}]}),
        )
        .unwrap();
    }
    assert_eq!(page(&mut ws, "physical_stackup")["board_thickness"], 1.845);
    ok(&mut ws, json!({"command": "undo"}));
    ok(&mut ws, json!({"command": "undo"}));

    // The same values again change nothing.
    let at = revision(&mut ws);
    set_page(
        &mut ws,
        "physical_stackup",
        json!({"layers": [{"layer": "In1.Cu", "thickness": 0.018}]}),
    )
    .unwrap();
    assert_eq!(revision(&mut ws), at);
}

#[test]
fn the_physical_stackup_panel_s_checks_give_kicad_s_messages() {
    let (mut ws, _) = opened("stackup-4", "stackup_checks");
    assert_eq!(
        refused(
            &mut ws,
            "physical_stackup",
            json!({"layers": [{"layer": "Dielectric 1", "thickness": -0.1}]})
        ),
        "physical_stackup: A layer thickness is < 0. Fix it"
    );
    assert_eq!(
        refused(
            &mut ws,
            "physical_stackup",
            json!({"layers": [{"layer": "Dielectric 1", "epsilon_r": -1.0, "loss_tan": -0.1}]})
        ),
        "physical_stackup: Incorrect value for Epsilon R (Epsilon R must be positive or null if \
         not used)\nIncorrect value for Loss tg (Loss tg must be positive or null if not used)"
    );
    assert_eq!(
        refused(
            &mut ws,
            "physical_stackup",
            json!({"layers": [{"layer": "Dielectric 1", "spec_freq": -1.0}]})
        ),
        "physical_stackup: Incorrect value for specified frequency (must be positive or null if \
         not used)"
    );
    // KiCad joins the messages of every row, Epsilon R's without a line break.
    assert_eq!(
        refused(
            &mut ws,
            "physical_stackup",
            json!({"layers": [{"layer": "F.Mask", "thickness": -0.01},
                              {"layer": "Dielectric 1", "epsilon_r": -1.0}]})
        ),
        "physical_stackup: A layer thickness is < 0. Fix itIncorrect value for Epsilon R \
         (Epsilon R must be positive or null if not used)"
    );
    assert!(
        refused(
            &mut ws,
            "physical_stackup",
            json!({"layers": [{"layer": "F.Mask", "color": "Orange"}]})
        )
        .starts_with("physical_stackup: F.Mask: color must be one of Not specified, Green, Red,")
    );
    assert!(
        refused(
            &mut ws,
            "physical_stackup",
            json!({"layers": [{"layer": "Dielectric 1", "type": "Laminate"}]})
        )
        .contains("Core, PrePreg")
    );
    assert!(
        refused(
            &mut ws,
            "physical_stackup",
            json!({"layers": [{"layer": "F.Cu", "epsilon_r": 4.0}]})
        )
        .contains("F.Cu has no epsilon_r")
    );
    assert!(
        refused(
            &mut ws,
            "physical_stackup",
            json!({"layers": [{"layer": "In3.Cu", "thickness": 0.035}]})
        )
        .contains("In3.Cu")
    );
    // A material is free text, as the panel's text box takes it; an empty one isn't specified.
    set_page(
        &mut ws,
        "physical_stackup",
        json!({"layers": [{"layer": "Dielectric 1", "material": ""}]}),
    )
    .unwrap();
    assert_eq!(
        row(&page(&mut ws, "physical_stackup"), "Dielectric 1")["material"],
        "Not specified"
    );
}

#[test]
fn the_board_finish_page_round_trips() {
    let (mut ws, _) = opened("stackup-4", "finish_round_trip");
    let before = page(&mut ws, "board_finish");
    assert_eq!(
        before,
        json!({"plated_board_edge": false, "copper_finish": "None",
               "edge_card_connectors": "None", "fill_vias": false, "cap_vias": false,
               "plug_vias_front": false, "plug_vias_back": false, "tent_vias_front": true,
               "tent_vias_back": true, "cover_vias_front": false, "cover_vias_back": false})
    );
    set_page(
        &mut ws,
        "board_finish",
        json!({"copper_finish": "ENIG", "plated_board_edge": true,
               "edge_card_connectors": "Yes, bevelled", "fill_vias": true, "cap_vias": true}),
    )
    .unwrap();
    let after = page(&mut ws, "board_finish");
    assert_eq!(after["copper_finish"], "ENIG");
    assert_eq!(after["plated_board_edge"], true);
    assert_eq!(after["edge_card_connectors"], "Yes, bevelled");
    assert_eq!(after["cap_vias"], true);
    let bds = &ws.documents()[0].board.design_settings;
    assert_eq!(bds.stackup.finish_type, "ENIG");
    assert!(bds.stackup.edge_plating && bds.fill_vias && bds.cap_vias);

    // Unfilling the vias rules out the cap, which the panel clears.
    set_page(&mut ws, "board_finish", json!({"fill_vias": false})).unwrap();
    assert_eq!(page(&mut ws, "board_finish")["cap_vias"], false);
    // A choice the others rule out can't be made: the panel greys it.
    assert!(refused(&mut ws, "board_finish", json!({"cap_vias": true})).contains("cap_vias"));
    assert!(
        refused(&mut ws, "board_finish", json!({"copper_finish": "Gold"})).contains("ENIG, ENEPIG")
    );

    let at = revision(&mut ws);
    set_page(&mut ws, "board_finish", json!({"copper_finish": "ENIG"})).unwrap();
    assert_eq!(revision(&mut ws), at);

    ok(&mut ws, json!({"command": "undo"}));
    ok(&mut ws, json!({"command": "undo"}));
    assert_eq!(page(&mut ws, "board_finish"), before);
}

/// A box the others rule out that the board holds anyway (a cap with no fill, from a file) can
/// be given back as the page read it alongside a change. A change to another box clears it,
/// as clicking a box makes the panel clear what it greys.
#[test]
fn a_stored_greyed_finish_box_given_back_with_a_change_is_cleared() {
    let (_, dir) = opened("stackup-4", "finish_greyed_echo");
    let path = dir.join("stackup-4.kicad_pcb");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, text.replace("(capping no)", "(capping yes)")).unwrap();
    let mut ws = Workspace::new(&dir);
    ok(
        &mut ws,
        json!({"command": "open_board", "path": "stackup-4.kicad_pcb"}),
    );
    let mut fields = page(&mut ws, "board_finish");
    assert_eq!(fields["cap_vias"], true);
    assert_eq!(fields["fill_vias"], false);
    let r = set_page(&mut ws, "board_finish", fields.clone()).unwrap();
    assert_eq!(r["revision"], 0, "the page given back changes nothing");
    // A change to another box: the panel clears the greyed cap.
    fields["tent_vias_front"] = json!(false);
    set_page(&mut ws, "board_finish", fields.clone()).unwrap();
    let after = page(&mut ws, "board_finish");
    assert_eq!(after["tent_vias_front"], false);
    assert_eq!(after["cap_vias"], false);
    // Once cleared, a cap the call asks for over no fill is refused.
    assert!(refused(&mut ws, "board_finish", json!({"cap_vias": true})).contains("cap_vias"));
    // A change elsewhere on the page leaves a greyed box as it is, as the panel only greys it.
    ok(&mut ws, json!({"command": "undo"}));
    fields["tent_vias_front"] = json!(true);
    fields["copper_finish"] = json!("ENIG");
    set_page(&mut ws, "board_finish", fields).unwrap();
    assert_eq!(page(&mut ws, "board_finish")["cap_vias"], true);
}

/// Board Finish builds Physical Stackup with it, which stores its stackup at OK: a board with
/// no stackup gets one when its finish changes.
#[test]
fn a_finish_on_a_board_without_a_stackup_gives_it_one() {
    let (mut ws, _) = opened("layers-2", "finish_first_set");
    let default = ws.documents()[0].board.stackup_or_default();
    set_page(&mut ws, "board_finish", json!({"copper_finish": "ENIG"})).unwrap();
    let bds = &ws.documents()[0].board.design_settings;
    assert!(bds.has_stackup);
    assert_eq!(bds.stackup.items, default.items);
    assert_eq!(bds.stackup.finish_type, "ENIG");
}

#[test]
fn the_solder_mask_paste_page_round_trips_through_the_board_and_the_project() {
    let (mut ws, dir) = opened("empty-styled", "mask_paste_round_trip");
    let before = page(&mut ws, "solder_mask_paste");
    assert_eq!(
        before,
        json!({"solder_mask_expansion": 0.0, "solder_mask_minimum_web_width": 0.0,
               "solder_mask_to_copper_clearance": 0.0,
               "allow_bridged_solder_mask_apertures_between_pads_within_footprints": false,
               "solder_paste_clearance": 0.0, "solder_paste_relative_clearance": 0.0})
    );
    set_page(
        &mut ws,
        "solder_mask_paste",
        json!({"solder_mask_expansion": 0.05, "solder_mask_minimum_web_width": 0.1,
               "solder_mask_to_copper_clearance": 0.02,
               "allow_bridged_solder_mask_apertures_between_pads_within_footprints": true,
               "solder_paste_clearance": -0.03, "solder_paste_relative_clearance": -5.0}),
    )
    .unwrap();
    let after = page(&mut ws, "solder_mask_paste");
    assert_eq!(after["solder_mask_expansion"], 0.05);
    assert_eq!(after["solder_paste_relative_clearance"], -5.0);
    let bds = &ws.documents()[0].board.design_settings;
    assert_eq!(bds.solder_mask_expansion, 50_000);
    assert_eq!(bds.solder_mask_min_width, 100_000);
    assert_eq!(bds.solder_paste_margin, -30_000);
    assert_eq!(bds.solder_paste_margin_ratio, -0.05);
    assert!(bds.allow_soldermask_bridges_in_fps);
    let tree = saved_project(&mut ws, &dir.join("empty-styled.kicad_pro"));
    assert_eq!(
        tree["board"]["design_settings"]["rules"]["solder_mask_to_copper_clearance"],
        0.02
    );

    let at = revision(&mut ws);
    set_page(
        &mut ws,
        "solder_mask_paste",
        json!({"solder_mask_expansion": 0.05}),
    )
    .unwrap();
    assert_eq!(revision(&mut ws), at);
    ok(&mut ws, json!({"command": "undo"}));
    assert_eq!(page(&mut ws, "solder_mask_paste"), before);
}

/// A paste ratio the page reads with float noise (the file's -0.49999 reads -49.999 percent,
/// which over 100 is not quite -0.49999) given back makes no revision.
#[test]
fn a_paste_ratio_given_back_as_read_makes_no_revision() {
    let (_, dir) = opened("empty-styled", "mask_paste_ratio_echo");
    let path = dir.join("empty-styled.kicad_pcb");
    let text = std::fs::read_to_string(&path).unwrap();
    let text = text.replacen(
        "\n)",
        "\n\t(setup\n\t\t(pad_to_mask_clearance 0)\n\t\t(pad_to_paste_clearance_ratio -0.49999)\n\t)\n)",
        1,
    );
    std::fs::write(&path, text).unwrap();
    let mut ws = Workspace::new(&dir);
    ok(
        &mut ws,
        json!({"command": "open_board", "path": "empty-styled.kicad_pcb"}),
    );
    assert_eq!(
        ws.documents()[0]
            .board
            .design_settings
            .solder_paste_margin_ratio,
        -0.49999
    );
    let fields = page(&mut ws, "solder_mask_paste");
    let r = set_page(&mut ws, "solder_mask_paste", fields).unwrap();
    assert_eq!(r["revision"], 0);
    assert_eq!(
        ws.documents()[0]
            .board
            .design_settings
            .solder_paste_margin_ratio,
        -0.49999
    );
    // A real change still takes.
    set_page(
        &mut ws,
        "solder_mask_paste",
        json!({"solder_paste_relative_clearance": -49.99}),
    )
    .unwrap();
    assert_eq!(
        ws.documents()[0]
            .board
            .design_settings
            .solder_paste_margin_ratio,
        -0.4999
    );
}

#[test]
fn the_solder_mask_paste_checks_give_kicad_s_messages() {
    let (mut ws, _) = opened("empty-styled", "mask_paste_checks");
    assert_eq!(
        refused(
            &mut ws,
            "solder_mask_paste",
            json!({"solder_mask_expansion": -25.1})
        ),
        "solder_mask_paste: solder_mask_expansion: Value must be between -25 mm and 25 mm."
    );
    assert_eq!(
        refused(
            &mut ws,
            "solder_mask_paste",
            json!({"solder_mask_minimum_web_width": -0.1})
        ),
        "solder_mask_paste: solder_mask_minimum_web_width: Value must be between 0 mm and 25 mm."
    );
    assert_eq!(
        refused(
            &mut ws,
            "solder_mask_paste",
            json!({"solder_paste_clearance": 26.0})
        ),
        "solder_mask_paste: solder_paste_clearance: Value must be between -25 mm and 25 mm."
    );
    // The panel shows the first field it refuses.
    assert_eq!(
        refused(
            &mut ws,
            "solder_mask_paste",
            json!({"solder_paste_clearance": 26.0, "solder_mask_minimum_web_width": -0.1})
        ),
        "solder_mask_paste: solder_mask_minimum_web_width: Value must be between 0 mm and 25 mm."
    );
    // A negative expansion within the range is KiCad's to take.
    set_page(
        &mut ws,
        "solder_mask_paste",
        json!({"solder_mask_expansion": -0.05}),
    )
    .unwrap();
}

#[test]
fn the_drill_chart_page_round_trips() {
    let (mut ws, _) = opened("empty-styled", "drill_chart_round_trip");
    let before = page(&mut ws, "drill_chart");
    assert_eq!(
        before,
        json!({"group_holes_by": {"hole_size": true, "slot_shape": true, "plating": true,
                                  "layer_span": true, "drill_operation": true,
                                  "hole_function": false, "ipc_4761_protection": false,
                                  "post_machining": true},
               "default_marks": "Curated shapes, then letters", "symbol_size": 1.5,
               "symbol_line_width": 0.15,
               "keep_existing_symbol_assignments_when_holes_change": true,
               "plated_holes": null, "non_plated_holes": null})
    );
    set_page(
        &mut ws,
        "drill_chart",
        json!({"group_holes_by": {"layer_span": false, "hole_function": true},
               "default_marks": "Letters", "symbol_size": 2.0, "symbol_line_width": 0.2,
               "keep_existing_symbol_assignments_when_holes_change": false,
               "plated_holes": {"plus": 0.076, "minus": -0.05},
               "non_plated_holes": {"plus": 0.0, "minus": 0.0}}),
    )
    .unwrap();
    let after = page(&mut ws, "drill_chart");
    assert_eq!(after["group_holes_by"]["layer_span"], false);
    assert_eq!(after["group_holes_by"]["hole_function"], true);
    assert_eq!(after["group_holes_by"]["plating"], true);
    assert_eq!(after["default_marks"], "Letters");
    assert_eq!(after["symbol_size"], 2.0);
    // A tolerance is kept as its size either way; a class with both zero is unspecified.
    assert_eq!(after["plated_holes"], json!({"plus": 0.076, "minus": 0.05}));
    assert_eq!(after["non_plated_holes"], Value::Null);
    assert!(
        refused(&mut ws, "drill_chart", json!({"default_marks": "Numbers"}))
            .contains("Curated shapes")
    );
    assert!(
        refused(
            &mut ws,
            "drill_chart",
            json!({"group_holes_by": {"colour": true}})
        )
        .contains("hole_size")
    );

    set_page(&mut ws, "drill_chart", json!({"plated_holes": null})).unwrap();
    assert_eq!(page(&mut ws, "drill_chart")["plated_holes"], Value::Null);
    ok(&mut ws, json!({"command": "undo"}));
    ok(&mut ws, json!({"command": "undo"}));
    assert_eq!(page(&mut ws, "drill_chart"), before);
}

#[test]
fn the_component_classes_page_round_trips_through_the_project() {
    let (mut ws, dir) = opened("empty-styled", "component_classes_round_trip");
    let before = page(&mut ws, "component_classes");
    assert_eq!(
        before,
        json!({"assign_component_class_per_sheet": false, "custom_assignments": []})
    );
    let (_, set) = execute(
        &mut ws,
        json!({"command": "set_board_setup", "page": "component_classes", "fields": {
            "assign_component_class_per_sheet": true,
            "custom_assignments": [
                {"component_class": "Passives", "conditions_operator": "ANY", "conditions": [
                    {"type": "REFERENCE", "primary": " R1, R2 "},
                    {"type": "FOOTPRINT_FIELD", "primary": "Value", "secondary": " 10k "},
                    {"type": "SIDE", "primary": "Front"},
                    {"type": "REFERENCE", "primary": "C'3\""},
                    {"type": "CUSTOM", "primary": " A.Type == 'Footprint' "}
                ]},
                {"component_class": "Everything"}
            ]
        }}),
    )
    .unwrap();
    let setup = set
        .unwrap()
        .setup
        .expect("the change set carries the setup");
    assert!(setup.board.is_none(), "a project-only page");

    // The panel trims each box and drops quotes from all but a custom expression. The project
    // keeps conditions by type, so they come back in its order, as KiCad reads them.
    let after = page(&mut ws, "component_classes");
    assert_eq!(
        after,
        json!({"assign_component_class_per_sheet": true, "custom_assignments": [
            {"component_class": "Passives", "conditions_operator": "ANY", "conditions": [
                {"type": "CUSTOM", "primary": "A.Type == 'Footprint'"},
                {"type": "FOOTPRINT_FIELD", "primary": "Value", "secondary": "10k"},
                {"type": "REFERENCE", "primary": "R1, R2"},
                {"type": "REFERENCE", "primary": "C3"},
                {"type": "SIDE", "primary": "Front"}
            ]},
            {"component_class": "Everything", "conditions_operator": "ALL", "conditions": []}
        ]})
    );

    let tree = saved_project(&mut ws, &dir.join("empty-styled.kicad_pro"));
    assert_eq!(
        tree["component_class_settings"],
        json!({
            "assignments": [
                {"component_class": "Passives", "conditions_operator": "ANY", "conditions": {
                    "CUSTOM": {"primary": "A.Type == 'Footprint'"},
                    "FOOTPRINT_FIELD": {"primary": "Value", "secondary": "10k"},
                    "REFERENCE": {"primary": "R1, R2"},
                    "REFERENCE-1": {"primary": "C3"},
                    "SIDE": {"primary": "Front"}
                }},
                {"component_class": "Everything", "conditions_operator": "ALL",
                 "conditions": null}
            ],
            "meta": {"version": 0},
            "sheet_component_classes": {"enabled": true}
        })
    );

    // The same values again change nothing.
    let at = revision(&mut ws);
    set_page(
        &mut ws,
        "component_classes",
        json!({"custom_assignments": after["custom_assignments"]}),
    )
    .unwrap();
    assert_eq!(revision(&mut ws), at);

    // A field left out keeps its value.
    set_page(
        &mut ws,
        "component_classes",
        json!({"assign_component_class_per_sheet": false}),
    )
    .unwrap();
    assert_eq!(
        page(&mut ws, "component_classes")["custom_assignments"],
        after["custom_assignments"]
    );
    ok(&mut ws, json!({"command": "undo"}));
    ok(&mut ws, json!({"command": "undo"}));
    assert_eq!(page(&mut ws, "component_classes"), before);
}

#[test]
fn the_component_classes_checks_give_kicad_s_messages() {
    let (mut ws, _) = opened("empty-styled", "component_classes_checks");
    let assign = |class: &str, conditions: Value| {
        json!({"custom_assignments": [
            {"component_class": "Fine", "conditions": [{"type": "REFERENCE", "primary": "R1"}]},
            {"component_class": class, "conditions": conditions}
        ]})
    };
    let message = "component_classes: custom_assignments[1]: Error with conditions for component \
                   class assignment";
    // No class name: KiCad's rule source is empty.
    assert_eq!(
        refused(&mut ws, "component_classes", assign("", json!([]))),
        format!("{message} ")
    );
    // A quote ends the class name's string in the rule KiCad compiles.
    assert_eq!(
        refused(&mut ws, "component_classes", assign("A\"B", json!([]))),
        format!("{message} A\"B")
    );
    // A custom expression keeps its quotes, and they break the rule the same way.
    assert_eq!(
        refused(
            &mut ws,
            "component_classes",
            assign(
                "C",
                json!([{"type": "CUSTOM", "primary": "A.Reference == \"R1\""}])
            )
        ),
        format!("{message} C")
    );
    // A text variable the rule can't resolve.
    assert_eq!(
        refused(
            &mut ws,
            "component_classes",
            assign(
                "C",
                json!([{"type": "FOOTPRINT", "primary": "${LIB}:R_0603"}])
            )
        ),
        format!("{message} C")
    );
    assert_eq!(
        refused(&mut ws, "component_classes", assign("${NAME}", json!([]))),
        format!("{message} ${{NAME}}")
    );
    // A component class selector is left for the rule, as KiCad leaves it.
    set_page(
        &mut ws,
        "component_classes",
        assign(
            "C",
            json!([{"type": "CUSTOM", "primary": "A.hasComponentClass('${CLASS:Power}')"}]),
        ),
    )
    .unwrap();
    // A condition whose boxes are all empty adds nothing to the rule, which then always applies.
    set_page(
        &mut ws,
        "component_classes",
        assign(
            "C",
            json!([{"type": "ROTATION", "primary": "Any"}, {"type": "SHEET_NAME"}]),
        ),
    )
    .unwrap();

    // What the panel's controls can't hold.
    assert!(
        refused(
            &mut ws,
            "component_classes",
            assign("C", json!([{"type": "SIDE", "primary": "Top"}]))
        )
        .contains("Any, Front or Back"),
    );
    assert!(
        refused(
            &mut ws,
            "component_classes",
            assign(
                "C",
                json!([{"type": "REFERENCE", "primary": "R1", "secondary": "R2"}])
            )
        )
        .contains("FOOTPRINT_FIELD"),
    );
    assert!(
        refused(
            &mut ws,
            "component_classes",
            assign("C", json!([{"type": "PAD"}]))
        )
        .contains("SHEET_NAME"),
    );
    assert!(
        refused(
            &mut ws,
            "component_classes",
            json!({"custom_assignments": [{"component_class": "C", "conditions_operator": "SOME"}]})
        )
        .contains("ALL or ANY"),
    );
    assert!(
        refused(
            &mut ws,
            "component_classes",
            json!({"custom_assignments": [{"conditions": []}]})
        )
        .contains("component_class"),
    );
}

#[test]
fn component_class_keys_leadframe_doesn_t_model_survive_a_change() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/edits");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-board-setup/component_classes_unknown_keys");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(
        src.join("empty-styled.kicad_pcb"),
        dir.join("empty-styled.kicad_pcb"),
    )
    .unwrap();
    let mut project: Value =
        serde_json::from_str(&std::fs::read_to_string(src.join("empty-styled.kicad_pro")).unwrap())
            .unwrap();
    project["component_class_settings"] = json!({
        "assignments": [],
        "generated_classes": {"prefix": "SHEET_"},
        "meta": {"version": 0},
        "sheet_component_classes": {"enabled": false, "hierarchical": true}
    });
    std::fs::write(
        dir.join("empty-styled.kicad_pro"),
        serde_json::to_string_pretty(&project).unwrap(),
    )
    .unwrap();
    let mut ws = Workspace::new(&dir);
    ok(
        &mut ws,
        json!({"command": "open_board", "path": "empty-styled.kicad_pcb"}),
    );
    set_page(
        &mut ws,
        "component_classes",
        json!({"assign_component_class_per_sheet": true,
               "custom_assignments": [{"component_class": "Power"}]}),
    )
    .unwrap();
    let tree = saved_project(&mut ws, &dir.join("empty-styled.kicad_pro"));
    let settings = &tree["component_class_settings"];
    assert_eq!(settings["generated_classes"], json!({"prefix": "SHEET_"}));
    assert_eq!(
        settings["sheet_component_classes"],
        json!({"enabled": true, "hierarchical": true})
    );
    assert_eq!(settings["assignments"][0]["component_class"], "Power");
}
