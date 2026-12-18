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
