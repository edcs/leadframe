// Ported from KiCad: none (Leadframe's public command interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_api::{ApiError, Envelope, ErrorCode, Workspace};
use lf_commit::Origin;
use serde_json::{Value, json};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The pic_programmer demo, or `None` where KiCad isn't vendored.
fn opened(name: &str) -> Option<Workspace> {
    let demo = root().join("vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    if !demo.is_file() {
        return None;
    }
    let dir = root().join("target/tmp/lf-api-padstack").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(demo, dir.join("b.kicad_pcb")).unwrap();
    let mut ws = Workspace::new(dir);
    ok(
        &mut ws,
        json!({"command": "open_board", "path": "b.kicad_pcb"}),
    );
    Some(ws)
}

fn run(ws: &mut Workspace, command: Value) -> Result<Value, ApiError> {
    let envelope: Envelope = serde_json::from_value(command).unwrap();
    ws.execute(envelope, Origin::default()).map(|o| o.0)
}

fn ok(ws: &mut Workspace, command: Value) -> Value {
    run(ws, command).unwrap()
}

/// A through-hole pad of C1.
const PAD: &str = "9a28a224-d529-43c3-a5a2-2254f4c1c34e";

fn stack(ws: &mut Workspace) -> Value {
    ok(ws, json!({"command": "get_item", "id": PAD}))["padstack"].clone()
}

fn set(ws: &mut Workspace, padstack: &Value) -> Result<Value, ApiError> {
    run(
        ws,
        json!({"command": "set_padstack", "id": PAD, "padstack": padstack}),
    )
}

fn revision(ws: &mut Workspace) -> Value {
    ok(ws, json!({"command": "board_summary"}))["revision"].clone()
}

#[test]
fn get_item_gives_a_pads_padstack() {
    let Some(mut ws) = opened("get") else { return };
    let stack = stack(&mut ws);
    assert_eq!(stack["mode"], "normal");
    assert_eq!(stack["layers"], json!(["*.Cu", "F.Mask", "B.Mask"]));
    assert_eq!(stack["copper_layers"].as_array().unwrap().len(), 1);
    let front = &stack["copper_layers"][0];
    assert_eq!(front["layer"], "F.Cu");
    assert_eq!(front["shape"], "circle");
    assert_eq!(front["size_mm"], json!({"x": 2.4, "y": 2.4}));
}

#[test]
fn the_padstack_get_item_gave_is_no_change() {
    let Some(mut ws) = opened("same") else { return };
    let same = stack(&mut ws);
    set(&mut ws, &same).unwrap();
    assert_eq!(revision(&mut ws), json!(0));
}

#[test]
fn a_new_padstack_is_one_revision_and_one_undo_step() {
    let Some(mut ws) = opened("undo") else { return };
    let before = stack(&mut ws);
    let mut wanted = before.clone();
    wanted["mode"] = json!("front_inner_back");
    wanted["copper_layers"] = json!([
        {"layer": "F.Cu", "shape": "chamfered_rect", "size_mm": {"x": 3.0, "y": 2.0},
         "chamfer_ratio": 0.25, "chamfered_corners": {"top_left": true},
         "offset_mm": {"x": 0.1, "y": -0.2}},
        {"layer": "In1.Cu", "shape": "trapezoid", "size_mm": {"x": 3.0, "y": 2.0},
         "trapezoid_delta_mm": {"x": 0.0, "y": 0.5}},
        {"layer": "B.Cu", "shape": "custom", "size_mm": {"x": 2.0, "y": 2.0},
         "custom_anchor_shape": "circle"},
    ]);
    assert_eq!(set(&mut ws, &wanted).unwrap()["revision"], 1);
    let after = stack(&mut ws);
    assert_eq!(after["mode"], "front_inner_back");
    assert_eq!(
        after["copper_layers"][0]["offset_mm"],
        json!({"x": 0.1, "y": -0.2})
    );
    assert_eq!(
        after["copper_layers"][0]["chamfered_corners"]["top_left"],
        true
    );
    assert_eq!(
        after["copper_layers"][1]["trapezoid_delta_mm"],
        json!({"x": 0.0, "y": 0.5})
    );
    assert_eq!(after["copper_layers"][2]["shape"], "custom");
    ok(&mut ws, json!({"command": "undo"}));
    assert_eq!(stack(&mut ws), before);
}

#[test]
fn a_pad_check_refuses_with_kicads_message_and_changes_nothing() {
    let Some(mut ws) = opened("check") else {
        return;
    };
    let mut wanted = stack(&mut ws);
    wanted["copper_layers"][0]["size_mm"] = json!({"x": 0.0, "y": 0.0});
    let error = set(&mut ws, &wanted).unwrap_err();
    assert_eq!(error.code, ErrorCode::InvalidArgument);
    assert!(
        error.message.contains("Pad must have a positive size"),
        "{}",
        error.message
    );
    assert_eq!(revision(&mut ws), json!(0));
}

#[test]
fn a_padstack_that_doesnt_fit_its_mode_is_refused() {
    let Some(mut ws) = opened("shape") else {
        return;
    };
    let good = stack(&mut ws);
    let front = good["copper_layers"][0].clone();
    let with = |key: &str, value: Value| {
        let mut bad = good.clone();
        bad[key] = value;
        bad
    };
    let entry = |key: &str, value: Value| {
        let mut bad = good.clone();
        bad["copper_layers"][0][key] = value;
        bad
    };
    for (bad, says) in [
        (with("mode", json!("front_inner_back")), "In1.Cu"),
        (with("copper_layers", json!([front, front])), "twice"),
        (with("layers", json!(["Top"])), "no layer is named"),
        (entry("layer", json!("F.Mask")), "isn't a copper layer"),
        (entry("corner_rounding_ratio", json!(0.7)), "0 to 0.5"),
        (
            entry("trapezoid_delta_mm", json!({"x": 1.0, "y": 1.0})),
            "one axis",
        ),
        (
            entry("custom_anchor_shape", json!("oval")),
            "circle or rectangle",
        ),
        (entry("size_mm", json!({"x": -1.0, "y": 1.0})), "negative"),
    ] {
        let error = set(&mut ws, &bad).unwrap_err();
        assert!(error.message.contains(says), "{says}: {}", error.message);
    }
    let error = run(
        &mut ws,
        json!({"command": "set_padstack", "id": "C1", "padstack": good}),
    )
    .unwrap_err();
    assert!(error.message.contains("isn't a pad"), "{}", error.message);
}

#[test]
fn a_pad_of_a_locked_footprint_needs_include_locked() {
    let Some(mut ws) = opened("locked") else {
        return;
    };
    ok(
        &mut ws,
        json!({"command": "set_properties", "ids": ["C1"], "properties": {"Locked": true}}),
    );
    let mut wanted = stack(&mut ws);
    wanted["copper_layers"][0]["shape"] = json!("rectangle");
    let error = set(&mut ws, &wanted).unwrap_err();
    assert!(
        error.message.contains("include_locked"),
        "{}",
        error.message
    );
    ok(
        &mut ws,
        json!({"command": "set_padstack", "id": PAD, "padstack": wanted,
               "include_locked": true}),
    );
    assert_eq!(stack(&mut ws)["copper_layers"][0]["shape"], "rectangle");
}

#[test]
fn a_batch_sets_the_pad_type_and_then_its_padstack() {
    let Some(mut ws) = opened("batch") else {
        return;
    };
    let mut wanted = stack(&mut ws);
    wanted["layers"] = json!(["F.Cu", "F.Mask", "F.Paste"]);
    let out = ok(
        &mut ws,
        json!({"command": "batch", "commands": [
            {"command": "set_properties", "ids": [PAD], "properties": {"Pad Type": "SMD"}},
            {"command": "set_padstack", "id": PAD, "padstack": wanted},
        ]}),
    );
    assert_eq!(out["revision"], 1);
    let layers = stack(&mut ws)["layers"].clone();
    for name in ["F.Cu", "F.Mask", "F.Paste"] {
        assert!(
            layers.as_array().unwrap().contains(&json!(name)),
            "{layers}"
        );
    }
    assert_eq!(layers.as_array().unwrap().len(), 3, "{layers}");
}

/// A through via of 0.8 mm with a 0.4 mm drill, clear of the board.
fn added_via(ws: &mut Workspace) -> String {
    let out = ok(
        ws,
        json!({"command": "add_items", "items": [{"kind": "via", "properties": {
            "Position X": 20, "Position Y": 20, "Diameter": 0.8, "Hole": 0.4}}]}),
    );
    out["added"][0].as_str().unwrap().to_string()
}

fn via_stack(ws: &mut Workspace, id: &str) -> Value {
    ok(ws, json!({"command": "get_item", "id": id}))["padstack"].clone()
}

#[test]
fn a_vias_padstack_is_read_and_set() {
    let Some(mut ws) = opened("via") else { return };
    let via = added_via(&mut ws);
    let mut wanted = via_stack(&mut ws, &via);
    assert_eq!(
        wanted,
        json!({"mode": "normal", "layers": [], "unconnected_layers": "keep_all",
               "copper_layers": [{"layer": "F.Cu", "shape": "circle",
                                  "size_mm": {"x": 0.8, "y": 0.8}}]})
    );
    wanted["mode"] = json!("front_inner_back");
    wanted["unconnected_layers"] = json!("remove_all");
    wanted["copper_layers"] = json!([
        {"layer": "F.Cu", "shape": "circle", "size_mm": {"x": 1.0, "y": 1.0}},
        {"layer": "In1.Cu", "shape": "circle", "size_mm": {"x": 0.7, "y": 0.7}},
        {"layer": "B.Cu", "shape": "circle", "size_mm": {"x": 0.9, "y": 0.9}},
    ]);
    ok(
        &mut ws,
        json!({"command": "set_padstack", "id": via, "padstack": wanted}),
    );
    assert_eq!(via_stack(&mut ws, &via), wanted);
}

#[test]
fn a_vias_padstack_refuses_what_a_via_lacks() {
    let Some(mut ws) = opened("via-refused") else {
        return;
    };
    let via = added_via(&mut ws);
    let good = via_stack(&mut ws, &via);
    let entry = |field: &str, value: Value| {
        let mut stack = good.clone();
        stack["copper_layers"][0][field] = value;
        stack
    };
    let mut layered = good.clone();
    layered["layers"] = json!(["F.Cu"]);
    for (bad, says) in [
        (layered, "empty layers"),
        (entry("shape", json!("rectangle")), "circle"),
        (
            entry("offset_mm", json!({"x": 0.0, "y": 0.0})),
            "only layer, shape and size_mm",
        ),
        (entry("size_mm", json!({"x": 1.0, "y": 0.9})), "diameter"),
        (
            entry("size_mm", json!({"x": 0.3, "y": 0.3})),
            "smaller than via diameter",
        ),
    ] {
        let error = run(
            &mut ws,
            json!({"command": "set_padstack", "id": via, "padstack": bad}),
        )
        .unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidArgument);
        assert!(error.message.contains(says), "{says}: {}", error.message);
    }
    let mut pad = stack(&mut ws);
    pad["unconnected_layers"] = json!("keep_all");
    let error = set(&mut ws, &pad).unwrap_err();
    assert!(error.message.contains("Copper Layers"), "{}", error.message);
}
