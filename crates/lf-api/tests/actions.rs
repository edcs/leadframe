// Ported from KiCad: none (Leadframe's public command interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `move_items`, `move_items_to`, `rotate_items`, `flip_items` and `mirror_items`.

#![cfg(not(target_arch = "wasm32"))]

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use lf_api::{ApiError, ChangeSet, Command, Envelope, ErrorCode, Workspace};
use lf_board::{Board, BoardItem, ItemId, PcbLayerId};
use lf_commit::Origin;
use serde_json::{Value, json};

const DEMO: &str = "pic_programmer";
/// The demo's ground zone on B.Cu.
const ZONE: &str = "00000000-0000-0000-0000-00005b22134f";

/// A fresh directory under `target/tmp` holding a copy of `file` from `src`.
fn scratch(name: &str, src: &Path, files: &[String]) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-actions")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for file in files {
        std::fs::copy(src.join(file), dir.join(file)).unwrap();
    }
    dir
}

fn open(name: &str, src: &str, stem: &str) -> Workspace {
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(src);
    let file = format!("{stem}.kicad_pcb");
    let dir = scratch(name, &src, std::slice::from_ref(&file));
    let mut ws = Workspace::new(dir);
    run(&mut ws, json!({"command": "open_board", "path": file})).unwrap();
    ws
}

/// The demo board, without its project.
fn demo(name: &str) -> Workspace {
    open(name, "vendor/kicad/demos/pic_programmer", DEMO)
}

/// The demo board with `extra` items added to the end of its file.
fn demo_with(name: &str, extra: &str) -> Workspace {
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer")
        .join(format!("{DEMO}.kicad_pcb"));
    let text = std::fs::read_to_string(src).unwrap();
    let end = text.trim_end().rfind(')').unwrap();
    let dir = scratch(name, Path::new("."), &[]);
    let file = format!("{DEMO}.kicad_pcb");
    std::fs::write(dir.join(&file), format!("{}{extra}\n)\n", &text[..end])).unwrap();
    let mut ws = Workspace::new(dir);
    run(&mut ws, json!({"command": "open_board", "path": file})).unwrap();
    ws
}

/// A rectangle and an axis-aligned four-sided polygon in the group "Shapes", whose lock is
/// `locked`, with the first demo track given `track_locked`.
const RECT: &str = "a0000000-0000-4000-8000-000000000001";
const POLY: &str = "a0000000-0000-4000-8000-000000000002";
const SHAPES: &str = "a0000000-0000-4000-8000-000000000003";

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

/// A board whose groups hold footprints and filled zones.
fn groups(name: &str) -> Workspace {
    open(
        name,
        "vendor/kicad/qa/data/downgrade/regressions/group_placement",
        "group_placement",
    )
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

fn board(ws: &Workspace) -> &Board {
    &ws.documents()[0].board
}

/// Whether two boards hold the same items.
fn same(a: &Board, b: &Board) -> bool {
    let items = |board: &Board| -> HashMap<ItemId, BoardItem> {
        board.items().map(|(k, i)| (*k, i.clone())).collect()
    };
    items(a) == items(b)
}

/// A footprint's summary, by reference.
fn footprint(ws: &mut Workspace, reference: &str) -> Value {
    let list = run(ws, json!({"command": "list_footprints"})).unwrap();
    list["footprints"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["reference"] == reference)
        .unwrap_or_else(|| panic!("no {reference}"))
        .clone()
}

fn position(fp: &Value) -> (f64, f64) {
    (
        fp["position_mm"]["x"].as_f64().unwrap(),
        fp["position_mm"]["y"].as_f64().unwrap(),
    )
}

/// The centre of the box around the footprints' boxes, in nanometres, rounded as KiCad's
/// `BOX2I::Centre` rounds.
fn box_centre(fps: &[&Value]) -> (i64, i64) {
    let nm = |v: &Value| (v.as_f64().unwrap() * 1e6).round() as i64;
    let x0 = fps
        .iter()
        .map(|f| nm(&f["bbox_mm"]["x_min"]))
        .min()
        .unwrap();
    let y0 = fps
        .iter()
        .map(|f| nm(&f["bbox_mm"]["y_min"]))
        .min()
        .unwrap();
    let x1 = fps
        .iter()
        .map(|f| nm(&f["bbox_mm"]["x_max"]))
        .max()
        .unwrap();
    let y1 = fps
        .iter()
        .map(|f| nm(&f["bbox_mm"]["y_max"]))
        .max()
        .unwrap();
    (x0 + (x1 - x0) / 2, y0 + (y1 - y0) / 2)
}

/// `p` turned a quarter turn counter-clockwise on screen (Y down) about `c`, in millimetres.
fn quarter_turn(p: (f64, f64), c: (f64, f64)) -> (f64, f64) {
    let (dx, dy) = (p.0 - c.0, p.1 - c.1);
    (c.0 + dy, c.1 - dx)
}

fn close(a: (f64, f64), b: (f64, f64)) {
    assert!(
        (a.0 - b.0).abs() < 1e-6 && (a.1 - b.1).abs() < 1e-6,
        "{a:?} is not {b:?}"
    );
}

fn first_track(ws: &Workspace) -> ItemId {
    board(ws)
        .items()
        .find(|(_, item)| matches!(item, BoardItem::Track(_)))
        .map(|(id, _)| *id)
        .expect("a track")
}

/// Two footprints turn a quarter turn about the centre of their box, as the edit tool turns a
/// selection of several items; one undo puts both back.
#[test]
fn rotate_selection_turns_about_kicads_centre() {
    let mut ws = demo("rotate_selection");
    let (r20, r21) = (footprint(&mut ws, "R20"), footprint(&mut ws, "R21"));
    let (cx, cy) = box_centre(&[&r20, &r21]);
    let centre = (cx as f64 / 1e6, cy as f64 / 1e6);
    let before = board(&ws).clone();
    let result = run(
        &mut ws,
        json!({"command": "rotate_items", "ids": ["R20", "R21"], "angle": 90}),
    )
    .unwrap();
    assert_eq!(result["revision"], 1);
    for (old, reference) in [(&r20, "R20"), (&r21, "R21")] {
        let new = footprint(&mut ws, reference);
        close(position(&new), quarter_turn(position(old), centre));
        let turned =
            (old["rotation_deg"].as_f64().unwrap() + 90.0 + 180.0).rem_euclid(360.0) - 180.0;
        let got = new["rotation_deg"].as_f64().unwrap();
        assert!(
            (got - turned).abs() < 1e-9 || (got.abs() - 180.0).abs() < 1e-9,
            "{reference}: {got} is not {turned}"
        );
    }
    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert!(same(board(&ws), &before), "undo puts both back");
}

/// A locked footprint among others refuses the whole call, naming it, and nothing turns. With
/// `include_locked` both turn, as one undo step.
#[test]
fn locked_item_in_a_selection_refuses_the_whole_call() {
    let mut ws = demo("locked_selection");
    run(
        &mut ws,
        json!({"command": "set_properties", "ids": ["R21"], "properties": {"Locked": true}}),
    )
    .unwrap();
    let before = board(&ws).clone();
    for command in [
        json!({"command": "rotate_items", "ids": ["R20", "R21"], "angle": 90}),
        json!({"command": "move_items", "ids": ["R20", "R21"], "dx": 1, "dy": 0}),
        json!({"command": "flip_items", "ids": ["R20", "R21"]}),
        json!({"command": "mirror_items", "ids": ["R20", "R21"], "direction": "vertical"}),
    ] {
        let e = run(&mut ws, command.clone()).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{command}");
        assert!(
            e.message.contains("R21") && e.message.contains("locked"),
            "{e:?}"
        );
        assert!(same(board(&ws), &before), "{command}: nothing changes");
    }
    // A pad of a locked footprint is refused as locked too.
    let e = run(
        &mut ws,
        json!({"command": "move_items", "ids": ["R21.1"], "dx": 1, "dy": 0}),
    )
    .unwrap_err();
    assert!(e.message.contains("locked"), "{e:?}");

    let r20 = footprint(&mut ws, "R20");
    let r21 = footprint(&mut ws, "R21");
    let result = run(
        &mut ws,
        json!({"command": "rotate_items", "ids": ["R20", "R21"], "angle": 90, "include_locked": true}),
    )
    .unwrap();
    assert_eq!(result["revision"], 2);
    assert_ne!(position(&footprint(&mut ws, "R20")), position(&r20));
    assert_ne!(position(&footprint(&mut ws, "R21")), position(&r21));
    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert!(same(board(&ws), &before), "one undo step");
}

/// A group named with one of its own members moves, turns or flips that member once, as the
/// group carries it.
#[test]
fn group_and_its_member_move_once() {
    let ws = groups("group_member_once");
    let (group, member) = {
        let b = board(&ws);
        let (group, g) = b
            .items()
            .find_map(|(id, item)| match item {
                BoardItem::Group(g) if g.name == "SourceB" => Some((*id, g.clone())),
                _ => None,
            })
            .expect("SourceB");
        let member = g
            .members
            .iter()
            .copied()
            .find(|m| matches!(b.item(m), Some(BoardItem::Footprint(_))))
            .expect("a footprint in SourceB");
        (group, member)
    };
    let (g, m) = (group.to_string(), member.to_string());
    for (name, both, alone) in [
        (
            "move",
            json!({"command": "move_items", "ids": [g, m], "dx": 2, "dy": 1}),
            json!({"command": "move_items", "ids": [g], "dx": 2, "dy": 1}),
        ),
        (
            "rotate",
            json!({"command": "rotate_items", "ids": [g, m], "angle": 90}),
            json!({"command": "rotate_items", "ids": [g], "angle": 90}),
        ),
        (
            "flip",
            json!({"command": "flip_items", "ids": [m, g]}),
            json!({"command": "flip_items", "ids": [g]}),
        ),
    ] {
        let mut a = groups(&format!("group_member_once_{name}_both"));
        let mut b = groups(&format!("group_member_once_{name}_alone"));
        run(&mut a, both).unwrap();
        run(&mut b, alone).unwrap();
        assert!(
            same(board(&a), board(&b)),
            "{name}: naming the member too changes nothing"
        );
        assert!(!same(board(&a), board(&ws)), "{name}: something changed");
    }

    // A shape member is normalised when named on its own, so naming it with its group must
    // leave it as the group carries it.
    for (name, both, alone) in [
        (
            "rotate",
            json!({"command": "rotate_items", "ids": [SHAPES, RECT, POLY], "angle": 90, "grid": 0.1}),
            json!({"command": "rotate_items", "ids": [SHAPES], "angle": 90, "grid": 0.1}),
        ),
        (
            "flip",
            json!({"command": "flip_items", "ids": [RECT, SHAPES, POLY]}),
            json!({"command": "flip_items", "ids": [SHAPES]}),
        ),
        (
            "mirror",
            json!({"command": "mirror_items", "ids": [SHAPES, POLY], "direction": "horizontal"}),
            json!({"command": "mirror_items", "ids": [SHAPES], "direction": "horizontal"}),
        ),
    ] {
        let mut a = demo_with(&format!("group_shape_{name}_both"), &shapes_group(false));
        let mut b = demo_with(&format!("group_shape_{name}_alone"), &shapes_group(false));
        let before = board(&a).clone();
        run(&mut a, both).unwrap();
        run(&mut b, alone).unwrap();
        assert!(
            same(board(&a), board(&b)),
            "{name}: naming the shapes too changes nothing"
        );
        assert!(!same(board(&a), &before), "{name}: something changed");
    }
}

/// A lone rectangular text box flips about the middle of its box, as KiCad's flip treats it as
/// the rectangle it derives from, so it stays where it was on the other side.
#[test]
fn a_lone_text_box_flips_in_place() {
    const BOX: &str = "a0000000-0000-4000-8000-000000000010";
    let mut ws = demo_with(
        "text_box_flip",
        &format!(
            r#"
	(gr_text_box "Box" (start 100 50) (end 120 60) (margins 1 1 1 1) (layer "F.SilkS")
		(uuid "{BOX}") (effects (font (size 1 1) (thickness 0.15)) (justify left top))
		(border yes) (stroke (width 0.1) (type solid)))"#
        ),
    );
    run(&mut ws, json!({"command": "flip_items", "ids": [BOX]})).unwrap();
    let id = board(&ws)
        .items()
        .find(|(_, i)| matches!(i, BoardItem::TextBox(_)))
        .map(|(id, _)| *id)
        .unwrap();
    let Some(BoardItem::TextBox(tb)) = board(&ws).item(&id) else {
        unreachable!()
    };
    let xs = [tb.shape.start.x, tb.shape.end.x];
    let (lo, hi) = (*xs.iter().min().unwrap(), *xs.iter().max().unwrap());
    assert_eq!((lo, hi), (100_000_000, 120_000_000), "stays at x 100..120");
    assert_eq!(tb.shape.layer, PcbLayerId::B_SILKS, "on the other side");
}

/// An unlocked group holding a locked item is refused as KiCad's `HasLockedDescendant` drops
/// it, and a member of a locked group named on its own counts as locked.
#[test]
fn group_locks_count() {
    // The rectangle locked, its group not.
    let locked_rect = shapes_group(false).replacen(
        "(layer \"F.SilkS\") (uuid",
        "(locked yes) (layer \"F.SilkS\") (uuid",
        1,
    );
    let mut ws = demo_with("locked_member", &locked_rect);
    let before = board(&ws).clone();
    let e = run(
        &mut ws,
        json!({"command": "rotate_items", "ids": [SHAPES], "angle": 90}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(
        e.message.contains(RECT) && e.message.contains("locked"),
        "{e:?}"
    );
    assert!(same(board(&ws), &before));
    run(
        &mut ws,
        json!({"command": "rotate_items", "ids": [SHAPES], "angle": 90, "include_locked": true}),
    )
    .unwrap();

    // The group locked: a member named alone is locked too.
    let mut ws = demo_with("locked_group", &shapes_group(true));
    let before = board(&ws).clone();
    let e = run(
        &mut ws,
        json!({"command": "move_items", "ids": [POLY], "dx": 1, "dy": 0}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(
        e.message.contains("Shapes") && e.message.contains("locked"),
        "{e:?}"
    );
    assert!(same(board(&ws), &before));
    run(
        &mut ws,
        json!({"command": "move_items", "ids": [POLY], "dx": 1, "dy": 0, "include_locked": true}),
    )
    .unwrap();
}

/// A flipped track goes to the other copper layer, mirrored about its own start.
#[test]
fn flip_puts_a_track_on_the_other_side() {
    let mut ws = demo("flip_track");
    let id = first_track(&ws);
    let BoardItem::Track(old) = board(&ws).item(&id).unwrap().clone() else {
        unreachable!()
    };
    run(
        &mut ws,
        json!({"command": "flip_items", "ids": [id.to_string()]}),
    )
    .unwrap();
    let BoardItem::Track(new) = board(&ws).item(&id).unwrap().clone() else {
        unreachable!()
    };
    let other = if old.layer == PcbLayerId::F_CU {
        PcbLayerId::B_CU
    } else {
        PcbLayerId::F_CU
    };
    assert_eq!(new.layer, other);
    assert_eq!(new.start, old.start, "a lone item flips about its position");
    assert_eq!(new.end.x, 2 * old.start.x - old.end.x, "left to right");
    assert_eq!(new.end.y, old.end.y);
}

/// A mirror leaves footprints alone and lists them in `skipped`; the track beside them mirrors.
#[test]
fn mirror_skips_footprints_and_reports_them() {
    let mut ws = demo("mirror_skips");
    let track = first_track(&ws);
    let r21 = footprint(&mut ws, "R21");
    let result = run(
        &mut ws,
        json!({"command": "mirror_items", "ids": ["R21", track.to_string()], "direction": "horizontal"}),
    )
    .unwrap();
    assert_eq!(result["skipped"], json!([r21["id"]]));
    assert_eq!(footprint(&mut ws, "R21")["position_mm"], r21["position_mm"]);
    let changed: Vec<&str> = result["changed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert!(changed.contains(&track.to_string().as_str()), "{changed:?}");
    assert!(
        !changed.contains(&r21["id"].as_str().unwrap()),
        "{changed:?}"
    );
}

/// `move_items_to` puts a lone footprint's position on the point, and the centre of several
/// items' box on it.
#[test]
fn move_items_to_puts_the_centre_on_the_point() {
    let mut ws = demo("move_to");
    run(
        &mut ws,
        json!({"command": "move_items_to", "ids": ["R21"], "x": 100, "y": 80}),
    )
    .unwrap();
    close(position(&footprint(&mut ws, "R21")), (100.0, 80.0));

    run(
        &mut ws,
        json!({"command": "move_items_to", "ids": ["R20", "R21"], "x": 120, "y": 90}),
    )
    .unwrap();
    let (r20, r21) = (footprint(&mut ws, "R20"), footprint(&mut ws, "R21"));
    let (cx, cy) = box_centre(&[&r20, &r21]);
    assert_eq!((cx, cy), (120_000_000, 90_000_000));
}

/// With a grid, the centre of several items is snapped to it before they turn.
#[test]
fn rotate_with_grid_snaps_the_centre() {
    let mut ws = demo("rotate_grid");
    let (r20, r21) = (footprint(&mut ws, "R20"), footprint(&mut ws, "R21"));
    let (cx, cy) = box_centre(&[&r20, &r21]);
    let grid = 2_540_000i64;
    let snap = |v: i64| ((v as f64 / grid as f64).round() as i64) * grid;
    let centre = (snap(cx) as f64 / 1e6, snap(cy) as f64 / 1e6);
    assert_ne!((snap(cx), snap(cy)), (cx, cy), "the centre is off the grid");
    run(
        &mut ws,
        json!({"command": "rotate_items", "ids": ["R20", "R21"], "angle": 90, "grid": 2.54}),
    )
    .unwrap();
    close(
        position(&footprint(&mut ws, "R20")),
        quarter_turn(position(&r20), centre),
    );
}

/// A turned zone's fill is stale: the commit reports the zone as changed, so the stale-zone
/// path marks it.
#[test]
fn rotating_a_zone_marks_its_fill_stale() {
    let mut ws = demo("rotate_zone");
    let stale = |ws: &mut Workspace| {
        run(ws, json!({"command": "get_item", "id": ZONE})).unwrap()["fill_stale"].clone()
    };
    assert_eq!(stale(&mut ws), Value::Bool(false));
    let (result, set) = execute(
        &mut ws,
        json!({"command": "rotate_items", "ids": [ZONE], "angle": 90}),
    )
    .unwrap();
    assert!(
        result["changed"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == ZONE),
        "{result}"
    );
    assert!(set.unwrap().items.iter().any(|i| i.id == ZONE));
    assert_eq!(stale(&mut ws), Value::Bool(true));
}

/// Every transform goes in a batch, which is one revision and one undo step, and each step sees
/// the ones before it.
#[test]
fn transform_actions_go_in_a_batch() {
    let mut ws = demo("transform_batch");
    let track = first_track(&ws).to_string();
    let before = board(&ws).clone();
    let r21 = footprint(&mut ws, "R21");
    let result = run(
        &mut ws,
        json!({"command": "batch", "commands": [
            {"command": "move_items", "ids": ["R21"], "dx": 1, "dy": 2},
            {"command": "move_items_to", "ids": ["R21"], "x": 50, "y": 60},
            {"command": "rotate_items", "ids": ["R21"], "angle": 90},
            {"command": "flip_items", "ids": ["R21"]},
            {"command": "mirror_items", "ids": [track], "direction": "vertical"},
        ]}),
    )
    .unwrap();
    assert_eq!(result["revision"], 1);
    let after = footprint(&mut ws, "R21");
    close(position(&after), (50.0, 60.0));
    assert_eq!(after["side"], "back");
    assert_ne!(after["rotation_deg"], r21["rotation_deg"]);
    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert!(same(board(&ws), &before), "one undo step");
}

/// A track of a tuning pattern stands for the pattern, as KiCad's editor selects it: moving
/// the track moves the pattern and all of its tracks.
#[test]
fn a_tuning_pattern_track_moves_its_pattern() {
    const PATTERN: &str = "4f22a815-3048-42b3-86fa-eb71720d35ae";
    const TRACK: &str = "23598711-1292-428d-920c-a74be818ad7e";
    let mut ws = open(
        "tuning_track",
        "vendor/kicad/qa/data/pcbnew",
        "tuning_generators_load_save",
    );
    let key = |s: &str| ItemId::parse(s).unwrap();
    let members = match board(&ws).item(&key(PATTERN)) {
        Some(BoardItem::Generator(g)) => g.members.clone(),
        other => panic!("{other:?}"),
    };
    let start = |ws: &Workspace, id: &ItemId| match board(ws).item(id) {
        Some(BoardItem::Track(t)) => t.start,
        Some(BoardItem::Arc(a)) => a.track.start,
        other => panic!("{other:?}"),
    };
    let other = *members.iter().find(|m| **m != key(TRACK)).unwrap();
    let before = start(&ws, &other);
    let result = run(
        &mut ws,
        json!({"command": "move_items", "ids": [TRACK], "dx": 1, "dy": 0}),
    )
    .unwrap();
    assert_eq!(start(&ws, &other).x - before.x, 1_000_000, "{result}");
    assert!(
        result["changed"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == PATTERN),
        "{result}"
    );
}

/// A tuning pattern's track named alone is refused when another member of its pattern is locked,
/// as the editor drops the pattern it selects for HasLockedDescendant, and nothing moves.
#[test]
fn a_tuning_pattern_track_is_refused_when_its_pattern_holds_a_locked_item() {
    const PATTERN: &str = "4f22a815-3048-42b3-86fa-eb71720d35ae";
    const TRACK: &str = "23598711-1292-428d-920c-a74be818ad7e";
    let mut ws = open(
        "tuning_track_locked",
        "vendor/kicad/qa/data/pcbnew",
        "tuning_generators_load_save",
    );
    let key = |s: &str| ItemId::parse(s).unwrap();
    let members = match board(&ws).item(&key(PATTERN)) {
        Some(BoardItem::Generator(g)) => g.members.clone(),
        other => panic!("{other:?}"),
    };
    let other = members
        .iter()
        .find(|m| **m != key(TRACK))
        .unwrap()
        .to_string();
    run(
        &mut ws,
        json!({"command": "set_properties", "ids": [other], "properties": {"Locked": true}}),
    )
    .unwrap();
    let before = board(&ws).clone();
    let e = run(
        &mut ws,
        json!({"command": "move_items", "ids": [TRACK], "dx": 1, "dy": 0}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    assert!(
        e.message.contains(TRACK) && e.message.contains(PATTERN) && e.message.contains("locked"),
        "{e:?}"
    );
    assert!(same(board(&ws), &before), "nothing moves");
}

/// A pad named with its footprint goes with it (`FilterCollectorForHierarchy`): the footprint
/// moves once, where the pad alone is refused.
#[test]
fn a_pad_named_with_its_footprint_goes_with_it() {
    let mut ws = demo("move-pad-with-footprint");
    let before = position(&footprint(&mut ws, "C9"));
    run(
        &mut ws,
        json!({"command": "move_items", "ids": ["C9", "C9.1"], "dx": 1, "dy": 0}),
    )
    .unwrap();
    let after = position(&footprint(&mut ws, "C9"));
    assert!(
        (after.0 - before.0 - 1.0).abs() < 1e-9 && after.1 == before.1,
        "{after:?}"
    );
    let e = run(
        &mut ws,
        json!({"command": "move_items", "ids": ["C9.1"], "dx": 1, "dy": 0}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
}
