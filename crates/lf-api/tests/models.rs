// Ported from KiCad: none (Leadframe's public command interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_api::tools::stage_set_footprint_models;
use lf_api::{ApiError, Command, Envelope, ErrorCode, Workspace};
use lf_board::footprint::EmbeddedFile;
use lf_board::{BoardItem, Model3D};
use lf_commit::Origin;
use serde_json::{Value, json};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn opened(name: &str) -> (Workspace, PathBuf) {
    let dir = root().join("target/tmp/lf-api-models").join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for ext in ["kicad_pcb", "kicad_pro"] {
        std::fs::copy(
            root().join(format!(
                "vendor/kicad/demos/pic_programmer/pic_programmer.{ext}"
            )),
            dir.join(format!("b.{ext}")),
        )
        .unwrap();
    }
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

fn saved(ws: &mut Workspace, dir: &Path) -> String {
    ok(ws, json!({"command": "save"}));
    std::fs::read_to_string(dir.join("b.kicad_pcb")).unwrap()
}

fn models(ws: &mut Workspace) -> Value {
    ok(ws, json!({"command": "get_item", "id": "U2"}))["footprint"]["models"].clone()
}

fn set(ws: &mut Workspace, models: Value) -> Result<Value, ApiError> {
    run(
        ws,
        json!({"command": "set_footprint_models", "id": "U2", "models": models}),
    )
}

fn two() -> Value {
    json!([
        {"filename": "${KICAD10_3DMODEL_DIR}/Package_TO.3dshapes/TO-220-3_Vertical.step",
         "show": false, "opacity": 0.5, "offset": [1.0, -2.5, 0.25],
         "scale": [1.0, 2.0, 0.5], "rotation": [-90.0, 0.0, 180.0]},
        {"filename": "second.wrl", "show": true, "opacity": 1.0, "offset": [0.0, 0.0, 0.0],
         "scale": [1.0, 1.0, 1.0], "rotation": [0.0, 0.0, 0.0]},
    ])
}

#[test]
fn set_footprint_models_replaces_the_list_and_saves_as_kicad_writes_it() {
    use lf_conformance::oracle::{REQUIRE_ORACLE_VAR, find_cli_from_env, require_oracle_from_env};
    let (mut ws, dir) = opened("replace");
    let before = models(&mut ws);
    assert!(!before.as_array().unwrap().is_empty());
    let set_result = set(&mut ws, two()).unwrap();
    assert_eq!(set_result["changed"][0]["reference"], "U2");
    assert_eq!(models(&mut ws), two());
    // The same list again is no change.
    assert_eq!(
        set(&mut ws, two()).unwrap()["revision"],
        set_result["revision"]
    );
    // One undo step.
    ok(&mut ws, json!({"command": "undo"}));
    assert_eq!(models(&mut ws), before);
    ok(&mut ws, json!({"command": "redo"}));

    let ours = saved(&mut ws, &dir);
    let Some(cli) = find_cli_from_env() else {
        assert!(
            !require_oracle_from_env(),
            "no kicad-cli found and {REQUIRE_ORACLE_VAR} is set"
        );
        println!("skipped: no kicad-cli (set LEADFRAME_KICAD_CLI or install kicad-nightly)");
        return;
    };
    let out = std::process::Command::new(cli)
        .args(["pcb", "upgrade", "--force"])
        .arg(dir.join("b.kicad_pcb"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "kicad-cli pcb upgrade failed ({}): {}{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("b.kicad_pcb")).unwrap(),
        ours
    );
}

#[test]
fn a_filename_is_all_a_model_needs() {
    let (mut ws, _) = opened("defaults");
    set(&mut ws, json!([{"filename": "a.step\n"}])).unwrap();
    assert_eq!(
        models(&mut ws),
        json!([{"filename": "a.step", "show": true, "opacity": 1.0, "offset": [0.0, 0.0, 0.0],
                "scale": [1.0, 1.0, 1.0], "rotation": [0.0, 0.0, 0.0]}])
    );
    // A typed alias takes its ':', as the dialog's filename cell gives it one.
    set(&mut ws, json!([{"filename": "MYLIB:a.step"}])).unwrap();
    assert_eq!(models(&mut ws)[0]["filename"], ":MYLIB:a.step");
    set(&mut ws, json!([{"filename": ":MYLIB:a.step"}])).unwrap();
    assert_eq!(models(&mut ws)[0]["filename"], ":MYLIB:a.step");
}

#[test]
fn an_empty_list_removes_every_model() {
    let (mut ws, dir) = opened("empty");
    set(&mut ws, json!([])).unwrap();
    assert_eq!(models(&mut ws), json!([]));
    let text = saved(&mut ws, &dir);
    let at = text
        .find("(uuid \"00000000-0000-0000-0000-00005a212ad4\")")
        .unwrap();
    let rest = &text[at..];
    let end = rest.find("\n\t(footprint ").unwrap_or(rest.len());
    assert!(!rest[..end].contains("(model "));
}

#[test]
fn bad_models_are_refused() {
    let (mut ws, _) = opened("bad");
    for models in [
        json!([{"filename": ""}]),
        json!([{"filename": "a.step", "opacity": 1.5}]),
        json!([{"filename": "a.step", "opacity": -0.1}]),
    ] {
        let e = set(&mut ws, models).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    }
    let e = run(
        &mut ws,
        json!({"command": "set_footprint_models",
               "id": "1b8e44f2-0000-0000-0000-000000000000", "models": []}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);
}

#[test]
fn a_batch_sets_models_as_one_step() {
    let (mut ws, _) = opened("batch");
    let before = models(&mut ws);
    ok(
        &mut ws,
        json!({"command": "batch", "commands": [
            {"command": "set_footprint_models", "id": "U2", "models": []},
            {"command": "set_properties", "ids": ["U2"], "properties": {"Value": "x"}},
        ]}),
    );
    assert_eq!(models(&mut ws), json!([]));
    ok(&mut ws, json!({"command": "undo"}));
    assert_eq!(models(&mut ws), before);
}

/// An embedded model taken off the list takes its embedded file with it, as the dialog's
/// Remove does. One a field still names stays.
#[test]
fn removing_an_embedded_model_removes_its_file() {
    let text = std::fs::read_to_string(
        root().join("vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb"),
    )
    .unwrap();
    let mut board = lf_pcb_io::read_board(&text).unwrap();
    let key = lf_board::Kiid::parse("00000000-0000-0000-0000-00005a212ad4").unwrap();
    board
        .edit_item(&key, |item| {
            let BoardItem::Footprint(fp) = item else {
                panic!("U2 is a footprint");
            };
            for name in ["m.step", "kept.step"] {
                fp.embedded_files.insert(
                    name.to_string(),
                    EmbeddedFile {
                        name: name.to_string(),
                        ..EmbeddedFile::default()
                    },
                );
            }
            fp.models = vec![Model3D {
                filename: "kicad-embed://m.step".to_string(),
                ..Model3D::default()
            }];
        })
        .unwrap();
    let command = Command::SetFootprintModels {
        id: "U2".to_string(),
        models: Vec::new(),
    };
    let changes = stage_set_footprint_models(&board, &command).unwrap();
    let Some(BoardItem::Footprint(after)) = &changes[0].after else {
        panic!("U2 changed");
    };
    assert_eq!(
        after.embedded_files.keys().collect::<Vec<_>>(),
        ["kept.step"]
    );
}
