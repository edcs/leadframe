// Ported from KiCad: none (Leadframe's own tests)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `remove_unused_pads`, `change_track_width` and `change_track_layer`.

#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;

use lf_api::{ApiError, Command, Envelope, ErrorCode, Workspace};
use lf_board::padstack::{PadstackMode, UnconnectedLayerMode};
use lf_board::{Board, BoardItem, Kiid, PcbLayerId};
use lf_commit::Origin;
use serde_json::{Value, json};

const FIXTURE: &str = "track_tools";

/// The fixture's items by UUID.
const VIA: &str = "00000000-0000-4000-8000-000000000001";
const TRACK_F: &str = "00000000-0000-4000-8000-000000000002";
const TRACK_IN1: &str = "00000000-0000-4000-8000-000000000003";
const ARC_B: &str = "00000000-0000-4000-8000-000000000004";
const BLIND_SHALLOW: &str = "00000000-0000-4000-8000-000000000005";
const MICROVIA: &str = "00000000-0000-4000-8000-000000000006";
const LOCKED_VIA: &str = "00000000-0000-4000-8000-000000000007";
const LOCKED_TRACK: &str = "00000000-0000-4000-8000-000000000008";
const BLIND_DEEP: &str = "00000000-0000-4000-8000-000000000009";
const H1_PTH: &str = "00000000-0000-4000-8000-000000000011";
const H1_NPTH: &str = "00000000-0000-4000-8000-000000000012";
const H1_SMD: &str = "00000000-0000-4000-8000-000000000015";
const H2_PTH: &str = "00000000-0000-4000-8000-000000000021";

/// A fresh copy of the fixture board and its project, opened. The Default class (the current
/// sizes) has 0.3 mm tracks and 0.9 mm vias with a 0.45 mm drill; net A, which every track and
/// via is on, is in the Power class, with 0.5 mm tracks, 1.2 mm vias with a 0.6 mm drill and
/// 0.45 mm microvias with a 0.2 mm drill.
fn opened(name: &str) -> Workspace {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-track-tools")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for ext in ["kicad_pcb", "kicad_pro"] {
        let file = format!("{FIXTURE}.{ext}");
        std::fs::copy(src.join(&file), dir.join(&file)).unwrap();
    }
    let mut ws = Workspace::new(dir);
    run(
        &mut ws,
        json!({"command": "open_board", "path": format!("{FIXTURE}.kicad_pcb")}),
    )
    .unwrap();
    ws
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

fn item<'a>(ws: &'a Workspace, uuid: &str) -> &'a BoardItem {
    board(ws).item(&Kiid::parse(uuid).unwrap()).unwrap()
}

fn mode(ws: &Workspace, uuid: &str) -> UnconnectedLayerMode {
    match item(ws, uuid) {
        BoardItem::Via(v) => v.padstack.unconnected_layer_mode,
        BoardItem::Pad(p) => p.padstack.unconnected_layer_mode,
        other => panic!("{uuid} is {other:?}"),
    }
}

fn width(ws: &Workspace, uuid: &str) -> i32 {
    match item(ws, uuid) {
        BoardItem::Track(t) => t.width,
        BoardItem::Arc(a) => a.track.width,
        other => panic!("{uuid} is {other:?}"),
    }
}

fn layer(ws: &Workspace, uuid: &str) -> PcbLayerId {
    match item(ws, uuid) {
        BoardItem::Track(t) => t.layer,
        BoardItem::Arc(a) => a.track.layer,
        other => panic!("{uuid} is {other:?}"),
    }
}

/// A via's diameter and drill.
fn via_size(ws: &Workspace, uuid: &str) -> (i32, i32) {
    match item(ws, uuid) {
        BoardItem::Via(v) => (v.width(PcbLayerId::F_CU), v.drill()),
        other => panic!("{uuid} is {other:?}"),
    }
}

fn revision(result: &Value) -> u64 {
    result["revision"].as_u64().unwrap()
}

fn skipped_ids(result: &Value) -> Vec<String> {
    result["skipped"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.get("id").unwrap_or(s).as_str().unwrap().to_string())
        .collect()
}

/// The whole board: through vias, and blind ones that span more than one layer pair, get the
/// mode; a blind via between neighbouring layers and the pads are left; a locked via is listed
/// in `skipped` until `include_locked`. Restore gives every via all its layers back.
#[test]
fn unused_layers_set_on_vias() {
    use UnconnectedLayerMode::*;
    let mut ws = opened("unused_layers_set_on_vias");
    let result = run(
        &mut ws,
        json!({"command": "remove_unused_pads", "vias": true, "mode": "keep_start_end"}),
    )
    .unwrap();
    assert_eq!(mode(&ws, VIA), RemoveExceptStartAndEnd);
    assert_eq!(mode(&ws, BLIND_DEEP), RemoveExceptStartAndEnd);
    assert_eq!(
        mode(&ws, MICROVIA),
        KeepAll,
        "a microvia spans one layer pair"
    );
    assert_eq!(mode(&ws, BLIND_SHALLOW), KeepAll);
    assert_eq!(mode(&ws, LOCKED_VIA), KeepAll);
    assert_eq!(mode(&ws, H1_PTH), KeepAll, "pads weren't asked for");
    assert_eq!(skipped_ids(&result), [LOCKED_VIA]);
    let changed: Vec<&str> = result["changed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap())
        .collect();
    assert!(
        changed.contains(&VIA) && changed.contains(&BLIND_DEEP),
        "{result}"
    );

    let result = run(
        &mut ws,
        json!({"command": "remove_unused_pads", "mode": "remove_all", "include_locked": true}),
    )
    .unwrap();
    assert!(skipped_ids(&result).is_empty(), "{result}");
    assert_eq!(mode(&ws, VIA), RemoveAll);
    assert_eq!(mode(&ws, LOCKED_VIA), RemoveAll);
    // Neither kind asked for: both. The locked footprint's pad goes too, with include_locked.
    assert_eq!(mode(&ws, H1_PTH), RemoveAll);
    assert_eq!(mode(&ws, H2_PTH), RemoveAll);
    assert_eq!(mode(&ws, H1_SMD), KeepAll, "only plated through-hole pads");
    assert_eq!(mode(&ws, H1_NPTH), KeepAll, "only plated through-hole pads");

    run(
        &mut ws,
        json!({"command": "remove_unused_pads", "mode": "restore", "include_locked": true}),
    )
    .unwrap();
    for uuid in [VIA, BLIND_DEEP, LOCKED_VIA, H1_PTH, H2_PTH] {
        assert_eq!(mode(&ws, uuid), KeepAll, "{uuid}");
    }

    let e = run(
        &mut ws,
        json!({"command": "remove_unused_pads", "mode": "keep_everything"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(e.message.contains("keep_start_end"), "{e:?}");
}

/// With `ids`, only the named footprints' pads, named pads and named vias change, as the
/// dialog's "Selected only". A locked footprint's pads are listed in `skipped`.
#[test]
fn unused_pads_on_selected_footprints() {
    use UnconnectedLayerMode::*;
    let mut ws = opened("unused_pads_on_selected_footprints");
    let result = run(
        &mut ws,
        json!({"command": "remove_unused_pads", "ids": ["H1", "H2"], "mode": "remove_all"}),
    )
    .unwrap();
    assert_eq!(mode(&ws, H1_PTH), RemoveAll);
    assert_eq!(mode(&ws, H1_SMD), KeepAll);
    assert_eq!(mode(&ws, H1_NPTH), KeepAll);
    assert_eq!(mode(&ws, H2_PTH), KeepAll);
    assert_eq!(mode(&ws, VIA), KeepAll, "the via wasn't named");
    assert_eq!(skipped_ids(&result), [H2_PTH]);

    // A pad named on its own, and a via; pads left out of the kinds.
    run(
        &mut ws,
        json!({"command": "remove_unused_pads", "ids": ["H2.1", VIA], "pads": false,
               "mode": "keep_start_end", "include_locked": true}),
    )
    .unwrap();
    assert_eq!(mode(&ws, H2_PTH), KeepAll, "pads: false");
    assert_eq!(mode(&ws, VIA), RemoveExceptStartAndEnd);
    run(
        &mut ws,
        json!({"command": "remove_unused_pads", "ids": ["H2.1"], "mode": "keep_start_end",
               "include_locked": true}),
    )
    .unwrap();
    assert_eq!(mode(&ws, H2_PTH), RemoveExceptStartAndEnd);

    let e = run(
        &mut ws,
        json!({"command": "remove_unused_pads", "ids": ["U99"], "mode": "remove_all"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound, "{e:?}");
}

/// Tracks and arcs take the current track width, vias the current via size and drill (the
/// Default class's, not their own net's Power class's), and a microvia its own net class's
/// microvia size. Other items are listed in `skipped`; a locked track
/// refuses the call until `include_locked`, as Override locks.
#[test]
fn change_track_width_takes_the_current_width() {
    let mut ws = opened("change_track_width_takes_the_current_width");
    let before = run(&mut ws, json!({"command": "board_summary"})).unwrap();
    let e = run(
        &mut ws,
        json!({"command": "change_track_width", "ids": [TRACK_F, LOCKED_TRACK]}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(e.message.contains(LOCKED_TRACK), "{e:?}");
    assert_eq!(width(&ws, TRACK_F), 200_000, "nothing changes");

    let result = run(
        &mut ws,
        json!({"command": "change_track_width",
               "ids": [TRACK_F, TRACK_IN1, ARC_B, VIA, MICROVIA, "H1"]}),
    )
    .unwrap();
    assert_eq!(revision(&result), before["revision"].as_u64().unwrap() + 1);
    for uuid in [TRACK_F, TRACK_IN1, ARC_B] {
        assert_eq!(width(&ws, uuid), 300_000, "{uuid}");
    }
    assert_eq!(via_size(&ws, VIA), (900_000, 450_000));
    assert_eq!(
        via_size(&ws, MICROVIA),
        (450_000, 200_000),
        "Power's microvia size"
    );
    if let BoardItem::Via(v) = item(&ws, VIA) {
        assert_eq!(v.padstack.mode(), PadstackMode::Normal);
    }
    assert_eq!(width(&ws, LOCKED_TRACK), 200_000);
    assert_eq!(skipped_ids(&result), ["H1"]);

    run(
        &mut ws,
        json!({"command": "change_track_width", "ids": [LOCKED_TRACK], "include_locked": true}),
    )
    .unwrap();
    assert_eq!(width(&ws, LOCKED_TRACK), 300_000);
}

/// Next moves the tracks to the copper layer after the first named track's, previous to the one
/// before, wrapping round; every track goes to that one layer, and vias stay.
#[test]
fn change_track_layer_next_and_back() {
    let mut ws = opened("change_track_layer_next_and_back");
    let result = run(
        &mut ws,
        json!({"command": "change_track_layer", "ids": [TRACK_F, VIA], "direction": "next"}),
    )
    .unwrap();
    assert_eq!(result["layer"], "In1.Cu", "{result}");
    assert_eq!(layer(&ws, TRACK_F), PcbLayerId::IN1_CU);
    assert!(matches!(item(&ws, VIA), BoardItem::Via(v) if v.layer() == PcbLayerId::F_CU));

    run(
        &mut ws,
        json!({"command": "change_track_layer", "ids": [TRACK_F], "direction": "previous"}),
    )
    .unwrap();
    assert_eq!(layer(&ws, TRACK_F), PcbLayerId::F_CU);

    // F.Cu's previous layer wraps round to B.Cu; the In1.Cu track and the B.Cu arc go there too.
    let result = run(
        &mut ws,
        json!({"command": "change_track_layer", "ids": [TRACK_F, TRACK_IN1, ARC_B],
               "direction": "previous"}),
    )
    .unwrap();
    assert_eq!(result["layer"], "B.Cu", "{result}");
    for uuid in [TRACK_F, TRACK_IN1, ARC_B] {
        assert_eq!(layer(&ws, uuid), PcbLayerId::B_CU, "{uuid}");
    }
    // The inner layers in stack order: In1.Cu, In2.Cu, then B.Cu.
    run(
        &mut ws,
        json!({"command": "change_track_layer", "ids": [TRACK_IN1], "direction": "next"}),
    )
    .unwrap();
    assert_eq!(
        layer(&ws, TRACK_IN1),
        PcbLayerId::F_CU,
        "B.Cu wraps to F.Cu"
    );
    for expected in [PcbLayerId::IN1_CU, PcbLayerId(6), PcbLayerId::B_CU] {
        run(
            &mut ws,
            json!({"command": "change_track_layer", "ids": [TRACK_IN1], "direction": "next"}),
        )
        .unwrap();
        assert_eq!(layer(&ws, TRACK_IN1), expected);
    }
    run(
        &mut ws,
        json!({"command": "change_track_layer", "ids": [TRACK_IN1], "direction": "previous"}),
    )
    .unwrap();
    assert_eq!(
        layer(&ws, TRACK_IN1),
        PcbLayerId(6),
        "B.Cu's previous is In2.Cu"
    );
    // B.Cu's next wraps to F.Cu.
    run(
        &mut ws,
        json!({"command": "change_track_layer", "ids": [ARC_B], "direction": "next"}),
    )
    .unwrap();
    assert_eq!(layer(&ws, ARC_B), PcbLayerId::F_CU);

    let e = run(
        &mut ws,
        json!({"command": "change_track_layer", "ids": [TRACK_F], "direction": "up"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    let e = run(
        &mut ws,
        json!({"command": "change_track_layer", "ids": [LOCKED_TRACK], "direction": "next"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert_eq!(layer(&ws, LOCKED_TRACK), PcbLayerId::F_CU);
}

/// The three go in a batch as one revision and one undo step.
#[test]
fn track_tools_go_in_a_batch() {
    use UnconnectedLayerMode::*;
    let mut ws = opened("track_tools_go_in_a_batch");
    let before = run(&mut ws, json!({"command": "board_summary"})).unwrap();
    let result = run(
        &mut ws,
        json!({"command": "batch", "commands": [
            {"command": "change_track_width", "ids": [TRACK_F]},
            {"command": "change_track_layer", "ids": [TRACK_F], "direction": "next"},
            {"command": "remove_unused_pads", "ids": [VIA], "mode": "remove_all"},
        ]}),
    )
    .unwrap();
    assert_eq!(revision(&result), before["revision"].as_u64().unwrap() + 1);
    assert_eq!(width(&ws, TRACK_F), 300_000);
    assert_eq!(layer(&ws, TRACK_F), PcbLayerId::IN1_CU);
    assert_eq!(mode(&ws, VIA), RemoveAll);

    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert_eq!(width(&ws, TRACK_F), 200_000);
    assert_eq!(layer(&ws, TRACK_F), PcbLayerId::F_CU);
    assert_eq!(mode(&ws, VIA), KeepAll);
}
