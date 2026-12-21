// Ported from KiCad: none (Leadframe's change sets)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! A changed footprint's text in a change set is put together from the kept text of its
//! children. After every kind of edit to a footprint and its children, and their undo and redo,
//! it must be the text a fresh write gives, byte for byte.

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_api::{ChangeSet, Command, Envelope, Workspace};
use lf_board::{BoardItem, ItemId};
use lf_commit::Origin;
use serde_json::{Value, json};

const DEMO: &str = "pic_programmer";

/// A fresh directory under `target/tmp` holding a copy of the demo board and its project.
fn opened(name: &str) -> Workspace {
    let dir: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-footprint-text")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let demo =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/demos/pic_programmer");
    for ext in ["kicad_pcb", "kicad_pro"] {
        std::fs::copy(
            demo.join(format!("{DEMO}.{ext}")),
            dir.join(format!("{DEMO}.{ext}")),
        )
        .unwrap();
    }
    let mut ws = Workspace::new(dir);
    edit(
        &mut ws,
        json!({"command": "open_board", "path": format!("{DEMO}.kicad_pcb")}),
    );
    ws
}

/// Runs the command, and checks every footprint in its change set against a fresh write.
#[track_caller]
fn edit(ws: &mut Workspace, command: Value) -> Value {
    let command: Command = serde_json::from_value(command).unwrap();
    let (result, set) = ws
        .execute(
            Envelope::new(command),
            Origin::Agent {
                client: "test".into(),
            },
        )
        .unwrap();
    if let Some(set) = set {
        check(ws, &set);
    }
    result
}

#[track_caller]
fn check(ws: &Workspace, set: &ChangeSet) {
    let board = &ws.documents()[0].board;
    let mut footprints = 0;
    for item in &set.items {
        let Some(text) = &item.sexpr else {
            continue;
        };
        let id: ItemId = lf_board::Kiid::parse(&item.id).unwrap();
        let fresh = lf_pcb_io::item_to_sexpr_transport(board, &id).unwrap();
        assert_eq!(text, &fresh, "{} at revision {}", item.id, set.revision);
        if matches!(board.item(&id), Some(BoardItem::Footprint(_))) {
            footprints += 1;
        }
    }
    assert!(footprints > 0 || set.items.iter().all(|i| i.deleted));
}

fn undo(ws: &mut Workspace) {
    edit(ws, json!({"command": "undo"}));
}

fn redo(ws: &mut Workspace) {
    edit(ws, json!({"command": "redo"}));
}

/// The keys of U1's first shape and first text among its drawings, and of its Value field.
fn children(ws: &Workspace) -> (String, String, String) {
    let board = &ws.documents()[0].board;
    let id = lf_api::resolve(board, "U1").unwrap();
    let Some(BoardItem::Footprint(fp)) = board.item(&id) else {
        panic!("U1 is not a footprint");
    };
    let find = |is: fn(&BoardItem) -> bool| {
        fp.drawings
            .iter()
            .find(|k| board.item(k).is_some_and(is))
            .unwrap()
            .to_string()
    };
    let shape = find(|i| matches!(i, BoardItem::Shape(_)));
    let text = find(|i| matches!(i, BoardItem::Text(_)));
    let value = fp
        .fields
        .iter()
        .find(|k| matches!(board.item(k), Some(BoardItem::Field(f)) if f.name() == "Value"))
        .unwrap()
        .to_string();
    (shape, text, value)
}

fn set(ws: &mut Workspace, id: &str, properties: Value) {
    edit(
        ws,
        json!({"command": "set_properties", "ids": [id], "properties": properties}),
    );
}

#[test]
fn a_footprints_text_is_a_fresh_writes_after_every_edit() {
    let mut ws = opened("every_edit");
    let (shape, text, value) = children(&ws);

    // Delete a pad, then undo and redo it, twice over.
    edit(&mut ws, json!({"command": "delete_items", "ids": ["U1.1"]}));
    undo(&mut ws);
    redo(&mut ws);
    undo(&mut ws);
    redo(&mut ws);
    undo(&mut ws);

    // Move, turn and flip the footprint: every child's text reads its placement.
    edit(
        &mut ws,
        json!({"command": "move_footprint", "id": "U1", "x": 120, "y": 80}),
    );
    edit(
        &mut ws,
        json!({"command": "rotate_footprint", "id": "U1", "angle": 33}),
    );
    set(&mut ws, "U1", json!({"Layer": "B.Cu"}));
    set(&mut ws, "U1", json!({"Position X": 100.5}));
    undo(&mut ws);
    undo(&mut ws);
    redo(&mut ws);
    set(&mut ws, "U1", json!({"Layer": "F.Cu"}));

    // Properties of a pad, a shape, a text and a field.
    set(&mut ws, "U1.2", json!({"Size X": 2.2}));
    set(&mut ws, &shape, json!({"Line Width": 0.3}));
    set(&mut ws, &text, json!({"Text": "kept"}));
    set(&mut ws, &value, json!({"Text": "PIC"}));
    set(&mut ws, "U1", json!({"Reference": "U99"}));
    undo(&mut ws);
    undo(&mut ws);
    redo(&mut ws);
    set(&mut ws, "U1.3", json!({"Position X": 101}));

    // Hide a field, then delete a shape, a text and several pads at once.
    set(&mut ws, &value, json!({"Visible": false}));
    edit(
        &mut ws,
        json!({"command": "delete_items", "ids": [shape, text, "U1.4", "U1.5"]}),
    );
    undo(&mut ws);
    redo(&mut ws);
    undo(&mut ws);

    // Add a footprint, edit and delete it, and bring it back.
    let source = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad/demos/ecc83/ecc83-pp.kicad_pcb"),
    )
    .unwrap();
    let start = source.find("\t(footprint \"Footprints:C_Disc").unwrap();
    let end = start + source[start..].find("\n\t)\n").unwrap() + 3;
    let added = edit(
        &mut ws,
        json!({"command": "add_items", "items": [{"sexpr": &source[start..end]}],
               "create_nets": true}),
    );
    let pasted = added["added"][0].as_str().unwrap().to_string();
    edit(
        &mut ws,
        json!({"command": "rotate_footprint", "id": pasted, "angle": 90}),
    );
    set(&mut ws, &pasted, json!({"Layer": "B.Cu"}));
    edit(
        &mut ws,
        json!({"command": "delete_items", "ids": [pasted.clone()]}),
    );
    undo(&mut ws);
    redo(&mut ws);
    undo(&mut ws);
    undo(&mut ws);
    undo(&mut ws);
    undo(&mut ws);
    redo(&mut ws);

    // After all of that, a pad's delete still writes its footprint as a fresh write does.
    let delete = edit(&mut ws, json!({"command": "delete_items", "ids": ["U1.6"]}));
    assert_eq!(delete["changed"][0]["kind"], "footprint", "{delete}");
    undo(&mut ws);
}

/// U1 of VCU118 is large enough that a change to it is written while the query index follows,
/// on threads of their own. Turning it, deleting one of its pads, and their undo and redo each
/// give a fresh write's text and leave the index a fresh build's.
#[test]
fn a_large_footprint_written_beside_the_index_matches_fresh_builds() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0");
    let dir =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/lf-api-footprint-text/large");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let name = "8851_HW-U1-VCU118_REV2-0_071417";
    for ext in ["kicad_pcb", "kicad_pro"] {
        std::fs::copy(
            source.join(format!("{name}.{ext}")),
            dir.join(format!("{name}.{ext}")),
        )
        .unwrap();
    }
    let mut ws = Workspace::new(dir);
    edit(
        &mut ws,
        json!({"command": "open_board", "path": format!("{name}.kicad_pcb")}),
    );
    let fresh_index = |ws: &Workspace, what: &str| {
        let doc = &ws.documents()[0];
        let inspector = doc.inspector();
        let fresh = lf_inspect::Inspector::with_text_variables(
            &doc.board,
            doc.connectivity().flashing(),
            inspector.net_settings().clone(),
            inspector.text_variables().clone(),
        );
        let differences = inspector.differences(&fresh);
        assert!(
            differences.is_empty(),
            "{what}: the query index is not a fresh build's: {differences:?}"
        );
    };

    set(&mut ws, "U1", json!({"Orientation": 33}));
    fresh_index(&ws, "U1 turned");
    edit(
        &mut ws,
        json!({"command": "delete_items", "ids": ["U1.A3"]}),
    );
    fresh_index(&ws, "U1.A3 deleted");
    undo(&mut ws);
    fresh_index(&ws, "U1.A3 put back");
    undo(&mut ws);
    fresh_index(&ws, "U1 turned back");
    redo(&mut ws);
    fresh_index(&ws, "U1 turned again");
    redo(&mut ws);
    fresh_index(&ws, "U1.A3 deleted again");
}
