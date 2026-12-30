// Ported from KiCad: none (Leadframe's public command interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_api::{Command, Envelope, ErrorCode, Workspace};
use lf_board::{Board, BoardItem, GeneratorKind, Kiid};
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

/// A workspace over a scratch copy of one of KiCad's test boards, named by its directory under
/// `vendor/kicad/qa/data` and its file stem.
fn opened_qa(name: &str, dir: &str, stem: &str) -> (Workspace, String) {
    let scratch = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-add-items")
        .join(name);
    let _ = std::fs::remove_dir_all(&scratch);
    std::fs::create_dir_all(&scratch).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data")
        .join(dir)
        .join(format!("{stem}.kicad_pcb"));
    let text = std::fs::read_to_string(&source).unwrap();
    std::fs::write(scratch.join(format!("{stem}.kicad_pcb")), &text).unwrap();
    let mut ws = Workspace::new(scratch);
    run(
        &mut ws,
        Command::OpenBoard {
            path: format!("{stem}.kicad_pcb"),
        },
    )
    .unwrap();
    (ws, text)
}

/// The text of the top-level `(generated ...)` with this UUID in a board file.
fn generated_text(board: &str, uuid: &str) -> String {
    let at = board.find(&format!("(uuid \"{uuid}\"")).unwrap();
    let begin = board[..at].rfind("(generated").unwrap();
    let mut depth = 0i32;
    for (i, c) in board[begin..].char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    return board[begin..begin + i + 1].to_string();
                }
            }
            _ => {}
        }
    }
    panic!("unbalanced");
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

const ARIAL_TEXT: &str = "(gr_text \"HELLO\" (at 100 80) (layer \"F.SilkS\") \
                          (uuid \"cccccccc-0000-4000-8000-000000000001\") \
                          (effects (font (face \"Arial\") (size 1 1) (thickness 0.15))))";

fn fonts_installed() -> bool {
    if std::env::var_os("LEADFRAME_REQUIRE_FONTS").is_none() {
        eprintln!("skipping: set LEADFRAME_REQUIRE_FONTS to run it with the fonts CI installs");
        return false;
    }
    true
}

/// The render cache of the board text `id`.
fn text_cache(ws: &Workspace, id: &str) -> Option<lf_board::RenderCache> {
    match ws.documents()[0].board.item(&Kiid::parse(id).unwrap()) {
        Some(BoardItem::Text(t)) => t.text.render_cache.clone(),
        _ => panic!("{id} is not a board text"),
    }
}

/// The cache `GetRenderCache` gives the board text `id` in the font the system's lookup finds.
fn laid_out(ws: &Workspace, id: &str) -> lf_board::RenderCache {
    use lf_board::FontResolver;
    let board = &ws.documents()[0].board;
    let item = board.item(&Kiid::parse(id).unwrap()).unwrap();
    let placement = lf_board::text_placement(item, None).unwrap();
    let a = &placement.text.attributes;
    let font = lf_font::SystemFonts::new()
        .resolve(&a.font_name, a.bold, a.italic, &board.embedded_files)
        .expect("fontconfig finds a font");
    let resolved = placement.resolved_text(board, &Default::default());
    placement.layout(&resolved, font.as_ref())
}

/// Outline-font text without a render cache, given as text or by kind, is laid out as it is
/// added, and the result says which font stood in for the face.
#[test]
fn outline_font_text_is_laid_out() {
    if !fonts_installed() {
        return;
    }
    let mut ws = opened("outline_font_text_is_laid_out");
    ws.set_fonts(std::sync::Arc::new(lf_font::SystemFonts::new()));
    for items in [
        json!([{ "sexpr": ARIAL_TEXT }]),
        json!([{"kind": "text", "properties": {"Text": "HI", "Font": "Arial"}}]),
    ] {
        let result = add(&mut ws, items.clone()).unwrap_or_else(|e| panic!("{items}: {e:?}"));
        let id = &added(&result)[0];
        let cache = text_cache(&ws, id).expect("laid out");
        assert!(!cache.glyphs.is_empty(), "{items}");
        assert_eq!(cache, laid_out(&ws, id), "{items}");
        assert!(result["fonts_used"]["Arial"].is_string(), "{result}");
    }
    assert_eq!(revision(&ws), 2);
}

/// Without a font lookup, outline-font text without a cache is refused, naming its font.
#[test]
fn without_a_resolver_outline_text_is_refused() {
    let mut ws = opened("without_a_resolver_outline_text_is_refused");
    for items in [
        json!([{ "sexpr": ARIAL_TEXT }]),
        json!([{"kind": "text", "properties": {"Text": "HI", "Font": "Arial"}}]),
    ] {
        let e = add(&mut ws, items.clone()).unwrap_err();
        assert_eq!(e.code, ErrorCode::Unsupported, "{e:?}");
        assert!(e.message.contains("Arial"), "{e:?}");
        assert!(!e.message.contains("ported"), "{e:?}");
    }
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

/// A line on F.SilkS with the UUID `id`, at height `y`.
fn silk_line(id: &str, y: f64) -> String {
    format!(
        "(gr_line (start 100 {y}) (end 110 {y}) (stroke (width 0.1) (type solid)) \
         (layer \"F.SilkS\") (uuid \"{id}\"))"
    )
}

/// The key of every item an added item holds, itself first.
fn keys_of(board: &Board, id: &Kiid) -> Vec<Kiid> {
    let mut keys = vec![*id];
    keys.extend(Board::referenced_ids(board.item(id).unwrap()));
    keys
}

#[test]
fn the_same_text_twice_adds_two_items() {
    let mut ws = opened("the_same_text_twice_adds_two_items");
    let source = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad/demos/ecc83/ecc83-pp.kicad_pcb"),
    )
    .unwrap();
    let footprint = footprint_text(&source, "C2");
    let via = "(via (at 20 25) (size 0.8) (drill 0.4) (layers \"F.Cu\" \"B.Cu\") \
               (uuid \"cccccccc-0000-4000-8000-000000000001\"))";
    let items_before = item_count(&ws);
    let result = run(
        &mut ws,
        command(json!({
            "command": "add_items",
            "items": [{"sexpr": via}, {"sexpr": via}, {"sexpr": footprint}, {"sexpr": footprint}],
            "create_nets": true,
        })),
    )
    .unwrap();
    let ids: Vec<Kiid> = added(&result)
        .iter()
        .map(|s| Kiid::parse(s).unwrap())
        .collect();
    assert_eq!(ids.len(), 4);
    let board = &ws.documents()[0].board;
    let mut all: Vec<Kiid> = ids.iter().flat_map(|id| keys_of(board, id)).collect();
    let count = all.len();
    assert!(count > 6, "two vias and two footprints with their children");
    assert_eq!(item_count(&ws), items_before + count);
    all.sort();
    all.dedup();
    assert_eq!(all.len(), count, "every key is distinct");
    for key in &all {
        assert_eq!(board.item(key).unwrap().file_uuid(), Some(*key));
    }
}

#[test]
fn a_group_naming_a_duplicated_uuid_is_refused() {
    let mut ws = opened("a_group_naming_a_duplicated_uuid_is_refused");
    let a = "dddddddd-0000-4000-8000-000000000001";
    let group = format!(
        "(group \"pair\" (uuid \"dddddddd-0000-4000-8000-000000000003\") (members \"{a}\"))"
    );
    let line = silk_line(a, 80.0);
    let e = add(
        &mut ws,
        json!([{"sexpr": line}, {"sexpr": line}, {"sexpr": group}]),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    assert!(e.message.contains(a), "{e:?}");
    assert_eq!(revision(&ws), 0, "nothing was applied");
}

#[test]
fn a_group_member_outside_the_call_is_dropped() {
    let mut ws = opened("a_group_member_outside_the_call_is_dropped");
    let a = "eeeeeeee-0000-4000-8000-000000000001";
    let elsewhere = "eeeeeeee-0000-4000-8000-000000000002";
    let group = format!(
        "(group \"pair\" (uuid \"eeeeeeee-0000-4000-8000-000000000003\") \
         (members \"{a}\" \"{elsewhere}\"))"
    );
    let result = add(
        &mut ws,
        json!([{"sexpr": silk_line(a, 80.0)}, {"sexpr": group}]),
    )
    .unwrap();
    let ids: Vec<Kiid> = added(&result)
        .iter()
        .map(|s| Kiid::parse(s).unwrap())
        .collect();
    let Some(BoardItem::Group(g)) = ws.documents()[0].board.item(&ids[1]) else {
        panic!("a group");
    };
    assert_eq!(g.members, [ids[0]]);
}

#[test]
fn a_constraint_member_outside_the_call_is_refused() {
    let mut ws = opened("a_constraint_member_outside_the_call_is_refused");
    let constraint = "(constraint (type horizontal) \
                      (uuid \"ffffffff-0000-4000-8000-000000000003\") \
                      (members (member \"ffffffff-0000-4000-8000-000000000001\" whole)))";
    let e = add(&mut ws, json!([{ "sexpr": constraint }])).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    assert!(e.message.contains("none of the items has"), "{e:?}");
    assert_eq!(revision(&ws), 0);
}

const GHOST: &str = "a tuning pattern or via stack with none of its members in the call is a ghost \
                     that KiCad doesn't keep";

#[test]
fn a_tuning_pattern_without_its_members_is_refused() {
    let mut ws = opened("a_tuning_pattern_without_its_members_is_refused");
    let generator = "(generated (uuid \"abababab-0000-4000-8000-000000000003\") \
                     (type tuning_pattern) (name \"Tuning Pattern\") (layer \"F.Cu\") \
                     (members \"abababab-0000-4000-8000-000000000001\"))";
    let e = add(&mut ws, json!([{ "sexpr": generator }])).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    assert!(e.message.contains(GHOST), "{e:?}");
    assert_eq!(revision(&ws), 0);
}

#[test]
fn a_via_stack_whose_members_list_is_empty_is_refused_the_same_way() {
    let mut ws = opened("a_via_stack_whose_members_list_is_empty_is_refused_the_same_way");
    let generator = "(generated (uuid \"abababab-0000-4000-8000-000000000004\") \
                     (type via_stack) (name \"Via Stack\") (layer \"F.Cu\") (members))";
    let e = add(&mut ws, json!([{ "sexpr": generator }])).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    assert!(e.message.contains(GHOST), "{e:?}");
    assert_eq!(revision(&ws), 0);
}

#[test]
fn a_via_stitch_without_its_members_is_added_empty() {
    let (mut ws, source) = opened_qa(
        "a_via_stitch_without_its_members_is_added_empty",
        "downgrade/regressions/via_generators",
        "via_generators",
    );
    let text = generated_text(&source, "7db29924-0d40-495c-a264-6342acc2d214");
    assert!(text.contains("(type via_stitch)"), "{text}");
    let before = item_count(&ws);
    let result = add(&mut ws, json!([{ "sexpr": text }])).unwrap();
    let ids = added(&result);
    assert_eq!(ids.len(), 1, "{result}");
    assert_eq!(item_count(&ws), before + 1);
    let board = &ws.documents()[0].board;
    let Some(BoardItem::Generator(g)) = board.item(&Kiid::parse(&ids[0]).unwrap()) else {
        panic!("a generator");
    };
    assert_eq!(g.kind, GeneratorKind::ViaStitch);
    assert!(g.members.is_empty(), "{:?}", g.members);
    // KiCad saves an empty via stitch, so a save writes it, with a UUID of its own.
    let saved = lf_pcb_io::save_board(board).unwrap();
    assert!(
        saved.contains(&format!("(uuid \"{}\")", ids[0])),
        "not written"
    );
}

#[test]
fn a_group_without_its_members_is_refused() {
    let mut ws = opened("a_group_without_its_members_is_refused");
    let group = "(group \"pair\" (uuid \"acacacac-0000-4000-8000-000000000003\") \
                 (members \"acacacac-0000-4000-8000-000000000001\"))";
    let e = add(&mut ws, json!([{ "sexpr": group }])).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    assert!(
        e.message
            .contains("a group needs at least one member in the same call"),
        "{e:?}"
    );
    assert_eq!(revision(&ws), 0);
    // A group the text gives no members is added as it is.
    let empty = "(group \"none\" (uuid \"acacacac-0000-4000-8000-000000000004\") (members))";
    add(&mut ws, json!([{ "sexpr": empty }])).unwrap();
}

#[test]
fn a_lone_field_text_or_table_cell_is_invalid() {
    let mut ws = opened("a_lone_field_text_or_table_cell_is_invalid");
    for sexpr in [
        "(property \"Reference\" \"R1\" (at 0 0 0) (layer \"F.SilkS\"))",
        "(fp_text reference \"R1\" (at 0 0) (layer \"F.SilkS\"))",
        "(table_cell \"x\" (start 0 0) (end 1 1) (layer \"F.SilkS\"))",
    ] {
        let e = add(&mut ws, json!([{ "sexpr": sexpr }])).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
        assert!(
            e.message
                .contains("items inside a footprint are made in the footprint editor"),
            "{e:?}"
        );
    }
    assert_eq!(revision(&ws), 0);
}

#[test]
fn a_pasted_zone_takes_a_name_no_zone_has() {
    let mut ws = opened("a_pasted_zone_takes_a_name_no_zone_has");
    let zone = |name: &str, id: &str| {
        format!(
            "(zone (net 0) (net_name \"\") (layer \"F.Cu\") (uuid \"{id}\") (name \"{name}\") \
             (hatch edge 0.5) (connect_pads (clearance 0.5)) (min_thickness 0.25) \
             (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)) \
             (polygon (pts (xy 10 10) (xy 20 10) (xy 20 20) (xy 10 20))))"
        )
    };
    let first = add(
        &mut ws,
        json!([{"sexpr": zone("pour", "acacacac-0000-4000-8000-000000000001")}]),
    )
    .unwrap();
    let second = add(
        &mut ws,
        json!([{"sexpr": zone("pour", "acacacac-0000-4000-8000-000000000002")}]),
    )
    .unwrap();
    let third = add(
        &mut ws,
        json!([{"sexpr": zone("pour_1", "acacacac-0000-4000-8000-000000000003")}]),
    )
    .unwrap();
    let board = &ws.documents()[0].board;
    let name = |result: &Value| match board.item(&Kiid::parse(&added(result)[0]).unwrap()) {
        Some(BoardItem::Zone(z)) => z.name.clone(),
        _ => panic!("a zone"),
    };
    assert_eq!(name(&first), "pour");
    assert_eq!(name(&second), "pour_1");
    assert_eq!(
        name(&third),
        "pour_2",
        "the root counts on, as foo_1 -> foo_2"
    );
}

/// As KiCad's `UniqueZoneNamesAcrossABatch`: zones pasted together each see the names their
/// siblings were given.
#[test]
fn zones_pasted_together_take_distinct_names() {
    let mut ws = opened("zones_pasted_together_take_distinct_names");
    let zone = |name: &str, id: &str| {
        format!(
            "(zone (net 0) (net_name \"\") (layer \"F.Cu\") (uuid \"{id}\") (name \"{name}\") \
             (hatch edge 0.5) (connect_pads (clearance 0.5)) (min_thickness 0.25) \
             (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)) \
             (polygon (pts (xy 10 10) (xy 20 10) (xy 20 20) (xy 10 20))))"
        )
    };
    add(
        &mut ws,
        json!([
            {"sexpr": zone("A", "acacacac-0000-4000-8000-000000000011")},
            {"sexpr": zone("A_1", "acacacac-0000-4000-8000-000000000012")},
        ]),
    )
    .unwrap();
    let batch = add(
        &mut ws,
        json!([
            {"sexpr": zone("A", "acacacac-0000-4000-8000-000000000013")},
            {"sexpr": zone("A_1", "acacacac-0000-4000-8000-000000000014")},
        ]),
    )
    .unwrap();
    let board = &ws.documents()[0].board;
    let names: Vec<String> = added(&batch)
        .iter()
        .map(|id| match board.item(&Kiid::parse(id).unwrap()) {
            Some(BoardItem::Zone(z)) => z.name.clone(),
            _ => panic!("a zone"),
        })
        .collect();
    assert_eq!(names, ["A_2", "A_3"]);
}

/// A pad's UUID, net and position in mm, from its footprint's reference and its number.
fn pad_at(ws: &mut Workspace, reference: &str, number: &str) -> (String, String, f64, f64) {
    let detail = run(ws, command(json!({"command": "get_item", "id": reference}))).unwrap();
    let pad = detail["footprint"]["pads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["number"] == number)
        .unwrap_or_else(|| panic!("no pad {reference}.{number}: {detail}"));
    (
        pad["id"].as_str().unwrap().to_string(),
        pad["net"].as_str().unwrap().to_string(),
        pad["position_mm"]["x"].as_f64().unwrap(),
        pad["position_mm"]["y"].as_f64().unwrap(),
    )
}

#[test]
fn copper_added_onto_another_nets_pad_reports_shorted() {
    let mut ws = opened("copper_added_onto_another_nets_pad_reports_shorted");
    // R1's two pads are on different nets. Copper that joins pads of different nets keeps its
    // own net, so a segment on the first pad's net that reaches the second pad is a short.
    let (_, first_net, x1, y1) = pad_at(&mut ws, "R1", "1");
    let (second, second_net, x2, y2) = pad_at(&mut ws, "R1", "2");
    assert_ne!(first_net, second_net);
    assert!(!first_net.is_empty() && !second_net.is_empty());
    let segment = |net: Option<&str>| {
        let net = net.map_or_else(String::new, |n| format!("(net \"{n}\") "));
        format!("(segment (start {x1} {y1}) (end {x2} {y2}) (width 0.25) (layer \"F.Cu\") {net})")
    };
    // A netless segment between them stays netless: nothing is shorted.
    let result = add(&mut ws, json!([{ "sexpr": segment(None) }])).unwrap();
    assert_eq!(result["shorted"], json!([]), "{result}");
    run(&mut ws, Command::Undo).unwrap();
    // One on the first pad's net is a short against the second pad.
    let result = add(&mut ws, json!([{ "sexpr": segment(Some(&first_net)) }])).unwrap();
    let new = &added(&result)[0];
    assert_eq!(
        result["shorted"],
        json!([{"id": new, "net": first_net, "touches": second, "other_net": second_net}]),
        "{result}"
    );
}

#[test]
fn a_pasted_footprint_takes_the_boards_embedded_data() {
    let (mut ws, source) = opened_qa(
        "a_pasted_footprint_takes_the_boards_embedded_data",
        "pcbnew/extract_embedded_models",
        "extract_embedded_models",
    );
    let text = footprint_text(&source, "U1");
    let name = "Part Studio 1 (7).step";
    assert!(
        !text.contains("(data "),
        "the footprint's own file carries no data"
    );
    let result = add(&mut ws, json!([{ "sexpr": text }])).unwrap();
    let board = &ws.documents()[0].board;
    let Some(BoardItem::Footprint(fp)) = board.item(&Kiid::parse(&added(&result)[0]).unwrap())
    else {
        panic!("a footprint");
    };
    let data = &fp.embedded_files[name].data;
    assert!(!data.is_empty());
    assert_eq!(data, &board.embedded_files[name].data);
}
