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
        .load_snapshot(&std::fs::read_to_string(path).unwrap(), 3, "{}", "{}")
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

fn demo_board() -> lf_board::Board {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    read_board(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn key(id: &str) -> ItemId {
    lf_board::Kiid::parse(id).unwrap()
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
    let preview = replica.scene().preview().expect("a preview is set");
    assert!(preview.moves(&key(&fp.id)));
    assert!(
        !preview.hidden().is_empty(),
        "the footprint's drawing is hidden"
    );
    assert_eq!(
        live_triangles(&replica, layer),
        before,
        "the scene's meshes stay"
    );
    assert_eq!(replica.revision(), 3);
    replica.end_preview();
    assert!(replica.scene().preview().is_none());
    assert_eq!(live_triangles(&replica, layer), before);
    assert_eq!(replica.footprints()[0], fp);
}

#[test]
fn preview_leaves_the_board_unchanged() {
    let mut replica = loaded();
    let fp = replica.footprints().remove(0);
    let id = key(&fp.id);
    let at = |r: &Replica| match r.board().item(&id) {
        Some(BoardItem::Footprint(f)) => f.position(),
        _ => panic!("the footprint is gone"),
    };
    let position = at(&replica);
    for step in 1..=3 {
        let d = f64::from(step) * 2.5;
        replica.preview_move(&fp.id, fp.x + d, fp.y - d).unwrap();
        assert_eq!(at(&replica), position, "step {step}");
        assert_eq!(replica.revision(), 3);
        assert_eq!(replica.footprints()[0], fp);
        let preview = replica.scene().preview().unwrap();
        let iu = (d * 1e6).round() as i32;
        assert_eq!(preview.offset(), lf_geom::Vector2I::new(iu, -iu));
    }
    // Back where the board has it: nothing to preview.
    replica.preview_move(&fp.id, fp.x, fp.y).unwrap();
    assert!(replica.scene().preview().is_none());
}

#[test]
fn preview_items_moves_every_item_by_the_offset() {
    let mut replica = loaded();
    let fps = replica.footprints();
    let ids = json!([fps[0].id, fps[1].id]).to_string();
    replica.preview_items(&ids, 1.5, -2.0).unwrap();
    let preview = replica.scene().preview().unwrap();
    assert!(preview.moves(&key(&fps[0].id)) && preview.moves(&key(&fps[1].id)));
    assert!(!preview.moves(&key(&fps[2].id)));
    assert_eq!(
        preview.offset(),
        lf_geom::Vector2I::new(1_500_000, -2_000_000)
    );
    assert_eq!(replica.footprints(), fps, "the board stays put");
    assert!(replica.preview_items("[", 1.0, 1.0).is_err());
    assert!(replica.preview_items(r#"["zz"]"#, 1.0, 1.0).is_err());
    assert!(replica.preview_items(&ids, f64::NAN, 1.0).is_err());
    replica.end_preview();
    assert!(replica.scene().preview().is_none());
}

/// A change set for the dragged footprint wins over the preview: the preview goes, and the
/// footprint is drawn once where the change set puts it, not moved by the preview again.
#[test]
fn change_set_on_dragged_item_clears_preview() {
    let mut replica = loaded();
    let fp = replica.footprints().remove(0);
    replica
        .preview_move(&fp.id, fp.x + 7.0, fp.y - 3.0)
        .unwrap();
    // The server commits the same move.
    let mut server = demo_board();
    let id = key(&fp.id);
    let offset = lf_geom::Vector2I::new(7_000_000, -3_000_000);
    server.move_items(&[id], offset).unwrap();
    let set = json!({"revision": 4, "items": [item(&server, &id)]});
    assert!(replica.apply_change_set(&set.to_string()).unwrap());
    assert!(replica.scene().preview().is_none());
    let now = replica.footprints().remove(0);
    assert!((now.x - (fp.x + 7.0)).abs() < 1e-6 && (now.y - (fp.y - 3.0)).abs() < 1e-6);

    // The drawing is the committed board's, as a fresh snapshot of it draws.
    let layer = RenderLayer::PadCopper(PcbLayerId::F_CU);
    let mut fresh = Replica::new((800.0, 600.0));
    fresh
        .load_snapshot(&write_board_transport(&server).unwrap(), 4, "{}", "{}")
        .unwrap();
    assert_eq!(
        live_triangles(&replica, layer),
        live_triangles(&fresh, layer)
    );
}

/// A change set for other items leaves the drag's preview where it is.
#[test]
fn change_set_on_other_items_keeps_the_preview() {
    let mut replica = loaded();
    let fps = replica.footprints();
    replica
        .preview_move(&fps[0].id, fps[0].x + 7.0, fps[0].y - 3.0)
        .unwrap();
    let mut server = demo_board();
    let other = key(&fps[1].id);
    server
        .move_items(&[other], lf_geom::Vector2I::new(1_000_000, 0))
        .unwrap();
    let set = json!({"revision": 4, "items": [item(&server, &other)]});
    assert!(replica.apply_change_set(&set.to_string()).unwrap());
    let preview = replica.scene().preview().expect("the preview stays");
    assert!(preview.moves(&key(&fps[0].id)));
    assert_eq!(
        preview.offset(),
        lf_geom::Vector2I::new(7_000_000, -3_000_000)
    );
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
    assert!(replica.load_snapshot("", 0, "{}", "{}").is_err());
    assert!(
        replica
            .load_snapshot("(kicad_pcb)", 0, "[1]", "{}")
            .is_err()
    );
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
        .load_snapshot(&write_board_transport(&server).unwrap(), 0, "{}", "{}")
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
        .load_snapshot(&write_board_transport(&server).unwrap(), 5, "{}", "{}")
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

/// The layer list shows the names the user gave the layers, and either name works to hide one.
#[test]
fn layers_go_by_the_user_s_names() {
    let text = r#"(kicad_pcb (version 20261031) (generator "pcbnew") (generator_version "10.99")
  (layers (0 "F.Cu" signal "Top") (2 "B.Cu" signal) (25 "Edge.Cuts" user))
)
"#;
    let mut replica = Replica::new((800.0, 600.0));
    replica.load_snapshot(text, 1, "{}", "{}").unwrap();
    let names: Vec<String> = replica.layers().into_iter().map(|l| l.name).collect();
    assert!(names.contains(&"Top".to_string()), "{names:?}");
    assert!(names.contains(&"B.Cu".to_string()), "{names:?}");
    replica.set_layer_visible("Top", false).unwrap();
    let top = replica
        .layers()
        .into_iter()
        .find(|l| l.name == "Top")
        .unwrap();
    assert!(!top.visible);
}

/// The net-name layers follow the board's layers in the list, and hide like any other.
#[test]
fn netnames_layer_toggle() {
    use lf_render::RenderLayer;
    let text = r#"(kicad_pcb (version 20261031) (generator "pcbnew") (generator_version "10.99")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal))
)
"#;
    let mut replica = Replica::new((800.0, 600.0));
    replica.load_snapshot(text, 1, "{}", "{}").unwrap();
    let names: Vec<String> = replica.layers().into_iter().map(|l| l.name).collect();
    let tail: Vec<&str> = names[names.len() - 4..]
        .iter()
        .map(String::as_str)
        .collect();
    assert_eq!(
        tail,
        [
            "Pad numbers",
            "Pad net names",
            "Via net names",
            "Track net names"
        ]
    );
    assert!(replica.mask().shows(RenderLayer::PadNetnames));
    replica.set_layer_visible("Track net names", false).unwrap();
    let mask = *replica.mask();
    assert!(!mask.shows(RenderLayer::TrackNetnames(lf_board::PcbLayerId::F_CU)));
    assert!(mask.shows(RenderLayer::ViaNetnames));
    let flag = |replica: &Replica, name: &str| {
        replica
            .layers()
            .into_iter()
            .find(|l| l.name == name)
            .unwrap()
            .visible
    };
    replica.set_layer_visible("Pad net names", false).unwrap();
    assert!(!flag(&replica, "Pad net names") && flag(&replica, "Pad numbers"));
    // They stay hidden when a snapshot replaces the board.
    replica.load_snapshot(text, 2, "{}", "{}").unwrap();
    assert!(!flag(&replica, "Pad net names") && !flag(&replica, "Track net names"));
    replica.set_layer_visible("Pad net names", true).unwrap();
    assert!(flag(&replica, "Pad net names"));
}

/// Pad numbers and the net names on pads are separate switches, and stay as set when a
/// snapshot replaces the board.
#[test]
fn pad_numbers_and_net_names_are_separate() {
    use lf_render::RenderLayer;
    let text = r#"(kicad_pcb (version 20261031) (generator "pcbnew") (generator_version "10.99")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (44 "Edge.Cuts" user))
  (net 0 "") (net 1 "GND")
  (gr_rect (start 0 0) (end 10 10) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts") (uuid "00000000-0000-0000-0000-0000000000e1"))
  (footprint "T:X" (layer "F.Cu") (uuid "00000000-0000-0000-0000-0000000000f1") (at 5 5)
    (pad "1" smd rect (at 0 0) (size 2 1) (layers "F.Cu") (net 1 "GND") (uuid "00000000-0000-0000-0000-0000000000a1")))
)
"#;
    let mut replica = Replica::new((800.0, 600.0));
    replica.load_snapshot(text, 1, "{}", "{}").unwrap();
    while replica.camera().view_scale() < 20.0 {
        replica.zoom_at(400.0, 300.0, 1.25).unwrap();
    }
    settle(&mut replica);
    let height = |replica: &Replica| {
        replica
            .scene()
            .mesh(RenderLayer::PadFrNetnames)
            .and_then(|m| m.bounds())
            .map(|b| b[3] - b[1])
    };
    let both = height(&replica).expect("the pad has its number and net name");
    replica.set_layer_visible("Pad net names", false).unwrap();
    let number = height(&replica).expect("the number stays");
    assert_ne!(number, both);
    replica.set_layer_visible("Pad numbers", false).unwrap();
    assert_eq!(height(&replica), None);
    replica.set_layer_visible("Pad net names", true).unwrap();
    assert!(height(&replica).is_some_and(|h| h != both));
    replica.load_snapshot(text, 2, "{}", "{}").unwrap();
    assert!(height(&replica).is_some_and(|h| h != both));
}

/// Steps the replica's net-name layout until it is done.
fn settle(replica: &mut Replica) {
    while replica.step(std::time::Duration::from_millis(4)) != lf_render::StepResult::Idle {}
}

/// The replica gives the scene its view: a track's name shows once zoomed in past its level,
/// and a pan or zoom moves its names along.
#[test]
fn names_follow_the_view() {
    use lf_render::RenderLayer;
    let text = r#"(kicad_pcb (version 20261031) (generator "pcbnew") (generator_version "10.99")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal))
  (gr_rect (start 0 0) (end 100 50) (stroke (width 0.1) (type solid)) (fill no) (layer "Edge.Cuts") (uuid "00000000-0000-0000-0000-0000000000e1"))
  (segment (start 0 25) (end 100 25) (width 0.25) (layer "F.Cu") (net "GND") (uuid "00000000-0000-0000-0000-0000000000b1"))
)
"#;
    let layer = RenderLayer::TrackNetnames(lf_board::PcbLayerId::F_CU);
    let mut replica = Replica::new((800.0, 600.0));
    replica.load_snapshot(text, 1, "{}", "{}").unwrap();
    // Fitted, the board is far below the name's level of 16.
    assert!(replica.camera().view_scale() < 16.0);
    assert!(replica.scene().mesh(layer).is_none());
    // Zoomed in on the track's middle until its name shows.
    while replica.camera().view_scale() < 20.0 {
        replica.zoom_at(400.0, 300.0, 1.25).unwrap();
    }
    settle(&mut replica);
    let at = |replica: &Replica| {
        let b = replica
            .scene()
            .mesh(layer)
            .and_then(|m| m.bounds())
            .unwrap();
        (b[0] + b[2]) / 2.0 / 1e6
    };
    let before = at(&replica);
    assert!((before - 50.0).abs() < 30.0, "{before}");
    let stamp = replica.scene().mesh(layer).unwrap().stamp();
    // A small pan keeps the layout; three views to the left lays it out again.
    replica.pan(-10.0, 0.0).unwrap();
    settle(&mut replica);
    assert_eq!(replica.scene().mesh(layer).unwrap().stamp(), stamp);
    replica.pan(-2400.0, 0.0).unwrap();
    settle(&mut replica);
    let viewport = replica.camera().viewport((800.0, 600.0));
    let centre = (viewport[0] + viewport[2]) / 2.0 / 1e6;
    let after = at(&replica);
    assert!(after > before, "{before} {after}");
    assert!((after - centre).abs() < (viewport[2] - viewport[0]) / 1e6 * 1.5);
}

/// An item that stays on the board with no text (an empty group) is kept, not removed.
#[test]
fn an_item_with_no_text_that_stays_is_kept() {
    let text = r#"(kicad_pcb (version 20261031) (generator "pcbnew") (generator_version "10.99")
  (footprint "R" (layer "F.Cu") (uuid "00000000-0000-0000-0000-0000000000a1") (at 10 10)
    (property "Reference" "R1" (at 0 0) (layer "F.SilkS") (uuid "00000000-0000-0000-0000-0000000000a2")))
)
"#;
    let mut replica = Replica::new((800.0, 600.0));
    replica.load_snapshot(text, 1, "{}", "{}").unwrap();
    let set = json!({"revision": 2, "items": [
        {"id": "00000000-0000-0000-0000-0000000000a1", "deleted": false, "sexpr": null}
    ]});
    assert!(replica.apply_change_set(&set.to_string()).unwrap());
    assert_eq!(replica.footprints().len(), 1);
    let gone = json!({"revision": 3, "items": [
        {"id": "00000000-0000-0000-0000-0000000000a1", "deleted": true, "sexpr": null}
    ]});
    assert!(replica.apply_change_set(&gone.to_string()).unwrap());
    assert_eq!(replica.footprints().len(), 0);
}

/// A stray track far from the outline does not pull the fit away from the board edges.
#[test]
fn fit_frames_the_board_outline_not_a_stray_track() {
    let text = r#"(kicad_pcb (version 20261031) (generator "pcbnew") (generator_version "10.99")
  (gr_rect (start 0 0) (end 20 20) (stroke (width 0.1) (type default)) (fill no) (layer "Edge.Cuts") (uuid "00000000-0000-0000-0000-0000000000b1"))
  (segment (start 500 500) (end 510 500) (width 0.25) (layer "F.Cu") (net 0) (uuid "00000000-0000-0000-0000-0000000000b2"))
)
"#;
    let mut replica = Replica::new((800.0, 600.0));
    replica.load_snapshot(text, 1, "{}", "{}").unwrap();
    replica.fit();
    let camera = replica.camera();
    let mm = 1_000_000.0;
    assert!(
        (camera.center_iu.0 - 10.0 * mm).abs() < 0.2 * mm,
        "{camera:?}"
    );
    assert!(
        (camera.center_iu.1 - 10.0 * mm).abs() < 0.2 * mm,
        "{camera:?}"
    );
    assert!(camera.iu_per_px < 0.1 * mm, "{camera:?}");
}

#[test]
fn a_snapshot_carries_net_settings() {
    let mut replica = Replica::new((100.0, 100.0));
    let settings = r#"{"classes":[],"netclass_patterns":[{"netclass":"POWER","pattern":"GND"}],"netclass_assignments":{}}"#;
    replica
        .load_snapshot("(kicad_pcb)", 1, "{}", settings)
        .unwrap();
    assert_eq!(
        replica.net_settings().effective_classes("GND"),
        ["POWER", "Default"]
    );
    assert!(replica.load_snapshot("(kicad_pcb)", 2, "{}", "[1").is_err());
}
