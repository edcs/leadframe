// Ported from KiCad: none (Leadframe's public command interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use lf_api::{ChangeSet, Command, Envelope, ErrorCode, Workspace};
use lf_board::{BoardChild, BoardItem, ItemId, Kiid};
use lf_commit::Origin;
use serde_json::{Value, json};

const DEMO: &str = "pic_programmer";

/// A fresh directory under `target/tmp` holding a copy of the demo board and its project.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-delete-items")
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

fn execute(
    ws: &mut Workspace,
    command: Command,
) -> Result<(Value, Option<ChangeSet>), lf_api::ApiError> {
    ws.execute(
        Envelope::new(command),
        Origin::Agent {
            client: "test".into(),
        },
    )
}

fn run(ws: &mut Workspace, command: Command) -> Result<Value, lf_api::ApiError> {
    execute(ws, command).map(|(v, _)| v)
}

fn delete(ws: &mut Workspace, ids: &[&str]) -> Result<(Value, ChangeSet), lf_api::ApiError> {
    execute(ws, command(json!({"command": "delete_items", "ids": ids})))
        .map(|(v, set)| (v, set.expect("a change set")))
}

fn add(ws: &mut Workspace, items: Value) -> Vec<String> {
    let result = run(
        ws,
        command(json!({"command": "add_items", "items": items, "create_nets": true})),
    )
    .unwrap();
    result["added"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap().to_string())
        .collect()
}

fn undo(ws: &mut Workspace) {
    run(ws, Command::Undo).unwrap();
}

fn redo(ws: &mut Workspace) {
    run(ws, Command::Redo).unwrap();
}

fn key(id: &str) -> ItemId {
    Kiid::parse(id).unwrap()
}

/// The board as saved, and its top-level children in order: what an undo must give back.
fn state(ws: &Workspace) -> (String, Vec<BoardChild>) {
    let board = &ws.documents()[0].board;
    (
        lf_pcb_io::save_board(board).unwrap(),
        board.children.clone(),
    )
}

fn exists(ws: &Workspace, id: &str) -> bool {
    ws.documents()[0].board.item(&key(id)).is_some()
}

fn revision(ws: &Workspace) -> u64 {
    ws.documents()[0].revision()
}

#[track_caller]
fn assert_error(
    result: Result<(Value, ChangeSet), lf_api::ApiError>,
    code: ErrorCode,
    says: &[&str],
) {
    let e = result.map(|(v, _)| v).unwrap_err();
    assert_eq!(e.code, code, "{e:?}");
    for part in says {
        assert!(e.message.contains(part), "{part:?} not in {:?}", e.message);
    }
}

/// The first top-level track, by UUID, with its place among the board's children.
fn first_track(ws: &Workspace) -> (String, usize) {
    let board = &ws.documents()[0].board;
    board
        .children
        .iter()
        .enumerate()
        .find_map(|(at, c)| match c {
            BoardChild::Item(id) if matches!(board.item(id), Some(BoardItem::Track(_))) => {
                Some((id.to_string(), at))
            }
            _ => None,
        })
        .unwrap()
}

/// A footprint's key and the keys of its pads, by reference.
fn footprint(ws: &Workspace, reference: &str) -> (ItemId, Vec<ItemId>) {
    let board = &ws.documents()[0].board;
    let id = lf_api::resolve(board, reference).unwrap();
    let Some(BoardItem::Footprint(fp)) = board.item(&id) else {
        panic!("{reference} is not a footprint");
    };
    (id, fp.pads.clone())
}

/// The key of a footprint's field by name.
fn field(ws: &Workspace, reference: &str, name: &str) -> String {
    let board = &ws.documents()[0].board;
    let id = lf_api::resolve(board, reference).unwrap();
    let Some(BoardItem::Footprint(fp)) = board.item(&id) else {
        panic!("{reference} is not a footprint");
    };
    fp.fields
        .iter()
        .find(|f| matches!(board.item(f), Some(BoardItem::Field(field)) if field.name() == name))
        .unwrap_or_else(|| panic!("{reference} has no field {name}"))
        .to_string()
}

#[test]
fn deletes_a_track_and_undo_restores() {
    let mut ws = opened("deletes_a_track_and_undo_restores");
    let (track, at) = first_track(&ws);
    let before = state(&ws);
    let nets = ws.documents()[0].board.nets.len();
    let (result, set) = delete(&mut ws, &[&track]).unwrap();
    assert_eq!(result["revision"], 1);
    assert!(result.get("shorted").is_none(), "{result}");
    let changed = result["changed"].as_array().unwrap();
    assert!(
        changed
            .iter()
            .any(|c| c["id"] == track && c["deleted"] == true && c["kind"] == "track"),
        "{result}"
    );
    assert!(!exists(&ws, &track));
    let item = set.items.iter().find(|i| i.id == track).unwrap();
    assert!(item.deleted && item.sexpr.is_none());
    assert!(set.nets_removed.is_empty());
    assert_eq!(ws.documents()[0].board.nets.len(), nets);

    undo(&mut ws);
    assert!(exists(&ws, &track));
    assert_eq!(
        ws.documents()[0].board.children[at],
        BoardChild::Item(key(&track))
    );
    assert_eq!(
        state(&ws),
        before,
        "the undo gives the board back as it was"
    );
    redo(&mut ws);
    assert!(!exists(&ws, &track));
    undo(&mut ws);
    assert_eq!(state(&ws), before);

    // An unknown id deletes nothing, however many known ones come with it.
    let missing = "abcdef00-0000-4000-8000-000000000000";
    assert_error(
        delete(&mut ws, &[&track, missing]),
        ErrorCode::NotFound,
        &[missing],
    );
    assert!(exists(&ws, &track));
    assert_error(
        delete(&mut ws, &[&track, "NOPE9"]),
        ErrorCode::NotFound,
        &[],
    );
    assert!(exists(&ws, &track));
    assert_error(delete(&mut ws, &[]), ErrorCode::InvalidArgument, &["ids"]);
    assert_eq!(revision(&ws), 4);
}

#[test]
fn deleting_a_pad_changes_its_footprint() {
    let mut ws = opened("deleting_a_pad_changes_its_footprint");
    let (fp, pads) = footprint(&ws, "U1");
    let before = state(&ws);
    let (result, set) = delete(&mut ws, &["U1.1"]).unwrap();
    // The footprint changed; the pad isn't an item of its own to a client.
    let changed = result["changed"].as_array().unwrap();
    assert_eq!(changed.len(), 1, "{result}");
    assert_eq!(changed[0]["id"], fp.to_string());
    assert_eq!(changed[0]["kind"], "footprint");
    assert_eq!(changed[0]["deleted"], false);
    let item = set.items.iter().find(|i| i.id == fp.to_string()).unwrap();
    assert!(!item.deleted);
    assert!(
        !item
            .sexpr
            .as_deref()
            .unwrap()
            .contains(&pads[0].to_string())
    );
    let (_, now) = footprint(&ws, "U1");
    assert_eq!(now, pads[1..]);
    assert!(!exists(&ws, &pads[0].to_string()));
    undo(&mut ws);
    assert_eq!(footprint(&ws, "U1").1, pads, "the pad is back in its place");
    assert_eq!(state(&ws), before);

    // A pad named twice, and with its footprint, deletes once: the footprint goes, pads and all.
    let pad = pads[1].to_string();
    let (result, _) = delete(&mut ws, &["U1.2", &pad, "U1", &fp.to_string()]).unwrap();
    assert!(!exists(&ws, &fp.to_string()));
    assert!(pads.iter().all(|p| !exists(&ws, &p.to_string())));
    let changed = result["changed"].as_array().unwrap();
    assert!(
        changed
            .iter()
            .any(|c| c["id"] == fp.to_string() && c["deleted"] == true),
        "{result}"
    );
    undo(&mut ws);
    assert_eq!(state(&ws), before);
}

/// ecc83's C2 with a visible user field, `MPN`.
fn footprint_with_mpn() -> String {
    let source = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad/demos/ecc83/ecc83-pp.kicad_pcb"),
    )
    .unwrap();
    let start = source.find("\t(footprint \"Footprints:C_Disc").unwrap();
    let end = start + source[start..].find("\n\t)\n").unwrap() + 3;
    source[start..end].replacen(
        "(property \"Datasheet\"",
        "(property \"MPN\" \"X1\" (at 0 0 90) (layer \"F.Fab\") \
         (uuid \"cccccccc-0000-4000-8000-000000000001\") \
         (effects (font (size 1 1) (thickness 0.15))))\n\t\t(property \"Datasheet\"",
        1,
    )
}

#[test]
fn deleting_a_field_hides_it() {
    let mut ws = opened("deleting_a_field_hides_it");
    let pasted = add(&mut ws, json!([{ "sexpr": footprint_with_mpn() }]));
    let fp = pasted[0].clone();
    // The pasted footprint's reference is taken on this board, so it goes by UUID.
    let mpn = field(&ws, &fp, "MPN");
    let visible = |ws: &Workspace| match ws.documents()[0].board.item(&key(&mpn)) {
        Some(BoardItem::Field(f)) => f.text.text.visible,
        _ => panic!("the field is gone"),
    };
    assert!(visible(&ws));
    let before = state(&ws);
    let fields = |ws: &Workspace| match ws.documents()[0].board.item(&key(&fp)) {
        Some(BoardItem::Footprint(f)) => f.fields.clone(),
        _ => panic!("no footprint"),
    };
    let listed = fields(&ws);

    // As KiCad's commit does for a removed field: it stays, hidden, and the footprint changed.
    let (result, set) = delete(&mut ws, &[&mpn]).unwrap();
    assert_eq!(result["revision"], 2);
    let changed = result["changed"].as_array().unwrap();
    assert_eq!(changed.len(), 1, "{result}");
    assert_eq!(changed[0]["id"], fp);
    assert_eq!(changed[0]["deleted"], false);
    let text = set
        .items
        .iter()
        .find(|i| i.id == fp && !i.deleted)
        .and_then(|i| i.sexpr.clone())
        .unwrap();
    let at = text.find("(property \"MPN\"").unwrap();
    let property = &text[at..at + text[at..].find("(effects").unwrap()];
    assert!(property.contains("(hide yes)"), "{property}");
    assert!(!visible(&ws));
    assert_eq!(fields(&ws), listed);
    // Hidden already, it is no change.
    let (again, _) = execute(
        &mut ws,
        command(json!({"command": "delete_items", "ids": [mpn]})),
    )
    .unwrap();
    assert_eq!(again["revision"], 2);
    undo(&mut ws);
    assert!(visible(&ws));
    assert_eq!(state(&ws), before);
    redo(&mut ws);
    assert!(!visible(&ws));
}

fn remove_fields(ids: &[&str]) -> Command {
    command(json!({"command": "delete_items", "ids": ids, "remove_fields": true}))
}

#[test]
fn remove_fields_takes_a_user_field_off_its_footprint_and_undo_restores_it() {
    let mut ws = opened("remove_fields_takes_a_user_field_off_its_footprint");
    let fp = add(&mut ws, json!([{ "sexpr": footprint_with_mpn() }]))[0].clone();
    let mpn = field(&ws, &fp, "MPN");
    let item = ws.documents()[0].board.item(&key(&mpn)).cloned();
    let before = state(&ws);

    let (result, set) = execute(&mut ws, remove_fields(&[&mpn])).unwrap();
    assert_eq!(result["revision"], 2);
    let changed = result["changed"].as_array().unwrap();
    let footprint = changed.iter().find(|c| c["id"] == fp).unwrap();
    assert_eq!(footprint["deleted"], false);
    assert!(!exists(&ws, &mpn));
    let text = set
        .expect("a change set")
        .items
        .into_iter()
        .find(|i| i.id == fp)
        .and_then(|i| i.sexpr)
        .unwrap();
    assert!(!text.contains("(property \"MPN\""), "{text}");
    let saved = lf_pcb_io::save_board(&ws.documents()[0].board).unwrap();
    assert!(!saved.contains("(property \"MPN\""));

    undo(&mut ws);
    assert_eq!(ws.documents()[0].board.item(&key(&mpn)).cloned(), item);
    assert_eq!(state(&ws), before);
    redo(&mut ws);
    assert!(!exists(&ws, &mpn));
}

#[test]
fn remove_fields_takes_a_hidden_field_and_frees_its_name_within_a_batch() {
    let mut ws = opened("remove_fields_takes_a_hidden_field");
    let fp = add(&mut ws, json!([{ "sexpr": footprint_with_mpn() }]))[0].clone();
    let mpn = field(&ws, &fp, "MPN");
    execute(
        &mut ws,
        command(json!({"command": "delete_items", "ids": [mpn]})),
    )
    .unwrap();
    run(
        &mut ws,
        command(json!({"command": "batch", "commands": [
            {"command": "delete_items", "ids": [mpn], "remove_fields": true},
            {"command": "add_items", "items": [
                {"kind": "field", "parent": fp, "properties": {"Name": "MPN", "Text": "new"}},
            ]},
        ]})),
    )
    .unwrap();
    assert!(!exists(&ws, &mpn));
    assert_ne!(field(&ws, &fp, "MPN"), mpn);
}

#[test]
fn remove_fields_refuses_a_mandatory_field_and_leaves_other_ids_as_they_were() {
    let mut ws = opened("remove_fields_refuses_a_mandatory_field");
    let before = state(&ws);
    for name in ["Reference", "Value", "Datasheet", "Description"] {
        let id = field(&ws, "U1", name);
        let error = execute(&mut ws, remove_fields(&[&id]))
            .map(|(v, _)| v)
            .unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidArgument);
        assert!(
            error.message.contains("The first 4 fields are mandatory."),
            "{}",
            error.message
        );
    }
    assert_eq!(state(&ws), before);
    let track = first_track(&ws).0;
    execute(&mut ws, remove_fields(&[&track])).unwrap();
    assert!(!exists(&ws, &track));
}

#[test]
fn reference_field_cant_be_deleted() {
    let mut ws = opened("reference_field_cant_be_deleted");
    let before = state(&ws);
    let track = first_track(&ws).0;
    // KiCad's mandatory fields, as `PCB_FIELD::IsMandatory` names them.
    for name in ["Reference", "Value", "Datasheet", "Description"] {
        let id = field(&ws, "U1", name);
        assert_error(
            delete(&mut ws, &[&track, &id]),
            ErrorCode::InvalidArgument,
            &[&id, name],
        );
    }
    assert_eq!(state(&ws), before, "nothing was deleted");
    assert_eq!(revision(&ws), 0);

    // Named with its own footprint, a mandatory field goes with it, as KiCad deletes the
    // footprint.
    let reference = field(&ws, "U1", "Reference");
    let (fp, _) = footprint(&ws, "U1");
    delete(&mut ws, &[&reference, "U1"]).unwrap();
    assert!(!exists(&ws, &fp.to_string()) && !exists(&ws, &reference));
    undo(&mut ws);
    assert_eq!(state(&ws), before);
}

#[test]
fn pointed_at_items_restore_exactly() {
    let mut ws = opened("pointed_at_items_restore_exactly");
    let line = |id: &str, y: f64| {
        format!(
            "(gr_line (start 100 {y}) (end 110 {y}) (stroke (width 0.1) (type solid)) \
             (layer \"F.SilkS\") (uuid \"{id}\"))"
        )
    };
    let (a, b, c) = (
        "aaaaaaaa-0000-4000-8000-000000000001",
        "aaaaaaaa-0000-4000-8000-000000000002",
        "aaaaaaaa-0000-4000-8000-000000000003",
    );
    let group = format!(
        "(group \"three\" (uuid \"aaaaaaaa-0000-4000-8000-000000000004\") \
         (members \"{a}\" \"{b}\" \"{c}\"))"
    );
    let ids = add(
        &mut ws,
        json!([{"sexpr": line(a, 80.0)}, {"sexpr": line(b, 82.0)}, {"sexpr": line(c, 84.0)}, {"sexpr": group}]),
    );
    let members = |ws: &Workspace| match ws.documents()[0].board.item(&key(&ids[3])) {
        Some(BoardItem::Group(g)) => g.members.clone(),
        _ => panic!("no group"),
    };
    let all: Vec<ItemId> = ids[..3].iter().map(|i| key(i)).collect();
    assert_eq!(members(&ws), all);

    // A group member: the group loses it and the undo puts it back in its place.
    let before = state(&ws);
    let (_, set) = delete(&mut ws, &[&ids[1]]).unwrap();
    assert_eq!(members(&ws), [all[0], all[2]]);
    assert!(set.items.iter().any(|i| i.id == ids[3] && !i.deleted));
    undo(&mut ws);
    assert_eq!(members(&ws), all);
    assert_eq!(state(&ws), before);

    // Every member: the group stays, empty, as in KiCad's commit, and a save leaves it out.
    delete(&mut ws, &[&ids[0], &ids[1], &ids[2]]).unwrap();
    assert!(exists(&ws, &ids[3]));
    assert!(members(&ws).is_empty());
    assert!(!state(&ws).0.contains("\"three\""));
    undo(&mut ws);
    assert_eq!(state(&ws), before);

    // The group itself goes without its members, as the API's `DeleteItems` removes it.
    delete(&mut ws, &[&ids[3]]).unwrap();
    assert!(!exists(&ws, &ids[3]));
    assert!(ids[..3].iter().all(|i| exists(&ws, i)));
    undo(&mut ws);
    assert_eq!(state(&ws), before);

    // A footprint in a group.
    let source = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad/demos/ecc83/ecc83-pp.kicad_pcb"),
    )
    .unwrap();
    let start = source.find("\t(footprint \"Footprints:C_Disc").unwrap();
    let end = start + source[start..].find("\n\t)\n").unwrap() + 3;
    let fp_text = &source[start..end];
    let fp_uuid = "00000000-0000-0000-0000-000054a581ea";
    assert!(fp_text.contains(fp_uuid));
    let d = "aaaaaaaa-0000-4000-8000-000000000005";
    let pair = format!(
        "(group \"pair\" (uuid \"aaaaaaaa-0000-4000-8000-000000000006\") \
         (members \"{fp_uuid}\" \"{d}\"))"
    );
    let ids = add(
        &mut ws,
        json!([{"sexpr": fp_text}, {"sexpr": line(d, 90.0)}, {"sexpr": pair}]),
    );
    let before = state(&ws);
    delete(&mut ws, &[&ids[0]]).unwrap();
    assert!(!exists(&ws, &ids[0]));
    match ws.documents()[0].board.item(&key(&ids[2])) {
        Some(BoardItem::Group(g)) => assert_eq!(g.members, [key(&ids[1])]),
        _ => panic!("no group"),
    }
    undo(&mut ws);
    assert_eq!(state(&ws), before);

    // A constraint's item: the constraint keeps naming it, as KiCad leaves it.
    let e = "aaaaaaaa-0000-4000-8000-000000000007";
    let constraint = format!(
        "(constraint (type horizontal) (uuid \"aaaaaaaa-0000-4000-8000-000000000008\") \
         (members (member \"{e}\" whole)))"
    );
    let ids = add(
        &mut ws,
        json!([{"sexpr": line(e, 95.0)}, {"sexpr": constraint}]),
    );
    let constraint_before = ws.documents()[0].board.item(&key(&ids[1])).cloned();
    let before = state(&ws);
    let (_, set) = delete(&mut ws, &[&ids[0]]).unwrap();
    assert!(!exists(&ws, &ids[0]));
    assert_eq!(
        ws.documents()[0].board.item(&key(&ids[1])).cloned(),
        constraint_before
    );
    assert!(
        set.items.iter().all(|i| i.id != ids[1]),
        "the constraint didn't change"
    );
    assert!(
        state(&ws).0.contains(&ids[0]),
        "the saved constraint still names it"
    );
    undo(&mut ws);
    assert_eq!(state(&ws), before);
    redo(&mut ws);
    undo(&mut ws);
    assert_eq!(state(&ws), before);

    // A pad from the middle of its footprint's list goes back to its place.
    let (_, pads) = footprint(&ws, "U1");
    assert!(pads.len() > 4);
    let before = state(&ws);
    delete(&mut ws, &["U1.4"]).unwrap();
    assert_eq!(footprint(&ws, "U1").1.len(), pads.len() - 1);
    undo(&mut ws);
    assert_eq!(footprint(&ws, "U1").1, pads);
    assert_eq!(state(&ws), before);

    // A net's last pad: the net stays, as in KiCad until cleanup.
    let board = &ws.documents()[0].board;
    let mut on_net: HashMap<String, Vec<ItemId>> = HashMap::new();
    for (id, item) in board.items() {
        if let Some(net) = item.net().filter(|n| !n.is_empty()) {
            on_net.entry(net.to_string()).or_default().push(*id);
        }
    }
    let (net, pad) = on_net
        .iter()
        .find_map(|(net, ids)| match ids.as_slice() {
            [one] if matches!(board.item(one), Some(BoardItem::Pad(_))) => {
                Some((net.clone(), one.to_string()))
            }
            _ => None,
        })
        .expect("a net with one pad");
    let before = state(&ws);
    let (_, set) = delete(&mut ws, &[&pad]).unwrap();
    assert!(set.nets_removed.is_empty());
    assert!(ws.documents()[0].board.find_net(&net).is_some());
    undo(&mut ws);
    assert_eq!(state(&ws), before);
}

#[test]
fn generators_go_as_kicad_removes_them() {
    let mut ws = opened("generators_go_as_kicad_removes_them");
    let via = "(via (at 100 80) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"B.Cu\") \
               (uuid \"abababab-0000-4000-8000-000000000001\"))";
    let stack = "(generated (uuid \"abababab-0000-4000-8000-000000000002\") \
                 (type via_stack) (name \"Via Stack\") (layer \"F.Cu\") \
                 (members \"abababab-0000-4000-8000-000000000001\"))";
    let ids = add(&mut ws, json!([{"sexpr": via}, {"sexpr": stack}]));
    let before = state(&ws);
    // `PCB_VIA_STACK::Remove` takes its vias with it.
    delete(&mut ws, &[&ids[1]]).unwrap();
    assert!(!exists(&ws, &ids[0]) && !exists(&ws, &ids[1]));
    undo(&mut ws);
    assert_eq!(state(&ws), before);

    // One via of a stack of two: the stack keeps the other, and the undo restores it exactly.
    let via = |n: u8, x: f64| {
        format!(
            "(via (at {x} 85) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"B.Cu\") \
             (uuid \"abababab-0000-4000-8000-0000000000{n:02}\"))"
        )
    };
    let two = "(generated (uuid \"abababab-0000-4000-8000-000000000012\") \
               (type via_stack) (name \"Via Stack\") (layer \"F.Cu\") \
               (members \"abababab-0000-4000-8000-000000000010\" \
               \"abababab-0000-4000-8000-000000000011\"))";
    let ids = add(
        &mut ws,
        json!([{"sexpr": via(10, 100.0)}, {"sexpr": via(11, 102.0)}, {"sexpr": two}]),
    );
    let before = state(&ws);
    delete(&mut ws, &[&ids[0]]).unwrap();
    match ws.documents()[0].board.item(&key(&ids[2])) {
        Some(BoardItem::Generator(g)) => assert_eq!(g.members, [key(&ids[1])]),
        _ => panic!("no generator"),
    }
    undo(&mut ws);
    assert_eq!(state(&ws), before);

    // Deleting a stack's last vias takes the stack too, as a microvia stack `RequiresMembers`;
    // an undo puts all three back.
    delete(&mut ws, &[&ids[0], &ids[1]]).unwrap();
    assert!(!ids.iter().any(|id| exists(&ws, id)));
    undo(&mut ws);
    assert_eq!(state(&ws), before);

    // Via stitching doesn't require members: deleting its last via leaves it.
    let stitch = "(generated (uuid \"abababab-0000-4000-8000-000000000022\") \
                  (type via_stitch) (name \"Via Stitching\") (layer \"F.Cu\") \
                  (members \"abababab-0000-4000-8000-000000000020\"))";
    let ids = add(
        &mut ws,
        json!([{"sexpr": via(20, 104.0)}, {"sexpr": stitch}]),
    );
    delete(&mut ws, &[&ids[0]]).unwrap();
    assert!(!exists(&ws, &ids[0]) && exists(&ws, &ids[1]));

    // A tuning pattern's removal puts its tracks back on their baseline through the router.
    let track = "(segment (start 100 90) (end 110 90) (width 0.25) (layer \"F.Cu\") \
                 (uuid \"abababab-0000-4000-8000-000000000003\"))";
    let pattern = "(generated (uuid \"abababab-0000-4000-8000-000000000004\") \
                   (type tuning_pattern) (name \"Tuning Pattern\") (layer \"F.Cu\") \
                   (members \"abababab-0000-4000-8000-000000000003\"))";
    let ids = add(&mut ws, json!([{"sexpr": track}, {"sexpr": pattern}]));
    assert_error(
        delete(&mut ws, &[&ids[1]]),
        ErrorCode::Unsupported,
        &["tuning pattern"],
    );
    assert!(exists(&ws, &ids[1]));

    // Deleting its last track takes the pattern too, as `BOARD_COMMIT::Push` removes a
    // generator that `RequiresMembers` and has none; an undo puts both back.
    let before = state(&ws);
    delete(&mut ws, &[&ids[0]]).unwrap();
    assert!(!exists(&ws, &ids[0]) && !exists(&ws, &ids[1]));
    undo(&mut ws);
    assert_eq!(state(&ws), before);
}

/// `BOARD_COMMIT::Push` removes a generator that `RequiresMembers` and has none on every
/// commit: a board read with a tuning pattern whose members are all missing loses it on its
/// next edit of any kind,
/// and an undo puts it back where it was.
#[test]
fn an_empty_tuning_pattern_goes_on_the_next_commit() {
    let dir = scratch("an_empty_tuning_pattern_goes_on_the_next_commit");
    let path = dir.join(format!("{DEMO}.kicad_pcb"));
    let text = std::fs::read_to_string(&path).unwrap();
    let pattern = "\t(generated\n\t\t(uuid \"abababab-0000-4000-8000-0000000000aa\")\n\
                   \t\t(type tuning_pattern)\n\t\t(name \"Tuning Pattern\")\n\
                   \t\t(layer \"F.Cu\")\n\t\t(members \"abababab-0000-4000-8000-0000000000bb\")\n\t)\n";
    // Before the first track, so the pattern isn't the board's last item.
    let at = text.find("\t(segment").unwrap();
    std::fs::write(&path, format!("{}{pattern}{}", &text[..at], &text[at..])).unwrap();
    let mut ws = Workspace::new(dir);
    run(
        &mut ws,
        Command::OpenBoard {
            path: format!("{DEMO}.kicad_pcb"),
        },
    )
    .unwrap();
    let id = "abababab-0000-4000-8000-0000000000aa";
    // `resolveGroups` skips a member the board lacks, so the pattern reads in empty. (One the
    // file gives no members at all, `parseGENERATOR` drops as a ghost.)
    assert!(exists(&ws, id), "the reader keeps the tuning pattern");
    let before = state(&ws);

    // An edit that has nothing to do with the pattern.
    let (track, _) = first_track(&ws);
    run(
        &mut ws,
        command(json!({"command": "set_properties", "ids": [track], "properties": {"Width": 0.3}})),
    )
    .unwrap();
    assert!(!exists(&ws, id));
    undo(&mut ws);
    assert_eq!(state(&ws), before);
    redo(&mut ws);
    assert!(!exists(&ws, id));
}

/// The same pattern, with the edit, its undo and its redo all made while the query index is
/// still being built. The index catches up on the IDs those three named, which name the
/// pattern three times, and the pattern, last in the visit order, is off the board: it leaves
/// the order once.
#[test]
fn an_empty_tuning_pattern_dropped_while_the_index_builds_leaves_it_once() {
    let dir = scratch("an_empty_tuning_pattern_dropped_while_the_index_builds");
    let path = dir.join(format!("{DEMO}.kicad_pcb"));
    let text = std::fs::read_to_string(&path).unwrap();
    let pattern = "\t(generated\n\t\t(uuid \"abababab-0000-4000-8000-0000000000aa\")\n\
                   \t\t(type tuning_pattern)\n\t\t(name \"Tuning Pattern\")\n\
                   \t\t(layer \"F.Cu\")\n\t\t(members \"abababab-0000-4000-8000-0000000000bb\")\n\t)\n";
    let at = text.find("\t(segment").unwrap();
    std::fs::write(&path, format!("{}{pattern}{}", &text[..at], &text[at..])).unwrap();
    let (release, held) = std::sync::mpsc::channel::<()>();
    let mut doc = lf_api::Document::open_with_index_hook(
        &path,
        format!("{DEMO}.kicad_pcb"),
        Box::new(move || {
            let _ = held.recv();
        }),
    )
    .unwrap();
    let agent = || Origin::Agent {
        client: "test".into(),
    };
    let id = key("abababab-0000-4000-8000-0000000000aa");
    let track = doc
        .board
        .children
        .iter()
        .find_map(|c| match c {
            BoardChild::Item(k) if matches!(doc.board.item(k), Some(BoardItem::Track(_))) => {
                Some(k.to_string())
            }
            _ => None,
        })
        .unwrap();
    let edit = json!({"command": "set_properties", "ids": [track], "properties": {"Width": 0.3}});
    doc.execute(Envelope::new(command(edit)), agent()).unwrap();
    doc.execute(Envelope::new(Command::Undo), agent()).unwrap();
    doc.execute(Envelope::new(Command::Redo), agent()).unwrap();
    assert!(doc.board.item(&id).is_none());
    assert!(!doc.query_index_ready());
    release.send(()).unwrap();

    let q = lf_inspect::Query {
        limit: Some(10_000),
        ..lf_inspect::Query::default()
    };
    let frame = lf_inspect::frame::Frame::default().resolve(&doc.board);
    let ids = |found: lf_inspect::Found| -> Vec<String> {
        found.items.into_iter().map(|i| i.id).collect()
    };
    let caught_up = ids(doc.inspector().find(&doc.board, &q, &frame).unwrap());
    let fresh = lf_inspect::Inspector::new(&doc.board, Default::default());
    assert_eq!(caught_up, ids(fresh.find(&doc.board, &q, &frame).unwrap()));
}

#[test]
fn locked_needs_include_locked() {
    let mut ws = opened("locked_needs_include_locked");
    let (track, _) = first_track(&ws);
    run(
        &mut ws,
        command(
            json!({"command": "set_properties", "ids": [track], "properties": {"Locked": true}}),
        ),
    )
    .unwrap();
    let other = {
        let board = &ws.documents()[0].board;
        board
            .items()
            .find_map(|(id, item)| {
                (matches!(item, BoardItem::Track(_)) && id.to_string() != track)
                    .then(|| id.to_string())
            })
            .unwrap()
    };
    assert_error(
        delete(&mut ws, &[&other, &track]),
        ErrorCode::InvalidArgument,
        &[&track, "locked", "unlock it first", "include_locked"],
    );
    assert!(exists(&ws, &track) && exists(&ws, &other));
    let (result, _) = execute(
        &mut ws,
        command(json!({"command": "delete_items", "ids": [track], "include_locked": true})),
    )
    .unwrap();
    assert!(!exists(&ws, &track), "{result}");

    // A pad of a locked footprint is locked too (`PAD::IsLocked` asks its footprint).
    run(
        &mut ws,
        command(
            json!({"command": "set_properties", "ids": ["U1"], "properties": {"Locked": true}}),
        ),
    )
    .unwrap();
    assert_error(
        delete(&mut ws, &["U1.1"]),
        ErrorCode::InvalidArgument,
        &["U1.1", "locked"],
    );
    assert_error(
        delete(&mut ws, &["U1"]),
        ErrorCode::InvalidArgument,
        &["U1", "locked"],
    );
    // A field or a drawing of a locked footprint isn't: `BOARD_ITEM::IsLocked` doesn't ask the
    // footprint.
    let locked = add(&mut ws, json!([{ "sexpr": footprint_with_mpn() }]))[0].clone();
    let mpn = field(&ws, &locked, "MPN");
    let drawing = match ws.documents()[0].board.item(&key(&locked)) {
        Some(BoardItem::Footprint(fp)) => fp.drawings[0].to_string(),
        _ => panic!("{locked} is not a footprint"),
    };
    run(
        &mut ws,
        command(
            json!({"command": "set_properties", "ids": [locked], "properties": {"Locked": true}}),
        ),
    )
    .unwrap();
    delete(&mut ws, &[&mpn]).unwrap();
    delete(&mut ws, &[&drawing]).unwrap();
    assert!(!exists(&ws, &drawing));
}

#[test]
fn delete_items_goes_in_a_batch() {
    let mut ws = opened("delete_items_goes_in_a_batch");
    let (track, at) = first_track(&ws);
    let before = state(&ws);
    let batch = |steps: Value| command(json!({"command": "batch", "commands": steps}));
    let result = run(
        &mut ws,
        batch(json!([
            {"command": "set_properties", "ids": [track], "properties": {"Width": 0.9}},
            {"command": "delete_items", "ids": [track]},
            {"command": "move_footprint", "id": "U1", "x": 120.0, "y": 80.0},
        ])),
    )
    .unwrap();
    assert_eq!(result["revision"], 1);
    assert!(!exists(&ws, &track));
    undo(&mut ws);
    assert_eq!(
        state(&ws),
        before,
        "one undo step takes back the whole batch"
    );
    assert_eq!(
        ws.documents()[0].board.children[at],
        BoardChild::Item(key(&track))
    );

    // A batch that fails after a delete leaves the board as it was, in its order.
    let e = run(
        &mut ws,
        batch(json!([
            {"command": "delete_items", "ids": [track]},
            {"command": "delete_items", "ids": [track]},
        ])),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::BatchFailed, "{e:?}");
    assert_eq!(state(&ws), before);
}

#[test]
fn a_mandatory_field_with_only_its_group_named_is_refused() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-delete-items/a_mandatory_field_with_only_its_group_named");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/downgrade/regressions/group_placement");
    std::fs::copy(
        source.join("group_placement.kicad_pcb"),
        dir.join("group_placement.kicad_pcb"),
    )
    .unwrap();
    let mut ws = Workspace::new(dir);
    run(
        &mut ws,
        Command::OpenBoard {
            path: "group_placement.kicad_pcb".into(),
        },
    )
    .unwrap();
    // A group that holds a footprint, and that footprint's Reference field.
    let (group, reference) = {
        let board = &ws.documents()[0].board;
        board
            .items()
            .find_map(|(id, item)| {
                let BoardItem::Group(g) = item else {
                    return None;
                };
                g.members.iter().find_map(|m| match board.item(m) {
                    Some(BoardItem::Footprint(fp)) => {
                        let field = fp.fields.iter().find(|f| {
                            matches!(board.item(f), Some(BoardItem::Field(f)) if f.name() == "Reference")
                        })?;
                        Some((id.to_string(), field.to_string()))
                    }
                    _ => None,
                })
            })
            .expect("a group holding a footprint")
    };
    // A group goes without its members, so the field's footprint isn't deleted with it, and a
    // mandatory field is refused on its own, as the API refuses it.
    assert_error(
        delete(&mut ws, &[&group, &reference]),
        ErrorCode::InvalidArgument,
        &["field, which every footprint keeps"],
    );
    assert_eq!(revision(&ws), 0);
}

/// A footprint of the kitchen-sink board holds a constraint naming a member the file lacks.
/// Deleting the footprint and undoing puts it back, constraint and all, and so does a batch
/// refused after the delete.
#[test]
fn a_footprint_whose_constraint_names_nothing_comes_back() {
    const FOOTPRINT: &str = "c5b4b2f5-3ec9-48de-8d18-9b8e5fe05695";
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-delete/constraint-names-nothing");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(&source, dir.join("api_kitchen_sink.kicad_pcb")).unwrap();
    let mut ws = Workspace::new(&dir);
    run(
        &mut ws,
        Command::OpenBoard {
            path: "api_kitchen_sink.kicad_pcb".into(),
        },
    )
    .unwrap();
    // The footprint and every item it owns, as the board holds them.
    let held = |ws: &Workspace| -> Vec<(ItemId, BoardItem)> {
        let board = &ws.documents()[0].board;
        let key = Kiid::parse(FOOTPRINT).unwrap();
        let mut ids = vec![key];
        if let Some(BoardItem::Footprint(fp)) = board.item(&key) {
            ids.extend(fp.constraints.iter().chain(&fp.pads).chain(&fp.drawings));
        }
        ids.iter()
            .filter_map(|id| board.item(id).map(|item| (*id, item.clone())))
            .collect()
    };
    let before = held(&ws);
    assert!(before.len() > 1);
    delete(&mut ws, &[FOOTPRINT]).unwrap();
    run(&mut ws, Command::Undo).unwrap();
    assert_eq!(held(&ws), before);
    let e = run(
        &mut ws,
        command(json!({"command": "batch", "commands": [
            {"command": "delete_items", "ids": [FOOTPRINT]},
            {"command": "delete_items", "ids": ["NOPE99"]},
        ]})),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::BatchFailed, "{e:?}");
    assert_eq!(held(&ws), before);
}
