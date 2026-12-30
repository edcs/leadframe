// Ported from KiCad: none (Leadframe's public command interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_api::{ApiError, Command, Envelope, ErrorCode, Workspace};
use lf_board::{Board, BoardItem};
use lf_commit::Origin;
use lf_geom::Vector2I;
use serde_json::{Value, json};

const DEMO: &str = "pic_programmer";

/// A fresh directory under `target/tmp` holding a copy of the demo board and its project.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api")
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

fn board_file() -> String {
    format!("{DEMO}.kicad_pcb")
}

/// A workspace over a scratch copy, with the demo board open.
fn opened(name: &str) -> (Workspace, PathBuf) {
    let dir = scratch(name);
    let mut ws = Workspace::new(&dir);
    run(&mut ws, Command::OpenBoard { path: board_file() }).unwrap();
    (ws, dir)
}

fn run(ws: &mut Workspace, command: Command) -> Result<Value, ApiError> {
    ws.execute(Envelope::new(command), agent()).map(|(v, _)| v)
}

fn run_at(ws: &mut Workspace, command: Command, revision: u64) -> Result<Value, ApiError> {
    ws.execute(Envelope::new(command).at_revision(revision), agent())
        .map(|(v, _)| v)
}

fn agent() -> Origin {
    Origin::Agent {
        client: "test".into(),
    }
}

fn mv(id: &str, x: f64, y: f64) -> Command {
    Command::MoveFootprint {
        id: id.into(),
        x,
        y,
    }
}

fn rot(id: &str, angle: f64) -> Command {
    Command::RotateFootprint {
        id: id.into(),
        angle,
    }
}

fn board(ws: &Workspace) -> &Board {
    &ws.documents()[0].board
}

fn revision(ws: &Workspace) -> u64 {
    ws.documents()[0].history.revision()
}

/// The footprint with this reference: its position and orientation.
fn placement(board: &Board, reference: &str) -> (Vector2I, f64) {
    let id = lf_api::resolve_footprint(board, reference).unwrap();
    match board.item(&id) {
        Some(BoardItem::Footprint(fp)) => (fp.position(), fp.orientation().as_degrees()),
        _ => panic!("not a footprint"),
    }
}

fn code(result: Result<Value, ApiError>) -> ErrorCode {
    result.expect_err("an error").code
}

#[test]
fn batch_moves_and_rotates_atomically() {
    let (mut ws, _) = opened("batch_moves_and_rotates_atomically");
    let before = board(&ws).clone();
    let r0 = revision(&ws);
    let out = run(
        &mut ws,
        Command::Batch {
            commands: vec![mv("U1", 50.0, 60.0), rot("U2", 45.0)],
            expected_revision: None,
        },
    )
    .unwrap();
    assert_eq!(out["revision"], json!(r0 + 1));
    assert_eq!(revision(&ws), r0 + 1);
    assert_eq!(
        placement(board(&ws), "U1").0,
        Vector2I::new(50_000_000, 60_000_000)
    );
    assert_eq!(placement(board(&ws), "U2").1, 45.0);
    let changed: Vec<&str> = out["changed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["reference"].as_str().unwrap())
        .collect();
    assert!(changed.contains(&"U1") && changed.contains(&"U2"), "{out}");

    // One undo step takes back both.
    run(&mut ws, Command::Undo).unwrap();
    assert_eq!(board(&ws), &before);
    assert_eq!(code(run(&mut ws, Command::Undo)), ErrorCode::NothingToUndo);
    run(&mut ws, Command::Redo).unwrap();
    assert_eq!(
        placement(board(&ws), "U1").0,
        Vector2I::new(50_000_000, 60_000_000)
    );
}

#[test]
fn stale_revision_rejected() {
    let (mut ws, _) = opened("stale_revision_rejected");
    for i in 0..3 {
        run(&mut ws, mv("R1", 10.0 + f64::from(i), 10.0)).unwrap();
    }
    assert_eq!(revision(&ws), 3);
    run_at(&mut ws, mv("R2", 20.0, 20.0), 3).unwrap();
    let after_first = board(&ws).clone();
    let err = run_at(&mut ws, mv("R3", 30.0, 30.0), 3).unwrap_err();
    assert_eq!(err.code, ErrorCode::RevisionMismatch);
    assert_eq!(err.current_revision, Some(4));
    assert_eq!(board(&ws), &after_first);
    assert_eq!(revision(&ws), 4);
}

#[test]
fn batch_failure_names_index() {
    let (mut ws, _) = opened("batch_failure_names_index");
    let before = board(&ws).clone();
    let err = run(
        &mut ws,
        Command::Batch {
            commands: vec![
                mv("U1", 50.0, 60.0),
                rot("U2", 45.0),
                mv("NOPE99", 1.0, 1.0),
                mv("U3", 5.0, 5.0),
            ],
            expected_revision: None,
        },
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::BatchFailed);
    assert_eq!(err.failed_index, Some(2));
    assert!(err.message.contains("not_found"), "{}", err.message);
    assert_eq!(board(&ws), &before);
    assert_eq!(revision(&ws), 0);
    assert_eq!(code(run(&mut ws, Command::Undo)), ErrorCode::NothingToUndo);
}

#[test]
fn ref_resolution() {
    let dir = scratch("ref_resolution");
    // Give R21 the reference R20, so R20 names two footprints.
    let path = dir.join(board_file());
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(
        &path,
        text.replace(
            "(property \"Reference\" \"R21\"",
            "(property \"Reference\" \"R20\"",
        ),
    )
    .unwrap();
    let mut ws = Workspace::new(&dir);
    run(&mut ws, Command::OpenBoard { path: board_file() }).unwrap();

    let u3 = run(
        &mut ws,
        Command::GetItem {
            id: "U3".into(),
            include_fill: None,
        },
    )
    .unwrap();
    assert_eq!(u3["kind"], "footprint");
    assert_eq!(u3["footprint"]["reference"], "U3");
    let uuid = u3["id"].as_str().unwrap().to_string();
    assert_eq!(uuid, "00000000-0000-0000-0000-00005a2a01d8");

    assert_eq!(
        code(run(
            &mut ws,
            Command::GetItem {
                id: "R20".into(),
                include_fill: None
            }
        )),
        ErrorCode::AmbiguousRef
    );
    assert_eq!(
        code(run(&mut ws, mv("R20", 1.0, 1.0))),
        ErrorCode::AmbiguousRef
    );
    assert_eq!(
        code(run(
            &mut ws,
            Command::GetItem {
                id: "X99".into(),
                include_fill: None
            }
        )),
        ErrorCode::NotFound
    );

    let by_uuid = run(
        &mut ws,
        Command::GetItem {
            id: uuid.clone(),
            include_fill: None,
        },
    )
    .unwrap();
    assert_eq!(by_uuid["footprint"]["reference"], "U3");
    run(&mut ws, mv(&uuid, 12.5, 7.25)).unwrap();
    assert_eq!(
        placement(board(&ws), "U3").0,
        Vector2I::new(12_500_000, 7_250_000)
    );
}

#[test]
fn units_are_mm_absolute() {
    let (mut ws, _) = opened("units_are_mm_absolute");
    run(&mut ws, mv("U3", 10.0, 20.0)).unwrap();
    assert_eq!(
        placement(board(&ws), "U3").0,
        Vector2I::new(10_000_000, 20_000_000)
    );
    // Absolute, not a delta: the same move again changes nothing.
    let out = run(&mut ws, mv("U3", 10.0, 20.0)).unwrap();
    assert_eq!(out["changed"], json!([]));
    assert_eq!(
        placement(board(&ws), "U3").0,
        Vector2I::new(10_000_000, 20_000_000)
    );
    // Rounded as KiCad rounds.
    run(&mut ws, mv("U3", 0.000_000_5, -0.000_000_5)).unwrap();
    assert_eq!(placement(board(&ws), "U3").0, Vector2I::new(1, -1));
    // The orientation is absolute too, kept in (-180, 180].
    run(&mut ws, rot("U3", 270.0)).unwrap();
    assert_eq!(placement(board(&ws), "U3").1, -90.0);
    let item = run(
        &mut ws,
        Command::GetItem {
            id: "U3".into(),
            include_fill: None,
        },
    )
    .unwrap();
    assert_eq!(item["footprint"]["rotation_deg"], json!(-90.0));
    assert_eq!(
        item["footprint"]["position_mm"],
        json!({"x": 0.000001, "y": -0.000001})
    );
}

#[test]
fn the_change_set_carries_whole_footprints() {
    let (mut ws, _) = opened("the_change_set_carries_whole_footprints");
    let (_, changes) = ws
        .execute(Envelope::new(mv("U3", 10.0, 20.0)), agent())
        .unwrap();
    let changes = changes.expect("a change set");
    assert_eq!(changes.revision, 1);
    assert_eq!(changes.origin, agent());
    assert_eq!(
        changes.items.len(),
        1,
        "fields and pads fold into the footprint"
    );
    let item = &changes.items[0];
    assert_eq!(item.id, "00000000-0000-0000-0000-00005a2a01d8");
    let text = item.sexpr.as_deref().unwrap();
    assert!(text.starts_with("(footprint "), "{text}");
    assert!(text.contains("(pad "), "{text}");
    assert!(text.contains("(translate 10 20)"), "{text}");

    // Reads give no change set.
    let (_, none) = ws
        .execute(Envelope::new(Command::BoardSummary), agent())
        .unwrap();
    assert!(none.is_none());

    // Undo sends the footprint back, with the undoer as the origin.
    let (_, undone) = ws
        .execute(Envelope::new(Command::Undo), Origin::Server)
        .unwrap();
    let undone = undone.unwrap();
    assert_eq!(undone.revision, 2);
    assert_eq!(undone.origin, Origin::Server);
    assert!(
        undone.items[0]
            .sexpr
            .as_deref()
            .unwrap()
            .contains("(translate 96.52 71.12)")
    );
}

#[test]
fn expected_revision_on_the_envelope_and_the_batch_must_agree() {
    let (mut ws, _) = opened("expected_revision_must_agree");
    let batch = Command::Batch {
        commands: vec![mv("U1", 1.0, 1.0)],
        expected_revision: Some(0),
    };
    let err = ws
        .execute(Envelope::new(batch.clone()).at_revision(1), agent())
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::RevisionMismatch);
    assert_eq!(err.current_revision, Some(0));
    assert_eq!(revision(&ws), 0);
    ws.execute(Envelope::new(batch.clone()).at_revision(0), agent())
        .unwrap();
    // The batch's own expected revision alone is checked too.
    let err = run(&mut ws, batch).unwrap_err();
    assert_eq!(err.code, ErrorCode::RevisionMismatch);
    assert_eq!(err.current_revision, Some(1));
}

#[test]
fn undo_and_redo_check_the_revision_and_say_when_there_is_nothing() {
    let (mut ws, _) = opened("undo_and_redo");
    assert_eq!(code(run(&mut ws, Command::Undo)), ErrorCode::NothingToUndo);
    assert_eq!(code(run(&mut ws, Command::Redo)), ErrorCode::NothingToRedo);
    run(&mut ws, mv("U1", 1.0, 2.0)).unwrap();
    let err = run_at(&mut ws, Command::Undo, 0).unwrap_err();
    assert_eq!(err.code, ErrorCode::RevisionMismatch);
    assert_eq!(revision(&ws), 1);
    let out = run_at(&mut ws, Command::Undo, 1).unwrap();
    assert_eq!(out["revision"], json!(2));
    let out = run_at(&mut ws, Command::Redo, 2).unwrap();
    assert_eq!(out["revision"], json!(3));
    assert_eq!(
        placement(board(&ws), "U1").0,
        Vector2I::new(1_000_000, 2_000_000)
    );
}

#[test]
fn save_writes_the_board_and_clears_dirty() {
    let (mut ws, dir) = opened("save_writes_the_board");
    run(&mut ws, mv("U3", 10.0, 20.0)).unwrap();
    assert!(ws.documents()[0].dirty);
    run(&mut ws, Command::Save { force: false }).unwrap();
    assert!(!ws.documents()[0].dirty);
    let text = std::fs::read_to_string(dir.join(board_file())).unwrap();
    let reread = lf_pcb_io::read_board(&text).unwrap();
    assert_eq!(
        placement(&reread, "U3").0,
        Vector2I::new(10_000_000, 20_000_000)
    );
    // A project KiCad's own save leaves alone stays as it was.
    let demo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pro");
    assert_eq!(
        std::fs::read(dir.join(format!("{DEMO}.kicad_pro"))).unwrap(),
        std::fs::read(demo).unwrap()
    );
    // A second save, with the file as this one left it, needs no force.
    run(&mut ws, mv("U3", 11.0, 20.0)).unwrap();
    run(&mut ws, Command::Save { force: false }).unwrap();
}

#[test]
fn save_after_the_file_changed_on_disk_needs_force() {
    let (mut ws, dir) = opened("save_after_the_file_changed_on_disk");
    run(&mut ws, mv("U3", 10.0, 20.0)).unwrap();
    let path = dir.join(board_file());
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push('\n');
    std::fs::write(&path, &text).unwrap();

    let err = run(&mut ws, Command::Save { force: false }).unwrap_err();
    assert_eq!(err.code, ErrorCode::SaveConflict);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        text,
        "nothing written"
    );
    assert!(ws.documents()[0].dirty);

    run(&mut ws, Command::Save { force: true }).unwrap();
    assert!(!ws.documents()[0].dirty);
    let reread = lf_pcb_io::read_board(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_eq!(
        placement(&reread, "U3").0,
        Vector2I::new(10_000_000, 20_000_000)
    );
    // The saved file is now the one the document knows.
    run(&mut ws, Command::Save { force: false }).unwrap();
}

#[test]
fn a_board_that_would_not_survive_a_save_refuses_it_even_with_force() {
    let dir = scratch("lossy_save");
    let path = dir.join(board_file());
    let text = std::fs::read_to_string(&path).unwrap();
    // An older format holding a node the reader keeps raw: raw text can't be upgraded.
    let old = text
        .replacen("(version 20260206)", "(version 20240108)", 1)
        .replacen(
            "(generator ",
            "(leadframe_unknown_node 1)\n\t(generator ",
            1,
        );
    std::fs::write(&path, old).unwrap();
    let mut ws = Workspace::new(&dir);
    let opened = run(&mut ws, Command::OpenBoard { path: board_file() }).unwrap();
    assert_eq!(opened["lossless_save"], json!(false), "{opened}");
    run(&mut ws, mv("U3", 10.0, 20.0)).unwrap();
    for force in [false, true] {
        let err = run(&mut ws, Command::Save { force }).unwrap_err();
        assert_eq!(err.code, ErrorCode::LossySave);
    }
}

#[test]
fn a_command_without_a_board_needs_exactly_one_open() {
    let dir = scratch("several_boards");
    let mut ws = Workspace::new(&dir);
    assert_eq!(
        code(run(&mut ws, Command::BoardSummary)),
        ErrorCode::NotFound
    );
    std::fs::create_dir_all(dir.join("copy")).unwrap();
    std::fs::copy(dir.join(board_file()), dir.join("copy").join(board_file())).unwrap();
    run(&mut ws, Command::OpenBoard { path: board_file() }).unwrap();
    let second = run(
        &mut ws,
        Command::OpenBoard {
            path: format!("copy/{}", board_file()),
        },
    )
    .unwrap();
    assert_eq!(second["board"], json!(format!("copy/{}", board_file())));
    // Opening it again gives the same document.
    run(
        &mut ws,
        Command::OpenBoard {
            path: format!("copy/{}", board_file()),
        },
    )
    .unwrap();
    let list = run(&mut ws, Command::ListOpen).unwrap();
    assert_eq!(list["boards"].as_array().unwrap().len(), 2);

    assert_eq!(
        code(run(&mut ws, Command::BoardSummary)),
        ErrorCode::AmbiguousBoard
    );
    let mut env = Envelope::new(mv("U1", 3.0, 4.0));
    env.board = Some(format!("copy/{}", board_file()));
    ws.execute(env, agent()).unwrap();
    assert_eq!(ws.documents()[1].history.revision(), 1);
    assert_eq!(ws.documents()[0].history.revision(), 0);

    let mut env = Envelope::new(Command::BoardSummary);
    env.board = Some("missing.kicad_pcb".into());
    assert_eq!(
        ws.execute(env, agent()).unwrap_err().code,
        ErrorCode::NotFound
    );
}

#[test]
fn open_board_stays_inside_the_workspace() {
    let dir = scratch("open_board_stays_inside");
    let mut ws = Workspace::new(&dir);
    assert_eq!(
        code(run(
            &mut ws,
            Command::OpenBoard {
                path: "../../../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb"
                    .into()
            }
        )),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        code(run(
            &mut ws,
            Command::OpenBoard {
                path: "nothing-here.kicad_pcb".into()
            }
        )),
        ErrorCode::NotFound
    );
    assert_eq!(
        code(run(
            &mut ws,
            Command::OpenBoard {
                path: format!("{DEMO}.kicad_pro")
            }
        )),
        ErrorCode::InvalidArgument
    );
}

#[test]
fn reads_describe_the_board() {
    let (mut ws, _) = opened("reads_describe_the_board");
    let summary = run(&mut ws, Command::BoardSummary).unwrap();
    assert_eq!(summary["revision"], json!(0));
    assert_eq!(summary["counts"]["footprint"], json!(63));
    assert!(summary["nets"].as_u64().unwrap() > 10);
    assert!(
        summary["layers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["name"] == "F.Cu")
    );
    let bbox = &summary["outline_bbox_mm"];
    assert!(
        bbox["x_max"].as_f64().unwrap() > bbox["x_min"].as_f64().unwrap(),
        "{summary}"
    );
    assert!(summary["aux_origin_mm"]["x"].is_number());
    assert!(summary["grid_origin_mm"]["y"].is_number());
    assert_eq!(summary["project_loaded"], json!(true));

    let all = run(&mut ws, Command::ListFootprints { filter: None }).unwrap();
    assert_eq!(all["footprints"].as_array().unwrap().len(), 63);
    let some = run(
        &mut ws,
        Command::ListFootprints {
            filter: Some("to-220".into()),
        },
    )
    .unwrap();
    let some = some["footprints"].as_array().unwrap();
    assert!(!some.is_empty() && some.len() < 63);
    assert!(some.iter().all(|f| {
        f["lib_id"]
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains("to-220")
            || f["value"]
                .as_str()
                .unwrap()
                .to_lowercase()
                .contains("to-220")
            || f["reference"]
                .as_str()
                .unwrap()
                .to_lowercase()
                .contains("to-220")
    }));
    let u3 = some.iter().find(|f| f["reference"] == "U3").unwrap();
    assert_eq!(u3["side"], "front");
    assert_eq!(u3["position_mm"], json!({"x": 96.52, "y": 71.12}));
    assert!(u3["bbox_mm"]["x_min"].is_number());

    let item = run(
        &mut ws,
        Command::GetItem {
            id: "U3".into(),
            include_fill: None,
        },
    )
    .unwrap();
    let pads = item["footprint"]["pads"].as_array().unwrap();
    assert_eq!(pads.len(), 3 + 1, "three pins and the tab: {item}");
    assert!(pads.iter().all(|p| p["position_mm"]["x"].is_number()));
    assert!(item["sexpr"].as_str().unwrap().contains("(pad "));

    // A pad on its own, by its UUID.
    let pad_id = pads[0]["id"].as_str().unwrap().to_string();
    let pad = run(
        &mut ws,
        Command::GetItem {
            id: pad_id,
            include_fill: None,
        },
    )
    .unwrap();
    assert_eq!(pad["kind"], "pad");
    assert_eq!(pad["owner"], item["id"]);
    assert_eq!(pad["pad"]["position_mm"], pads[0]["position_mm"]);
}

#[test]
fn render_png_needs_the_server() {
    let (mut ws, _) = opened("render_png");
    assert_eq!(
        code(run(
            &mut ws,
            Command::RenderPng {
                center: None,
                width_mm: None,
                layers: None,
                px: None,
                focus: None,
                highlight: None,
                active_layer: None,
                high_contrast: None,
                from_back: None,
                zone_display: None,
                net_names: None,
                overlay: None,
                ratsnest: None,
            }
        )),
        ErrorCode::Unsupported
    );
}

/// No envelope a client can send makes the dispatcher panic.
#[test]
fn odd_envelopes_give_errors_not_panics() {
    let (mut ws, _) = opened("odd_envelopes");
    let odd = vec![
        mv("U1", f64::NAN, 0.0),
        mv("U1", f64::INFINITY, 0.0),
        mv("U1", 1e12, 0.0),
        mv("U1", -2147.5, 0.0),
        rot("U1", f64::NAN),
        mv("", 0.0, 0.0),
        Command::GetItem {
            id: "".into(),
            include_fill: None,
        },
        Command::GetItem {
            id: "zzzzzzzz-zzzz-zzzz-zzzz-zzzzzzzzzzzz".into(),
            include_fill: None,
        },
        Command::Batch {
            commands: vec![Command::Batch {
                commands: vec![],
                expected_revision: None,
            }],
            expected_revision: None,
        },
        Command::Batch {
            commands: vec![Command::Save { force: true }],
            expected_revision: None,
        },
        Command::OpenBoard { path: "".into() },
        Command::OpenBoard { path: "/".into() },
        Command::ListFootprints {
            filter: Some("\u{0}".into()),
        },
    ];
    for command in odd {
        let result = run(&mut ws, command.clone());
        assert!(
            result.is_err() || matches!(command, Command::ListFootprints { .. }),
            "{command:?}"
        );
    }
    // A move of a pad, not a footprint.
    let item = run(
        &mut ws,
        Command::GetItem {
            id: "U3".into(),
            include_fill: None,
        },
    )
    .unwrap();
    let pad_id = item["footprint"]["pads"][0]["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        code(run(&mut ws, mv(&pad_id, 1.0, 1.0))),
        ErrorCode::InvalidArgument
    );
    // A huge angle is folded, as KiCad folds it.
    run(&mut ws, rot("U1", 1e300)).unwrap();
    // An empty batch changes nothing.
    let out = run(
        &mut ws,
        Command::Batch {
            commands: vec![],
            expected_revision: None,
        },
    )
    .unwrap();
    assert_eq!(out["changed"], json!([]));
    // Odd JSON envelopes are refused by serde, before the dispatcher.
    for text in [
        r#"{"command": "move_footprint", "id": "U1"}"#,
        r#"{"command": "launch_rockets"}"#,
        r#"{"command": "move_footprint", "id": "U1", "x": "1", "y": 2}"#,
    ] {
        assert!(serde_json::from_str::<Envelope>(text).is_err(), "{text}");
    }
    let env: Envelope = serde_json::from_str(
        r#"{"board": "pic_programmer.kicad_pcb", "expected_revision": 1, "command": "move_footprint", "id": "U1", "x": 1, "y": 2}"#,
    )
    .unwrap();
    assert_eq!(env.expected_revision, Some(1));
    assert_eq!(env.command, mv("U1", 1.0, 2.0));
}

/// Boards in older formats whose save changes only what KiCad's own save and load change:
/// negative stroke widths, front-and-back pads written as `*.Cu`, teardrop zone UUIDs and
/// names, and the layer table.
#[test]
fn older_demo_boards_save_losslessly() {
    let demos = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/demos");
    let mut ws = Workspace::new(&demos);
    for path in [
        "openair-max/One-Air-Max.kicad_pcb",
        "cm5_minima/CM5_MINIMA_3.kicad_pcb",
        "royalblue54L_feather/RoyalBlue54L-Feather.kicad_pcb",
        "complex_hierarchy/complex_hierarchy.kicad_pcb",
        "multichannel/multichannel_mixer-unrouted.kicad_pcb",
    ] {
        let opened = run(&mut ws, Command::OpenBoard { path: path.into() }).unwrap();
        assert_eq!(opened["lossless_save"], json!(true), "{opened}");
    }
}

#[test]
fn reload_reads_the_file_again_and_moves_the_revision_on() {
    let (mut ws, dir) = opened("reload_reads_the_file_again");
    run(&mut ws, mv("U3", 10.0, 20.0)).unwrap();
    run(&mut ws, mv("U3", 11.0, 20.0)).unwrap();
    let path = dir.join(board_file());
    let mut doc = ws.documents()[0].clone();
    assert_eq!(doc.revision(), 2);

    // A file that doesn't parse changes nothing.
    let err = doc.reload_from(b"(kicad_pcb".to_vec()).unwrap_err();
    assert_eq!(err.code, ErrorCode::Io);
    assert_eq!(doc.revision(), 2);
    assert!(doc.dirty);

    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push('\n');
    std::fs::write(&path, &text).unwrap();
    doc.reload().unwrap();
    assert_eq!(doc.revision(), 3, "a reload is a new revision");
    assert!(!doc.dirty);
    assert!(!doc.history.can_undo(), "the old history doesn't apply");
    assert_eq!(doc.disk_hash, lf_api::document::sha256(text.as_bytes()));
    assert_ne!(
        placement(&doc.board, "U3").0,
        Vector2I::new(11_000_000, 20_000_000)
    );
}

#[cfg(unix)]
#[test]
fn a_failed_save_keeps_the_file_and_the_edits() {
    use std::os::unix::fs::PermissionsExt;
    let (mut ws, dir) = opened("a_failed_save_keeps_the_file");
    let path = dir.join(board_file());
    let original = std::fs::read(&path).unwrap();
    let hash = ws.documents()[0].disk_hash;
    run(&mut ws, mv("U3", 10.0, 20.0)).unwrap();

    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let result = run(&mut ws, Command::Save { force: false });
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();

    assert_eq!(result.unwrap_err().code, ErrorCode::Io);
    assert_eq!(std::fs::read(&path).unwrap(), original);
    assert!(ws.documents()[0].dirty);
    assert_eq!(ws.documents()[0].disk_hash, hash, "the old hash is kept");
    run(&mut ws, Command::Save { force: false }).unwrap();
}

/// A path outside the workspace gets the same answer whether or not its file exists, so
/// `open_board` can't be used to find out what is on disk elsewhere.
#[test]
fn paths_outside_the_workspace_are_refused_alike() {
    let dir = scratch("paths_outside_are_refused_alike");
    let outside = dir.with_file_name("paths_outside_are_refused_alike-elsewhere");
    let _ = std::fs::remove_dir_all(&outside);
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("there.kicad_pcb"), "(kicad_pcb)").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, dir.join("out")).unwrap();
        std::os::unix::fs::symlink(
            outside.join("gone.kicad_pcb"),
            dir.join("dangling.kicad_pcb"),
        )
        .unwrap();
    }
    let mut ws = Workspace::new(&dir);
    let refusal = |ws: &mut Workspace, path: String| {
        let err = run(ws, Command::OpenBoard { path: path.clone() }).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument, "{path}: {err}");
        assert_eq!(
            err.message,
            format!("{path:?} is outside the workspace directory")
        );
    };
    let up = "../paths_outside_are_refused_alike-elsewhere";
    refusal(&mut ws, format!("{up}/there.kicad_pcb"));
    refusal(&mut ws, format!("{up}/missing.kicad_pcb"));
    refusal(&mut ws, format!("{up}/no-dir/missing.kicad_pcb"));
    refusal(&mut ws, "no-dir/../../x/missing.kicad_pcb".into());
    let abs = outside.canonicalize().unwrap();
    refusal(&mut ws, abs.join("there.kicad_pcb").display().to_string());
    refusal(&mut ws, abs.join("missing.kicad_pcb").display().to_string());
    #[cfg(unix)]
    {
        refusal(&mut ws, "out/there.kicad_pcb".into());
        refusal(&mut ws, "out/missing.kicad_pcb".into());
        refusal(&mut ws, "dangling.kicad_pcb".into());
    }
    // Inside, a missing file is still just missing.
    assert_eq!(
        code(run(
            &mut ws,
            Command::OpenBoard {
                path: "no-dir/missing.kicad_pcb".into()
            }
        )),
        ErrorCode::NotFound
    );
}

/// A link named like a board that leads to some other file in the workspace is refused, so a
/// save can't write a board over that file.
#[cfg(unix)]
#[test]
fn a_board_link_to_another_kind_of_file_is_refused() {
    let dir = scratch("board_link_to_another_file");
    std::fs::write(dir.join("notes.txt"), "keep me").unwrap();
    std::os::unix::fs::symlink(dir.join("notes.txt"), dir.join("notes.kicad_pcb")).unwrap();
    let mut ws = Workspace::new(&dir);
    let err = run(
        &mut ws,
        Command::OpenBoard {
            path: "notes.kicad_pcb".into(),
        },
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument, "{err}");
    assert!(err.message.contains("notes.txt"), "{err}");
}

/// Items with no UUID get keys in read order, and the writer sorts them, so a written board
/// reads back with its UUID-less items under other keys. That isn't a loss.
#[test]
fn uuidless_items_in_another_order_are_not_lossy() {
    for version in ["20261031", "20240108"] {
        let text = format!(
            "(kicad_pcb (version {version}) (generator \"pcbnew\") (generator_version \"10.99\")\n\
             (gr_line (start 10 0) (end 20 0) (layer \"F.SilkS\") (stroke (width 0.1) (type solid)))\n\
             (gr_line (start 0 0) (end 5 0) (layer \"F.SilkS\") (stroke (width 0.1) (type solid)))\n)\n"
        );
        let board = lf_pcb_io::read_board(&text).unwrap();
        assert_eq!(lf_api::document::lossy_reason(&board), None, "{version}");
    }
}

/// KiCad writes no line endings for a closed shape, so endings a file gives one are not a loss.
#[test]
fn line_endings_on_a_closed_shape_are_not_lossy() {
    let text = "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")\n\
        (gr_rect (start 0 0) (end 5 5) (stroke (width 0.1) (type solid)) (fill no) (layer \"F.SilkS\")\n\
          (start_shape arrow (length 1) (width 1)) (uuid \"00000000-0000-0000-0000-000000000001\"))\n)\n";
    let board = lf_pcb_io::read_board(text).unwrap();
    assert_eq!(lf_api::document::lossy_reason(&board), None);
}

/// A footprint's scale changes the stroke widths a save writes, rounding each way: a shape's
/// goes out scaled and back, a text box's border was divided by the scale when read. Both
/// are what a save does on purpose, not a loss.
#[test]
fn stroke_widths_a_footprint_scale_rounds_are_not_lossy() {
    let text = "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")\n\
        (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (35 \"F.Fab\" user))\n\
        (footprint \"Lib:Part\" (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-000000000001\")\n\
          (transform (translate 20 0) (rotate 0) (scale 1.3 1.3))\n\
          (fp_text_box \"T\" (start 0 3) (end 2 4) (margins 0.1 0.1 0.1 0.1) (layer \"F.Fab\") (uuid \"00000000-0000-0000-0000-000000000003\") (effects (font (size 1 1) (thickness 0.15))) (border yes) (stroke (width 0.000002) (type solid)) (knockout no)))\n\
        (footprint \"Lib:Part\" (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-000000000004\")\n\
          (transform (translate 30 0) (rotate 0) (scale 0.5 0.5))\n\
          (fp_line (start 0 0) (end 1 0) (stroke (width 0.000001) (type solid)) (layer \"F.Fab\") (uuid \"00000000-0000-0000-0000-000000000005\"))))\n";
    let board = lf_pcb_io::read_board(text).unwrap();
    // The text box's 2 nm border reads as 2 / 1.3, rounded to 2, and writes as 2 * 1.3,
    // rounded to 3. The line's 1 nm goes out as 0.5, rounded to 1, and back as 2.
    let written = lf_pcb_io::write_board(&board).unwrap();
    assert!(written.contains("(width 0.000003)"), "{written}");
    assert!(written.contains("(width 0.000002)"), "{written}");
    assert_eq!(lf_api::document::lossy_reason(&board), None);
}

/// Shapes and tracks on one copper layer with the mask beside it, a pad on front and back
/// copper, and a zone on two non-copper layers all go through `formatLayers`. Only the pad
/// matches the `*.Cu` wildcard, which reads back as every copper layer; a save is expected to
/// do that, so none of it is a loss.
#[test]
fn layer_wildcards_are_not_lossy() {
    let text = "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")\n\
        (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (1 \"F.Mask\" user) (3 \"B.Mask\" user) (5 \"F.SilkS\" user \"F.Silkscreen\") (7 \"B.SilkS\" user \"B.Silkscreen\"))\n\
        (gr_line (start 0 0) (end 5 0) (stroke (width 0.1) (type solid)) (layers \"F.Cu\" \"F.Mask\") (solder_mask_margin 0.05) (uuid \"00000000-0000-0000-0000-000000000001\"))\n\
        (segment (start 0 1) (end 5 1) (width 0.2) (layers \"B.Cu\" \"B.Mask\") (solder_mask_margin 0.05) (uuid \"00000000-0000-0000-0000-000000000002\"))\n\
        (zone (layers \"F.SilkS\" \"B.SilkS\") (uuid \"00000000-0000-0000-0000-000000000003\") (hatch edge 0.5) (connect_pads (clearance 0)) (min_thickness 0.25) (filled_areas_thickness no) (keepout (tracks allowed) (vias allowed) (pads allowed) (copperpour allowed) (footprints allowed)) (fill (thermal_gap 0.5) (thermal_bridge_width 0.5)) (polygon (pts (xy 0 0) (xy 1 0) (xy 1 1) (xy 0 1))))\n\
        (footprint \"Lib:Part\" (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-000000000004\") (at 10 10)\n\
          (pad \"1\" thru_hole circle (at 0 0) (size 1 1) (drill 0.5) (layers \"F.Cu\" \"B.Cu\") (uuid \"00000000-0000-0000-0000-000000000005\"))))\n";
    let board = lf_pcb_io::read_board(text).unwrap();
    let written = lf_pcb_io::write_board(&board).unwrap();
    assert_eq!(written.matches("\"*.Cu\"").count(), 1, "{written}");
    assert_eq!(lf_api::document::lossy_reason(&board), None);
}

/// A move or a turn that would put one of a footprint's children past the coordinate range is
/// refused before anything changes, though the footprint's own position is in range.
#[test]
fn a_move_or_turn_that_pushes_a_child_out_of_range_is_refused() {
    let dir = scratch("child_out_of_range");
    let pad = |n: u8, x: i32, y: i32| {
        format!(
            "(pad \"{n}\" smd rect (at {x} {y}) (size 1 1) (layers \"F.Cu\") (uuid \"00000000-0000-0000-0000-00000000000{n}\"))"
        )
    };
    let text = format!(
        "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")\n\
         (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (5 \"F.SilkS\" user \"F.Silkscreen\"))\n\
         (footprint \"Lib:Part\" (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-0000000000f1\") (at 2140 0)\n\
         (property \"Reference\" \"U1\" (at 0 0 0) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-0000000000f2\") (effects (font (size 1 1) (thickness 0.15))))\n\
         {}\n{}\n{}))\n",
        pad(1, 5, 0),
        pad(2, 0, 8),
        pad(3, 0, -8)
    );
    std::fs::write(dir.join("edge.kicad_pcb"), text).unwrap();
    let mut ws = Workspace::new(&dir);
    run(
        &mut ws,
        Command::OpenBoard {
            path: "edge.kicad_pcb".into(),
        },
    )
    .unwrap();
    let before = board(&ws).clone();
    // The range ends a little past 2147 mm. The anchor fits each time; the pad 5 mm to its
    // right doesn't after the move, and one of the pads 8 mm above and below doesn't after
    // a quarter turn either way.
    for command in [mv("U1", 2147.0, 0.0), rot("U1", 90.0), rot("U1", -90.0)] {
        let err = run(&mut ws, command.clone()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidArgument, "{command:?}: {err}");
        assert!(err.message.contains("range"), "{err}");
        assert_eq!(revision(&ws), 0);
        assert_eq!(board(&ws), &before);
    }
    // In a batch the step fails as `invalid_argument`, and the steps before it come off.
    let err = run(
        &mut ws,
        Command::Batch {
            commands: vec![mv("U1", 2141.0, 0.0), mv("U1", 2147.0, 0.0)],
            expected_revision: None,
        },
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::BatchFailed, "{err}");
    assert!(err.message.contains("invalid_argument"), "{err}");
    assert_eq!(board(&ws), &before);
    // Inside the range it moves.
    run(&mut ws, mv("U1", 2141.0, 0.0)).unwrap();
    assert_eq!(revision(&ws), 1);
}

/// A dimension in a footprint pushes its crossbar out by its height and puts its text beside
/// it. Its points fit after a move that would push the crossbar past the range, and the server
/// refuses that move too.
#[test]
fn a_move_that_pushes_a_dimension_crossbar_out_of_range_is_refused() {
    let dir = scratch("dimension_out_of_range");
    let text = "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")\n\
         (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (5 \"F.SilkS\" user \"F.Silkscreen\") (17 \"Dwgs.User\" user \"User.Drawings\"))\n\
         (footprint \"Lib:Part\" (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-0000000000f1\") (at 2130 0)\n\
         (property \"Reference\" \"U1\" (at 0 0 0) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-0000000000f2\") (effects (font (size 1 1) (thickness 0.15))))\n\
         (dimension (type aligned) (layer \"Dwgs.User\") (uuid \"00000000-0000-0000-0000-0000000000f3\") (pts (xy 2130 0) (xy 2130 1)) (height -6) (format (prefix \"\") (suffix \"\") (units 2) (units_format 1) (precision 3)) (style (thickness 0.1) (arrow_length 1.27) (text_position_mode 0) (arrow_direction outward) (extension_height 0.58642) (extension_offset 0) (keep_text_aligned yes)) (gr_text \"1\" (at 2131 0 90) (layer \"Dwgs.User\") (uuid \"00000000-0000-0000-0000-0000000000f4\") (effects (font (size 1 1) (thickness 0.15))))))\n)\n";
    std::fs::write(dir.join("edge.kicad_pcb"), text).unwrap();
    let mut ws = Workspace::new(&dir);
    run(
        &mut ws,
        Command::OpenBoard {
            path: "edge.kicad_pcb".into(),
        },
    )
    .unwrap();
    let before = board(&ws).clone();
    // The file gives a footprint's dimension in board coordinates. At 2142 mm the
    // dimension's ends and stored text fit, but its crossbar 6 mm to the right doesn't.
    let err = run(&mut ws, mv("U1", 2142.0, 0.0)).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument, "{err}");
    assert_eq!(board(&ws), &before);
    run(&mut ws, mv("U1", 2135.0, 0.0)).unwrap();
    assert_eq!(revision(&ws), 1);
}

/// A real loss is still found: the writer never writes a legacy net class, which KiCad moves
/// to the project file.
#[test]
fn a_legacy_net_class_is_lossy() {
    let text = "(kicad_pcb (version 20171130) (host pcbnew 5.1.0)\n\
                (net 0 \"\")\n\
                (net_class Default \"kept in the board file\" (clearance 0.3))\n)\n";
    let board = lf_pcb_io::read_board(text).unwrap();
    let reason = lf_api::document::lossy_reason(&board).expect("a loss");
    assert!(reason.contains("net classes"), "{reason}");
}

#[test]
fn a_batch_longer_than_the_cap_is_refused() {
    let (mut ws, _dir) = opened("batch_cap");
    let commands = vec![mv("U3", 10.0, 20.0); lf_api::MAX_BATCH_STEPS + 1];
    let err = run(
        &mut ws,
        Command::Batch {
            commands,
            expected_revision: None,
        },
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument, "{err:?}");
    assert_eq!(ws.documents()[0].revision(), 0);
    let commands = vec![mv("U3", 10.0, 20.0); lf_api::MAX_BATCH_STEPS];
    run(
        &mut ws,
        Command::Batch {
            commands,
            expected_revision: None,
        },
    )
    .unwrap();
}

/// `get_item` writes items as change sets do: every item carries its arena key as its UUID,
/// so a footprint whose pads the file gave no UUID still names each pad by its id.
#[test]
fn get_item_names_every_item_by_its_id() {
    let dir = scratch("get_item_transport");
    let text = "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")\n\
        (footprint \"R\" (layer \"F.Cu\") (at 10 10)\n\
          (property \"Reference\" \"R1\" (at 0 0) (layer \"F.SilkS\"))\n\
          (pad \"1\" smd rect (at -1 0) (size 1 1) (layers \"F.Cu\"))\n\
          (pad \"2\" smd rect (at 1 0) (size 1 1) (layers \"F.Cu\"))\n\
        )\n)\n";
    std::fs::write(dir.join("bare.kicad_pcb"), text).unwrap();
    let mut ws = Workspace::new(&dir);
    run(
        &mut ws,
        Command::OpenBoard {
            path: "bare.kicad_pcb".into(),
        },
    )
    .unwrap();
    let item = run(
        &mut ws,
        Command::GetItem {
            id: "R1".into(),
            include_fill: None,
        },
    )
    .unwrap();
    let sexpr = item["sexpr"].as_str().unwrap();
    assert!(
        sexpr.contains(&format!("(uuid \"{}\")", item["id"].as_str().unwrap())),
        "{sexpr}"
    );
    let pads = item["footprint"]["pads"].as_array().unwrap();
    assert_eq!(pads.len(), 2);
    for pad in pads {
        let id = pad["id"].as_str().unwrap();
        assert!(
            sexpr.contains(&format!("(uuid \"{id}\")")),
            "{id} in {sexpr}"
        );
        let detail = run(
            &mut ws,
            Command::GetItem {
                id: id.into(),
                include_fill: None,
            },
        )
        .unwrap();
        let own = detail["sexpr"].as_str().unwrap();
        assert!(own.contains(&format!("(uuid \"{id}\")")), "{own}");
    }
}

/// Temporary files a save left beside the board are reported when it opens, and left alone:
/// another process may still be writing one.
#[test]
fn open_board_reports_stray_temp_files() {
    let dir = scratch("stray_temp");
    let text =
        "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\"))\n";
    std::fs::write(dir.join("main.kicad_pcb"), text).unwrap();
    let strays = [
        "main.kicad_pcb.4242-0.leadframe-tmp",
        "main.kicad_pcb.4242-1.leadframe-tmp",
    ];
    for name in strays {
        std::fs::write(dir.join(name), "half a board").unwrap();
    }
    // Neither of these is a temp file of this board.
    std::fs::write(dir.join("other.kicad_pcb.4242-0.leadframe-tmp"), "x").unwrap();
    std::fs::write(dir.join("main.kicad_pcb.leadframe-tmp"), "x").unwrap();
    let mut ws = Workspace::new(&dir);
    let opened = run(
        &mut ws,
        Command::OpenBoard {
            path: "main.kicad_pcb".into(),
        },
    )
    .unwrap();
    assert_eq!(
        opened["warnings"],
        serde_json::json!([{"kind": "stray_temp_file", "count": 2}]),
        "{opened}"
    );
    for name in strays {
        assert_eq!(
            std::fs::read_to_string(dir.join(name)).unwrap(),
            "half a board"
        );
    }
}

/// What the reader leaves out, as KiCad's does, is reported by kind and count when the board
/// opens, and the board can still be saved.
#[test]
fn open_board_reports_what_the_reader_left_out() {
    let dir = scratch("read_warnings");
    let text = "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")\n\
        (segment (start 0 0) (end 1 0) (width 0.2) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-000000000001\"))\n\
        (segment (start 0 1) (end 1 1) (width 0.2) (layer \"B.Mask\") (uuid \"00000000-0000-0000-0000-000000000002\"))\n\
        (arc (start 0 0) (mid 1 0) (end 2 0) (width 0.2) (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-000000000003\"))\n\
        (segment (start 0 2) (end 1 2) (width 0.2) (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-000000000004\"))\n\
        )\n";
    std::fs::write(dir.join("drops.kicad_pcb"), text).unwrap();
    let mut ws = Workspace::new(&dir);
    let opened = run(
        &mut ws,
        Command::OpenBoard {
            path: "drops.kicad_pcb".into(),
        },
    )
    .unwrap();
    let info = &opened;
    assert_eq!(
        info["warnings"],
        serde_json::json!([
            {"kind": "straight_arc_read_as_segment", "count": 1},
            {"kind": "track_on_non_copper_layer", "count": 2},
        ]),
        "{info}"
    );
    assert_eq!(info["lossless_save"], true, "{info}");
    let listed = run(&mut ws, Command::ListOpen).unwrap();
    assert_eq!(listed["boards"][0]["warnings"], info["warnings"]);
    // Saving is allowed, and writes the board as it was read.
    run(&mut ws, Command::Save { force: false }).unwrap();
    let saved = std::fs::read_to_string(dir.join("drops.kicad_pcb")).unwrap();
    // The F.Cu segment and the straight arc, now a segment; the other two are gone.
    assert_eq!(saved.matches("(segment").count(), 2, "{saved}");
    assert!(!saved.contains("(arc"), "{saved}");

    // A board with nothing left out says so with an empty list.
    let clean =
        "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\"))\n";
    std::fs::write(dir.join("clean.kicad_pcb"), clean).unwrap();
    let opened = run(
        &mut ws,
        Command::OpenBoard {
            path: "clean.kicad_pcb".into(),
        },
    )
    .unwrap();
    assert_eq!(opened["warnings"], serde_json::json!([]));
}

/// A save leaves out the font files of a board that doesn't embed its fonts, and says so.
#[test]
fn save_reports_the_font_files_it_leaves_out() {
    use lf_board::{EmbeddedFile, EmbeddedFileType};
    let (mut ws, _dir) = opened("save_reports_dropped_fonts");
    let clean = run(&mut ws, Command::Save { force: false }).unwrap();
    assert!(clean.get("warnings").is_none(), "{clean}");

    let mut doc = ws.documents()[0].clone();
    doc.board.embedded_fonts = false;
    for name in ["a.ttf", "b.ttf"] {
        doc.board.embedded_files.insert(
            name.into(),
            EmbeddedFile {
                name: name.into(),
                file_type: EmbeddedFileType::Font,
                data: String::new(),
                checksum: String::new(),
            },
        );
    }
    let warnings = doc.save(false).unwrap().warnings;
    assert_eq!(
        serde_json::to_value(&warnings).unwrap(),
        json!([{"kind": "embedded_font_not_saved", "count": 2}])
    );
    // A board that embeds its fonts loses none.
    doc.board.embedded_fonts = true;
    assert!(doc.save(false).unwrap().warnings.is_empty());
}

/// A path spelt differently from the handle still finds the open board.
#[test]
fn a_command_finds_an_open_board_by_a_differently_spelt_path() {
    let (mut ws, _dir) = opened("find_by_spelt_path");
    let mut envelope = Envelope::new(Command::BoardSummary);
    envelope.board = Some(format!("./{}", board_file()));
    ws.execute(envelope, agent()).unwrap();
}

/// The warning comes through the `save` command's JSON result.
#[test]
fn save_command_result_carries_the_font_warning() {
    use lf_board::{EmbeddedFile, EmbeddedFileType};
    let (ws, _dir) = opened("save_result_font_warning");
    let mut doc = ws.documents()[0].clone();
    doc.board.embedded_fonts = false;
    doc.board.embedded_files.insert(
        "a.ttf".into(),
        EmbeddedFile {
            name: "a.ttf".into(),
            file_type: EmbeddedFileType::Font,
            data: String::new(),
            checksum: String::new(),
        },
    );
    let (result, _) = doc
        .execute(Envelope::new(Command::Save { force: false }), agent())
        .unwrap();
    assert_eq!(
        result["warnings"],
        json!([{"kind": "embedded_font_not_saved", "count": 1}]),
        "{result}"
    );
}

/// The document's query index follows every change: a move, its undo and its redo.
#[test]
fn find_items_follows_moves_undo_and_redo() {
    let (mut ws, _dir) = opened("find_follows_changes");
    let near = |ws: &mut Workspace| {
        let found = run(
            ws,
            Command::FindItems {
                kinds: Some(vec!["footprint".into()]),
                layers: None,
                nets: None,
                footprint: None,
                text: None,
                area: Some(lf_inspect::Area::Circle {
                    center: lf_api::PointMm { x: 20.0, y: 20.0 },
                    radius: 1.0,
                }),
                limit: None,
            },
        )
        .unwrap();
        found["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|i| i["id"].as_str().unwrap().to_string())
            .collect::<Vec<_>>()
    };
    assert!(near(&mut ws).is_empty());
    let moved = run(&mut ws, mv("U3", 20.0, 20.0)).unwrap();
    let id = moved["changed"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(near(&mut ws), std::slice::from_ref(&id));
    run(&mut ws, Command::Undo).unwrap();
    assert!(near(&mut ws).is_empty());
    run(&mut ws, Command::Redo).unwrap();
    assert_eq!(near(&mut ws), [id]);
}

#[test]
fn the_overlay_palette_is_seven_colours_with_yellow_by_default() {
    use lf_api::{OverlayColor, OverlayShape};
    let names: Vec<&str> = OverlayColor::ALL.iter().map(|c| c.name()).collect();
    assert_eq!(
        names,
        ["red", "green", "blue", "yellow", "magenta", "cyan", "white"]
    );
    let shape: OverlayShape =
        serde_json::from_value(json!({"type": "point", "at": [1, 2]})).unwrap();
    assert_eq!(shape.color(), OverlayColor::Yellow);
    assert!(
        serde_json::from_value::<OverlayShape>(
            json!({"type": "point", "at": [1, 2], "color": "orange"})
        )
        .is_err(),
        "orange isn't in the palette"
    );
}

/// How long a deep clone of VCU118, the largest board in KiCad's test data, takes: the price
/// of handing the query index its own copy of the board at open. Prints the median of five.
#[test]
#[ignore = "a timing run on a 46 MB board; run in release with --ignored"]
fn vcu118_board_clone_time() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb",
    );
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("skipping: no board at {}", path.display());
        return;
    };
    let board = lf_pcb_io::read_board(&text).expect("the board reads");
    let mut times: Vec<f64> = (0..5)
        .map(|_| {
            let start = std::time::Instant::now();
            let copy = std::hint::black_box(board.clone());
            let elapsed = start.elapsed().as_secs_f64() * 1000.0;
            drop(copy);
            elapsed
        })
        .collect();
    times.sort_by(f64::total_cmp);
    println!(
        "Board::clone on VCU118: {:.1} ms median, {:.1} ms at most",
        times[2], times[4]
    );
}

/// The footprints within a millimetre of `(x, y)`, by ID.
fn footprints_near(doc: &mut lf_api::Document, x: f64, y: f64) -> Vec<String> {
    let (found, _) = doc
        .execute(
            Envelope::new(Command::FindItems {
                kinds: Some(vec!["footprint".into()]),
                layers: None,
                nets: None,
                footprint: None,
                text: None,
                area: Some(lf_inspect::Area::Circle {
                    center: lf_api::PointMm { x, y },
                    radius: 1.0,
                }),
                limit: None,
            }),
            agent(),
        )
        .unwrap();
    found["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect()
}

/// Every item on the board, as `find_items` lists them.
fn everything(ws: &mut Workspace) -> Value {
    run(
        ws,
        Command::FindItems {
            kinds: None,
            layers: None,
            nets: None,
            footprint: None,
            text: None,
            area: None,
            limit: Some(10_000),
        },
    )
    .unwrap()
}

#[test]
fn find_items_right_after_open() {
    let (mut ws, _dir) = opened("find_right_after_open");
    let first = everything(&mut ws);
    assert!(!first["items"].as_array().unwrap().is_empty(), "{first}");
    assert_eq!(first["truncated"], false);
    // Once the index is certainly built, the same query gives the same answer.
    ws.documents()[0].inspector();
    assert!(ws.documents()[0].query_index_ready());
    assert_eq!(everything(&mut ws), first);
}

#[test]
fn commit_before_index_ready() {
    let dir = scratch("commit_before_index_ready");
    let (release, held) = std::sync::mpsc::channel::<()>();
    let mut doc = lf_api::Document::open_with_index_hook(
        &dir.join(board_file()),
        board_file(),
        Box::new(move || {
            let _ = held.recv();
        }),
    )
    .unwrap();
    // Two edits land while the index is still being built: U3 moves twice, then C1 moves and
    // is undone.
    let (moved, _) = doc
        .execute(Envelope::new(mv("U3", 30.0, 30.0)), agent())
        .unwrap();
    let u3 = moved["changed"][0]["id"].as_str().unwrap().to_string();
    doc.execute(Envelope::new(mv("U3", 20.0, 20.0)), agent())
        .unwrap();
    doc.execute(Envelope::new(mv("C1", 40.0, 40.0)), agent())
        .unwrap();
    doc.execute(Envelope::new(Command::Undo), agent()).unwrap();
    assert!(!doc.query_index_ready());
    release.send(()).unwrap();
    assert_eq!(footprints_near(&mut doc, 20.0, 20.0), [u3]);
    assert!(footprints_near(&mut doc, 30.0, 30.0).is_empty());
    assert!(footprints_near(&mut doc, 40.0, 40.0).is_empty());
}

#[test]
fn a_query_index_build_that_panics_is_done_again_on_the_spot() {
    let dir = scratch("query_index_build_panics");
    let mut doc = lf_api::Document::open_with_index_hook(
        &dir.join(board_file()),
        board_file(),
        Box::new(|| panic!("the index build fails, as the test asks")),
    )
    .unwrap();
    let (moved, _) = doc
        .execute(Envelope::new(mv("U3", 20.0, 20.0)), agent())
        .unwrap();
    let u3 = moved["changed"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(footprints_near(&mut doc, 20.0, 20.0), [u3]);
    assert!(doc.query_index_ready());
}

/// A scratch copy of the kitchen-sink board, whose drill chart's cells are stale as written:
/// each diameter lacks its unit.
fn kitchen_sink(name: &str) -> (Workspace, PathBuf) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/qa/data/pcbnew");
    for ext in ["kicad_pcb", "kicad_pro"] {
        std::fs::copy(
            data.join(format!("api_kitchen_sink.{ext}")),
            dir.join(format!("api_kitchen_sink.{ext}")),
        )
        .unwrap();
    }
    let mut ws = Workspace::new(&dir);
    run(
        &mut ws,
        Command::OpenBoard {
            path: "api_kitchen_sink.kicad_pcb".into(),
        },
    )
    .unwrap();
    (ws, dir)
}

/// The kitchen sink's drill chart: its ID and its cells' texts.
fn chart_texts(board: &Board) -> (String, Vec<String>) {
    let (id, chart) = board
        .items()
        .find_map(|(id, item)| match item {
            BoardItem::DrillChart(c) => Some((id.to_string(), c)),
            _ => None,
        })
        .expect("a drill chart");
    let texts = chart
        .table
        .cells
        .iter()
        .map(|c| c.text_box.text.text.clone())
        .collect();
    (id, texts)
}

/// Opening a board leaves its generated tables as the file has them, as KiCad's does; an edit
/// rebuilds them (`OnModify`), the change set carries the rebuilt chart to every client, and a
/// save writes it.
#[test]
fn an_edit_rebuilds_generated_tables_and_a_save_writes_them() {
    let (mut ws, dir) = kitchen_sink("an_edit_rebuilds_generated_tables_and_a_save_writes_them");
    let (chart_id, opened) = chart_texts(board(&ws));
    assert_eq!(opened[3], "0.30");

    // JP1's pads are drilled, so moving it moves holes.
    let (_, changes) = ws
        .execute(Envelope::new(mv("JP1", 20.0, 30.0)), agent())
        .unwrap();
    let changes = changes.unwrap();
    assert!(changes.items.iter().any(|i| i.id == chart_id));
    assert_eq!(chart_texts(board(&ws)).1[3], "0.30 mm");

    run(&mut ws, Command::Save { force: false }).unwrap();
    let saved = std::fs::read_to_string(dir.join("api_kitchen_sink.kicad_pcb")).unwrap();
    assert!(saved.contains("\"0.30 mm\""), "the saved chart");
    assert!(!saved.contains("\"0.30\""), "the saved chart");

    // An undo goes back to the board as it was before the edit, whose chart is rebuilt again,
    // and the redo still finds the board its commit expects.
    let (_, undone) = ws.execute(Envelope::new(Command::Undo), agent()).unwrap();
    assert!(undone.unwrap().items.iter().any(|i| i.id == chart_id));
    assert_eq!(chart_texts(board(&ws)).1[3], "0.30 mm");
    run(&mut ws, Command::Redo).unwrap();
    assert_eq!(chart_texts(board(&ws)).1[3], "0.30 mm");
    run(&mut ws, Command::Undo).unwrap();
    run(&mut ws, Command::Undo).unwrap_err();
}

/// A save with no edit writes the chart as KiCad's save does: rebuilt, while the open board
/// keeps the cells it read.
#[test]
fn an_unedited_save_writes_rebuilt_generated_tables() {
    let (mut ws, dir) = kitchen_sink("an_unedited_save_writes_rebuilt_generated_tables");
    run(&mut ws, Command::Save { force: true }).unwrap();
    let saved = std::fs::read_to_string(dir.join("api_kitchen_sink.kicad_pcb")).unwrap();
    assert!(saved.contains("\"1.14 mm\""), "the saved chart");
    assert_eq!(chart_texts(board(&ws)).1[5], "1.14");
}

// Group moves.

const GROUPS: &str = "group_placement";

/// A workspace over a scratch copy of the board whose groups hold footprints and filled zones.
fn opened_groups(name: &str) -> Workspace {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/downgrade/regressions/group_placement");
    let file = format!("{GROUPS}.kicad_pcb");
    std::fs::copy(src.join(&file), dir.join(&file)).unwrap();
    let mut ws = Workspace::new(&dir);
    run(&mut ws, Command::OpenBoard { path: file }).unwrap();
    ws
}

fn group_move(id: &str, dx: f64, dy: f64) -> Command {
    Command::MoveGroup {
        id: id.into(),
        dx,
        dy,
    }
}

/// Every item on the board, by key.
fn snapshot(ws: &Workspace) -> Vec<(lf_board::ItemId, BoardItem)> {
    board(ws)
        .items()
        .map(|(k, item)| (*k, item.clone()))
        .collect()
}

/// The members of the group, at any depth, apart from groups.
fn members_of(ws: &Workspace, name: &str) -> Vec<lf_board::ItemId> {
    let b = board(ws);
    let (root, _) = b
        .items()
        .find(|(_, i)| matches!(i, BoardItem::Group(g) if g.name == name))
        .expect("group");
    let mut out = Vec::new();
    let mut stack = vec![*root];
    while let Some(k) = stack.pop() {
        let item = b.item(&k).unwrap();
        if matches!(item, BoardItem::Group(_)) {
            stack.extend(Board::member_uuids(item));
        } else {
            out.push(k);
        }
    }
    out
}

#[test]
fn move_group_moves_every_member() {
    let mut ws = opened_groups("move_group_members");
    let before = snapshot(&ws);
    let members = members_of(&ws, "SourceB");
    assert!(members.len() >= 2);
    let rev = revision(&ws);
    let result = run(&mut ws, group_move("SourceB", 1.5, -2.0)).unwrap();
    assert_eq!(revision(&ws), rev + 1);
    assert_eq!(result["revision"], rev + 1);
    let changed: Vec<&str> = result["changed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    for m in &members {
        assert!(changed.contains(&m.to_string().as_str()), "{m} changed");
        let old = &before.iter().find(|(k, _)| k == m).unwrap().1;
        assert_ne!(board(&ws).item(m).unwrap(), old, "{m} moved");
    }
    // Nothing outside the group moved.
    for (k, old) in &before {
        if !members.contains(k) {
            assert_eq!(board(&ws).item(k).unwrap(), old);
        }
    }
    for (k, old) in &before {
        if let (BoardItem::Footprint(a), Some(BoardItem::Footprint(b))) = (old, board(&ws).item(k))
            && members.contains(k)
        {
            assert_eq!(
                b.position(),
                a.position() + Vector2I::new(1_500_000, -2_000_000)
            );
        }
    }
}

#[test]
fn move_group_is_one_undo_step() {
    let mut ws = opened_groups("move_group_undo");
    let before = snapshot(&ws);
    // SourceA holds a filled zone in the fixture.
    let name = "SourceA";
    let members = members_of(&ws, name);
    assert!(
        members.iter().any(|k| {
            matches!(board(&ws).item(k), Some(BoardItem::Zone(z)) if !z.filled.is_empty())
        }),
        "the fixture's SourceA holds a filled zone"
    );
    let rev = revision(&ws);
    run(&mut ws, group_move(name, 3.0, 4.0)).unwrap();
    assert_ne!(snapshot(&ws), before);
    run(&mut ws, Command::Undo).unwrap();
    assert_eq!(
        snapshot(&ws),
        before,
        "one undo restores every member and fill"
    );
    // Undo is a revision of its own, not a return to the old one.
    assert_eq!(revision(&ws), rev + 2);
    run(&mut ws, Command::Redo).unwrap();
    assert_ne!(snapshot(&ws), before);
}

#[test]
fn move_group_y_up_frame() {
    let mut ws = opened_groups("move_group_y_up");
    let members = members_of(&ws, "SourceB");
    let fp = members
        .iter()
        .find(|k| matches!(board(&ws).item(k), Some(BoardItem::Footprint(_))))
        .copied()
        .expect("a footprint in the group");
    let at = |ws: &Workspace| match board(ws).item(&fp) {
        Some(BoardItem::Footprint(f)) => f.position(),
        _ => unreachable!(),
    };
    let start = at(&ws);
    let envelope: Envelope = serde_json::from_value(json!({
        "command": "move_group", "id": "SourceB", "dx": 1.0, "dy": 2.0,
        "frame": { "origin": "aux", "y_up": true }
    }))
    .unwrap();
    ws.execute(envelope, agent()).unwrap();
    // Up the page is smaller Y in board units, whatever the frame's origin.
    assert_eq!(at(&ws), start + Vector2I::new(1_000_000, -2_000_000));
}

#[test]
fn move_group_unknown_is_not_found() {
    let mut ws = opened_groups("move_group_unknown");
    assert_eq!(
        code(run(&mut ws, group_move("Nope", 1.0, 1.0))),
        ErrorCode::NotFound
    );
    assert_eq!(
        code(run(
            &mut ws,
            group_move("00000000-0000-4000-8000-000000000000", 1.0, 1.0)
        )),
        ErrorCode::NotFound
    );
    assert_eq!(
        code(run(&mut ws, group_move("SourceB", f64::NAN, 1.0))),
        ErrorCode::InvalidArgument
    );
    assert_eq!(
        code(run(&mut ws, group_move("SourceB", 1.0, f64::INFINITY))),
        ErrorCode::InvalidArgument
    );
    // A move off the board's range is refused and changes nothing.
    let rev = revision(&ws);
    assert_eq!(
        code(run(&mut ws, group_move("SourceB", 2000.0, 0.0))),
        ErrorCode::InvalidArgument
    );
    assert_eq!(revision(&ws), rev);
}

#[test]
fn move_group_goes_in_a_batch() {
    let mut ws = opened_groups("move_group_batch");
    let before = snapshot(&ws);
    run(
        &mut ws,
        Command::Batch {
            commands: vec![
                group_move("SourceA", 1.0, 0.0),
                group_move("SourceB", 0.0, 1.0),
            ],
            expected_revision: None,
        },
    )
    .unwrap();
    run(&mut ws, Command::Undo).unwrap();
    assert_eq!(snapshot(&ws), before);
}

/// A workspace over a scratch copy of `dir/stem.kicad_pcb` with `extra` (group text) added
/// before the closing parenthesis.
fn opened_with(name: &str, dir: &str, stem: &str, extra: &str) -> Workspace {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api")
        .join(name);
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad")
        .join(dir);
    let text = std::fs::read_to_string(src.join(format!("{stem}.kicad_pcb"))).unwrap();
    let close = text.rfind("\n)").unwrap();
    let edited = format!("{}\n{extra}{}", &text[..close], &text[close..]);
    std::fs::write(root.join(format!("{stem}.kicad_pcb")), edited).unwrap();
    let mut ws = Workspace::new(&root);
    run(
        &mut ws,
        Command::OpenBoard {
            path: format!("{stem}.kicad_pcb"),
        },
    )
    .unwrap();
    ws
}

const ZONE_FP: &str = "stitch_fp_rulearea";
const GROUP_DIR: &str = "qa/data/downgrade/regressions/group_placement";

#[test]
fn move_group_by_nothing_changes_nothing() {
    let mut ws = opened_groups("move_group_nothing");
    let rev = revision(&ws);
    let before = snapshot(&ws);
    let result = run(&mut ws, group_move("SourceB", 0.0, 0.0)).unwrap();
    assert_eq!(result["changed"].as_array().unwrap().len(), 0);
    // Under a nanometre rounds to no move at all.
    run(&mut ws, group_move("SourceB", 0.000_000_4, -0.000_000_4)).unwrap();
    assert_eq!(revision(&ws), rev);
    assert_eq!(snapshot(&ws), before);
}

#[test]
fn move_group_moves_nested_groups() {
    let extra = "\t(group \"Outer\"\n\t\t(uuid \"0a0a0a0a-1111-4222-8333-444444444444\")\n\t\t(members \"6d2490a2-d7f1-4e30-a8cf-a25780be7623\" \"ef72d5e7-400b-4916-8e66-fcd328854629\")\n\t)\n";
    let mut ws = opened_with("move_group_nested", GROUP_DIR, GROUPS, extra);
    let before = snapshot(&ws);
    let mut inner = members_of(&ws, "SourceA");
    inner.extend(members_of(&ws, "SourceB"));
    run(&mut ws, group_move("Outer", 2.0, 1.0)).unwrap();
    assert_eq!(members_of(&ws, "Outer").len(), inner.len());
    for m in &inner {
        let old = &before.iter().find(|(k, _)| k == m).unwrap().1;
        assert_ne!(board(&ws).item(m).unwrap(), old, "{m} moved");
    }
    for (k, old) in &before {
        if !inner.contains(k) {
            assert_eq!(board(&ws).item(k).unwrap(), old);
        }
    }
}

#[test]
fn move_group_refuses_what_is_not_a_group() {
    let mut ws = opened_groups("move_group_not_group");
    // A footprint's UUID.
    let err = run(
        &mut ws,
        group_move("a92c0079-d2f9-4495-a5c1-644cce7d3fdf", 1.0, 1.0),
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    assert!(err.message.contains("not a group"), "{}", err.message);
}

#[test]
fn move_group_refuses_a_shared_name() {
    let extra = "\t(group \"SourceA\"\n\t\t(uuid \"0b0b0b0b-1111-4222-8333-444444444444\")\n\t\t(members \"a92c0079-d2f9-4495-a5c1-644cce7d3fdf\")\n\t)\n";
    let mut ws = opened_with("move_group_shared_name", GROUP_DIR, GROUPS, extra);
    let rev = revision(&ws);
    let err = run(&mut ws, group_move("SourceA", 1.0, 1.0)).unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidArgument);
    assert!(
        err.message.contains("6d2490a2-d7f1-4e30-a8cf-a25780be7623"),
        "{}",
        err.message
    );
    assert!(
        err.message.contains("0b0b0b0b-1111-4222-8333-444444444444"),
        "{}",
        err.message
    );
    assert_eq!(revision(&ws), rev);
    // The UUID still names one.
    run(
        &mut ws,
        group_move("0b0b0b0b-1111-4222-8333-444444444444", 1.0, 1.0),
    )
    .unwrap();
}

#[test]
fn move_group_reports_a_footprints_zones() {
    let probe = opened_with("move_group_zone_probe", "qa/data/pcbnew", ZONE_FP, "");
    let fp = board(&probe)
        .items()
        .find_map(|(k, i)| match i {
            BoardItem::Footprint(f) if !f.zones.is_empty() => Some((*k, f.zones.clone())),
            _ => None,
        })
        .expect("a footprint with a zone");
    let extra = format!(
        "\t(group \"Z\"\n\t\t(uuid \"0d0d0d0d-1111-4222-8333-444444444444\")\n\t\t(members \"{}\")\n\t)\n",
        fp.0
    );
    let mut ws = opened_with("move_group_zone", "qa/data/pcbnew", ZONE_FP, &extra);
    let zone_before = board(&ws).item(&fp.1[0]).unwrap().clone();
    let fp_before = board(&ws).item(&fp.0).unwrap().clone();
    let result = run(&mut ws, group_move("Z", 2.0, 2.0)).unwrap();
    assert!(
        result["changed"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == fp.0.to_string()),
        "the footprint, with its zone, is in the change set"
    );
    // The zone sits in the footprint's frame, so the footprint is what moves; it stays unfilled.
    assert_ne!(board(&ws).item(&fp.0).unwrap(), &fp_before);
    assert!(
        matches!(board(&ws).item(&fp.1[0]), Some(BoardItem::Zone(z)) if z.filled.values().all(|p| p.polys.is_empty()))
    );
    run(&mut ws, Command::Undo).unwrap();
    assert_eq!(board(&ws).item(&fp.0).unwrap(), &fp_before);
    assert_eq!(board(&ws).item(&fp.1[0]).unwrap(), &zone_before);
}

#[test]
fn move_group_carries_the_rebuilt_drill_chart() {
    let (probe, _) = kitchen_sink("move_group_chart_probe");
    let jp1 = lf_api::resolve_footprint(board(&probe), "JP1").unwrap();
    let (chart_id, _) = chart_texts(board(&probe));
    let extra = format!(
        "\t(group \"G\"\n\t\t(uuid \"0e0e0e0e-1111-4222-8333-444444444444\")\n\t\t(members \"{jp1}\")\n\t)\n"
    );
    let mut ws = opened_with(
        "move_group_chart",
        "qa/data/pcbnew",
        "api_kitchen_sink",
        &extra,
    );
    let result = run(&mut ws, group_move("G", 5.0, 5.0)).unwrap();
    let ids: Vec<&str> = result["changed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert!(
        ids.contains(&chart_id.as_str()),
        "the rebuilt chart is in the change set"
    );
    assert_eq!(chart_texts(board(&ws)).1[3], "0.30 mm");
}

/// Times `move_group` over every footprint of a large board: `LEADFRAME_BENCH_BOARD` names a
/// `.kicad_pcb`. Run with `--ignored --nocapture`.
#[test]
#[ignore = "a timing run, not a check"]
fn move_group_timing_on_a_large_board() {
    let Ok(src) = std::env::var("LEADFRAME_BENCH_BOARD") else {
        return;
    };
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/lf-api/bench");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let text = std::fs::read_to_string(&src).unwrap();
    let mut uuids = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        if line.starts_with("\t(footprint ") {
            for next in lines.by_ref() {
                if let Some(rest) = next.strip_prefix("\t\t(uuid \"") {
                    uuids.push(rest.trim_end_matches("\")").to_string());
                    break;
                }
            }
        }
    }
    let members: Vec<String> = uuids.iter().map(|u| format!("\"{u}\"")).collect();
    let group = format!(
        "\t(group \"everything\"\n\t\t(uuid \"11111111-2222-4333-8444-555555555555\")\n\t\t(members {})\n\t)\n",
        members.join(" ")
    );
    let close = text.rfind("\n)").unwrap();
    let mut out = text[..close + 1].to_string();
    out.push_str(&group);
    out.push_str(&text[close + 1..]);
    std::fs::write(dir.join("bench.kicad_pcb"), out).unwrap();
    let mut ws = Workspace::new(&dir);
    run(
        &mut ws,
        Command::OpenBoard {
            path: "bench.kicad_pcb".into(),
        },
    )
    .unwrap();
    let mut times = Vec::new();
    for _ in 0..5 {
        let start = std::time::Instant::now();
        run(&mut ws, group_move("everything", 1.0, 1.0)).unwrap();
        times.push(start.elapsed());
    }
    println!("{} footprints, move_group: {times:?}", uuids.len());
}

/// `high_contrast` takes a mode, and `true` and `false` as older clients send them.
#[test]
fn high_contrast_true_means_dimmed() {
    use lf_api::HighContrast::{Dimmed, Hidden, Normal};
    let parse = |v: serde_json::Value| -> lf_api::HighContrast {
        let cmd: Command =
            serde_json::from_value(json!({"command": "render_png", "high_contrast": v})).unwrap();
        match cmd {
            Command::RenderPng { high_contrast, .. } => high_contrast.unwrap(),
            _ => unreachable!(),
        }
    };
    assert_eq!(parse(json!(true)), Dimmed);
    assert_eq!(parse(json!(false)), Normal);
    assert_eq!(parse(json!("normal")), Normal);
    assert_eq!(parse(json!("dimmed")), Dimmed);
    assert_eq!(parse(json!("hidden")), Hidden);
    assert!(
        serde_json::from_value::<Command>(
            json!({"command": "render_png", "high_contrast": "bright"})
        )
        .is_err()
    );
}

/// `get_item` says whether a zone's fill is stale, and says nothing of it for other items.
#[test]
fn get_item_reports_a_zones_fill_stale() {
    let (mut ws, _dir) = opened("get_item_fill_stale");
    let zone = board(&ws)
        .items()
        .find(|(_, item)| matches!(item, BoardItem::Zone(_)))
        .map(|(id, _)| id.to_string())
        .expect("the demo has a zone");
    let get = |ws: &mut Workspace, id: String| {
        run(
            ws,
            Command::GetItem {
                id,
                include_fill: None,
            },
        )
        .unwrap()
    };
    assert_eq!(get(&mut ws, zone)["fill_stale"], Value::Bool(false));
    let track = board(&ws)
        .items()
        .find(|(_, item)| matches!(item, BoardItem::Track(_)))
        .map(|(id, _)| id.to_string())
        .expect("the demo has a track");
    assert!(get(&mut ws, track).get("fill_stale").is_none());
}

/// An edit to copper near a zone marks the zone's fill stale, as `BOARD_COMMIT::propagateDamage`
/// finds the zones to refill: copper on one of the zone's layers whose box meets the zone's.
/// Undo leaves it stale.
#[test]
fn copper_near_a_zone_marks_its_fill_stale() {
    let fill_stale = |ws: &mut Workspace| {
        run(
            ws,
            Command::GetItem {
                id: STALE_ZONE.to_string(),
                include_fill: None,
            },
        )
        .unwrap()["fill_stale"]
            .clone()
    };
    let add_segment = |ws: &mut Workspace, sexpr: &str| {
        run(
            ws,
            Command::AddItems {
                items: vec![lf_api::NewItem::Sexpr {
                    sexpr: sexpr.to_string(),
                }],
                create_nets: None,
            },
        )
        .unwrap();
    };

    let (mut ws, _dir) = opened("stale_zone_near");
    assert_eq!(fill_stale(&mut ws), Value::Bool(false));
    add_segment(
        &mut ws,
        r#"(segment (start 100 80) (end 110 80) (width 0.25) (layer "B.Cu"))"#,
    );
    assert_eq!(fill_stale(&mut ws), Value::Bool(true));
    run(&mut ws, Command::Undo).unwrap();
    assert_eq!(
        fill_stale(&mut ws),
        Value::Bool(true),
        "undo leaves it stale"
    );

    let (mut ws, _dir) = opened("stale_zone_other_layer");
    add_segment(
        &mut ws,
        r#"(segment (start 100 80) (end 110 80) (width 0.25) (layer "F.Cu"))"#,
    );
    assert_eq!(fill_stale(&mut ws), Value::Bool(false));

    let (mut ws, _dir) = opened("stale_zone_far");
    add_segment(
        &mut ws,
        r#"(segment (start 20 20) (end 30 20) (width 0.25) (layer "B.Cu"))"#,
    );
    assert_eq!(fill_stale(&mut ws), Value::Bool(false));

    let (mut ws, _dir) = opened("stale_zone_delete");
    let inside = |p: Vector2I| {
        (74_295_000..=232_410_000).contains(&p.x) && (41_910_000..=138_430_000).contains(&p.y)
    };
    let track = board(&ws)
        .items()
        .find(|(_, item)| {
            matches!(item, BoardItem::Track(t)
                if t.layer == lf_board::PcbLayerId::B_CU && inside(t.start) && inside(t.end))
        })
        .map(|(id, _)| id.to_string())
        .expect("the demo has a B.Cu track inside the zone's box");
    run(
        &mut ws,
        Command::DeleteItems {
            ids: vec![track],
            include_locked: Some(true),
            remove_fields: None,
        },
    )
    .unwrap();
    assert_eq!(fill_stale(&mut ws), Value::Bool(true));

    // A footprint's pads are its children: moving it damages the copper they cover.
    let (mut ws, _dir) = opened("stale_zone_footprint");
    let (footprint, at) = board(&ws)
        .items()
        .find_map(|(id, item)| match item {
            BoardItem::Footprint(fp) if inside(fp.position()) => Some((*id, fp.position())),
            _ => None,
        })
        .expect("the demo has a footprint inside the zone's box");
    let (x, y) = (f64::from(at.x) / 1e6 + 1.0, f64::from(at.y) / 1e6);
    run(&mut ws, mv(&footprint.to_string(), x, y)).unwrap();
    assert_eq!(fill_stale(&mut ws), Value::Bool(true));
}

/// The B.Cu zone of the demo, whose outline's box is (74.295, 41.91)-(232.41, 138.43).
const STALE_ZONE: &str = "00000000-0000-0000-0000-00005b22134f";

/// The demo board opened as a document of its own, whose set of stale zones a test can clear.
fn opened_document(name: &str) -> lf_api::Document {
    let path = scratch(name).join(board_file());
    lf_api::Document::open(&path, board_file()).unwrap()
}

fn step(doc: &mut lf_api::Document, command: Command) -> Value {
    doc.execute(Envelope::new(command), agent()).unwrap().0
}

fn zone_stale(doc: &mut lf_api::Document) -> bool {
    let detail = step(
        doc,
        Command::GetItem {
            id: STALE_ZONE.to_string(),
            include_fill: None,
        },
    );
    detail["fill_stale"] == Value::Bool(true)
}

/// A footprint's shapes are kept in the library frame: the damage they do is where the
/// footprint puts them on the board.
#[test]
fn a_moved_footprints_shape_marks_the_zone_around_it() {
    let mut doc = opened_document("stale_zone_footprint_shape");
    let footprint = r#"(footprint "Test:Line" (layer "F.Cu") (at 20 20)
        (property "Reference" "TST1" (at 0 -2 0) (layer "F.SilkS")
            (effects (font (size 1 1) (thickness 0.15))))
        (property "Value" "line" (at 0 2 0) (layer "F.Fab")
            (effects (font (size 1 1) (thickness 0.15))))
        (fp_line (start -2 0) (end 2 0) (stroke (width 0.25) (type solid)) (layer "B.Cu")))"#;
    step(
        &mut doc,
        Command::AddItems {
            items: vec![lf_api::NewItem::Sexpr {
                sexpr: footprint.to_string(),
            }],
            create_nets: None,
        },
    );
    assert!(!zone_stale(&mut doc), "the footprint is outside the zone");
    // Inside the zone's box, far from the library origin where the line is stored.
    step(&mut doc, mv("TST1", 150.0, 90.0));
    assert!(zone_stale(&mut doc));
}

/// Undo and redo mark the zones near what they change, as a commit does; a reload reads the
/// fills again, so no zone is stale after it.
#[test]
fn undo_and_redo_mark_zones_stale_and_a_reload_clears_them() {
    let mut doc = opened_document("stale_zone_undo_reload");
    let inside = |p: Vector2I| {
        (74_295_000..=232_410_000).contains(&p.x) && (41_910_000..=138_430_000).contains(&p.y)
    };
    let track = doc
        .board
        .items()
        .find(|(_, item)| {
            matches!(item, BoardItem::Track(t)
                if t.layer == lf_board::PcbLayerId::B_CU && inside(t.start) && inside(t.end))
        })
        .map(|(id, _)| id.to_string())
        .expect("the demo has a B.Cu track inside the zone's box");
    step(
        &mut doc,
        Command::DeleteItems {
            ids: vec![track],
            include_locked: Some(true),
            remove_fields: None,
        },
    );
    assert!(zone_stale(&mut doc));

    doc.stale_zones.clear();
    assert!(!zone_stale(&mut doc));
    step(&mut doc, Command::Undo);
    assert!(zone_stale(&mut doc), "the undo puts the track back");

    doc.stale_zones.clear();
    step(&mut doc, Command::Redo);
    assert!(zone_stale(&mut doc), "the redo deletes it again");

    doc.reload().unwrap();
    assert!(!zone_stale(&mut doc));
}
