// Ported from KiCad: none (Leadframe's public command interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `duplicate_items`.

#![cfg(not(target_arch = "wasm32"))]

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use lf_api::{ApiError, ChangeSet, Command, Envelope, ErrorCode, Workspace};
use lf_board::{Board, BoardItem, ItemId, Kiid};
use lf_commit::Origin;
use serde_json::{Value, json};

const DEMO: &str = "pic_programmer";

/// A fresh directory under `target/tmp` for one test.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-duplicate")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The demo board with `extra` items added to the end of its file.
fn demo_with(name: &str, extra: &str) -> Workspace {
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer")
        .join(format!("{DEMO}.kicad_pcb"));
    let text = std::fs::read_to_string(src).unwrap();
    let end = text.trim_end().rfind(')').unwrap();
    let dir = scratch(name);
    let file = format!("{DEMO}.kicad_pcb");
    std::fs::write(dir.join(&file), format!("{}{extra}\n)\n", &text[..end])).unwrap();
    let mut ws = Workspace::new(dir);
    run(&mut ws, json!({"command": "open_board", "path": file})).unwrap();
    ws
}

fn demo(name: &str) -> Workspace {
    demo_with(name, "")
}

const RECT: &str = "a0000000-0000-4000-8000-000000000001";
const POLY: &str = "a0000000-0000-4000-8000-000000000002";
const SHAPES: &str = "a0000000-0000-4000-8000-000000000003";
const ZONE: &str = "a0000000-0000-4000-8000-000000000004";

/// A rectangle and a polygon in the group "Shapes".
const SHAPES_GROUP: &str = r#"
	(gr_rect (start 150 50) (end 160 55) (stroke (width 0.2) (type solid)) (fill no)
		(layer "F.SilkS") (uuid "a0000000-0000-4000-8000-000000000001"))
	(gr_poly (pts (xy 165 50) (xy 175 50) (xy 175 55) (xy 165 55))
		(stroke (width 0.2) (type solid)) (fill no) (layer "F.SilkS")
		(uuid "a0000000-0000-4000-8000-000000000002"))
	(group "Shapes" (uuid "a0000000-0000-4000-8000-000000000003")
		(members "a0000000-0000-4000-8000-000000000001" "a0000000-0000-4000-8000-000000000002"))"#;

/// A zone named "Pour" on F.Cu.
const NAMED_ZONE: &str = r#"
	(zone (net "GND") (layer "F.Cu") (uuid "a0000000-0000-4000-8000-000000000004")
		(name "Pour") (hatch edge 0.5) (connect_pads (clearance 0.5)) (min_thickness 0.25)
		(fill (thermal_gap 0.5) (thermal_bridge_width 0.5))
		(polygon (pts (xy 180 50) (xy 190 50) (xy 190 60) (xy 180 60))))"#;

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

fn board(ws: &Workspace) -> &Board {
    &ws.documents()[0].board
}

fn same(a: &Board, b: &Board) -> bool {
    let items = |board: &Board| -> HashMap<ItemId, BoardItem> {
        board.items().map(|(k, i)| (*k, i.clone())).collect()
    };
    items(a) == items(b)
}

fn key(text: &str) -> ItemId {
    Kiid::parse(text).unwrap()
}

/// The `added` list of a result, as keys.
fn added(result: &Value) -> Vec<ItemId> {
    result["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| key(v.as_str().unwrap()))
        .collect()
}

/// A footprint's key, by reference; the first when several share it.
fn footprint_key(board: &Board, reference: &str) -> ItemId {
    board
        .index()
        .footprints_with_reference(board, reference)
        .first()
        .copied()
        .unwrap_or_else(|| panic!("no {reference}"))
}

/// Every file UUID an item and what it owns have.
fn uuids(board: &Board, id: &ItemId) -> HashSet<Kiid> {
    let item = board.item(id).unwrap();
    let mut out: HashSet<Kiid> = item.file_uuid().into_iter().collect();
    out.insert(*id);
    for child in Board::referenced_ids(item) {
        out.insert(child);
        if let Some(uuid) = board.item(&child).and_then(BoardItem::file_uuid) {
            out.insert(uuid);
        }
    }
    out
}

fn group_members(board: &Board, id: &ItemId) -> Vec<ItemId> {
    match board.item(id) {
        Some(BoardItem::Group(g)) => g.members.clone(),
        other => panic!("{id} isn't a group: {other:?}"),
    }
}

/// A duplicate of a footprint is a new footprint whose UUIDs, its children's included, are all
/// new, moved by the offset.
#[test]
fn duplicate_gets_new_uuids_and_offset() {
    let mut ws = demo("new_uuids");
    let original = footprint_key(board(&ws), "R1");
    let count = board(&ws).footprints().count();
    let result = run(
        &mut ws,
        json!({"command": "duplicate_items", "ids": ["R1"], "dx": 2.5, "dy": -1}),
    )
    .unwrap();
    let copies = added(&result);
    assert_eq!(copies.len(), 1, "{result}");
    let copy = copies[0];
    let b = board(&ws);
    assert_eq!(b.footprints().count(), count + 1);
    let fp = |id: &ItemId| match b.item(id) {
        Some(BoardItem::Footprint(fp)) => fp.clone(),
        other => panic!("{other:?}"),
    };
    let (old, new) = (fp(&original), fp(&copy));
    assert_eq!(
        new.position().x - old.position().x,
        2_500_000,
        "moved by dx"
    );
    assert_eq!(
        new.position().y - old.position().y,
        -1_000_000,
        "moved by dy"
    );
    assert_eq!(old.pads.len(), new.pads.len());
    let shared: Vec<_> = uuids(b, &original)
        .intersection(&uuids(b, &copy))
        .copied()
        .collect();
    assert!(shared.is_empty(), "shared UUIDs: {shared:?}");
    assert_eq!(result["revision"], 1);
}

/// With no offset the copy lands on the original, as it does in KiCad when the mouse doesn't
/// move before the click.
#[test]
fn duplicate_without_offset_lands_on_the_original() {
    let mut ws = demo("no_offset");
    let original = footprint_key(board(&ws), "R1");
    let result = run(
        &mut ws,
        json!({"command": "duplicate_items", "ids": ["R1"]}),
    )
    .unwrap();
    let copy = added(&result)[0];
    let b = board(&ws);
    let at = |id: &ItemId| match b.item(id) {
        Some(BoardItem::Footprint(fp)) => fp.position(),
        _ => panic!(),
    };
    assert_eq!(at(&original), at(&copy));
}

/// KiCad's board editor copies the reference as it is, both with Duplicate and with Duplicate
/// and Increment, and keeps the footprint's path.
#[test]
fn duplicate_keeps_the_reference() {
    let mut ws = demo("keeps_reference");
    let original = footprint_key(board(&ws), "R1");
    let result = run(
        &mut ws,
        json!({"command": "duplicate_items", "ids": ["R1"], "dx": 5, "dy": 0}),
    )
    .unwrap();
    let copy = added(&result)[0];
    let b = board(&ws);
    assert_eq!(
        b.index().footprints_with_reference(b, "R1").len(),
        2,
        "two R1s"
    );
    let path = |id: &ItemId| match b.item(id) {
        Some(BoardItem::Footprint(fp)) => fp.path.clone(),
        _ => panic!(),
    };
    assert_eq!(path(&original), path(&copy));
    assert!(!path(&copy).is_empty(), "the demo's footprints have paths");
    assert_eq!(result["changed"][0]["reference"], "R1", "{result}");
}

/// A pad stands for its footprint, as the editor promotes a pad to its footprint.
#[test]
fn duplicating_a_pad_duplicates_its_footprint() {
    let mut ws = demo("pad");
    let count = board(&ws).footprints().count();
    let result = run(
        &mut ws,
        json!({"command": "duplicate_items", "ids": ["R1.1", "R1.2"], "dx": 0, "dy": 5}),
    )
    .unwrap();
    let copies = added(&result);
    assert_eq!(
        copies.len(),
        1,
        "both pads stand for one footprint: {result}"
    );
    let b = board(&ws);
    assert!(matches!(b.item(&copies[0]), Some(BoardItem::Footprint(_))));
    assert_eq!(b.footprints().count(), count + 1);
}

/// Another child of a footprint is refused: the editor duplicates nothing for it.
#[test]
fn a_footprint_field_is_refused() {
    let mut ws = demo("field");
    let fp = footprint_key(board(&ws), "R1");
    let field = match board(&ws).item(&fp) {
        Some(BoardItem::Footprint(fp)) => fp.fields[0],
        _ => panic!(),
    };
    let e = run(
        &mut ws,
        json!({"command": "duplicate_items", "ids": [field.to_string()]}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(e.message.contains("R1"), "{e:?}");
}

/// A duplicated group is a new group of copies of its members; a member duplicated on its own
/// joins its group, as a copy joins the original's group in KiCad.
#[test]
fn duplicate_a_group_keeps_membership() {
    let mut ws = demo_with("group", SHAPES_GROUP);
    let result = run(
        &mut ws,
        json!({"command": "duplicate_items", "ids": [SHAPES, RECT], "dx": 0, "dy": 10}),
    )
    .unwrap();
    let copies = added(&result);
    assert_eq!(copies.len(), 1, "a member named with its group counts once");
    let b = board(&ws);
    let members = group_members(b, &copies[0]);
    assert_eq!(members.len(), 2);
    for m in &members {
        assert!(*m != key(RECT) && *m != key(POLY));
        assert!(b.item(m).is_some(), "{m} is on the board");
    }
    assert_eq!(group_members(b, &key(SHAPES)), vec![key(RECT), key(POLY)]);
    let name = match b.item(&copies[0]) {
        Some(BoardItem::Group(g)) => g.name.clone(),
        _ => panic!(),
    };
    assert_eq!(name, "Shapes");

    let result = run(
        &mut ws,
        json!({"command": "duplicate_items", "ids": [RECT], "dx": 1, "dy": 0}),
    )
    .unwrap();
    let rect = added(&result)[0];
    let members = group_members(board(&ws), &key(SHAPES));
    assert_eq!(members, vec![key(RECT), key(POLY), rect]);

    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert_eq!(
        group_members(board(&ws), &key(SHAPES)),
        vec![key(RECT), key(POLY)]
    );
}

/// A duplicated zone's name is made unique, as `ZONE::Duplicate` makes it.
#[test]
fn duplicated_zone_gets_a_unique_name() {
    let mut ws = demo_with("zone", NAMED_ZONE);
    let name = |ws: &Workspace, id: &ItemId| match board(ws).item(id) {
        Some(BoardItem::Zone(z)) => z.name.clone(),
        other => panic!("{other:?}"),
    };
    let first = added(
        &run(
            &mut ws,
            json!({"command": "duplicate_items", "ids": [ZONE], "dx": 20, "dy": 0}),
        )
        .unwrap(),
    )[0];
    assert_eq!(name(&ws, &first), "Pour_1");
    let second = added(
        &run(
            &mut ws,
            json!({"command": "duplicate_items", "ids": [ZONE, first.to_string()], "dx": 0, "dy": 20}),
        )
        .unwrap(),
    );
    assert_eq!(name(&ws, &second[0]), "Pour_2");
    assert_eq!(name(&ws, &second[1]), "Pour_3");
    assert_eq!(name(&ws, &key(ZONE)), "Pour");
}

/// One undo takes every copy off again.
#[test]
fn undo_removes_the_copies() {
    let mut ws = demo_with("undo", SHAPES_GROUP);
    let before = board(&ws).clone();
    run(
        &mut ws,
        json!({"command": "duplicate_items", "ids": ["R1", SHAPES, "C1"], "dx": 3, "dy": 3}),
    )
    .unwrap();
    assert!(!same(board(&ws), &before));
    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert!(same(board(&ws), &before), "one undo step");
    run(&mut ws, json!({"command": "redo"})).unwrap();
    assert_eq!(
        board(&ws)
            .index()
            .footprints_with_reference(board(&ws), "C1")
            .len(),
        2
    );
}

/// A locked item refuses the call unless it says `include_locked`; the copy keeps the lock.
#[test]
fn a_locked_item_needs_include_locked() {
    let mut ws = demo("locked");
    run(
        &mut ws,
        json!({"command": "set_properties", "ids": ["R1"], "properties": {"Locked": true}}),
    )
    .unwrap();
    let e = run(
        &mut ws,
        json!({"command": "duplicate_items", "ids": ["R2", "R1"], "dx": 1, "dy": 1}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(
        e.message.contains("R1") && e.message.contains("locked"),
        "{e:?}"
    );
    let result = run(
        &mut ws,
        json!({"command": "duplicate_items", "ids": ["R1"], "dx": 1, "dy": 1, "include_locked": true}),
    )
    .unwrap();
    let copy = added(&result)[0];
    assert!(matches!(board(&ws).item(&copy), Some(BoardItem::Footprint(fp)) if fp.locked));
}

/// No items, or an offset beyond the board's range, is refused and changes nothing.
#[test]
fn ids_and_offset_are_checked() {
    let mut ws = demo("checked");
    let before = board(&ws).clone();
    let e = run(&mut ws, json!({"command": "duplicate_items", "ids": []})).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    let e = run(
        &mut ws,
        json!({"command": "duplicate_items", "ids": ["R1"], "dx": 1e9}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(same(board(&ws), &before));
}

/// `duplicate_items` goes in a batch, and a later step sees the copies.
#[test]
fn duplicate_goes_in_a_batch() {
    let mut ws = demo_with("batch", SHAPES_GROUP);
    let before = board(&ws).clone();
    let result = run(
        &mut ws,
        json!({"command": "batch", "commands": [
            {"command": "duplicate_items", "ids": ["R1"], "dx": 1, "dy": 0},
            {"command": "duplicate_items", "ids": [SHAPES], "dx": 0, "dy": 1},
            {"command": "move_items", "ids": [SHAPES], "dx": 5, "dy": 0},
        ]}),
    )
    .unwrap();
    assert_eq!(result["revision"], 1, "{result}");
    let b = board(&ws);
    assert_eq!(b.index().footprints_with_reference(b, "R1").len(), 2);
    let groups = b
        .items()
        .filter(|(_, i)| matches!(i, BoardItem::Group(g) if g.name == "Shapes"))
        .count();
    assert_eq!(groups, 2);
    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert!(same(board(&ws), &before));
}

/// A board constraint whose members are all copied is copied too, naming the copies
/// (`CloneFullySelectedConstraints`); one that names an item left behind isn't.
#[test]
fn a_constraint_on_copied_items_comes_along() {
    let constraint = format!(
        "{SHAPES_GROUP}
	(constraint (type horizontal) (uuid \"a0000000-0000-4000-8000-000000000005\")
		(members (member \"{RECT}\" whole)))"
    );
    let mut ws = demo_with("constraint", &constraint);
    let constraints = |ws: &Workspace| -> Vec<Vec<Kiid>> {
        board(ws)
            .items()
            .filter_map(|(_, i)| match i {
                BoardItem::Constraint(c) => Some(c.members.iter().map(|m| m.item).collect()),
                _ => None,
            })
            .collect()
    };
    let result = run(
        &mut ws,
        json!({"command": "duplicate_items", "ids": [SHAPES], "dx": 0, "dy": 10}),
    )
    .unwrap();
    let copy = added(&result)[0];
    let copied_rect = group_members(board(&ws), &copy)[0];
    let mut found = constraints(&ws);
    found.sort();
    let mut want = vec![vec![key(RECT)], vec![copied_rect]];
    want.sort();
    assert_eq!(found, want);
    // The polygon alone: the constraint names the rectangle, so it stays.
    run(
        &mut ws,
        json!({"command": "duplicate_items", "ids": [POLY], "dx": 0, "dy": 10}),
    )
    .unwrap();
    assert_eq!(constraints(&ws).len(), 2);
}

/// A copy of a filled zone keeps the fill, moved with it, and the fill is stale.
#[test]
fn a_copied_zone_keeps_its_fill_stale() {
    const DEMO_ZONE: &str = "00000000-0000-0000-0000-00005b22134f";
    let mut ws = demo("zone_fill");
    let fill = |ws: &Workspace, id: &ItemId| match board(ws).item(id) {
        Some(BoardItem::Zone(z)) => z.clone(),
        other => panic!("{other:?}"),
    };
    let original = fill(&ws, &key(DEMO_ZONE));
    let copy = added(
        &run(
            &mut ws,
            json!({"command": "duplicate_items", "ids": [DEMO_ZONE], "dx": 0, "dy": 0}),
        )
        .unwrap(),
    )[0];
    let copied = fill(&ws, &copy);
    assert_eq!(copied.filled, original.filled, "the fill is copied");
    let item = run(
        &mut ws,
        json!({"command": "get_item", "id": copy.to_string()}),
    )
    .unwrap();
    assert_eq!(item["fill_stale"], Value::Bool(true), "{item}");
}

/// A board with a tuning pattern and a text beside it.
fn tuning(name: &str) -> Workspace {
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew/tuning_generators_load_save.kicad_pcb");
    let dir = scratch(name);
    std::fs::copy(src, dir.join("tuning.kicad_pcb")).unwrap();
    let mut ws = Workspace::new(dir);
    run(
        &mut ws,
        json!({"command": "open_board", "path": "tuning.kicad_pcb"}),
    )
    .unwrap();
    ws
}

const PATTERN: &str = "4f22a815-3048-42b3-86fa-eb71720d35ae";
const PATTERN_TRACK: &str = "23598711-1292-428d-920c-a74be818ad7e";
const TEXT: &str = "53c1f939-ba9e-4da8-9dfc-8f32e3549f4d";

/// A track of a tuning pattern stands for the pattern, as the editor selects it. A tuning
/// pattern on its own isn't duplicated (`CanDuplicateSelection`); with another item, it is
/// copied whole, with a copy of every track.
#[test]
fn a_tuning_pattern_track_stands_for_its_pattern() {
    let mut ws = tuning("tuning_pattern");
    let before = board(&ws).clone();
    let generators = |ws: &Workspace| {
        board(ws)
            .items()
            .filter(|(_, i)| matches!(i, BoardItem::Generator(_)))
            .count()
    };
    let e = run(
        &mut ws,
        json!({"command": "duplicate_items", "ids": [PATTERN_TRACK]}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(e.message.contains("tuning pattern"), "{e:?}");
    assert!(same(board(&ws), &before), "nothing was copied");

    let members = match board(&ws).item(&key(PATTERN)) {
        Some(BoardItem::Generator(g)) => g.members.clone(),
        other => panic!("{other:?}"),
    };
    let result = run(
        &mut ws,
        json!({"command": "duplicate_items", "ids": [PATTERN_TRACK, TEXT], "dx": 0, "dy": 20}),
    )
    .unwrap();
    let copies = added(&result);
    assert_eq!(copies.len(), 2, "{result}");
    assert_eq!(generators(&ws), 2);
    match board(&ws).item(&copies[0]) {
        Some(BoardItem::Generator(g)) => {
            assert_eq!(g.members.len(), members.len());
            assert!(g.members.iter().all(|m| !members.contains(m)));
        }
        other => panic!("the first copy is the pattern: {other:?}"),
    }
    match board(&ws).item(&key(PATTERN)) {
        Some(BoardItem::Generator(g)) => {
            assert_eq!(g.members, members, "the original is as it was")
        }
        other => panic!("{other:?}"),
    }
}

/// Zones copied in a duplicated group look only at the board's zone names, as KiCad's
/// `DeepDuplicate` names them, so two of one name get the same new name; a zone duplicated on
/// its own also avoids names given earlier in the call.
#[test]
fn zones_in_a_duplicated_group_are_named_as_kicad_names_them() {
    let zone = |uuid: &str, x: i32| {
        format!(
            r#"
	(zone (net "GND") (layer "F.Cu") (uuid "{uuid}") (name "Pour") (hatch edge 0.5)
		(connect_pads (clearance 0.5)) (min_thickness 0.25)
		(fill (thermal_gap 0.5) (thermal_bridge_width 0.5))
		(polygon (pts (xy {x} 50) (xy {} 50) (xy {} 60) (xy {x} 60))))"#,
            x + 5,
            x + 5
        )
    };
    let a = "a0000000-0000-4000-8000-0000000000a1";
    let b = "a0000000-0000-4000-8000-0000000000a2";
    let c = "a0000000-0000-4000-8000-0000000000a3";
    let group = "a0000000-0000-4000-8000-0000000000a4";
    let extra = format!(
        "{}{}{}
	(group \"Pours\" (uuid \"{group}\") (members \"{a}\" \"{b}\"))",
        zone(a, 180),
        zone(b, 190),
        zone(c, 200)
    );
    let mut ws = demo_with("zones_in_group", &extra);
    let result = run(
        &mut ws,
        json!({"command": "duplicate_items", "ids": [group, c], "dx": 0, "dy": 20}),
    )
    .unwrap();
    let copies = added(&result);
    let b2 = board(&ws);
    let name = |id: &ItemId| match b2.item(id) {
        Some(BoardItem::Zone(z)) => z.name.clone(),
        other => panic!("{other:?}"),
    };
    let mut in_group: Vec<String> = group_members(b2, &copies[0]).iter().map(name).collect();
    in_group.sort();
    assert_eq!(in_group, ["Pour_1", "Pour_1"]);
    assert_eq!(name(&copies[1]), "Pour_2");
}

/// A footprint's field named with its footprint goes with it (`FilterCollectorForHierarchy`):
/// one copy, nothing refused.
#[test]
fn a_field_named_with_its_footprint_goes_with_it() {
    let mut ws = demo("duplicate-field-with-footprint");
    let fp = footprint_key(board(&ws), "C9");
    let Some(BoardItem::Footprint(c9)) = board(&ws).item(&fp) else {
        panic!("no C9");
    };
    let field = c9.fields[0].to_string();
    let result = run(
        &mut ws,
        json!({"command": "duplicate_items", "ids": ["C9", field]}),
    )
    .unwrap();
    assert_eq!(added(&result).len(), 1, "{result}");
}
