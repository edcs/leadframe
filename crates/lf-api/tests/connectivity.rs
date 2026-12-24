// Ported from KiCad: none (Leadframe's checks that open boards keep KiCad's nets)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Nets spread as KiCad spreads them: when a board opens, in every edit, and back again in undo
//! and redo, which restore what the edit recorded.
//!
//! The fixture has R1 with pads on A and B, a loose track to its right, R3 with a pad on C beside a
//! loose track that a group holds, and R4 and R5, whose pads on D a zone's fill joins.

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_api::document::WARN_NET_REASSIGNED;
use lf_api::{ApiError, ChangeSet, Command, Document, Envelope, ReadWarning, Workspace};
use lf_board::{Board, ItemId, Kiid};
use lf_commit::Origin;
use lf_connectivity::Connectivity;
use lf_geom::Vector2I;
use serde_json::Value;

const FIXTURE: &str = "loose_track.kicad_pcb";

fn id(n: u32) -> ItemId {
    Kiid::parse(&format!("00000000-0000-4000-8000-{n:012}")).expect("a UUID")
}

/// R1, whose first pad is on A.
const R1: u32 = 1;
/// The loose track beside R1.
const TRACK: u32 = 20;
/// The loose track in the group `loose`.
const GROUPED: u32 = 21;
const ZONE: u32 = 30;

fn fixture_path() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(FIXTURE)
}

/// A fresh directory under `target/tmp` holding a copy of the fixture.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-connectivity")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(fixture_path(), dir.join(FIXTURE)).unwrap();
    dir
}

fn opened(name: &str) -> Workspace {
    let mut ws = Workspace::new(scratch(name));
    run(
        &mut ws,
        Command::OpenBoard {
            path: FIXTURE.into(),
        },
    )
    .unwrap();
    ws
}

fn agent() -> Origin {
    Origin::Agent {
        client: "test".into(),
    }
}

/// The result and the change set.
fn run(ws: &mut Workspace, command: Command) -> Result<(Value, Option<ChangeSet>), ApiError> {
    ws.execute(Envelope::new(command), agent())
}

fn doc(ws: &Workspace) -> &Document {
    &ws.documents()[0]
}

fn board(ws: &Workspace) -> &Board {
    &doc(ws).board
}

/// A copy of the board's engine, with its missing connections worked out.
fn engine(ws: &Workspace) -> Connectivity {
    let mut engine = doc(ws).connectivity().clone();
    engine.refresh_unconnected(board(ws));
    engine
}

fn net(ws: &Workspace, n: u32) -> Option<String> {
    board(ws).item(&id(n)).unwrap().net().map(str::to_string)
}

fn mv(id: &str, x: f64, y: f64) -> Command {
    Command::MoveFootprint {
        id: id.into(),
        x,
        y,
    }
}

/// The IDs a result lists as changed, sorted.
fn changed(result: &Value) -> Vec<String> {
    let mut ids: Vec<String> = result["changed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["id"].as_str().unwrap().to_string())
        .collect();
    ids.sort();
    ids
}

/// The IDs a change set carries, sorted.
fn carried(set: &ChangeSet) -> Vec<String> {
    let mut ids: Vec<String> = set.items.iter().map(|i| i.id.clone()).collect();
    ids.sort();
    ids
}

fn names(numbers: &[u32]) -> Vec<String> {
    let mut ids: Vec<String> = numbers.iter().map(|n| id(*n).to_string()).collect();
    ids.sort();
    ids
}

#[track_caller]
fn assert_same(a: &Connectivity, b: &Connectivity, board: &Board, what: &str) {
    if a != b {
        let difference = a.difference(b, board);
        panic!("{what}: the engines differ: {difference:?}");
    }
}

const VCU118: &str = "../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0";

#[test]
fn open_reports_reassigned_nets() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(VCU118);
    let mut ws = Workspace::new(&root);
    let (info, _) = run(
        &mut ws,
        Command::OpenBoard {
            path: "8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb".into(),
        },
    )
    .unwrap();
    let warnings: Vec<ReadWarning> = serde_json::from_value(info["warnings"].clone()).unwrap();
    assert!(
        warnings.contains(&ReadWarning {
            kind: WARN_NET_REASSIGNED.into(),
            count: 1876,
        }),
        "{warnings:?}"
    );
    assert_eq!(info["dirty"], false);
    assert_eq!(info["lossless_save"], true, "{info}");
    assert!(!doc(&ws).dirty);
}

#[test]
fn a_board_whose_nets_stay_reports_nothing() {
    let ws = opened("a_board_whose_nets_stay_reports_nothing");
    assert!(
        doc(&ws)
            .warnings
            .iter()
            .all(|w| w.kind != WARN_NET_REASSIGNED),
        "{:?}",
        doc(&ws).warnings
    );
    assert!(!doc(&ws).dirty);
    assert!(doc(&ws).lossy.is_none(), "{:?}", doc(&ws).lossy);
}

#[test]
fn a_move_lists_the_track_whose_net_changed() {
    let mut ws = opened("a_move_lists_the_track_whose_net_changed");
    let before = engine(&ws);
    assert_eq!(net(&ws, TRACK), None);

    // R1's first pad lands on the end of the track.
    let (result, set) = run(&mut ws, mv("R1", 121.0, 100.0)).unwrap();
    assert_eq!(net(&ws, TRACK).as_deref(), Some("A"));
    assert_eq!(changed(&result), names(&[R1, TRACK]), "{result}");
    assert_eq!(carried(&set.unwrap()), names(&[R1, TRACK]));
    let summary = result["changed"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == id(TRACK).to_string())
        .unwrap();
    assert_eq!(summary["kind"], "track");
    let after = engine(&ws);
    assert_same(
        &after,
        &Connectivity::build(board(&ws)),
        board(&ws),
        "after the move",
    );

    let (result, set) = run(&mut ws, Command::Undo).unwrap();
    assert_eq!(net(&ws, TRACK), None);
    assert_eq!(changed(&result), names(&[R1, TRACK]), "{result}");
    assert_eq!(carried(&set.unwrap()), names(&[R1, TRACK]));
    assert_same(&engine(&ws), &before, board(&ws), "after the undo");

    let (result, set) = run(&mut ws, Command::Redo).unwrap();
    assert_eq!(net(&ws, TRACK).as_deref(), Some("A"));
    assert_eq!(changed(&result), names(&[R1, TRACK]), "{result}");
    assert_eq!(carried(&set.unwrap()), names(&[R1, TRACK]));
    assert_same(&engine(&ws), &after, board(&ws), "after the redo");
}

#[test]
fn a_batch_spreads_nets_once_at_the_end() {
    let mut ws = opened("a_batch_spreads_nets_once_at_the_end");
    // The first step puts R1's pad on the track, and the second takes it off again.
    let (result, _) = run(
        &mut ws,
        Command::Batch {
            commands: vec![mv("R1", 121.0, 100.0), mv("R1", 90.0, 100.0)],
            expected_revision: None,
        },
    )
    .unwrap();
    assert_eq!(net(&ws, TRACK), None);
    assert_eq!(changed(&result), names(&[R1]), "{result}");
    assert_same(
        &engine(&ws),
        &Connectivity::build(board(&ws)),
        board(&ws),
        "after the batch",
    );
}

#[test]
fn a_group_member_track_can_change_net() {
    let mut ws = opened("a_group_member_track_can_change_net");
    // The grouped track moves onto R3's pad on C.
    let (result, set) = run(
        &mut ws,
        Command::MoveGroup {
            id: "loose".into(),
            dx: 10.0,
            dy: 0.0,
        },
    )
    .unwrap();
    assert_eq!(net(&ws, GROUPED).as_deref(), Some("C"));
    assert_eq!(changed(&result), names(&[GROUPED]), "{result}");
    assert_eq!(carried(&set.unwrap()), names(&[GROUPED]));
    let commit = doc(&ws).history.latest().unwrap();
    assert_eq!(commit.changes.len(), 1);
    let change = &commit.changes[0];
    let (lf_board::BoardItem::Track(was), Some(lf_board::BoardItem::Track(now))) =
        (change.before.as_ref().unwrap(), change.after.as_ref())
    else {
        panic!("not a track");
    };
    assert_eq!((was.net.as_deref(), was.start.x), (None, 140_000_000));
    assert_eq!((now.net.as_deref(), now.start.x), (Some("C"), 150_000_000));

    run(&mut ws, Command::Undo).unwrap();
    assert_eq!(net(&ws, GROUPED), None);
}

#[test]
fn a_refused_batch_leaves_the_engine_alone() {
    let mut ws = opened("a_refused_batch_leaves_the_engine_alone");
    let before = engine(&ws);
    let board_before = board(&ws).clone();
    let error = run(
        &mut ws,
        Command::Batch {
            commands: vec![mv("R1", 121.0, 100.0), mv("R9", 0.0, 0.0)],
            expected_revision: None,
        },
    )
    .unwrap_err();
    assert_eq!(error.code, lf_api::ErrorCode::BatchFailed, "{error:?}");
    assert_eq!(board(&ws), &board_before);
    assert_same(&engine(&ws), &before, board(&ws), "after the refused batch");
    assert_eq!(doc(&ws).revision(), 0);
}

#[test]
fn a_refused_edit_leaves_the_engine_alone() {
    let mut ws = opened("a_refused_edit_leaves_the_engine_alone");
    let before = engine(&ws);
    let board_before = board(&ws).clone();
    let unknown = run(&mut ws, mv("R9", 121.0, 100.0)).unwrap_err();
    assert_eq!(unknown.code, lf_api::ErrorCode::NotFound, "{unknown:?}");
    // R1's pad would land on the track, but the place can't be on the board.
    let outside = run(&mut ws, mv("R1", 121.0, 1.0e12)).unwrap_err();
    assert_eq!(
        outside.code,
        lf_api::ErrorCode::InvalidArgument,
        "{outside:?}"
    );
    assert_eq!(board(&ws), &board_before);
    assert_same(&engine(&ws), &before, board(&ws), "after the refused edits");
    assert_eq!(net(&ws, TRACK), None);
    assert_eq!(doc(&ws).revision(), 0);
}

#[test]
fn a_reload_builds_it_again() {
    let dir = scratch("a_reload_builds_it_again");
    let path = dir.join(FIXTURE);
    let mut document = Document::open(&path, FIXTURE.into()).unwrap();
    // An edit the reload throws away: R3 leaves its place.
    document
        .execute(Envelope::new(mv("R3", 0.0, 0.0)), agent())
        .unwrap();

    // The file on disk now has R1 on the track, whose net it doesn't name yet.
    let mut on_disk = lf_pcb_io::read_board(&std::fs::read_to_string(&path).unwrap()).unwrap();
    on_disk
        .set_footprint_position(&id(R1), Vector2I::new(121_000_000, 100_000_000))
        .unwrap();
    let text = lf_pcb_io::save_board(&on_disk).unwrap();
    std::fs::write(&path, &text).unwrap();
    document.reload().unwrap();

    let (loaded, changes) = Connectivity::load(&mut lf_pcb_io::read_board(&text).unwrap());
    assert_eq!(changes.len(), 1);
    let document = &document;
    assert_eq!(
        document.board.item(&id(TRACK)).unwrap().net(),
        Some("A"),
        "the reload spreads nets"
    );
    assert!(document.warnings.contains(&ReadWarning {
        kind: WARN_NET_REASSIGNED.into(),
        count: 1,
    }));
    assert!(!document.dirty);
    assert_same(
        document.connectivity(),
        &loaded,
        &document.board,
        "after the reload",
    );
}

#[test]
fn a_stale_fill_is_kept() {
    let mut ws = opened("a_stale_fill_is_kept");
    let zone = board(&ws).item(&id(ZONE)).cloned();
    let count = doc(&ws).connectivity().unconnected_count();
    // R4's pad leaves the zone's fill, which isn't filled again.
    run(&mut ws, mv("R4", 162.0, 130.0)).unwrap();
    assert_eq!(board(&ws).item(&id(ZONE)).cloned(), zone);
    assert_eq!(engine(&ws).unconnected_count(), count + 1);
}

/// A change set lists the nets the board gained since the last one, in the board's order, so a
/// replica numbers them as the server does whatever order its items come in. No command makes
/// a net yet, so the board gains them here as one would, before an edit.
#[test]
fn a_change_set_lists_the_nets_the_board_gained() {
    let dir = scratch("a_change_set_lists_the_nets_the_board_gained");
    let mut document = Document::open(&dir.join(FIXTURE), FIXTURE.into()).unwrap();
    let first = document
        .execute(Envelope::new(mv("R3", 0.0, 0.0)), agent())
        .unwrap()
        .1
        .unwrap();
    assert!(first.nets.is_empty(), "{:?}", first.nets);

    document.board.find_or_add_net("Z_NEW");
    document.board.find_or_add_net("A_NEW");
    let set = document
        .execute(Envelope::new(mv("R3", 1.0, 0.0)), agent())
        .unwrap()
        .1
        .unwrap();
    assert_eq!(set.nets, ["Z_NEW", "A_NEW"]);
    let json = serde_json::to_value(&set).unwrap();
    assert_eq!(json["nets"], serde_json::json!(["Z_NEW", "A_NEW"]));

    // Told once: the next change set lists none, and leaves the field out.
    let next = document
        .execute(Envelope::new(mv("R3", 2.0, 0.0)), agent())
        .unwrap()
        .1
        .unwrap();
    assert!(next.nets.is_empty());
    assert!(serde_json::to_value(&next).unwrap().get("nets").is_none());
}

/// A four-layer board with a via that removes its unused inner layers, and a track on In1.Cu
/// that ends on it.
const UNUSED_LAYERS: &str = "unused_layers.kicad_pcb";
const VIA: u32 = 1;
const VIA_TRACK: u32 = 2;
/// H1's plated pad, which removes its unused layers and nothing connects to.
const HOLE_PAD: u32 = 11;
/// H1's unplated hole, as big as its pad.
const HOLE: u32 = 12;

fn unused_layers(name: &str) -> Workspace {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-connectivity")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(
        fixture_path().with_file_name(UNUSED_LAYERS),
        dir.join(UNUSED_LAYERS),
    )
    .unwrap();
    let mut ws = Workspace::new(dir);
    run(
        &mut ws,
        Command::OpenBoard {
            path: UNUSED_LAYERS.into(),
        },
    )
    .unwrap();
    ws
}

fn get_item(ws: &mut Workspace, n: u32) -> Value {
    run(
        ws,
        Command::GetItem {
            id: id(n).to_string(),
            include_fill: None,
        },
    )
    .unwrap()
    .0
}

#[test]
fn get_item_lists_copper_layers() {
    let mut ws = unused_layers("get_item_lists_copper_layers");
    let via = get_item(&mut ws, VIA);
    assert_eq!(
        via["copper_layers"],
        serde_json::json!(["F.Cu", "B.Cu", "In1.Cu"])
    );
    // `layers` keeps its meaning: the via is still found on a layer it has no copper on.
    let found = run(
        &mut ws,
        Command::FindItems {
            kinds: Some(vec!["via".into()]),
            layers: Some(vec!["In2.Cu".into()]),
            nets: None,
            footprint: None,
            text: None,
            area: None,
            limit: None,
        },
    )
    .unwrap()
    .0;
    assert_eq!(found["items"][0]["id"], id(VIA).to_string());
    assert_eq!(
        found["items"][0]["layers"],
        serde_json::json!(["F.Cu", "B.Cu", "In1.Cu", "In2.Cu"])
    );
    // A plated pad that removes its unused layers, with nothing connected, keeps its outer
    // copper; an unplated hole as big as its pad has none, as KiCad draws none for it.
    let pad = get_item(&mut ws, HOLE_PAD);
    assert_eq!(pad["copper_layers"], serde_json::json!(["F.Cu", "B.Cu"]));
    let hole = get_item(&mut ws, HOLE);
    assert_eq!(hole["copper_layers"], serde_json::json!([]));
    // `geometry` still gives the hole its shape on its copper layers.
    assert!(
        !hole["geometry"]["shapes"].as_array().unwrap().is_empty(),
        "{hole}"
    );
    // A track has no `copper_layers`.
    let track = get_item(&mut ws, VIA_TRACK);
    assert!(track.get("copper_layers").is_none(), "{track}");
}

const PCBNEW_DATA: &str = "../../vendor/kicad/qa/data/pcbnew";

/// A board from KiCad's test data, opened where it lies. Nothing here writes to it.
fn vendor_board(file: &str) -> Workspace {
    let mut ws = Workspace::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(PCBNEW_DATA));
    run(&mut ws, Command::OpenBoard { path: file.into() }).unwrap();
    ws
}

fn list_unconnected(net: Option<&str>, footprint: Option<&str>, limit: Option<usize>) -> Command {
    Command::ListUnconnected {
        net: net.map(str::to_string),
        footprint: footprint.map(str::to_string),
        limit,
    }
}

fn list_connected(id: &str, direct: Option<bool>, exclude_zones: Option<bool>) -> Command {
    Command::ListConnected {
        id: id.into(),
        direct,
        exclude_zones,
        limit: None,
    }
}

/// The `ref`s of an entry's two ends.
fn end_refs(item: &Value) -> [String; 2] {
    ["from", "to"].map(|end| item[end]["ref"].as_str().unwrap_or("").to_string())
}

#[test]
fn lists_every_missing_connection() {
    let mut ws = vendor_board("issue16182.kicad_pcb");
    let (list, set) = run(&mut ws, list_unconnected(None, None, None)).unwrap();
    assert!(set.is_none());
    assert_eq!(list["total"], 16, "{list}");
    assert_eq!(list["truncated"], false);
    assert_eq!(list["revision"], 0);
    assert_eq!(
        list["frame"],
        serde_json::json!({"origin": "page", "y_up": false})
    );
    let items = list["items"].as_array().unwrap();
    assert_eq!(items.len(), 16);
    let pair = items.iter().find(|item| {
        let mut refs = end_refs(item);
        refs.sort();
        item["net"] == "GND" && refs == ["SW202.2", "U103.1"]
    });
    assert!(pair.is_some(), "{list}");
    // In net-name order, then by length; each length is the straight line between the ends.
    let keys: Vec<(String, f64)> = items
        .iter()
        .map(|i| {
            (
                i["net"].as_str().unwrap().to_string(),
                i["length_mm"].as_f64().unwrap(),
            )
        })
        .collect();
    assert!(
        keys.is_sorted_by(|a, b| a.0 < b.0 || (a.0 == b.0 && a.1 <= b.1)),
        "{keys:?}"
    );
    for item in items {
        let at = |end: &str| {
            let p = &item[end]["position_mm"];
            (p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap())
        };
        let ((x0, y0), (x1, y1)) = (at("from"), at("to"));
        let length = item["length_mm"].as_f64().unwrap();
        assert!(((x1 - x0).hypot(y1 - y0) - length).abs() < 1e-6, "{item}");
        for end in ["from", "to"] {
            assert!(item[end]["id"].is_string(), "{item}");
            assert!(item[end]["kind"].is_string(), "{item}");
            assert!(
                !item[end]["layers"].as_array().unwrap().is_empty(),
                "{item}"
            );
        }
    }
    // The board's count and each net's agree with the list.
    let (summary, _) = run(&mut ws, Command::BoardSummary).unwrap();
    assert_eq!(summary["unconnected"], 16);
    let (nets, _) = run(
        &mut ws,
        Command::ListNets {
            net: None,
            name_contains: None,
        },
    )
    .unwrap();
    let gnd = nets["nets"]
        .as_array()
        .unwrap()
        .iter()
        .find(|n| n["name"] == "GND")
        .unwrap();
    let on_gnd = items.iter().filter(|i| i["net"] == "GND").count();
    assert_eq!(gnd["unconnected"], on_gnd);
    let sum: u64 = nets["nets"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["unconnected"].as_u64().unwrap())
        .sum();
    assert_eq!(sum, 16);
}

#[test]
fn filters_by_net_and_by_footprint() {
    let mut ws = vendor_board("issue16182.kicad_pcb");
    let all = run(&mut ws, list_unconnected(None, None, None)).unwrap().0;
    let all = all["items"].as_array().unwrap().clone();

    let gnd = run(&mut ws, list_unconnected(Some("GND"), None, None))
        .unwrap()
        .0;
    let expected: Vec<&Value> = all.iter().filter(|i| i["net"] == "GND").collect();
    assert!(!expected.is_empty());
    assert_eq!(gnd["total"], expected.len());
    assert_eq!(
        gnd["items"].as_array().unwrap().iter().collect::<Vec<_>>(),
        expected
    );

    let u103 = run(&mut ws, list_unconnected(None, Some("U103"), None))
        .unwrap()
        .0;
    let expected: Vec<&Value> = all
        .iter()
        .filter(|i| end_refs(i).iter().any(|r| r.starts_with("U103.")))
        .collect();
    assert!(!expected.is_empty());
    assert_eq!(u103["total"], expected.len());
    assert_eq!(
        u103["items"].as_array().unwrap().iter().collect::<Vec<_>>(),
        expected
    );

    // Both filters must hold.
    let both = run(&mut ws, list_unconnected(Some("GND"), Some("U103"), None))
        .unwrap()
        .0;
    assert!(
        both["items"]
            .as_array()
            .unwrap()
            .iter()
            .all(|i| i["net"] == "GND" && end_refs(i).iter().any(|r| r.starts_with("U103.")))
    );

    let error = run(&mut ws, list_unconnected(Some("NO_SUCH_NET"), None, None)).unwrap_err();
    assert_eq!(error.code, lf_api::ErrorCode::NotFound, "{error:?}");
    let error = run(&mut ws, list_unconnected(None, Some("U999"), None)).unwrap_err();
    assert_eq!(error.code, lf_api::ErrorCode::NotFound, "{error:?}");
}

#[test]
fn limit_truncates_and_keeps_the_total() {
    let mut ws = vendor_board("issue16182.kicad_pcb");
    let all = run(&mut ws, list_unconnected(None, None, None)).unwrap().0;
    let some = run(&mut ws, list_unconnected(None, None, Some(3)))
        .unwrap()
        .0;
    assert_eq!(some["total"], 16);
    assert_eq!(some["truncated"], true);
    assert_eq!(
        some["items"].as_array().unwrap()[..],
        all["items"].as_array().unwrap()[..3]
    );
    let exact = run(&mut ws, list_unconnected(None, None, Some(16)))
        .unwrap()
        .0;
    assert_eq!(exact["truncated"], false);
    let error = run(&mut ws, list_unconnected(None, None, Some(10_001))).unwrap_err();
    assert_eq!(error.code, lf_api::ErrorCode::InvalidArgument, "{error:?}");
}

/// A board with a path of copper and a zone; see the fixture.
const COPPER_PATH: &str = "copper_path.kicad_pcb";
const R1_PAD: u32 = 2;
const R2_PAD: u32 = 4;
const R6_PAD: u32 = 6;
const R4_PAD: u32 = 8;
const R5_PAD: u32 = 10;
const J1_PADS: [u32; 2] = [12, 13];
const JP1_PADS: [u32; 2] = [15, 16];
const PATH_TRACK: u32 = 20;
const PATH_VIA: u32 = 21;
const PATH_ZONE: u32 = 30;
const NOTE: u32 = 40;

fn copper_path(name: &str) -> Workspace {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-connectivity")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(
        fixture_path().with_file_name(COPPER_PATH),
        dir.join(COPPER_PATH),
    )
    .unwrap();
    let mut ws = Workspace::new(dir);
    run(
        &mut ws,
        Command::OpenBoard {
            path: COPPER_PATH.into(),
        },
    )
    .unwrap();
    ws
}

#[test]
fn positions_are_in_the_frame() {
    let mut ws = copper_path("positions_are_in_the_frame");
    let page = run(&mut ws, list_unconnected(None, None, None)).unwrap().0;
    assert_eq!(page["total"], 2, "{page}");
    let frame: lf_api::Frame =
        serde_json::from_value(serde_json::json!({"origin": "grid", "y_up": true})).unwrap();
    let framed = ws
        .execute(
            Envelope::new(list_unconnected(None, None, None)).in_frame(frame),
            agent(),
        )
        .unwrap()
        .0;
    assert_eq!(
        framed["frame"],
        serde_json::json!({"origin": "grid", "y_up": true})
    );
    // The grid origin is at (50, 60).
    for (a, b) in page["items"]
        .as_array()
        .unwrap()
        .iter()
        .zip(framed["items"].as_array().unwrap())
    {
        for end in ["from", "to"] {
            let (p, f) = (&a[end]["position_mm"], &b[end]["position_mm"]);
            assert_eq!(f["x"].as_f64().unwrap(), p["x"].as_f64().unwrap() - 50.0);
            assert_eq!(f["y"].as_f64().unwrap(), 60.0 - p["y"].as_f64().unwrap());
        }
        assert_eq!(a["length_mm"], b["length_mm"]);
    }
    // R6's pad is 20 mm from R1's.
    let a = &page["items"][0];
    assert_eq!(a["net"], "A");
    assert_eq!(a["length_mm"], 20.0);
    assert!(end_refs(a).contains(&"R6.1".to_string()), "{a}");
    assert!(
        [&a["from"]["id"], &a["to"]["id"]].contains(&&Value::from(id(R6_PAD).to_string())),
        "{a}"
    );
    assert_eq!(page["items"][1]["net"], "G");
}

/// The IDs a `list_connected` result lists, sorted.
fn connected_ids(result: &Value) -> Vec<String> {
    let mut ids: Vec<String> = result["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect();
    ids.sort();
    ids
}

#[test]
fn connected_follows_copper() {
    let mut ws = copper_path("connected_follows_copper");
    let pad = id(R1_PAD).to_string();
    let all = run(&mut ws, list_connected(&pad, None, None)).unwrap().0;
    assert_eq!(all["id"], pad);
    assert_eq!(all["total"], 3);
    assert_eq!(all["truncated"], false);
    assert_eq!(
        connected_ids(&all),
        names(&[PATH_TRACK, PATH_VIA, R2_PAD]),
        "{all}"
    );
    let r2 = all["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == id(R2_PAD).to_string())
        .unwrap();
    assert_eq!(r2["kind"], "pad");
    assert_eq!(r2["ref"], "R2.1");
    assert_eq!(r2["net"], "A");
    assert_eq!(r2["layers"], serde_json::json!(["B.Cu"]));
    let via = all["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["id"] == id(PATH_VIA).to_string())
        .unwrap();
    assert_eq!(via["kind"], "via");
    assert_eq!(via["ref"], Value::Null);

    let direct = run(&mut ws, list_connected(&pad, Some(true), None))
        .unwrap()
        .0;
    assert_eq!(connected_ids(&direct), names(&[PATH_TRACK]), "{direct}");

    // R4's pad reaches R5's through the zone alone.
    let r4 = id(R4_PAD).to_string();
    let through = run(&mut ws, list_connected(&r4, None, None)).unwrap().0;
    assert_eq!(
        connected_ids(&through),
        names(&[PATH_ZONE, R5_PAD]),
        "{through}"
    );
    let without = run(&mut ws, list_connected(&r4, None, Some(true)))
        .unwrap()
        .0;
    assert_eq!(without["total"], 0, "{without}");
    // The zone itself can be asked about.
    let zone = run(
        &mut ws,
        list_connected(&id(PATH_ZONE).to_string(), None, None),
    )
    .unwrap()
    .0;
    assert_eq!(connected_ids(&zone), names(&[R4_PAD, R5_PAD]), "{zone}");

    // Pads a jumper joins touch directly.
    let jumper = id(JP1_PADS[0]).to_string();
    let direct = run(&mut ws, list_connected(&jumper, Some(true), None))
        .unwrap()
        .0;
    assert_eq!(connected_ids(&direct), names(&[JP1_PADS[1]]), "{direct}");

    let limited = run(
        &mut ws,
        Command::ListConnected {
            id: pad.clone(),
            direct: None,
            exclude_zones: None,
            limit: Some(1),
        },
    )
    .unwrap()
    .0;
    assert_eq!(limited["total"], 3);
    assert_eq!(limited["truncated"], true);
    assert_eq!(limited["items"].as_array().unwrap().len(), 1);
}

#[test]
fn connected_takes_ref_dot_pad() {
    let mut ws = copper_path("connected_takes_ref_dot_pad");
    let by_ref = run(&mut ws, list_connected("R1.1", None, None)).unwrap().0;
    let by_id = run(&mut ws, list_connected(&id(R1_PAD).to_string(), None, None))
        .unwrap()
        .0;
    assert_eq!(by_ref, by_id);
    assert_eq!(by_ref["id"], id(R1_PAD).to_string());

    // J1 has two pads numbered 1.
    let error = run(&mut ws, list_connected("J1.1", None, None)).unwrap_err();
    assert_eq!(error.code, lf_api::ErrorCode::AmbiguousRef, "{error:?}");
    for pad in J1_PADS {
        assert!(error.message.contains(&id(pad).to_string()), "{error:?}");
    }
    let error = run(&mut ws, list_connected(&id(NOTE).to_string(), None, None)).unwrap_err();
    assert_eq!(error.code, lf_api::ErrorCode::InvalidArgument, "{error:?}");
    let error = run(&mut ws, list_connected("R1", None, None)).unwrap_err();
    assert_eq!(error.code, lf_api::ErrorCode::InvalidArgument, "{error:?}");
    for unknown in ["00000000-0000-4000-8000-000000000099", "R9.1", "R1.7"] {
        let error = run(&mut ws, list_connected(unknown, None, None)).unwrap_err();
        assert_eq!(
            error.code,
            lf_api::ErrorCode::NotFound,
            "{unknown}: {error:?}"
        );
    }
}

#[test]
fn a_board_with_no_nets_lists_nothing() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-connectivity/a_board_with_no_nets_lists_nothing");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("bare.kicad_pcb"),
        r#"(kicad_pcb (version 20240108) (generator "test") (generator_version "8.0")
  (general (thickness 1.6) (legacy_teardrops no))
  (paper "A4")
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (44 "Edge.Cuts" user))
  (setup (pad_to_mask_clearance 0))
  (segment (start 10 10) (end 20 10) (width 0.25) (layer "F.Cu") (uuid "00000000-0000-4000-8000-000000000001"))
)"#,
    )
    .unwrap();
    let mut ws = Workspace::new(&dir);
    run(
        &mut ws,
        Command::OpenBoard {
            path: "bare.kicad_pcb".into(),
        },
    )
    .unwrap();
    let list = run(&mut ws, list_unconnected(None, None, None)).unwrap().0;
    assert_eq!(list["total"], 0);
    assert_eq!(list["items"], serde_json::json!([]));
    let summary = run(&mut ws, Command::BoardSummary).unwrap().0;
    assert_eq!(summary["unconnected"], 0);
}

#[test]
fn counts_follow_a_move() {
    let mut ws = opened("counts_follow_a_move");
    let count = |ws: &mut Workspace| -> (u64, u64, u64) {
        let summary = run(ws, Command::BoardSummary).unwrap().0;
        let nets = run(
            ws,
            Command::ListNets {
                net: Some("D".into()),
                name_contains: None,
            },
        )
        .unwrap()
        .0;
        let list = run(ws, list_unconnected(Some("D"), None, None)).unwrap().0;
        (
            summary["unconnected"].as_u64().unwrap(),
            nets["nets"][0]["unconnected"].as_u64().unwrap(),
            list["total"].as_u64().unwrap(),
        )
    };
    let (before, on_d, listed) = count(&mut ws);
    assert_eq!((on_d, listed), (0, 0));
    // R4's pad leaves the zone's fill.
    run(&mut ws, mv("R4", 162.0, 130.0)).unwrap();
    assert_eq!(count(&mut ws), (before + 1, 1, 1));
    run(&mut ws, Command::Undo).unwrap();
    assert_eq!(count(&mut ws), (before, 0, 0));
}

/// Fails unless the engine, its missing connections worked out, is in the order of a fresh
/// build's and equals what a fresh load of the board gives, and that load spreads no net: the
/// board's nets are the ones a load would give it.
#[track_caller]
fn assert_fresh(ws: &Workspace, what: &str) {
    let engine = engine(ws);
    let mut copy = board(ws).clone();
    let (mut fresh, spread) = Connectivity::load(&mut copy);
    fresh.refresh_unconnected(&copy);
    assert!(spread.is_empty(), "{what}: a fresh load spreads {spread:?}");
    assert_eq!(
        engine.node_order(),
        fresh.node_order(),
        "{what}: the nodes are not in a fresh build's order"
    );
    assert_same(&engine, &fresh, board(ws), what);
    let inspector = doc(ws).inspector();
    let fresh = lf_inspect::Inspector::with_text_variables(
        board(ws),
        doc(ws).connectivity().flashing(),
        inspector.net_settings().clone(),
        inspector.text_variables().clone(),
    );
    let differences = inspector.differences(&fresh);
    assert!(
        differences.is_empty(),
        "{what}: the query index is not a fresh build's: {differences:?}"
    );
}

/// The pads of a footprint by number, in the footprint's order.
fn pad_numbers(ws: &Workspace, reference: &str) -> Vec<String> {
    let board = board(ws);
    let id = lf_api::resolve(board, reference).unwrap();
    let Some(lf_board::BoardItem::Footprint(fp)) = board.item(&id) else {
        panic!("{reference} is not a footprint");
    };
    fp.pads
        .iter()
        .map(|pad| match board.item(pad) {
            Some(lf_board::BoardItem::Pad(p)) => p.number.clone(),
            _ => panic!("{pad} is not a pad"),
        })
        .collect()
}

fn delete_pad(ws: &mut Workspace, pad: &str) {
    let delete: Command =
        serde_json::from_value(serde_json::json!({"command": "delete_items", "ids": [pad]}))
            .unwrap();
    run(ws, delete).unwrap();
}

/// Deleting a pad of U1, VCU118's largest footprint, follows only that pad, and so do its undo
/// and redo; the engine and the query index stay a fresh build's. A pad put back between pads
/// whose ranks an earlier delete left apart from their places is followed with its whole
/// footprint, so no two pads tie. A pad of a small footprint is followed the same way.
#[test]
fn a_pad_deleted_alone_leaves_the_engine_and_index_a_fresh_builds() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join(VCU118);
    let dir =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/lf-api-connectivity/pad");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for ext in ["kicad_pcb", "kicad_pro"] {
        let name = format!("8851_HW-U1-VCU118_REV2-0_071417.{ext}");
        std::fs::copy(root.join(&name), dir.join(&name)).unwrap();
    }
    let mut ws = Workspace::new(&dir);
    run(
        &mut ws,
        Command::OpenBoard {
            path: "8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb".into(),
        },
    )
    .unwrap();
    let undo = |ws: &mut Workspace| run(ws, Command::Undo).unwrap();
    let redo = |ws: &mut Workspace| run(ws, Command::Redo).unwrap();

    delete_pad(&mut ws, "U1.A3");
    assert_fresh(&ws, "U1.A3 deleted");
    undo(&mut ws);
    assert_fresh(&ws, "U1.A3 put back");
    redo(&mut ws);
    assert_fresh(&ws, "U1.A3 deleted again");

    // With A3 gone, the pads after it keep the ranks of their old places. Deleting the pad two
    // places on and putting it back gives it the place, and so the rank, its neighbour kept.
    let numbers = pad_numbers(&ws, "U1");
    let later = format!("U1.{}", numbers[numbers.len() / 2]);
    delete_pad(&mut ws, &later);
    assert_fresh(&ws, "a later pad deleted");
    undo(&mut ws);
    assert_fresh(&ws, "the later pad put back");
    undo(&mut ws);
    assert_fresh(&ws, "U1.A3 put back again");

    delete_pad(&mut ws, "R1200.2");
    assert_fresh(&ws, "R1200.2 deleted");
    undo(&mut ws);
    assert_fresh(&ws, "R1200.2 put back");
    redo(&mut ws);
    assert_fresh(&ws, "R1200.2 deleted again");
}

/// A group's layers are its members', so a member that changes side changes its group's entry
/// in the query index: a flip, a layer change and their undo leave the index a fresh build's.
#[test]
fn a_member_that_changes_side_changes_its_group() {
    let mut ws = opened("a_member_that_changes_side_changes_its_group");
    let grouped = id(GROUPED).to_string();
    let command = |value: Value| -> Command { serde_json::from_value(value).unwrap() };
    run(
        &mut ws,
        command(serde_json::json!({"command": "flip_items", "ids": [grouped]})),
    )
    .unwrap();
    assert_fresh(&ws, "the grouped track flipped");
    run(&mut ws, Command::Undo).unwrap();
    assert_fresh(&ws, "the flip undone");
    run(
        &mut ws,
        command(
            serde_json::json!({"command": "set_properties", "ids": [grouped],
                                   "properties": {"Layer": "B.Cu"}}),
        ),
    )
    .unwrap();
    assert_fresh(&ws, "the grouped track on B.Cu");
}

/// A pad of a jumper group joins the group's other pads and, after the first, itself, as
/// KiCad's loop does. Deleting JP1's first pad leaves its second alone in the group, which
/// then joins nothing: the engine follows the whole footprint, and stays a fresh build's.
#[test]
fn a_jumper_pad_deleted_leaves_the_engine_a_fresh_builds() {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let dir =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/lf-api-connectivity/jumper");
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
    delete_pad(&mut ws, "JP1.1");
    assert_fresh(&ws, "JP1.1 deleted");
    run(&mut ws, Command::Undo).unwrap();
    assert_fresh(&ws, "JP1.1 put back");
}
