// Ported from KiCad: none (Leadframe's public command interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_api::{ApiError, Envelope, ErrorCode, Workspace};
use lf_commit::Origin;
use serde_json::{Value, json};

const U2: &str = "00000000-0000-0000-0000-00005a212ad4";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A workspace over a scratch copy of the KiCad pair's `before` board, with the demo's project.
fn opened(name: &str) -> (Workspace, PathBuf) {
    let dir = root().join("target/tmp/lf-api-fields").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(
        root().join("corpus/edits/add-field/before.kicad_pcb"),
        dir.join("b.kicad_pcb"),
    )
    .unwrap();
    std::fs::copy(
        root().join("vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pro"),
        dir.join("b.kicad_pro"),
    )
    .unwrap();
    let mut ws = Workspace::new(dir.clone());
    ok(
        &mut ws,
        json!({"command": "open_board", "path": "b.kicad_pcb"}),
    );
    (ws, dir)
}

fn run(ws: &mut Workspace, command: Value) -> Result<Value, ApiError> {
    let envelope: Envelope = serde_json::from_value(command).unwrap();
    ws.execute(envelope, Origin::default()).map(|o| o.0)
}

fn ok(ws: &mut Workspace, command: Value) -> Value {
    run(ws, command).unwrap()
}

fn add(ws: &mut Workspace, parent: &str, properties: Value) -> Result<Value, ApiError> {
    run(
        ws,
        json!({"command": "add_items", "items": [
            {"kind": "field", "parent": parent, "properties": properties}
        ]}),
    )
}

fn saved(ws: &mut Workspace, dir: &Path) -> String {
    ok(ws, json!({"command": "save"}));
    std::fs::read_to_string(dir.join("b.kicad_pcb")).unwrap()
}

fn property<'a>(item: &'a Value, name: &str) -> Option<&'a Value> {
    item["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == name)
        .map(|p| &p["value"])
}

#[test]
fn add_items_gives_a_footprint_a_user_field_as_the_dialog_does() {
    let (mut ws, dir) = opened("as-dialog");
    let added = add(&mut ws, "U2", json!({"Name": "MPN", "Text": "LM7805CT"})).unwrap();
    let id = added["added"][0].as_str().unwrap().to_string();
    assert_eq!(added["changed"][0]["id"], U2);
    let ours = saved(&mut ws, &dir);
    let kicads =
        std::fs::read_to_string(root().join("corpus/edits/add-field/after.kicad_pcb")).unwrap();
    let at = kicads.find("(property \"MPN\"").unwrap();
    let uuid = kicads[at..].split("(uuid \"").nth(1).unwrap();
    let uuid = &uuid[..36];
    assert_eq!(ours, kicads.replace(uuid, &id));
}

/// Whether the field `id` has these values: setting the values an item has changes nothing.
fn has(ws: &mut Workspace, id: &Value, properties: Value) -> bool {
    let revision = ok(ws, json!({"command": "board_summary"}))["revision"].clone();
    let set = ok(
        ws,
        json!({"command": "set_properties", "ids": [id], "properties": properties}),
    );
    set["revision"] == revision
}

#[test]
fn a_back_footprints_field_goes_on_b_fab_mirrored() {
    let (mut ws, _) = opened("back");
    ok(&mut ws, json!({"command": "flip_items", "ids": ["U2"]}));
    let added = add(&mut ws, "U2", json!({"Name": "MPN"})).unwrap();
    assert!(has(
        &mut ws,
        &added["added"][0],
        json!({"Layer": "B.Fab", "Mirrored": true, "Visible": false, "Text": ""}),
    ));
}

#[test]
fn a_field_takes_the_other_properties_of_a_field() {
    let (mut ws, _) = opened("properties");
    let added = add(
        &mut ws,
        "U2",
        json!({"Name": "MPN", "Visible": true, "Layer": "F.SilkS", "Position X": 100.0}),
    )
    .unwrap();
    assert!(has(
        &mut ws,
        &added["added"][0],
        json!({"Visible": true, "Layer": "F.SilkS", "Position X": 100.0}),
    ));
    assert!(!has(
        &mut ws,
        &added["added"][0],
        json!({"Position X": 101.0})
    ));
}

#[test]
fn a_duplicate_field_name_is_refused_with_kicads_message() {
    let (mut ws, _) = opened("duplicate");
    let revision = add(&mut ws, "U2", json!({"Name": "MPN"})).unwrap()["revision"].clone();
    let refused = |ws: &mut Workspace, properties: Value, message: &str| {
        let e = add(ws, "U2", properties).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
        assert!(e.message.contains(message), "{}", e.message);
    };
    refused(
        &mut ws,
        json!({"Name": "MPN"}),
        "Field name 'MPN' already in use.",
    );
    for name in [
        "Reference",
        "value",
        "Datasheet",
        "DESCRIPTION",
        "Footprint",
    ] {
        let message = format!("Field name '{name}' already in use.");
        refused(&mut ws, json!({"Name": name}), &message);
    }
    refused(&mut ws, json!({"Name": "ki_fp_filters"}), "already in use");
    refused(&mut ws, json!({"Name": ""}), "Fields must have a name.");
    refused(&mut ws, json!({"Text": "x"}), "Fields must have a name.");
    refused(&mut ws, json!({"Name": "A", "Nope": 1}), "Nope");
    refused(
        &mut ws,
        json!({"Name": "A", "Width": 1, "Height": 1, "Thickness": 0.5}),
        "Text thickness is too large",
    );
    // Two of one name in one call.
    let e = run(
        &mut ws,
        json!({"command": "add_items", "items": [
            {"kind": "field", "parent": "U2", "properties": {"Name": "A"}},
            {"kind": "field", "parent": "U2", "properties": {"Name": "A"}},
        ]}),
    )
    .unwrap_err();
    assert!(e.message.contains("already in use"), "{}", e.message);
    // A case variant of a user field's name is another name, as in KiCad.
    let added = add(&mut ws, "U2", json!({"Name": "mpn"})).unwrap();
    assert_ne!(added["revision"], revision);
    // Nothing of the refused calls stayed on the board.
    let fields = ok(&mut ws, json!({"command": "get_item", "id": "U2"}));
    assert_eq!(fields["footprint"]["fields"].as_array().unwrap().len(), 6);
}

#[test]
fn added_ids_follow_the_order_of_the_items() {
    let (mut ws, _) = opened("order");
    let added = ok(
        &mut ws,
        json!({"command": "add_items", "items": [
            {"kind": "via", "properties": {"Position X": 100, "Position Y": 100}},
            {"kind": "field", "parent": "U2", "properties": {"Name": "A"}},
            {"kind": "via", "properties": {"Position X": 102, "Position Y": 100}},
        ]}),
    );
    let ids = added["added"].as_array().unwrap();
    assert_eq!(ids.len(), 3);
    for (id, kind) in [(&ids[0], "via"), (&ids[2], "via")] {
        assert_eq!(
            ok(&mut ws, json!({"command": "get_item", "id": id}))["kind"],
            kind
        );
    }
    assert!(has(
        &mut ws,
        &ids[1],
        json!({"Visible": false, "Layer": "F.Fab"})
    ));
}

#[test]
fn a_field_name_is_trimmed_and_takes_no_line_breaks_or_tabs() {
    let (mut ws, _) = opened("trim");
    let refused = |ws: &mut Workspace, name: &str, message: &str| {
        let e = add(ws, "U2", json!({"Name": name})).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
        assert!(e.message.contains(message), "{name:?}: {}", e.message);
    };
    refused(&mut ws, "   ", "Fields must have a name.");
    refused(&mut ws, " Value ", "Field name 'Value' already in use.");
    refused(
        &mut ws,
        "A\nB",
        "The field cannot contain line feed character(s).",
    );
    refused(
        &mut ws,
        "MPN\t",
        "The field cannot contain tab character(s).",
    );
    refused(
        &mut ws,
        "A\r\nB",
        "The field cannot contain carriage return or line feed character(s).",
    );
    refused(
        &mut ws,
        "\r\n\t",
        "The field cannot contain carriage return, line feed, tab character(s).",
    );
    add(&mut ws, "U2", json!({"Name": "  MPN ", "Text": " a "})).unwrap();
    refused(&mut ws, "MPN ", "Field name 'MPN' already in use.");
    let item = ok(&mut ws, json!({"command": "get_item", "id": "U2"}));
    assert_eq!(property(&item, "MPN"), Some(&json!(" a ")));
}

/// Adds a footprint field named `Width`, a track and a text; gives the last two's ids.
fn width_field(ws: &mut Workspace) -> (Value, Value) {
    add(ws, "U2", json!({"Name": "Width", "Text": "wide"})).unwrap();
    let added = ok(
        ws,
        json!({"command": "add_items", "items": [
            {"kind": "track", "properties": {
                "Start X": 100, "Start Y": 100, "End X": 105, "End Y": 100
            }},
            {"kind": "text", "properties": {
                "Text": "x", "Position X": 100, "Position Y": 110
            }},
        ]}),
    );
    (added["added"][0].clone(), added["added"][1].clone())
}

fn field_width(ws: &mut Workspace) -> Value {
    let item = ok(ws, json!({"command": "get_item", "id": "U2"}));
    property(&item, "Width").cloned().unwrap()
}

#[test]
fn another_targets_property_keeps_its_meaning_over_a_field_of_its_name() {
    let (mut ws, _) = opened("static-wins");
    let (track, text) = width_field(&mut ws);
    for (other, value) in [(&track, json!(0.5)), (&text, json!("2"))] {
        let set = ok(
            &mut ws,
            json!({"command": "set_properties", "ids": ["U2", other],
                   "properties": {"Width": value}}),
        );
        assert_eq!(set["skipped"][0]["property"], "Width", "{set}");
        assert_eq!(set["skipped"].as_array().unwrap().len(), 1);
        let item = ok(&mut ws, json!({"command": "get_item", "id": other}));
        let width: f64 = property(&item, "Width")
            .unwrap()
            .as_str()
            .unwrap()
            .parse()
            .unwrap();
        assert!(width == 0.5 || width == 2.0, "{width}");
        assert_eq!(field_width(&mut ws), "wide");
    }
    // A string the property doesn't take is refused for the item that has it.
    let e = run(
        &mut ws,
        json!({"command": "set_properties", "ids": ["U2", track],
               "properties": {"Width": "narrow"}}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert_eq!(field_width(&mut ws), "wide");
}

#[test]
fn a_footprint_alone_sets_its_field_named_as_another_kinds_property() {
    let (mut ws, _) = opened("field-alone");
    width_field(&mut ws);
    ok(
        &mut ws,
        json!({"command": "set_properties", "ids": ["U2", "C1"],
               "properties": {"Width": "narrow"}}),
    );
    assert_eq!(field_width(&mut ws), "narrow");
    let described = ok(
        &mut ws,
        json!({"command": "describe_properties", "id": "U2"}),
    );
    let dynamic: Vec<&Value> = described["properties"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["dynamic"] == true)
        .map(|p| &p["name"])
        .collect();
    assert_eq!(dynamic, ["Width"]);
}

#[test]
fn a_field_needs_a_footprint_parent() {
    let (mut ws, _) = opened("parent");
    for command in [
        json!({"command": "add_items", "items": [{"kind": "field", "properties": {"Name": "A"}}]}),
        json!({"command": "add_items", "items": [
            {"kind": "via", "parent": "U2", "properties": {}}
        ]}),
    ] {
        let e = run(&mut ws, command).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    }
    assert_eq!(
        add(&mut ws, "U999", json!({"Name": "A"})).unwrap_err().code,
        ErrorCode::NotFound
    );
}

#[test]
fn a_user_field_is_a_property_of_its_footprint() {
    let (mut ws, _) = opened("property");
    add(&mut ws, "U2", json!({"Name": "zeta", "Text": "z"})).unwrap();
    add(&mut ws, "U2", json!({"Name": "MPN", "Text": "a"})).unwrap();
    let item = ok(&mut ws, json!({"command": "get_item", "id": "U2"}));
    assert_eq!(property(&item, "MPN"), Some(&json!("a")));
    // In the Fields group after Description, by name without regard to case.
    let names: Vec<&str> = item["properties"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].as_str().unwrap())
        .collect();
    let at = names.iter().position(|n| *n == "Description").unwrap();
    assert_eq!(&names[at + 1..at + 3], ["MPN", "zeta"]);

    let described = ok(
        &mut ws,
        json!({"command": "describe_properties", "id": "U2"}),
    );
    let info = described["properties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["name"] == "MPN")
        .unwrap();
    assert_eq!(info["group"], "Fields");
    assert_eq!(info["type"], "text");
    assert_eq!(info["read_only"], false);
    assert_eq!(info["shown"], true);

    // A footprint without the field skips it.
    let set = ok(
        &mut ws,
        json!({"command": "set_properties", "ids": ["U2", "C1"], "properties": {"MPN": "b"}}),
    );
    assert_eq!(set["skipped"].as_array().unwrap().len(), 1);
    assert_eq!(set["skipped"][0]["property"], "MPN");
    let item = ok(&mut ws, json!({"command": "get_item", "id": "U2"}));
    assert_eq!(property(&item, "MPN"), Some(&json!("b")));

    // The same value is no change, and a move in the same call takes the field along.
    let before = set["revision"].clone();
    let same = ok(
        &mut ws,
        json!({"command": "set_properties", "ids": ["U2"], "properties": {"MPN": "b"}}),
    );
    assert_eq!(same["revision"], before);
    ok(
        &mut ws,
        json!({"command": "set_properties", "ids": ["U2"],
               "properties": {"MPN": "c", "Position X": 100.0}}),
    );
    let item = ok(&mut ws, json!({"command": "get_item", "id": "U2"}));
    assert_eq!(property(&item, "MPN"), Some(&json!("c")));

    let e = run(
        &mut ws,
        json!({"command": "set_properties", "ids": ["U2"], "properties": {"MPN": 3}}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    let e = run(
        &mut ws,
        json!({"command": "set_properties", "ids": ["C1"], "properties": {"MPN": "x"}}),
    )
    .unwrap_err();
    assert!(e.message.contains("no kind of item"), "{}", e.message);

    ok(
        &mut ws,
        json!({"command": "set_properties", "ids": ["U2"], "properties": {"Locked": true}}),
    );
    let e = run(
        &mut ws,
        json!({"command": "set_properties", "ids": ["U2"], "properties": {"MPN": "d"}}),
    )
    .unwrap_err();
    assert!(e.message.contains("locked"), "{}", e.message);
    // Adding a field to a locked footprint is allowed, as the footprint dialog allows it.
    add(&mut ws, "U2", json!({"Name": "more"})).unwrap();
}

#[test]
fn undo_removes_the_added_field() {
    let (mut ws, dir) = opened("undo");
    let before = saved(&mut ws, &dir);
    add(&mut ws, "U2", json!({"Name": "MPN", "Text": "a"})).unwrap();
    ok(&mut ws, json!({"command": "undo"}));
    assert_eq!(saved(&mut ws, &dir), before);
    ok(&mut ws, json!({"command": "redo"}));
    assert!(saved(&mut ws, &dir).contains("(property \"MPN\""));
}

#[test]
fn a_batch_adds_a_field_and_sets_it_by_name() {
    let (mut ws, _) = opened("batch");
    ok(
        &mut ws,
        json!({"command": "batch", "commands": [
            {"command": "add_items", "items": [
                {"kind": "field", "parent": "U2", "properties": {"Name": "MPN"}}
            ]},
            {"command": "set_properties", "ids": ["U2"], "properties": {"MPN": "x"}},
        ]}),
    );
    let item = ok(&mut ws, json!({"command": "get_item", "id": "U2"}));
    assert_eq!(property(&item, "MPN"), Some(&json!("x")));
    ok(&mut ws, json!({"command": "undo"}));
    let item = ok(&mut ws, json!({"command": "get_item", "id": "U2"}));
    assert_eq!(property(&item, "MPN"), None);
}
