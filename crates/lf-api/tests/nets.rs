// Ported from KiCad: none (Leadframe's own tests)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `rename_net` and `delete_net`.

#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;

use lf_api::{ApiError, Command, Envelope, ErrorCode, Workspace};
use lf_board::pcb_generator::GeneratorValue;
use lf_board::{Board, BoardItem, Kiid};
use lf_commit::Origin;
use serde_json::{Value, json};

const FIXTURE: &str = "nets";

/// The fixture's items by UUID. R1's pads are on SIG and GND, R2 (locked) is on SIG and VCC.
const SIG_TRACK: &str = "00000000-0000-4000-8000-000000000001";
const GND_TRACK: &str = "00000000-0000-4000-8000-000000000002";
const GND_VIA: &str = "00000000-0000-4000-8000-000000000003";
const GND_ZONE: &str = "00000000-0000-4000-8000-000000000004";
const R1: &str = "00000000-0000-4000-8000-000000000010";
const R1_GND: &str = "00000000-0000-4000-8000-000000000012";
const R2_SIG: &str = "00000000-0000-4000-8000-000000000021";

/// A fresh copy of the fixture board and its project, opened. GND is in the Power class by
/// name; VCC is by the pattern `VCC*`. SPARE is on no item, only in the net chain CH.
fn opened(name: &str) -> Workspace {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-nets")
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

fn net_of(ws: &Workspace, uuid: &str) -> Option<String> {
    board(ws)
        .item(&Kiid::parse(uuid).unwrap())
        .unwrap()
        .net()
        .map(str::to_string)
}

fn net_names(ws: &Workspace) -> Vec<String> {
    board(ws).nets.iter().map(|n| n.name.clone()).collect()
}

fn revision(ws: &Workspace) -> u64 {
    ws.documents()[0].revision()
}

fn classes(ws: &mut Workspace, net: &str) -> Value {
    let list = run(ws, json!({"command": "list_nets", "net": net})).unwrap();
    list["nets"][0]["classes"].clone()
}

fn changed_ids(result: &Value) -> Vec<String> {
    let mut ids: Vec<String> = result["changed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap().to_string())
        .collect();
    ids.sort();
    ids
}

const GND_ITEMS: [&str; 4] = [R1_GND, GND_TRACK, GND_VIA, GND_ZONE];

#[test]
fn rename_net_and_undo() {
    let mut ws = opened("rename_net_and_undo");
    let nets = net_names(&ws);
    assert_eq!(classes(&mut ws, "GND"), json!(["Power", "Default"]));
    let result = run(
        &mut ws,
        json!({"command": "rename_net", "net": "GND", "name": "AGND"}),
    )
    .unwrap();
    assert_eq!(result["revision"], 1, "{result}");
    // The footprint stands for its pad; the locked track is renamed too, as in KiCad.
    assert_eq!(
        changed_ids(&result),
        vec![GND_TRACK, GND_VIA, GND_ZONE, R1],
        "{result}"
    );
    for item in GND_ITEMS {
        assert_eq!(net_of(&ws, item).as_deref(), Some("AGND"), "{item}");
    }
    // The net keeps its place in the list.
    let renamed: Vec<String> = nets
        .iter()
        .map(|n| if n == "GND" { "AGND".into() } else { n.clone() })
        .collect();
    assert_eq!(net_names(&ws), renamed);
    // The zone's fill isn't refilled, so it is stale.
    let zone = Kiid::parse(GND_ZONE).unwrap();
    assert!(ws.documents()[0].stale_zones.contains(&zone));
    // The project's assignment by name stays with GND, as KiCad's rename leaves it.
    assert_eq!(classes(&mut ws, "AGND"), json!(["Default"]));
    // A pattern matches the new name as it would any.
    run(
        &mut ws,
        json!({"command": "rename_net", "net": "VCC", "name": "VCC_IO"}),
    )
    .unwrap();
    assert_eq!(classes(&mut ws, "VCC_IO"), json!(["Power", "Default"]));

    run(&mut ws, json!({"command": "undo"})).unwrap();
    let result = run(&mut ws, json!({"command": "undo"})).unwrap();
    assert_eq!(result["revision"], 4, "{result}");
    for item in GND_ITEMS {
        assert_eq!(net_of(&ws, item).as_deref(), Some("GND"), "{item}");
    }
    assert_eq!(net_names(&ws), nets);
    assert_eq!(classes(&mut ws, "GND"), json!(["Power", "Default"]));
    run(&mut ws, json!({"command": "redo"})).unwrap();
    assert_eq!(net_names(&ws), renamed);
    assert_eq!(net_of(&ws, GND_VIA).as_deref(), Some("AGND"));

    // A net on no item is renamed too, and keeps its chain.
    let result = run(
        &mut ws,
        json!({"command": "rename_net", "net": "SPARE", "name": "SPARE2"}),
    )
    .unwrap();
    assert_eq!(result["revision"], 6, "{result}");
    assert!(changed_ids(&result).is_empty(), "{result}");
    run(&mut ws, json!({"command": "save", "force": true})).unwrap();
    let saved = std::fs::read_to_string(&ws.documents()[0].path).unwrap();
    assert!(saved.contains("(net \"AGND\")"), "{saved}");
    assert!(!saved.contains("(net \"GND\")"), "{saved}");
    assert!(saved.contains("(net \"SPARE2\")"), "{saved}");
    assert!(!saved.contains("\"SPARE\""), "{saved}");
}

#[test]
fn rename_onto_an_existing_name_is_invalid() {
    let mut ws = opened("rename_onto_an_existing_name_is_invalid");
    let e = run(
        &mut ws,
        json!({"command": "rename_net", "net": "GND", "name": "SIG"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    assert!(e.message.contains("already in use"), "{e:?}");
    // Its own name is in use too, and an empty one is refused.
    for name in ["GND", "", "/sheet/", "A\nB"] {
        let e = run(
            &mut ws,
            json!({"command": "rename_net", "net": "GND", "name": name}),
        )
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{name}: {e:?}");
    }
    // KiCad refuses a new name whose last part, after the path, names a net.
    let e = run(
        &mut ws,
        json!({"command": "rename_net", "net": "GND", "name": "/sheet/SIG"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    let e = run(
        &mut ws,
        json!({"command": "rename_net", "net": "NOPE", "name": "X"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound, "{e:?}");
    assert_eq!(revision(&ws), 0);
    assert_eq!(net_of(&ws, GND_VIA).as_deref(), Some("GND"));
}

#[test]
fn delete_net_leaves_items_unconnected() {
    let mut ws = opened("delete_net_leaves_items_unconnected");
    let nets = net_names(&ws);
    let result = run(
        &mut ws,
        json!({"command": "delete_net", "net": "GND", "include_locked": true}),
    )
    .unwrap();
    assert_eq!(result["revision"], 1, "{result}");
    assert_eq!(
        changed_ids(&result),
        vec![GND_TRACK, GND_VIA, GND_ZONE, R1],
        "{result}"
    );
    for item in GND_ITEMS {
        assert_eq!(net_of(&ws, item), None, "{item}");
    }
    assert!(!net_names(&ws).contains(&"GND".to_string()));
    let zone = Kiid::parse(GND_ZONE).unwrap();
    assert!(ws.documents()[0].stale_zones.contains(&zone));
    // Other nets are left alone.
    assert_eq!(net_of(&ws, SIG_TRACK).as_deref(), Some("SIG"));
    assert_eq!(net_of(&ws, R2_SIG).as_deref(), Some("SIG"));
    let e = run(&mut ws, json!({"command": "delete_net", "net": "GND"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound, "{e:?}");

    run(&mut ws, json!({"command": "undo"})).unwrap();
    for item in GND_ITEMS {
        assert_eq!(net_of(&ws, item).as_deref(), Some("GND"), "{item}");
    }
    let mut sorted = net_names(&ws);
    sorted.sort();
    let mut expected = nets.clone();
    expected.sort();
    assert_eq!(sorted, expected);

    // A net on no item goes, and its undo brings back its chain.
    let result = run(&mut ws, json!({"command": "delete_net", "net": "SPARE"})).unwrap();
    assert_eq!(result["revision"], 3, "{result}");
    assert!(!net_names(&ws).contains(&"SPARE".to_string()));
    run(&mut ws, json!({"command": "undo"})).unwrap();
    let spare = board(&ws).nets.iter().find(|n| n.name == "SPARE").unwrap();
    assert_eq!(spare.net_chain, "CH");
}

/// A locked item on the net refuses a delete unless `include_locked`, and nothing changes.
#[test]
fn delete_net_refuses_a_locked_item() {
    let mut ws = opened("delete_net_refuses_a_locked_item");
    let e = run(&mut ws, json!({"command": "delete_net", "net": "GND"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    assert!(
        e.message.contains(GND_TRACK) && e.message.contains("include_locked"),
        "{e:?}"
    );
    assert_eq!(revision(&ws), 0);
    assert_eq!(net_of(&ws, GND_VIA).as_deref(), Some("GND"));
    // A pad of a locked footprint is locked as KiCad judges it.
    let e = run(&mut ws, json!({"command": "delete_net", "net": "VCC"})).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    run(
        &mut ws,
        json!({"command": "delete_net", "net": "VCC", "include_locked": true}),
    )
    .unwrap();
    assert!(!net_names(&ws).contains(&"VCC".to_string()));
}

/// A batch that deleted a net from the middle of the list and then failed leaves the list
/// exactly as it was, so the clients' net numbers still match the server's.
#[test]
fn a_failed_batch_keeps_the_net_order() {
    let mut ws = opened("a_failed_batch_keeps_the_net_order");
    let nets = net_names(&ws);
    assert!(nets.iter().position(|n| n == "GND") < Some(nets.len() - 1));
    let e = run(
        &mut ws,
        json!({"command": "batch", "commands": [
            {"command": "delete_net", "net": "GND", "include_locked": true},
            {"command": "rename_net", "net": "NOPE", "name": "X"},
        ]}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::BatchFailed, "{e:?}");
    assert_eq!(net_names(&ws), nets);
    assert_eq!(net_of(&ws, GND_VIA).as_deref(), Some("GND"));
    assert_eq!(revision(&ws), 0);
}

#[test]
fn net_commands_go_in_a_batch() {
    let mut ws = opened("net_commands_go_in_a_batch");
    let nets = net_names(&ws);
    let result = run(
        &mut ws,
        json!({"command": "batch", "commands": [
            {"command": "rename_net", "net": "SIG", "name": "DATA"},
            {"command": "delete_net", "net": "GND", "include_locked": true},
            {"command": "set_properties", "ids": [GND_VIA], "properties": {"Net": "DATA"}},
        ]}),
    )
    .unwrap();
    assert_eq!(result["revision"], 1, "{result}");
    assert_eq!(net_of(&ws, SIG_TRACK).as_deref(), Some("DATA"));
    assert_eq!(net_of(&ws, GND_VIA).as_deref(), Some("DATA"));
    // The track the via joins, left on no net, takes the via's net as the batch spreads nets.
    assert_eq!(net_of(&ws, GND_TRACK).as_deref(), Some("DATA"));
    assert_eq!(net_of(&ws, R1_GND), None);
    assert!(!net_names(&ws).contains(&"GND".to_string()));
    assert!(!net_names(&ws).contains(&"SIG".to_string()));
    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert_eq!(net_of(&ws, SIG_TRACK).as_deref(), Some("SIG"));
    assert_eq!(net_of(&ws, GND_VIA).as_deref(), Some("GND"));
    let mut sorted = net_names(&ws);
    sorted.sort();
    let mut expected = nets.clone();
    expected.sort();
    assert_eq!(sorted, expected);

    // A name one step frees can't be taken by another in the same batch.
    let e = run(
        &mut ws,
        json!({"command": "batch", "commands": [
            {"command": "delete_net", "net": "GND", "include_locked": true},
            {"command": "rename_net", "net": "SIG", "name": "GND"},
        ]}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::BatchFailed, "{e:?}");
    assert_eq!(e.failed_index, Some(1), "{e:?}");
    assert_eq!(revision(&ws), 2);
    // Without `include_locked`, the locked GND track refuses the step.
    let e = run(
        &mut ws,
        json!({"command": "batch", "commands": [{"command": "delete_net", "net": "GND"}]}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::BatchFailed, "{e:?}");
    assert!(e.message.contains(GND_TRACK), "{e:?}");
    assert_eq!(net_of(&ws, GND_VIA).as_deref(), Some("GND"));
}

/// The QA board with via stitching: one area stitches GND and guards SIGNAL.
fn opened_via_stitch(name: &str) -> Workspace {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-nets")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join(
        "../../vendor/kicad/qa/data/downgrade/regressions/via_generators/via_generators.kicad_pcb",
    );
    std::fs::copy(src, dir.join("via_generators.kicad_pcb")).unwrap();
    let mut ws = Workspace::new(dir);
    run(
        &mut ws,
        json!({"command": "open_board", "path": "via_generators.kicad_pcb"}),
    )
    .unwrap();
    ws
}

fn stitch_net(ws: &Workspace, key: &str) -> Option<String> {
    let id = Kiid::parse("7db29924-0d40-495c-a264-6342acc2d214").unwrap();
    let Some(BoardItem::Generator(g)) = board(ws).item(&id) else {
        panic!("a generator");
    };
    match g.properties.get(key) {
        Some(GeneratorValue::Text(t)) => Some(t.clone()),
        _ => None,
    }
}

/// A rename reaches a via stitching area's net names, so it goes on stitching its net. KiCad
/// reaches them only once the area's net binding was set in the session, so on a board just
/// opened its file keeps the old name: a listed difference. After a delete the area keeps the
/// name it had, as in KiCad.
#[test]
fn via_stitching_follows_a_rename() {
    let mut ws = opened_via_stitch("via_stitching_follows_a_rename");
    run(
        &mut ws,
        json!({"command": "rename_net", "net": "GND", "name": "GND_A"}),
    )
    .unwrap();
    assert_eq!(stitch_net(&ws, "net_name").as_deref(), Some("GND_A"));
    assert_eq!(
        stitch_net(&ws, "guarded_net_name").as_deref(),
        Some("SIGNAL")
    );
    run(&mut ws, json!({"command": "delete_net", "net": "SIGNAL"})).unwrap();
    assert_eq!(
        stitch_net(&ws, "guarded_net_name").as_deref(),
        Some("SIGNAL")
    );
    run(&mut ws, json!({"command": "undo"})).unwrap();
    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert_eq!(stitch_net(&ws, "net_name").as_deref(), Some("GND"));
}
