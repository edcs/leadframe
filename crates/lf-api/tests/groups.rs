// Ported from KiCad: none (Leadframe's public command interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `group_items` and `ungroup`.

#![cfg(not(target_arch = "wasm32"))]

use std::collections::HashMap;
use std::path::Path;

use lf_api::{ApiError, Command, Envelope, ErrorCode, Workspace};
use lf_board::{Board, BoardItem, Group, ItemId};
use lf_commit::Origin;
use serde_json::{Value, json};

const DEMO: &str = "pic_programmer";
const RECT: &str = "a0000000-0000-4000-8000-000000000001";
const POLY: &str = "a0000000-0000-4000-8000-000000000002";
const SHAPES: &str = "a0000000-0000-4000-8000-000000000003";
const OUTER: &str = "a0000000-0000-4000-8000-000000000004";
/// The demo's "+8/12V" text on F.Cu.
const TEXT: &str = "14a6c3ac-e639-40b6-838b-1677460b7b74";

/// A rectangle and a polygon in the group "Shapes", whose lock is `locked`.
fn shapes_group(locked: bool) -> String {
    format!(
        r#"
	(gr_rect (start 150 50) (end 160 55) (stroke (width 0.2) (type solid)) (fill no)
		(layer "F.SilkS") (uuid "{RECT}"))
	(gr_poly (pts (xy 165 50) (xy 175 50) (xy 175 55) (xy 165 55))
		(stroke (width 0.2) (type solid)) (fill no) (layer "F.SilkS") (uuid "{POLY}"))
	(group "Shapes" (uuid "{SHAPES}") {}(members "{RECT}" "{POLY}"))"#,
        if locked { "(locked yes) " } else { "" }
    )
}

/// The demo board with `extra` items added to the end of its file.
fn demo_with(name: &str, extra: &str) -> Workspace {
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer")
        .join(format!("{DEMO}.kicad_pcb"));
    let text = std::fs::read_to_string(src).unwrap();
    let end = text.trim_end().rfind(')').unwrap();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-groups")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = format!("{DEMO}.kicad_pcb");
    std::fs::write(dir.join(&file), format!("{}{extra}\n)\n", &text[..end])).unwrap();
    let mut ws = Workspace::new(dir);
    run(&mut ws, json!({"command": "open_board", "path": file})).unwrap();
    ws
}

fn demo(name: &str) -> Workspace {
    demo_with(name, "")
}

fn run(ws: &mut Workspace, command: Value) -> Result<Value, ApiError> {
    let command: Command = serde_json::from_value(command).unwrap();
    ws.execute(
        Envelope::new(command),
        Origin::Agent {
            client: "test".into(),
        },
    )
    .map(|(v, _)| v)
}

fn board(ws: &Workspace) -> &Board {
    &ws.documents()[0].board
}

fn items(board: &Board) -> HashMap<ItemId, BoardItem> {
    board.items().map(|(k, i)| (*k, i.clone())).collect()
}

fn tracks(ws: &Workspace, n: usize) -> Vec<String> {
    let mut found: Vec<ItemId> = board(ws)
        .items()
        .filter(|(_, item)| matches!(item, BoardItem::Track(_)))
        .map(|(id, _)| *id)
        .collect();
    found.sort();
    found.into_iter().take(n).map(|id| id.to_string()).collect()
}

fn group(ws: &Workspace, id: &str) -> Group {
    let key = ItemId::parse(id).unwrap();
    match board(ws).item(&key) {
        Some(BoardItem::Group(g)) => (**g).clone(),
        other => panic!("{id} is not a group: {other:?}"),
    }
}

fn members(g: &Group) -> Vec<String> {
    let mut m: Vec<String> = g.members.iter().map(ToString::to_string).collect();
    m.sort();
    m
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v
}

/// Two tracks become one new group, named as asked, in one revision; undo takes it away.
#[test]
fn group_two_tracks_and_undo() {
    let mut ws = demo("group_two_tracks");
    let before = items(board(&ws));
    let ids = tracks(&ws, 2);
    let result = run(
        &mut ws,
        json!({"command": "group_items", "ids": ids, "name": "Pair"}),
    )
    .unwrap();
    assert_eq!(result["revision"], 1);
    let id = result["group"].as_str().unwrap().to_string();
    let g = group(&ws, &id);
    assert_eq!(g.name, "Pair");
    assert!(!g.locked);
    assert_eq!(members(&g), sorted(ids.clone()));
    assert!(
        result["changed"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == id.as_str()),
        "{result}"
    );
    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert!(items(board(&ws)) == before, "undo puts the board back");
}

/// A grouped item named stands for its top-level group, as the editor selects the group for
/// it: the group joins the new one whole and keeps its members.
#[test]
fn grouping_a_grouped_item_groups_its_group() {
    let nested = format!(
        r#"{}
	(group "Outer" (uuid "{OUTER}") (members "{SHAPES}"))"#,
        shapes_group(false)
    );
    let mut ws = demo_with("group_grouped_item", &nested);
    let track = tracks(&ws, 1).remove(0);
    let result = run(
        &mut ws,
        json!({"command": "group_items", "ids": [RECT, track]}),
    )
    .unwrap();
    let g = group(&ws, result["group"].as_str().unwrap());
    assert_eq!(g.name, "");
    assert_eq!(members(&g), sorted(vec![OUTER.to_string(), track]));
    assert_eq!(members(&group(&ws, OUTER)), [SHAPES]);
    assert_eq!(
        members(&group(&ws, SHAPES)),
        sorted(vec![RECT.into(), POLY.into()])
    );

    // A member and its group are one item, so there is nothing to group it with.
    let e = run(
        &mut ws,
        json!({"command": "group_items", "ids": [RECT, POLY, SHAPES]}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    assert!(e.message.contains("two"), "{e:?}");
}

/// Ungrouping removes the group and leaves its members on the board; a locked group needs
/// `include_locked`, as ungrouping deletes it and unlocks its members. An inner group leaves
/// its outer one, and its members don't join it.
#[test]
fn ungroup_keeps_the_members() {
    let mut ws = demo_with("ungroup", &shapes_group(true));
    let e = run(&mut ws, json!({"command": "ungroup", "ids": [SHAPES]})).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    assert!(e.message.contains("locked"), "{e:?}");
    assert_eq!(ws.documents()[0].revision(), 0);
    run(
        &mut ws,
        json!({"command": "ungroup", "ids": [SHAPES], "include_locked": true}),
    )
    .unwrap();
    let b = board(&ws);
    assert!(b.item(&ItemId::parse(SHAPES).unwrap()).is_none());
    for id in [RECT, POLY] {
        let key = ItemId::parse(id).unwrap();
        assert!(matches!(b.item(&key), Some(BoardItem::Shape(_))), "{id}");
        assert!(
            b.index().named_by_key(&key).is_empty(),
            "{id} is in no group"
        );
    }

    let nested = format!(
        r#"{}
	(group "Outer" (uuid "{OUTER}") (members "{SHAPES}" "{TEXT}"))"#,
        shapes_group(false)
    );
    let mut ws = demo_with("ungroup_nested", &nested);
    run(&mut ws, json!({"command": "ungroup", "ids": ["Shapes"]})).unwrap();
    assert_eq!(members(&group(&ws, OUTER)), [TEXT]);
    let rect = ItemId::parse(RECT).unwrap();
    assert!(board(&ws).index().named_by_key(&rect).is_empty());

    // Only groups ungroup.
    let e = run(&mut ws, json!({"command": "ungroup", "ids": [TEXT]})).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    assert!(e.message.contains("not a group"), "{e:?}");
}

/// A footprint's pad or field is grouped only with its footprint, so naming one is refused,
/// and so is a call left with fewer than two items.
#[test]
fn a_pad_cant_be_grouped() {
    let mut ws = demo("group_pad");
    let track = tracks(&ws, 1).remove(0);
    for ids in [json!(["R10.1", track]), json!(["R10", "R10.1"])] {
        let e = run(&mut ws, json!({"command": "group_items", "ids": ids})).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
        assert!(e.message.contains("R10.1"), "{e:?}");
        assert!(e.message.contains("footprint"), "{e:?}");
    }
    let e = run(&mut ws, json!({"command": "group_items", "ids": [track]})).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    assert_eq!(ws.documents()[0].revision(), 0);
}

/// A group inside a footprint is refused: the board editor selects the footprint for it.
#[test]
fn a_footprint_group_doesnt_ungroup() {
    let fp = r#"
	(footprint "Test:G" (layer "F.Cu") (uuid "a0000000-0000-4000-8000-000000000010") (at 150 80)
		(property "Reference" "G1" (at 0 -2 0) (layer "F.SilkS")
			(uuid "a0000000-0000-4000-8000-000000000011") (effects (font (size 1 1) (thickness 0.15))))
		(property "Value" "G" (at 0 2 0) (layer "F.Fab")
			(uuid "a0000000-0000-4000-8000-000000000012") (effects (font (size 1 1) (thickness 0.15))))
		(fp_line (start 0 0) (end 1 0) (stroke (width 0.1) (type solid)) (layer "F.SilkS")
			(uuid "a0000000-0000-4000-8000-000000000013"))
		(fp_line (start 0 1) (end 1 1) (stroke (width 0.1) (type solid)) (layer "F.SilkS")
			(uuid "a0000000-0000-4000-8000-000000000014"))
		(group "" (uuid "a0000000-0000-4000-8000-000000000015")
			(members "a0000000-0000-4000-8000-000000000013" "a0000000-0000-4000-8000-000000000014"))
	)"#;
    let mut ws = demo_with("ungroup_footprint_group", fp);
    let e = run(
        &mut ws,
        json!({"command": "ungroup", "ids": ["a0000000-0000-4000-8000-000000000015"]}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    assert!(e.message.contains("G1"), "{e:?}");
}

/// A locked item is grouped as any other, and the new group is locked, as KiCad's Group
/// locks it when any item it takes is locked.
#[test]
fn a_locked_item_locks_the_new_group() {
    let mut ws = demo("group_locked");
    let ids = tracks(&ws, 2);
    run(
        &mut ws,
        json!({"command": "set_properties", "ids": [ids[0]], "properties": {"Locked": true}}),
    )
    .unwrap();
    let result = run(&mut ws, json!({"command": "group_items", "ids": ids})).unwrap();
    assert!(group(&ws, result["group"].as_str().unwrap()).locked);
}

/// Group, justify and ungroup in one batch: one revision, and one undo takes all back.
#[test]
fn groups_go_in_a_batch() {
    let mut ws = demo_with("groups_batch", &shapes_group(false));
    let before = items(board(&ws));
    let ids = tracks(&ws, 2);
    let result = run(
        &mut ws,
        json!({"command": "batch", "commands": [
            {"command": "group_items", "ids": ids, "name": "Pair"},
            {"command": "justify_text", "ids": [TEXT], "justify": "left"},
            {"command": "ungroup", "ids": [SHAPES]},
        ]}),
    )
    .unwrap();
    assert_eq!(result["revision"], 1);
    let b = board(&ws);
    assert!(b.item(&ItemId::parse(SHAPES).unwrap()).is_none());
    assert!(
        b.items()
            .any(|(_, i)| matches!(i, BoardItem::Group(g) if g.name == "Pair"))
    );
    match b.item(&ItemId::parse(TEXT).unwrap()) {
        Some(BoardItem::Text(t)) => {
            assert_eq!(t.text.attributes.h_align, lf_board::HorizAlign::Left)
        }
        other => panic!("{other:?}"),
    }
    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert!(items(board(&ws)) == before, "one undo takes the batch back");
}
