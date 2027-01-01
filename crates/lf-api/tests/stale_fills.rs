// Ported from KiCad: none (Leadframe's `stale_fills`; the damage it reports is that of `stale_zones.rs`)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The stale fills change sets list, as `get_item`'s `fill_stale` has them.

#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;

use lf_api::{ChangeSet, Command, Document, Envelope};
use lf_commit::Origin;
use serde_json::{Value, json};

/// The demo's B.Cu zone, whose box spans (74.3, 41.9) to (232.4, 138.4).
const ZONE: &str = "00000000-0000-0000-0000-00005b22134f";

/// A fresh copy of the demo board, opened.
fn opened(name: &str) -> Document {
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-stale-fills")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("pic_programmer.kicad_pcb");
    std::fs::copy(src, &path).unwrap();
    Document::open(&path, "pic_programmer.kicad_pcb".into()).unwrap()
}

fn run(doc: &mut Document, command: Value) -> (Value, Option<ChangeSet>) {
    let command: Command = serde_json::from_value(command).unwrap();
    doc.execute(
        Envelope::new(command),
        Origin::Agent {
            client: "test".into(),
        },
    )
    .unwrap_or_else(|e| panic!("{e:?}"))
}

/// The change set's `stale_fills`, as it goes on the wire.
fn stale_fills(doc: &mut Document, command: Value) -> Value {
    let set = run(doc, command).1.expect("a change set");
    serde_json::to_value(&set).unwrap()["stale_fills"].clone()
}

fn fill_stale(doc: &mut Document, id: &str) -> Value {
    run(doc, json!({"command": "get_item", "id": id})).0["fill_stale"].clone()
}

/// Adds a B.Cu track clear of every zone and moves it into the zone's box, giving the move's
/// `stale_fills`.
fn move_a_track_into_the_zone(doc: &mut Document) -> Value {
    let (added, set) = run(
        doc,
        json!({"command": "add_items", "items": [
            {"sexpr": "(segment (start 20 20) (end 30 20) (width 0.25) (layer \"B.Cu\") (net \"\"))"}
        ]}),
    );
    let set = serde_json::to_value(set.unwrap()).unwrap();
    assert_eq!(set["stale_fills"], json!([]), "the track is clear of it");
    let id = added["changed"][0]["id"].clone();
    stale_fills(
        doc,
        json!({"command": "move_items", "ids": [id], "dx": 80, "dy": 80}),
    )
}

#[test]
fn a_track_moved_into_a_zone_puts_the_zone_in_the_change_sets_stale_fills() {
    let mut doc = opened("track_into_zone");
    assert_eq!(move_a_track_into_the_zone(&mut doc), json!([ZONE]));
    assert_eq!(doc.stale_fills(), [ZONE]);
    assert_eq!(fill_stale(&mut doc, ZONE), json!(true));
}

#[test]
fn undo_keeps_it_stale_and_a_reload_clears_it() {
    let mut doc = opened("undo_and_reload");
    move_a_track_into_the_zone(&mut doc);
    assert_eq!(
        stale_fills(&mut doc, json!({"command": "undo"})),
        json!([ZONE])
    );
    assert_eq!(
        stale_fills(&mut doc, json!({"command": "undo"})),
        json!([ZONE])
    );
    doc.reload().unwrap();
    assert_eq!(doc.stale_fills(), [""; 0]);
    assert_eq!(fill_stale(&mut doc, ZONE), json!(false));
}

/// A zone that is deleted has no fill to be out of date; undoing the delete puts it back
/// stale.
#[test]
fn a_deleted_zone_leaves_the_list() {
    let mut doc = opened("deleted_zone");
    move_a_track_into_the_zone(&mut doc);
    assert_eq!(
        stale_fills(&mut doc, json!({"command": "delete_items", "ids": [ZONE]})),
        json!([])
    );
    assert_eq!(
        stale_fills(&mut doc, json!({"command": "undo"})),
        json!([ZONE])
    );
}

/// A rule area has no fill, so moving one leaves none of its own out of date.
#[test]
fn a_rule_area_has_no_stale_fill() {
    let mut doc = opened("rule_area");
    let (added, _) = run(
        &mut doc,
        json!({"command": "add_items", "items": [{"sexpr": "(zone (layers \"F.Cu\") (hatch edge 0.5) (keepout (tracks not_allowed) (vias not_allowed) (pads allowed) (copperpour allowed) (footprints allowed)) (polygon (pts (xy 10 10) (xy 20 10) (xy 20 20))))"}]}),
    );
    let id = added["changed"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(
        stale_fills(
            &mut doc,
            json!({"command": "move_items", "ids": [id], "dx": 1, "dy": 1})
        ),
        json!([])
    );
    assert_eq!(fill_stale(&mut doc, &id), json!(false));
}
