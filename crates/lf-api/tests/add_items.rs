// Ported from KiCad: none (Leadframe's public command interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_api::{Command, Envelope, ErrorCode, Workspace};
use lf_board::{Board, BoardItem, Kiid};
use lf_commit::Origin;
use serde_json::{Value, json};

const DEMO: &str = "pic_programmer";

/// A fresh directory under `target/tmp` holding a copy of the demo board and its project.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-add-items")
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
    dir
}

fn opened(name: &str) -> Workspace {
    let mut ws = Workspace::new(scratch(name));
    run(
        &mut ws,
        Command::OpenBoard {
            path: format!("{DEMO}.kicad_pcb"),
        },
    )
    .unwrap();
    ws
}

fn command(value: Value) -> Command {
    serde_json::from_value(value).unwrap()
}

fn run(ws: &mut Workspace, command: Command) -> Result<Value, lf_api::ApiError> {
    ws.execute(
        Envelope::new(command),
        Origin::Agent {
            client: "test".into(),
        },
    )
    .map(|(v, _)| v)
}

fn add(ws: &mut Workspace, items: Value) -> Result<Value, lf_api::ApiError> {
    run(ws, command(json!({"command": "add_items", "items": items})))
}

/// The value `get_item` gives for one of the item's properties.
fn property(ws: &mut Workspace, id: &str, name: &str) -> String {
    let detail = run(ws, command(json!({"command": "get_item", "id": id}))).unwrap();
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

fn added(result: &Value) -> Vec<String> {
    result["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect()
}

fn revision(ws: &Workspace) -> u64 {
    ws.documents()[0].revision()
}

fn item_count(ws: &Workspace) -> usize {
    ws.documents()[0].board.items().count()
}

fn net_names(ws: &Workspace) -> Vec<String> {
    ws.documents()[0]
        .board
        .nets
        .iter()
        .map(|n| n.name.clone())
        .collect()
}

/// The `(uuid ...)` values in a text, once each.
fn uuids_in(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for part in text.split("(uuid \"").skip(1) {
        let id = part.split('"').next().unwrap().to_string();
        if !out.contains(&id) {
            out.push(id);
        }
    }
    out
}

/// The text of the top-level footprint whose reference is `reference` in a board file.
fn footprint_text(board: &str, reference: &str) -> String {
    let mut start = 0;
    while let Some(at) = board[start..].find("\n\t(footprint ") {
        let begin = start + at + 1;
        let mut depth = 0i32;
        let mut end = begin;
        let mut in_string = false;
        let mut escaped = false;
        for (i, c) in board[begin..].char_indices() {
            if in_string {
                match (escaped, c) {
                    (true, _) => escaped = false,
                    (false, '\\') => escaped = true,
                    (false, '"') => in_string = false,
                    _ => {}
                }
                continue;
            }
            match c {
                '"' => in_string = true,
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = begin + i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        let text = &board[begin..end];
        if text.contains(&format!("(property \"Reference\" \"{reference}\"")) {
            return text.to_string();
        }
        start = end;
    }
    panic!("no footprint {reference}");
}

const TRACK: &str = "(segment (start 20 20) (end 30 20) (width 0.25) (layer \"F.Cu\") \
                     (net \"GND\") (uuid \"0a1ce213-315a-410d-b535-00fcd4bfc037\"))";

#[test]
fn adds_a_via_by_properties() {
    let mut ws = opened("adds_a_via_by_properties");
    let result = add(
        &mut ws,
        json!([{"kind": "via", "properties": {"Position X": 100, "Position Y": 80}}]),
    )
    .unwrap();
    let ids = added(&result);
    assert_eq!(ids.len(), 1, "{result}");
    assert_eq!(result["revision"], 1);
    assert_eq!(result["nets_added"], json!([]));
    // The project's Default net class: a 1.6 mm via with a 0.6 mm hole, as KiCad's via tool
    // places it.
    assert_eq!(property(&mut ws, &ids[0], "Diameter"), "1.6");
    assert_eq!(property(&mut ws, &ids[0], "Hole"), "0.6");
    assert_eq!(property(&mut ws, &ids[0], "Position X"), "100");
    assert_eq!(property(&mut ws, &ids[0], "Layer Top"), "F.Cu");
    assert_eq!(property(&mut ws, &ids[0], "Layer Bottom"), "B.Cu");
}

#[test]
fn a_track_by_properties_takes_the_current_track_width() {
    let mut ws = opened("a_track_by_properties_takes_the_current_track_width");
    let result = add(
        &mut ws,
        json!([{"kind": "track", "properties": {"Start X": 100, "Start Y": 80, "End X": 110, "End Y": 80}}]),
    )
    .unwrap();
    let id = &added(&result)[0];
    assert_eq!(property(&mut ws, id, "Width"), "0.5");
    assert_eq!(property(&mut ws, id, "Layer"), "F.Cu");
}

#[test]
fn a_line_and_a_text_take_their_layer_class_defaults() {
    let mut ws = opened("a_line_and_a_text_take_their_layer_class_defaults");
    let result = add(
        &mut ws,
        json!([
            {"kind": "shape", "properties": {"Start X": 100, "Start Y": 80, "End X": 110, "End Y": 80}},
            {"kind": "text", "properties": {"Text": "HELLO", "Position X": 100, "Position Y": 90}},
        ]),
    )
    .unwrap();
    let ids = added(&result);
    assert_eq!(ids.len(), 2);
    // The project's silkscreen defaults.
    assert_eq!(property(&mut ws, &ids[0], "Layer"), "F.SilkS");
    assert_eq!(property(&mut ws, &ids[0], "Line Width"), "0.381");
    assert_eq!(property(&mut ws, &ids[1], "Layer"), "F.SilkS");
    assert_eq!(property(&mut ws, &ids[1], "Height"), "1.524");
    assert_eq!(property(&mut ws, &ids[1], "Thickness"), "0.3048");
}

#[test]
fn adds_a_track_by_sexpr() {
    let mut ws = opened("adds_a_track_by_sexpr");
    let before = item_count(&ws);
    let result = add(&mut ws, json!([{ "sexpr": TRACK }])).unwrap();
    let ids = added(&result);
    assert_eq!(ids.len(), 1);
    assert_ne!(ids[0], "0a1ce213-315a-410d-b535-00fcd4bfc037");
    assert_eq!(item_count(&ws), before + 1);
    assert_eq!(property(&mut ws, &ids[0], "Width"), "0.25");
    assert_eq!(property(&mut ws, &ids[0], "Net"), "GND");
    let changed = result["changed"].as_array().unwrap();
    assert_eq!(changed[0]["id"], ids[0]);
    assert_eq!(changed[0]["kind"], "track");
}

#[test]
fn pasted_text_gets_new_uuids_and_keeps_pad_numbers() {
    let mut ws = opened("pasted_text_gets_new_uuids_and_keeps_pad_numbers");
    let source = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad/demos/ecc83/ecc83-pp.kicad_pcb"),
    )
    .unwrap();
    let text = footprint_text(&source, "C2");
    let pasted = uuids_in(&text);
    assert!(pasted.len() > 3, "the footprint, its fields and pads");
    let result = run(
        &mut ws,
        command(json!({"command": "add_items", "items": [{"sexpr": text}], "create_nets": true})),
    )
    .unwrap();
    let id = Kiid::parse(&added(&result)[0]).unwrap();
    let board = &ws.documents()[0].board;
    let Some(BoardItem::Footprint(fp)) = board.item(&id) else {
        panic!("a footprint");
    };
    let mut ids = vec![id];
    ids.extend(Board::referenced_ids(&BoardItem::Footprint(fp.clone())));
    for key in &ids {
        let item = board.item(key).unwrap();
        let file = item.file_uuid().expect("every item has a UUID");
        assert_eq!(file, *key, "written as the key");
        assert!(
            !pasted.contains(&key.to_string()),
            "{key} came from the pasted text"
        );
    }
    let numbers: Vec<String> = fp
        .pads
        .iter()
        .map(|p| match board.item(p) {
            Some(BoardItem::Pad(pad)) => pad.number.clone(),
            _ => panic!("a pad"),
        })
        .collect();
    assert_eq!(numbers, ["1", "2"]);
    // As KiCad's paste does, the footprint loses its link to a schematic symbol.
    assert!(fp.path.is_empty(), "{:?}", fp.path);
    let saved = lf_pcb_io::save_board(board).unwrap();
    for uuid in &pasted {
        assert!(!saved.contains(uuid.as_str()), "{uuid} survived");
    }
}

#[test]
fn a_group_and_its_members_added_together_keep_membership() {
    let mut ws = opened("a_group_and_its_members_added_together_keep_membership");
    let a = "aaaaaaaa-0000-4000-8000-000000000001";
    let b = "aaaaaaaa-0000-4000-8000-000000000002";
    let line = |id: &str, y: f64| {
        format!(
            "(gr_line (start 100 {y}) (end 110 {y}) (stroke (width 0.1) (type solid)) \
             (layer \"F.SilkS\") (uuid \"{id}\"))"
        )
    };
    let group = format!(
        "(group \"pair\" (uuid \"aaaaaaaa-0000-4000-8000-000000000003\") (members \"{a}\" \"{b}\"))"
    );
    let result = add(
        &mut ws,
        json!([{"sexpr": line(a, 80.0)}, {"sexpr": line(b, 82.0)}, {"sexpr": group}]),
    )
    .unwrap();
    let ids: Vec<Kiid> = added(&result)
        .iter()
        .map(|s| Kiid::parse(s).unwrap())
        .collect();
    assert_eq!(ids.len(), 3);
    let board = &ws.documents()[0].board;
    let Some(BoardItem::Group(g)) = board.item(&ids[2]) else {
        panic!("a group");
    };
    assert_eq!(g.members, [ids[0], ids[1]]);
    assert_eq!(g.name, "pair");
}

#[test]
fn a_lone_pad_is_invalid() {
    let mut ws = opened("a_lone_pad_is_invalid");
    let pad = "(pad \"1\" smd rect (at 100 80) (size 1 1) (layers \"F.Cu\") \
               (uuid \"bbbbbbbb-0000-4000-8000-000000000001\"))";
    for items in [
        json!([{ "sexpr": pad }]),
        json!([{"kind": "pad", "properties": {}}]),
        json!([{ "sexpr": TRACK }, { "sexpr": pad }]),
    ] {
        let e = add(&mut ws, items).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
        assert!(
            e.message
                .contains("items inside a footprint are made in the footprint editor"),
            "{e:?}"
        );
    }
    assert_eq!(revision(&ws), 0, "nothing was applied");
}

#[test]
fn unknown_net_refused() {
    let mut ws = opened("unknown_net_refused");
    let nets = net_names(&ws);
    let items_before = item_count(&ws);
    let by_sexpr = TRACK.replace("GND", "NO_SUCH_NET");
    let by_kind = json!({"kind": "track", "properties": {"End X": 10, "Net": "NO_SUCH_NET"}});
    for items in [
        json!([{ "sexpr": by_sexpr }]),
        json!([by_kind]),
        json!([{ "sexpr": TRACK }, by_kind]),
    ] {
        let e = add(&mut ws, items).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
        assert!(e.message.contains("create_nets"), "{e:?}");
        assert_eq!(net_names(&ws), nets, "no net is left behind");
        assert_eq!(item_count(&ws), items_before);
    }
    assert_eq!(revision(&ws), 0);

    let result = run(
        &mut ws,
        command(json!({"command": "add_items", "items": [{"sexpr": by_sexpr}, by_kind], "create_nets": true})),
    )
    .unwrap();
    assert_eq!(result["nets_added"], json!(["NO_SUCH_NET"]));
    let ids = added(&result);
    assert_eq!(property(&mut ws, &ids[0], "Net"), "NO_SUCH_NET");
    assert_eq!(property(&mut ws, &ids[1], "Net"), "NO_SUCH_NET");
}

#[test]
fn outline_font_text_is_unsupported() {
    let mut ws = opened("outline_font_text_is_unsupported");
    let text = "(gr_text \"HELLO\" (at 100 80) (layer \"F.SilkS\") \
                (uuid \"cccccccc-0000-4000-8000-000000000001\") \
                (effects (font (face \"Arial\") (size 1 1) (thickness 0.15))))";
    let e = add(&mut ws, json!([{ "sexpr": text }])).unwrap_err();
    assert_eq!(e.code, ErrorCode::Unsupported, "{e:?}");
    let e = add(
        &mut ws,
        json!([{"kind": "text", "properties": {"Text": "HI", "Font": "Arial"}}]),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::Unsupported, "{e:?}");
    assert_eq!(revision(&ws), 0);
}

#[test]
fn undo_removes_every_added_item() {
    let mut ws = opened("undo_removes_every_added_item");
    let source = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad/demos/ecc83/ecc83-pp.kicad_pcb"),
    )
    .unwrap();
    let before = item_count(&ws);
    let nets = net_names(&ws);
    let children = ws.documents()[0].board.children.len();
    let result = run(
        &mut ws,
        command(json!({
            "command": "add_items",
            "items": [{"sexpr": footprint_text(&source, "C2")}, {"sexpr": TRACK}],
            "create_nets": true,
        })),
    )
    .unwrap();
    assert_eq!(added(&result).len(), 2);
    assert!(
        item_count(&ws) > before + 2,
        "the footprint's pads and fields"
    );
    assert_ne!(net_names(&ws), nets);
    let (_, set) = ws
        .execute(Envelope::new(Command::Undo), Origin::Server)
        .unwrap();
    assert_eq!(item_count(&ws), before);
    assert_eq!(ws.documents()[0].board.children.len(), children);
    assert_eq!(net_names(&ws), nets);
    let set = set.unwrap();
    assert!(set.items.iter().all(|i| i.deleted));
    assert!(!set.nets_removed.is_empty());
    // Redo puts them back with the same UUIDs.
    run(&mut ws, Command::Redo).unwrap();
    for id in added(&result) {
        assert!(
            ws.documents()[0]
                .board
                .item(&Kiid::parse(&id).unwrap())
                .is_some()
        );
    }
}

#[test]
fn add_items_goes_in_a_batch() {
    let mut ws = opened("add_items_goes_in_a_batch");
    let before = item_count(&ws);
    let result = run(
        &mut ws,
        command(json!({
            "command": "batch",
            "commands": [
                {"command": "add_items", "items": [{"sexpr": TRACK}]},
                {"command": "add_items", "items": [{"kind": "via", "properties": {"Position X": 100}}]},
            ],
        })),
    )
    .unwrap();
    assert_eq!(result["revision"], 1);
    assert_eq!(item_count(&ws), before + 2);
    assert_eq!(result["changed"].as_array().unwrap().len(), 2);
    run(&mut ws, Command::Undo).unwrap();
    assert_eq!(item_count(&ws), before);

    // A failing step applies nothing.
    let e = run(
        &mut ws,
        command(json!({
            "command": "batch",
            "commands": [
                {"command": "add_items", "items": [{"sexpr": TRACK}]},
                {"command": "add_items", "items": [{"kind": "pad"}]},
            ],
        })),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::BatchFailed, "{e:?}");
    assert_eq!(item_count(&ws), before);
}
