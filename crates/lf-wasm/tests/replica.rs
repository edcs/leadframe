// Ported from KiCad: none (Leadframe's check of the browser replica on the host)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;

use lf_board::{BoardChild, BoardItem, ItemId, PcbLayerId};
use lf_pcb_io::{item_to_sexpr_transport, read_board, write_board_transport};
use lf_render::RenderLayer;
use lf_wasm::replica::Replica;
use serde_json::json;

fn loaded() -> Replica {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    let mut replica = Replica::new((800.0, 600.0));
    replica
        .load_snapshot(&std::fs::read_to_string(path).unwrap(), 3, "{}")
        .unwrap();
    replica
}

/// The triangles a layer draws, as rounded corners and sorted. The scene blanks the triangles
/// of an item it redraws and keeps them until a layer compacts, so the blanks are left out.
fn live_triangles(replica: &Replica, layer: RenderLayer) -> Vec<[i64; 6]> {
    let mesh = replica.scene().mesh(layer).unwrap();
    let v = mesh.vertices();
    let q = |i: u32| {
        let p = v[i as usize];
        [
            (f64::from(p[0]) / 1e4).round() as i64,
            (f64::from(p[1]) / 1e4).round() as i64,
        ]
    };
    let mut out: Vec<[i64; 6]> = mesh
        .indices()
        .chunks(3)
        .filter(|t| t[0] != t[1] || t[1] != t[2])
        .map(|t| {
            let (a, b, c) = (q(t[0]), q(t[1]), q(t[2]));
            [a[0], a[1], b[0], b[1], c[0], c[1]]
        })
        .collect();
    out.sort_unstable();
    out
}

#[test]
fn ending_a_preview_restores_the_drawing() {
    let mut replica = loaded();
    let layer = RenderLayer::PadCopper(PcbLayerId::F_CU);
    let before = live_triangles(&replica, layer);
    let fp = replica.footprints().remove(0);
    replica
        .preview_move(&fp.id, fp.x + 7.0, fp.y - 3.0)
        .unwrap();
    assert_ne!(live_triangles(&replica, layer), before);
    assert_eq!(replica.revision(), 3);
    replica.end_preview();
    assert_eq!(live_triangles(&replica, layer), before);
    assert_eq!(replica.footprints()[0], fp);
}

#[test]
fn bad_input_is_an_error_not_a_panic() {
    let mut replica = loaded();
    assert!(replica.apply_change_set("{").is_err());
    assert!(
        replica
            .apply_change_set(r#"{"revision":9,"items":[{"id":"zz"}]}"#)
            .is_err()
    );
    assert!(replica.preview_move("zz", 0.0, 0.0).is_err());
    let id = replica.footprints()[0].id.clone();
    assert!(replica.preview_move(&id, f64::NAN, 0.0).is_err());
    assert!(replica.preview_move(&id, 1e30, 0.0).is_err());
    assert!(replica.zoom_at(0.0, 0.0, 0.0).is_err());
    assert!(replica.load_snapshot("", 0, "{}").is_err());
    assert!(replica.load_snapshot("(kicad_pcb)", 0, "[1]").is_err());
    assert_eq!(replica.revision(), 3, "a refused snapshot changes nothing");
}

/// The demo board with no `(uuid ...)` at all, as the server holds an older file: the
/// replica's keys must come from the transport text.
fn legacy_server() -> lf_board::Board {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    let text: String = std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter(|l| !l.trim_start().starts_with("(uuid \""))
        .map(|l| format!("{l}\n"))
        .collect();
    read_board(&text).unwrap()
}

fn footprint_keys(board: &lf_board::Board) -> Vec<ItemId> {
    board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) if matches!(board.item(id), Some(BoardItem::Footprint(_))) => {
                Some(*id)
            }
            _ => None,
        })
        .collect()
}

fn legacy_replica() -> (lf_board::Board, Replica) {
    let server = legacy_server();
    let mut replica = Replica::new((800.0, 600.0));
    replica
        .load_snapshot(&write_board_transport(&server).unwrap(), 0, "{}")
        .unwrap();
    (server, replica)
}

fn item(server: &lf_board::Board, id: &ItemId) -> serde_json::Value {
    json!({"id": id.to_string(), "deleted": false, "sexpr": item_to_sexpr_transport(server, id).unwrap()})
}

#[test]
fn items_with_no_file_uuid_keep_their_keys_through_change_sets() {
    let (server, mut replica) = legacy_replica();
    let keys = footprint_keys(&server);
    let before = replica.footprints();
    assert_eq!(before.len(), keys.len());
    // Two UUID-less footprints with pads in one set, replaced twice.
    for revision in 1..=2 {
        let set = json!({"revision": revision, "items": [item(&server, &keys[0]), item(&server, &keys[1])]});
        assert!(replica.apply_change_set(&set.to_string()).unwrap());
        assert_eq!(replica.footprints(), before, "revision {revision}");
    }
    assert!(!replica.is_stale());
}

#[test]
fn a_set_that_fails_its_checks_changes_nothing_and_goes_stale() {
    let (server, mut replica) = legacy_replica();
    let keys = footprint_keys(&server);
    let before = replica.footprints();
    // The first item is fine; the second claims a key another footprint holds.
    let mut clash = item(&server, &keys[3]);
    clash["id"] = json!(keys[2].to_string());
    let set = json!({"revision": 1, "items": [item(&server, &keys[0]), clash]});
    let error = replica.apply_change_set(&set.to_string()).unwrap_err();
    assert!(error.contains("used twice"), "{error}");
    assert_eq!(replica.footprints(), before);
    assert_eq!(replica.revision(), 0);
    assert!(replica.is_stale());

    // Stale: even a good set is refused, until a snapshot arrives.
    let good = json!({"revision": 2, "items": [item(&server, &keys[0])]});
    let error = replica.apply_change_set(&good.to_string()).unwrap_err();
    assert!(error.contains("stale"), "{error}");
    replica
        .load_snapshot(&write_board_transport(&server).unwrap(), 5, "{}")
        .unwrap();
    assert!(!replica.is_stale());
    let next = json!({"revision": 6, "items": [item(&server, &keys[0])]});
    assert!(replica.apply_change_set(&next.to_string()).unwrap());
}

#[test]
fn text_that_does_not_read_changes_nothing_and_goes_stale() {
    let (server, mut replica) = legacy_replica();
    let keys = footprint_keys(&server);
    let before = replica.footprints();
    let bad = json!({"id": keys[1].to_string(), "deleted": false, "sexpr": "((("});
    let set = json!({"revision": 1, "items": [item(&server, &keys[0]), bad]});
    assert!(replica.apply_change_set(&set.to_string()).is_err());
    assert_eq!(replica.footprints(), before);
    assert!(replica.is_stale());
}
