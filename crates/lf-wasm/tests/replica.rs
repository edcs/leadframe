// Ported from KiCad: none (Leadframe's check of the browser replica on the host)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::collections::{BTreeMap, HashSet};
use std::path::Path;

use lf_board::net_settings::NetSettings;

use lf_api::{ChangeSet, Command, Document, Envelope, Workspace};
use lf_board::{BoardChild, BoardItem, ItemId, PcbLayerId};
use lf_commit::Origin;
use lf_connectivity::Connectivity;
use lf_geom::Vector2I;
use lf_pcb_io::{item_to_sexpr_transport, read_board, write_board_transport};
use lf_render::{Ratsnest, RatsnestLine, RatsnestMode, RenderLayer, ViewOptions};
use lf_wasm::replica::{FootprintInfo, Replica};
use serde_json::{Value, json};

fn loaded() -> Replica {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    let mut replica = Replica::new((800.0, 600.0));
    replica
        .load_snapshot(&std::fs::read_to_string(path).unwrap(), 3, "{}", "{}", "")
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
        .load_snapshot(&write_board_transport(&server).unwrap(), 4, "{}", "{}", "")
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
    assert!(replica.load_snapshot("", 0, "{}", "{}", "").is_err());
    assert!(
        replica
            .load_snapshot("(kicad_pcb)", 0, "[1]", "{}", "")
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
        .load_snapshot(&write_board_transport(&server).unwrap(), 0, "{}", "{}", "")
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
        .load_snapshot(&write_board_transport(&server).unwrap(), 5, "{}", "{}", "")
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
    replica.load_snapshot(text, 1, "{}", "{}", "").unwrap();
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
    replica.load_snapshot(text, 1, "{}", "{}", "").unwrap();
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
    replica.load_snapshot(text, 2, "{}", "{}", "").unwrap();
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
    replica.load_snapshot(text, 1, "{}", "{}", "").unwrap();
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
    replica.load_snapshot(text, 2, "{}", "{}", "").unwrap();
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
    replica.load_snapshot(text, 1, "{}", "{}", "").unwrap();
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
    replica.load_snapshot(text, 1, "{}", "{}", "").unwrap();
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
    replica.load_snapshot(text, 1, "{}", "{}", "").unwrap();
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
        .load_snapshot("(kicad_pcb)", 1, "{}", settings, "")
        .unwrap();
    assert_eq!(
        replica.net_settings().effective_class("GND").constituents,
        ["POWER", "Default"]
    );
    assert!(
        replica
            .load_snapshot("(kicad_pcb)", 2, "{}", "[1", "")
            .is_err()
    );
}

/// A board opened as the server opens it, and the replica's copy of it.
struct Pair {
    ws: Workspace,
    replica: Replica,
}

const VCU118_DIR: &str = "../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0";
const VCU118_FILE: &str = "8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb";

impl Pair {
    /// Opens `file` in `dir`, relative to this crate, and gives the replica its snapshot.
    fn open(dir: &str, file: &str) -> Pair {
        let mut ws = Workspace::new(Path::new(env!("CARGO_MANIFEST_DIR")).join(dir));
        ws.execute(
            Envelope::new(Command::OpenBoard { path: file.into() }),
            agent(),
        )
        .unwrap();
        let mut pair = Pair {
            ws,
            replica: Replica::new((800.0, 600.0)),
        };
        pair.snapshot();
        pair
    }

    fn doc(&self) -> &Document {
        &self.ws.documents()[0]
    }

    /// A copy of the server's engine, with its missing connections worked out for the
    /// revision.
    fn engine(&self) -> Connectivity {
        let doc = self.doc();
        let mut engine = doc.connectivity().clone();
        engine.refresh_unconnected(&doc.board);
        engine
    }

    /// Gives the replica the server's snapshot: its text, revision and nets.
    fn snapshot(&mut self) {
        let doc = &self.ws.documents()[0];
        let (text, nets) = snapshot_of(&doc.board);
        self.replica
            .load_snapshot(&text, doc.revision(), "{}", "{}", &nets)
            .unwrap();
        let stale = json!(doc.stale_fills()).to_string();
        self.replica.set_stale_fills(&stale).unwrap();
    }

    /// Runs a command on the server and gives its change set, as the browser gets it.
    fn run(&mut self, command: Command) -> Option<ChangeSet> {
        let (_, set) = self
            .ws
            .execute(Envelope::new(command), agent())
            .unwrap_or_else(|e| panic!("{e:?}"));
        set
    }

    /// Runs a command and applies its change set to the replica. Gives whether the server
    /// took it, and how many items other than footprints the set carried: those whose net
    /// the edit changed. An edit the server refuses changes nothing.
    fn edit(&mut self, command: Command) -> Option<usize> {
        let (_, set) = self.ws.execute(Envelope::new(command), agent()).ok()?;
        let Some(set) = set else {
            return Some(0);
        };
        let board = &self.doc().board;
        let others = set
            .items
            .iter()
            .filter_map(|i| lf_board::Kiid::parse(&i.id))
            .filter(|id| !matches!(board.item(id), Some(BoardItem::Footprint(_))))
            .count();
        let json = serde_json::to_string(&set).unwrap();
        assert!(self.replica.apply_change_set(&json).unwrap());
        Some(others)
    }

    /// The replica's engine is the server's: the same contacts, copper layers and missing
    /// connections, in the same order and with the same items at each end.
    #[track_caller]
    fn assert_agree(&self, what: &str) {
        self.assert_agrees_with(&self.replica, what);
    }

    /// As [`Pair::assert_agree`], for another client's replica of the same board.
    #[track_caller]
    fn assert_agrees_with(&self, replica: &Replica, what: &str) {
        let theirs = &self.engine();
        let mine = replica.connectivity();
        if mine != theirs {
            let why = mine.difference(theirs, replica.board());
            panic!("{what}: the engines differ: {why:?}");
        }
        let ends = |c: &Connectivity| -> Vec<(String, ItemId, ItemId)> {
            c.unconnected()
                .map(|l| (c.net_name(l.net).to_string(), l.from.id, l.to.id))
                .collect()
        };
        assert_eq!(ends(mine), ends(theirs), "{what}: the missing connections");
    }
}

fn agent() -> Origin {
    Origin::Agent {
        client: "test".into(),
    }
}

/// What the server's `snapshot` frame carries for a board: its transport text and its nets as
/// a JSON array, in the server's order.
fn snapshot_of(board: &lf_board::Board) -> (String, String) {
    let nets: Vec<&str> = board.nets.iter().map(|n| n.name.as_str()).collect();
    (
        write_board_transport(board).unwrap(),
        serde_json::to_string(&nets).unwrap(),
    )
}

/// A small, repeatable source of numbers.
struct Numbers(u64);

impl Numbers {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    /// Between `-span` and `span`, in steps of a tenth.
    fn offset(&mut self, span: f64) -> f64 {
        let steps = (span * 10.0) as u64;
        (self.next() % (2 * steps + 1)) as f64 / 10.0 - span
    }
}

/// Fifty random edits on the server, each followed by its change set in the replica, and the
/// engines compared after the snapshot and after each one.
fn random_edits(dir: &str, file: &str, seed: u64) {
    let mut pair = Pair::open(dir, file);
    pair.assert_agree(&format!("{file}: the snapshot"));
    let mut numbers = Numbers(seed);
    let (mut taken, mut nets_changed, mut lines_changed) = (0, 0, 0);
    let mut odd_turns = 0;
    for step in 0..50 {
        let footprints = pair.replica.footprints();
        let fp = &footprints[numbers.below(footprints.len())];
        let history = &pair.doc().history;
        let command = match numbers.below(10) {
            0 if history.can_undo() => Command::Undo,
            1 if history.can_redo() => Command::Redo,
            // A right angle, and two that aren't, whose pads land between nanometres.
            2 | 7 => Command::RotateFootprint {
                id: fp.id.clone(),
                angle: fp.angle + [90.0, 37.0, 45.0][numbers.below(3)],
            },
            3 => {
                let other = &footprints[numbers.below(footprints.len())];
                let (dx, dy) = (numbers.offset(1.0), numbers.offset(1.0));
                let mv = |f: &FootprintInfo| Command::MoveFootprint {
                    id: f.id.clone(),
                    x: f.x + dx,
                    y: f.y + dy,
                };
                Command::Batch {
                    commands: vec![mv(fp), mv(other)],
                    expected_revision: None,
                }
            }
            // Onto the end of a track or a via, where its pads may change nets.
            4..=6 => {
                let spots = copper_spots(pair.replica.board());
                let at = spots[numbers.below(spots.len())];
                Command::MoveFootprint {
                    id: fp.id.clone(),
                    x: f64::from(at.x) / 1e6,
                    y: f64::from(at.y) / 1e6,
                }
            }
            _ => Command::MoveFootprint {
                id: fp.id.clone(),
                x: fp.x + numbers.offset(2.0),
                y: fp.y + numbers.offset(2.0),
            },
        };
        let what = format!("{file}: step {step}, {command:?}");
        if let Command::RotateFootprint { angle, .. } = &command {
            odd_turns += usize::from(angle.rem_euclid(90.0) != 0.0);
        }
        let lines = pair.replica.connectivity().unconnected_count();
        if let Some(others) = pair.edit(command) {
            taken += 1;
            nets_changed += usize::from(others > 0);
        }
        lines_changed += usize::from(pair.replica.connectivity().unconnected_count() != lines);
        pair.assert_agree(&what);
    }
    println!(
        "{file}: {taken} edits taken, {nets_changed} changed nets, {lines_changed} changed the \
         count of missing connections, {odd_turns} turns that aren't right angles"
    );
    assert!(
        odd_turns >= 2,
        "{file}: too few turns that aren't right angles"
    );
    assert!(lines_changed >= 10, "{file}: the edits changed too little");
    assert!(
        taken >= 40,
        "{file}: the server took only {taken} of the edits"
    );
}

/// The ends of the board's tracks and the centres of its vias.
fn copper_spots(board: &lf_board::Board) -> Vec<lf_geom::Vector2I> {
    let mut spots: Vec<lf_geom::Vector2I> = board
        .items()
        .filter_map(|(_, item)| match item {
            BoardItem::Track(t) => Some(t.start),
            BoardItem::Via(v) => Some(v.position),
            _ => None,
        })
        .collect();
    // The arena's order isn't the board's: sort, so a seed gives the same run.
    spots.sort_by_key(|p| (p.x, p.y));
    spots
}

#[test]
fn replica_and_document_agree() {
    random_edits(
        "../../vendor/kicad/qa/data/pcbnew",
        "issue22267.kicad_pcb",
        0x5eed_0905,
    );
    random_edits(
        "../../vendor/kicad/qa/data/pcbnew/issue24312",
        "issue24312.kicad_pcb",
        0x5eed_0902,
    );
}

#[test]
#[cfg_attr(debug_assertions, ignore = "VCU118 is checked in a release build")]
fn replica_and_document_agree_on_vcu118() {
    random_edits(VCU118_DIR, VCU118_FILE, 0x5eed_0903);
}

/// The fixture's loose track, which R1's first pad lands on when R1 moves to (121, 100).
const LOOSE_TRACK: &str = "00000000-0000-4000-8000-000000000020";

#[test]
fn a_change_set_never_spreads_nets() {
    let mut pair = Pair::open("../lf-api/tests/fixtures", "loose_track.kicad_pcb");
    pair.assert_agree("the snapshot");
    let track = key(LOOSE_TRACK);
    let mut set = pair
        .run(Command::MoveFootprint {
            id: "R1".into(),
            x: 121.0,
            y: 100.0,
        })
        .unwrap();
    // The server spread R1's net onto the track, and the change set says so.
    assert_eq!(pair.doc().board.item(&track).unwrap().net(), Some("A"));
    assert!(set.items.iter().any(|i| i.id == LOOSE_TRACK));

    // Without the track's new text, the replica keeps the net it has.
    set.items.retain(|i| i.id != LOOSE_TRACK);
    let json = serde_json::to_string(&set).unwrap();
    assert!(pair.replica.apply_change_set(&json).unwrap());
    let board = pair.replica.board();
    assert_eq!(board.item(&track).unwrap().net(), None);
    let fresh = Connectivity::build(board);
    if pair.replica.connectivity() != &fresh {
        let why = pair.replica.connectivity().difference(&fresh, board);
        panic!("the engine isn't the board's: {why:?}");
    }
}

#[test]
fn a_snapshot_never_spreads_nets() {
    // The server's board with R1 on the loose track and the track's net taken off again: a board
    // whose nets would spread if the replica loaded it as a file.
    let mut pair = Pair::open("../lf-api/tests/fixtures", "loose_track.kicad_pcb");
    pair.run(Command::MoveFootprint {
        id: "R1".into(),
        x: 121.0,
        y: 100.0,
    })
    .unwrap();
    let track = key(LOOSE_TRACK);
    let mut board = pair.doc().board.clone();
    match board.item_mut(&track) {
        Some(BoardItem::Track(t)) => t.net = None,
        other => panic!("not a track: {other:?}"),
    }
    let (text, nets) = snapshot_of(&board);
    pair.replica
        .load_snapshot(&text, 9, "{}", "{}", &nets)
        .unwrap();
    let board = pair.replica.board();
    assert_eq!(board.item(&track).unwrap().net(), None);
    let fresh = Connectivity::build(board);
    if pair.replica.connectivity() != &fresh {
        let why = pair.replica.connectivity().difference(&fresh, board);
        panic!("the engine isn't the board's: {why:?}");
    }
}

#[test]
fn a_failed_change_set_leaves_it_stale() {
    let mut pair = Pair::open("../lf-api/tests/fixtures", "loose_track.kicad_pcb");
    let before = pair.replica.connectivity().clone();
    let mut set = pair
        .run(Command::MoveFootprint {
            id: "R1".into(),
            x: 121.0,
            y: 100.0,
        })
        .unwrap();
    for item in &mut set.items {
        item.sexpr = Some("(((".into());
    }
    let json = serde_json::to_string(&set).unwrap();
    assert!(pair.replica.apply_change_set(&json).is_err());
    assert!(pair.replica.is_stale());
    assert!(pair.replica.connectivity() == &before, "the engine changed");

    // The next edit's change set is refused, and the snapshot after it puts the engine right.
    let next = pair
        .run(Command::MoveFootprint {
            id: "R1".into(),
            x: 121.0,
            y: 101.0,
        })
        .unwrap();
    let json = serde_json::to_string(&next).unwrap();
    assert!(pair.replica.apply_change_set(&json).is_err());
    assert!(pair.replica.connectivity() == &before, "the engine changed");
    assert!(pair.engine() != before, "the edits changed nothing");
    pair.snapshot();
    assert!(!pair.replica.is_stale());
    pair.assert_agree("the snapshot after a failed change set");
}

#[test]
fn the_snapshot_puts_the_nets_in_the_servers_order() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew/issue24312/issue24312.kicad_pcb");
    let server = read_board(&std::fs::read_to_string(path).unwrap()).unwrap();
    let (text, _) = snapshot_of(&server);
    let names =
        |b: &lf_board::Board| -> Vec<String> { b.nets.iter().map(|n| n.name.clone()).collect() };
    let in_text = names(&read_board(&text).unwrap());

    // An empty list, as an older server sends none, keeps the order of the text.
    let mut replica = Replica::new((800.0, 600.0));
    replica.load_snapshot(&text, 1, "{}", "{}", "").unwrap();
    assert_eq!(names(replica.board()), in_text);

    // A list puts them in its order, which numbers them as the server does.
    let mut order = in_text.clone();
    order.reverse();
    let json = serde_json::to_string(&order).unwrap();
    replica.load_snapshot(&text, 2, "{}", "{}", &json).unwrap();
    assert_eq!(names(replica.board()), order);
    assert!(replica.load_snapshot(&text, 3, "{}", "{}", "{").is_err());
}

fn boards_under(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            boards_under(&path, out);
        } else if path.extension().is_some_and(|e| e == "kicad_pcb") {
            out.push(path);
        }
    }
}

/// Every board in KiCad's demos and test data, opened as the server opens it: the replica's
/// engine from the snapshot is the server's.
#[test]
#[cfg_attr(
    debug_assertions,
    ignore = "reads every board in KiCad's test data; checked in a release build"
)]
fn the_snapshot_agrees_on_the_corpus() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad");
    let mut files = Vec::new();
    boards_under(&root.join("demos"), &mut files);
    boards_under(&root.join("qa/data/pcbnew"), &mut files);
    files.sort();
    let (mut compared, mut differ) = (0, Vec::new());
    for file in &files {
        let Ok(doc) = Document::open(file, file.display().to_string()) else {
            continue;
        };
        // A board the server can't send as text has no snapshot.
        if write_board_transport(&doc.board).is_err() {
            continue;
        }
        let (text, nets) = snapshot_of(&doc.board);
        let mut replica = Replica::new((800.0, 600.0));
        replica.load_snapshot(&text, 0, "{}", "{}", &nets).unwrap();
        compared += 1;
        if replica.connectivity() != doc.connectivity() {
            let name = file.strip_prefix(&root).unwrap().display().to_string();
            let why = replica
                .connectivity()
                .difference(doc.connectivity(), replica.board());
            let why: String = why.unwrap_or_default().chars().take(300).collect();
            differ.push(format!("{name}: {why}"));
        }
    }
    println!("{compared} boards compared");
    assert!(compared > 300, "only {compared} boards were compared");
    assert!(differ.is_empty(), "the snapshot differs: {differ:#?}");
}

/// Footprints turned again and again by angles that aren't right angles: a saved file gives a
/// pad's position in the footprint's frame, which reads back a nanometre away, so the transport
/// text has to carry the pad's own library position.
#[test]
fn a_turn_that_is_not_a_right_angle() {
    for (dir, file) in [
        (
            "../../vendor/kicad/qa/data/pcbnew/issue24312",
            "issue24312.kicad_pcb",
        ),
        (
            "../../vendor/kicad/demos/pic_programmer",
            "pic_programmer.kicad_pcb",
        ),
    ] {
        let mut pair = Pair::open(dir, file);
        for (turn, angle) in [37.0, 45.0, 37.0, 45.0].into_iter().enumerate() {
            for fp in pair.replica.footprints() {
                pair.edit(Command::RotateFootprint {
                    id: fp.id.clone(),
                    angle: fp.angle + angle,
                });
                pair.assert_agree(&format!(
                    "{file}: {} turned by {angle} degrees, turn {turn}",
                    fp.reference
                ));
            }
        }
    }
}

/// A board with four copper layers, a via with no drill of its own on no net, a track on In1.Cu
/// on `track_net` that ends 0.4 mm from it, and a part at `part_x` mm with a pad on POWER. The
/// default class drills 0.2 mm and POWER's class 1.0 mm, so the via's hole reaches the track only
/// on POWER.
fn drill_less_via_text(part_x: f64, track_net: &str) -> String {
    let uuid = |n: u32| format!("(uuid \"00000000-0000-4000-8000-{n:012}\")");
    format!(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\") (generator_version \"10.0\")
         (general (thickness 1.6)) (paper \"A4\")
         (layers (0 \"F.Cu\" signal) (4 \"In1.Cu\" signal) (6 \"In2.Cu\" signal)
                 (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))
         (net_class \"Default\" \"\" (via_drill 0.2))
         (net_class \"Wide\" \"\" (via_drill 1.0) (add_net \"POWER\"))
         (via (at 0 0) (size 1.2) (layers \"F.Cu\" \"B.Cu\")
           (remove_unused_layers yes) (keep_end_layers yes) {})
         (segment (start 0.4 0) (end 5 0) (width 0.2) (layer \"In1.Cu\") (net \"{track_net}\") {})
         (footprint \"lib:part\" (layer \"F.Cu\") {} (at {part_x} 0)
           (pad \"1\" smd rect (at 0 0) (size 1 1) (layers \"F.Cu\") (net \"POWER\") {})))",
        uuid(1),
        uuid(2),
        uuid(10),
        uuid(11)
    )
}

fn drill_less_via_board() -> lf_board::Board {
    read_board(&drill_less_via_text(-20.0, "")).unwrap()
}

/// Opens `text` as the server opens a file, from a folder of the test's own.
fn open_text(name: &str, text: &str) -> Pair {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("replica-boards");
    std::fs::create_dir_all(&dir).unwrap();
    let file = format!("{name}.kicad_pcb");
    std::fs::write(dir.join(&file), text).unwrap();
    Pair::open(dir.to_str().unwrap(), &file)
}

/// A via with no drill of its own takes its net class's, so the net it takes when nets spread on
/// open gives it a new hole. The server searches it again with that hole, so its missing
/// connections are those of the browser's fresh build of the snapshot.
#[test]
fn a_via_with_its_net_class_drill_agrees_on_open() {
    let via = key("00000000-0000-4000-8000-000000000001");
    let track = key("00000000-0000-4000-8000-000000000002");
    let pad = key("00000000-0000-4000-8000-000000000011");
    // The part sits on the via, which takes POWER and, with it, a hole that reaches the track.
    let pair = open_text("drill-less-via-open", &drill_less_via_text(0.0, "POWER"));
    assert_eq!(pair.doc().board.item(&via).unwrap().net(), Some("POWER"));
    assert_eq!(
        pair.engine().unconnected_count(),
        pair.replica.connectivity().unconnected_count(),
        "the missing connections on open"
    );
    pair.assert_agree("on open");
    assert_eq!(pair.engine().touching(&via), [track, pad]);
    assert_eq!(pair.engine().unconnected_count(), 0);
    assert!(pair.engine() == Connectivity::build(&pair.doc().board));
}

/// As above, when a commit gives the via its net: the server searches it again in the commit,
/// as the browser does every item a change set names.
#[test]
fn a_via_with_its_net_class_drill_agrees_after_a_net_change() {
    let via = key("00000000-0000-4000-8000-000000000001");
    let track = key("00000000-0000-4000-8000-000000000002");
    let pad = key("00000000-0000-4000-8000-000000000011");
    let mut pair = open_text("drill-less-via-edit", &drill_less_via_text(-20.0, "POWER"));
    pair.assert_agree("on open");
    assert_eq!(pair.engine().unconnected_count(), 1);

    // The part lands on the via, which takes POWER and its 1.0 mm hole.
    pair.edit(Command::MoveFootprint {
        id: "00000000-0000-4000-8000-000000000010".into(),
        x: 0.0,
        y: 0.0,
    })
    .expect("the move is taken");
    assert_eq!(pair.doc().board.item(&via).unwrap().net(), Some("POWER"));
    assert_eq!(
        pair.engine().unconnected_count(),
        pair.replica.connectivity().unconnected_count(),
        "the missing connections after the via's net changed"
    );
    pair.assert_agree("after the via's net changed");
    assert_eq!(pair.engine().touching(&via), [track, pad]);
    assert_eq!(pair.engine().unconnected_count(), 0);
    assert!(pair.engine() == Connectivity::build(&pair.doc().board));
}

/// The ID of the `n`th item of a synthetic board.
fn nth(n: u32) -> ItemId {
    key(&format!("00000000-0000-4000-8000-{n:012}"))
}

/// One change set brings two nets the board didn't have. The server added them in one order and
/// the items that name them come in another, so the replica numbers them as the server does
/// only by taking the set's `nets` first.
#[test]
fn a_change_set_that_brings_two_nets_numbers_them_as_the_server_does() {
    let mut server = drill_less_via_board();
    let (mut engine, _) = Connectivity::load(&mut server);
    let (text, nets) = snapshot_of(&server);
    let mut replica = Replica::new((800.0, 600.0));
    replica.load_snapshot(&text, 1, "{}", "{}", &nets).unwrap();
    let known = server.nets.len();

    // Two pieces of track on each new net, apart, so each net has a missing connection. The
    // server adds Z_NEW first, as a command that makes nets before it places copper would, and
    // then places A_NEW's copper first.
    let piece = |n: u32, x: f64, net: &str| {
        format!(
            "(segment (start {x} 10) (end {} 10) (width 0.2) (layer \"F.Cu\") (net \"{net}\") \
             (uuid \"00000000-0000-4000-8000-{n:012}\"))",
            x + 1.0
        )
    };
    let added = [
        (20, 30.0, "A_NEW"),
        (21, 10.0, "Z_NEW"),
        (22, 33.0, "A_NEW"),
        (23, 13.0, "Z_NEW"),
    ];
    server.find_or_add_net("Z_NEW");
    server.find_or_add_net("A_NEW");
    for (n, x, net) in added {
        lf_pcb_io::item_from_sexpr_in(&server, &piece(n, x, net))
            .unwrap()
            .insert_into(&mut server, None)
            .unwrap();
    }
    let ids: Vec<ItemId> = added.iter().map(|(n, ..)| nth(*n)).collect();
    engine.update(&server, &ids);
    engine.refresh_unconnected(&server);
    let new: Vec<&str> = server.nets[known..]
        .iter()
        .map(|n| n.name.as_str())
        .collect();
    assert_eq!(new, ["Z_NEW", "A_NEW"]);

    // The items come as the server placed them, as a change set lists them.
    let items: Vec<serde_json::Value> = ids.iter().map(|id| item(&server, id)).collect();
    let names =
        |b: &lf_board::Board| -> Vec<String> { b.nets.iter().map(|n| n.name.clone()).collect() };

    // Without the list, as from an older server, the replica meets A_NEW first.
    let mut older = Replica::new((800.0, 600.0));
    older.load_snapshot(&text, 1, "{}", "{}", &nets).unwrap();
    let set = json!({"revision": 2, "items": items});
    assert!(older.apply_change_set(&set.to_string()).unwrap());
    assert_ne!(names(older.board()), names(&server));

    // With it, the nets and the engine are the server's.
    let set = json!({"revision": 2, "items": items, "nets": new});
    assert!(replica.apply_change_set(&set.to_string()).unwrap());
    assert_eq!(names(replica.board()), names(&server));
    if replica.connectivity() != &engine {
        let why = replica.connectivity().difference(&engine, replica.board());
        panic!("the engines differ: {why:?}");
    }
    let lines = |c: &Connectivity| -> Vec<(String, ItemId, ItemId)> {
        c.unconnected()
            .map(|l| (c.net_name(l.net).to_string(), l.from.id, l.to.id))
            .collect()
    };
    assert_eq!(lines(replica.connectivity()), lines(&engine));
    assert_eq!(lines(&engine).len(), 2);
}

/// The browser's `describe` gives the copper layers the server's `get_item` gives, when the
/// board opens and after an edit.
#[test]
fn describe_lists_the_copper_layers_get_item_does() {
    let mut pair = Pair::open("../lf-api/tests/fixtures", "unused_layers.kicad_pcb");
    let ids = [1, 2, 11, 12].map(|n| format!("00000000-0000-4000-8000-{n:012}"));
    let check = |pair: &mut Pair, when: &str| {
        for id in &ids {
            let (server, _) = pair
                .ws
                .execute(
                    Envelope::new(Command::GetItem {
                        id: id.clone(),
                        include_fill: None,
                    }),
                    agent(),
                )
                .unwrap();
            let browser = lf_wasm::inspect::describe(&pair.replica, id, "").unwrap();
            assert_eq!(
                browser.get("copper_layers"),
                server.get("copper_layers"),
                "{id} {when}"
            );
            // Pads and vias have the field; the track has none.
            let is_track = id.ends_with("000000000002");
            assert_eq!(browser.get("copper_layers").is_none(), is_track, "{id}");
        }
    };
    check(&mut pair, "on open");
    // H1's plated pad onto the via's track on In1.Cu.
    assert!(
        pair.edit(Command::MoveFootprint {
            id: "H1".into(),
            x: 102.0,
            y: 100.0,
        })
        .is_some()
    );
    check(&mut pair, "after the move");
}

/// What `list_unconnected` gives on the server and in the browser, which counts with its own
/// engine: every entry, in page millimetres.
fn both_unconnected(pair: &Pair) -> (serde_json::Value, serde_json::Value) {
    let mut ws = pair.ws.clone();
    let (server, _) = ws
        .execute(
            Envelope::new(Command::ListUnconnected {
                net: None,
                footprint: None,
                limit: Some(10_000),
            }),
            agent(),
        )
        .unwrap();
    let browser = lf_wasm::inspect::unconnected(&pair.replica, None).unwrap();
    (server["items"].clone(), browser)
}

/// Each net's name and its count of missing connections.
type NetCounts = Vec<(String, u64)>;

/// Each net's count of missing connections, as `list_nets` gives it on each side.
fn both_counts(pair: &Pair) -> (NetCounts, NetCounts) {
    let counts = |list: &serde_json::Value| -> NetCounts {
        list["nets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| {
                (
                    n["name"].as_str().unwrap().to_string(),
                    n["unconnected"].as_u64().unwrap(),
                )
            })
            .collect()
    };
    let mut ws = pair.ws.clone();
    let (server, _) = ws
        .execute(
            Envelope::new(Command::ListNets {
                net: None,
                name_contains: None,
            }),
            agent(),
        )
        .unwrap();
    let browser = lf_wasm::inspect::nets(&pair.replica, None).unwrap();
    (counts(&server), counts(&browser))
}

#[test]
fn the_browser_lists_the_missing_connections_the_server_does() {
    let mut pair = Pair::open("../../vendor/kicad/qa/data/pcbnew", "issue16182.kicad_pcb");
    let (server, browser) = both_unconnected(&pair);
    assert_eq!(server.as_array().unwrap().len(), 16);
    assert_eq!(server, browser);
    let (server, browser) = both_counts(&pair);
    assert_eq!(server, browser);
    let one = lf_wasm::inspect::unconnected(&pair.replica, Some("GND")).unwrap();
    assert!(one.as_array().unwrap().iter().all(|i| i["net"] == "GND"));
    assert!(lf_wasm::inspect::unconnected(&pair.replica, Some("NO_SUCH_NET")).is_err());

    // After an edit, both follow it.
    let fp = pair.doc().board.items().find_map(|(id, item)| match item {
        BoardItem::Footprint(_) => Some(id.to_string()),
        _ => None,
    });
    pair.edit(Command::MoveFootprint {
        id: fp.unwrap(),
        x: 120.0,
        y: 80.0,
    })
    .unwrap();
    let (server, browser) = both_unconnected(&pair);
    assert_eq!(server, browser);
    let (server, browser) = both_counts(&pair);
    assert_eq!(server, browser);
}

/// The browser's ratsnest is the one the server's `render_png` draws for the revision, and its
/// generation moves only when the lines change.
#[test]
fn the_browser_draws_the_ratsnest_the_server_does() {
    let mut pair = Pair::open("../../vendor/kicad/qa/data/pcbnew", "issue16182.kicad_pcb");
    let server =
        |pair: &Pair| lf_render::Ratsnest::from_connectivity(&pair.doc().board, &pair.engine());
    assert_eq!(pair.replica.ratsnest(), &server(&pair));
    assert_eq!(pair.replica.ratsnest().lines.len(), 16);
    let first = pair.replica.ratsnest_generation();

    // Moving the footprint at one end of a line changes the lines on both sides.
    let end = pair
        .doc()
        .connectivity()
        .unconnected()
        .next()
        .unwrap()
        .from
        .id;
    let fp = pair.doc().board.items().find_map(|(id, item)| match item {
        BoardItem::Footprint(f) if f.pads.contains(&end) => Some(id.to_string()),
        _ => None,
    });
    pair.edit(Command::MoveFootprint {
        id: fp.unwrap(),
        x: 120.0,
        y: 80.0,
    })
    .unwrap();
    assert_eq!(pair.replica.ratsnest(), &server(&pair));
    let moved = pair.replica.ratsnest_generation();
    assert_eq!(moved, first + 1, "the lines moved");
    // A snapshot of the same board brings the same lines, so nothing is uploaded again.
    pair.snapshot();
    assert_eq!(pair.replica.ratsnest(), &server(&pair));
    assert_eq!(pair.replica.ratsnest_generation(), moved, "the same lines");
}

const ISSUE16182: (&str, &str) = ("../../vendor/kicad/qa/data/pcbnew", "issue16182.kicad_pcb");

/// The footprint whose pad ends the first missing connection, and its pads.
fn part_with_a_line(replica: &Replica) -> (FootprintInfo, HashSet<ItemId>) {
    let end = replica.connectivity().unconnected().next().unwrap().from.id;
    let board = replica.board();
    let (id, pads) = board
        .items()
        .find_map(|(id, item)| match item {
            BoardItem::Footprint(f) if f.pads.contains(&end) => Some((*id, f.pads.clone())),
            _ => None,
        })
        .unwrap();
    let info = replica
        .footprints()
        .into_iter()
        .find(|f| key(&f.id) == id)
        .unwrap();
    (info, pads.into_iter().collect())
}

/// The lines a drag of `id` by `offset` draws, worked out afresh from the replica's engine, by
/// net name.
fn fresh_lines(
    replica: &Replica,
    id: ItemId,
    offset: Vector2I,
) -> Vec<(String, Vector2I, Vector2I)> {
    let c = replica.connectivity();
    c.local(replica.board(), &[id])
        .lines(c, offset)
        .iter()
        .map(|l| (c.net_name(l.net).to_string(), l.a, l.b))
        .collect()
}

fn dynamic(replica: &Replica) -> Vec<(String, Vector2I, Vector2I)> {
    replica
        .ratsnest()
        .dynamic
        .iter()
        .map(|l| (l.net.clone(), l.a, l.b))
        .collect()
}

/// The static lines the board's engine gives, built afresh, with none hidden.
fn all_static(replica: &Replica) -> Vec<RatsnestLine> {
    let built = Connectivity::build(replica.board());
    Ratsnest::from_connectivity(replica.board(), &built).lines
}

/// The anchors of `pads` moved by `offset`.
fn moved_anchors(replica: &Replica, pads: &HashSet<ItemId>, offset: Vector2I) -> Vec<Vector2I> {
    pads.iter()
        .flat_map(|p| replica.connectivity().anchors(p).to_vec())
        .map(|p| Vector2I::new(p.x + offset.x, p.y + offset.y))
        .collect()
}

#[test]
fn a_drag_hides_the_parts_static_lines_and_draws_dynamic_ones() {
    for mode in [RatsnestMode::All, RatsnestMode::None] {
        let mut pair = Pair::open(ISSUE16182.0, ISSUE16182.1);
        pair.replica.set_view(ViewOptions {
            ratsnest: mode,
            ..ViewOptions::default()
        });
        let (fp, pads) = part_with_a_line(&pair.replica);
        let all = pair.replica.ratsnest().lines.clone();
        let on_part = pair
            .replica
            .connectivity()
            .unconnected()
            .filter(|l| pads.contains(&l.from.id) || pads.contains(&l.to.id))
            .count();
        assert!(on_part > 0);
        let (lines, dynamic_lines) = (
            pair.replica.ratsnest_generation(),
            pair.replica.dynamic_generation(),
        );

        pair.replica
            .preview_move(&fp.id, fp.x + 5.0, fp.y + 3.0)
            .unwrap();
        let offset = Vector2I::new(5_000_000, 3_000_000);
        let r = pair.replica.ratsnest();
        assert_eq!(r.lines.len(), all.len() - on_part, "{mode:?}");
        let c = pair.replica.connectivity();
        let hidden =
            Ratsnest::from_connectivity_blocked(pair.replica.board(), c, &pads, &HashSet::new());
        assert_eq!(r.lines, hidden.lines, "{mode:?}");
        let expected = fresh_lines(&pair.replica, key(&fp.id), offset);
        assert!(!expected.is_empty());
        assert_eq!(dynamic(&pair.replica), expected, "{mode:?}");
        // Each line to the rest of a net starts on one of the part's pads, moved.
        let moved = moved_anchors(&pair.replica, &pads, offset);
        for (net, a, _) in &expected {
            assert!(net.is_empty() || moved.contains(a), "{mode:?} {net}");
        }
        assert_eq!(pair.replica.ratsnest_generation(), lines + 1);
        assert_eq!(pair.replica.dynamic_generation(), dynamic_lines + 1);

        // Further moves change the dynamic lines alone.
        pair.replica
            .preview_move(&fp.id, fp.x + 9.0, fp.y - 4.0)
            .unwrap();
        let offset = Vector2I::new(9_000_000, -4_000_000);
        assert_eq!(
            dynamic(&pair.replica),
            fresh_lines(&pair.replica, key(&fp.id), offset)
        );
        assert_eq!(pair.replica.ratsnest_generation(), lines + 1);
        assert_eq!(pair.replica.dynamic_generation(), dynamic_lines + 2);
    }
}

#[test]
fn a_zero_offset_esc_and_a_drop_leave_no_dynamic_lines() {
    let mut pair = Pair::open(ISSUE16182.0, ISSUE16182.1);
    let start = pair.replica.ratsnest().clone();
    let (fp, _) = part_with_a_line(&pair.replica);

    // Back where the board has it.
    pair.replica
        .preview_move(&fp.id, fp.x + 5.0, fp.y + 3.0)
        .unwrap();
    assert!(!pair.replica.ratsnest().dynamic.is_empty());
    pair.replica.preview_move(&fp.id, fp.x, fp.y).unwrap();
    assert_eq!(pair.replica.ratsnest(), &start, "a zero offset");

    // Esc.
    pair.replica
        .preview_move(&fp.id, fp.x + 5.0, fp.y + 3.0)
        .unwrap();
    pair.replica.end_preview();
    assert_eq!(pair.replica.ratsnest(), &start, "Esc");

    // A group's drag ends the same way.
    let ids = json!([fp.id]).to_string();
    pair.replica.preview_items(&ids, 2.0, 2.0).unwrap();
    assert!(!pair.replica.ratsnest().dynamic.is_empty());
    pair.replica.preview_items(&ids, 0.0, 0.0).unwrap();
    assert_eq!(pair.replica.ratsnest(), &start, "a group's zero offset");

    // A drop: the server's change set for the move ends the preview.
    pair.replica
        .preview_move(&fp.id, fp.x + 5.0, fp.y + 3.0)
        .unwrap();
    pair.edit(Command::MoveFootprint {
        id: fp.id.clone(),
        x: fp.x + 5.0,
        y: fp.y + 3.0,
    })
    .unwrap();
    let r = pair.replica.ratsnest();
    assert!(r.dynamic.is_empty(), "a drop");
    let server = Ratsnest::from_connectivity(&pair.doc().board, &pair.engine());
    assert_eq!(r, &server);
    assert_ne!(r, &start, "the lines moved with the part");
}

#[test]
fn a_change_set_mid_drag_works_them_out_again() {
    let mut pair = Pair::open(ISSUE16182.0, ISSUE16182.1);
    let (fp, pads) = part_with_a_line(&pair.replica);
    pair.replica
        .preview_move(&fp.id, fp.x + 5.0, fp.y + 3.0)
        .unwrap();
    let offset = Vector2I::new(5_000_000, 3_000_000);
    let before = dynamic(&pair.replica);

    // Another part at the far end of one of the dragged part's lines moves next to it.
    let other_end = pair
        .replica
        .connectivity()
        .unconnected()
        .find_map(|l| {
            if pads.contains(&l.from.id) && !pads.contains(&l.to.id) {
                Some(l.to.id)
            } else if pads.contains(&l.to.id) && !pads.contains(&l.from.id) {
                Some(l.from.id)
            } else {
                None
            }
        })
        .unwrap();
    let other = pair
        .replica
        .board()
        .items()
        .find_map(|(id, item)| match item {
            BoardItem::Footprint(f) if f.pads.contains(&other_end) => Some(id.to_string()),
            _ => None,
        })
        .unwrap();
    pair.edit(Command::MoveFootprint {
        id: other,
        x: fp.x + 5.5,
        y: fp.y + 3.5,
    })
    .unwrap();
    let p = pair.replica.scene().preview().expect("the drag goes on");
    assert_eq!(p.offset(), offset);
    let after = dynamic(&pair.replica);
    assert_eq!(after, fresh_lines(&pair.replica, key(&fp.id), offset));
    assert_ne!(after, before);
    let c = pair.replica.connectivity();
    let hidden =
        Ratsnest::from_connectivity_blocked(pair.replica.board(), c, &pads, &HashSet::new());
    assert_eq!(pair.replica.ratsnest().lines, hidden.lines);
}

#[test]
fn deleting_the_dragged_part_drops_them() {
    let mut pair = Pair::open(ISSUE16182.0, ISSUE16182.1);
    let (fp, _) = part_with_a_line(&pair.replica);
    pair.replica
        .preview_move(&fp.id, fp.x + 5.0, fp.y + 3.0)
        .unwrap();
    assert!(!pair.replica.ratsnest().dynamic.is_empty());
    let revision = pair.replica.revision() + 1;
    let set = json!({"revision": revision, "items": [{"id": fp.id, "deleted": true}]});
    assert!(pair.replica.apply_change_set(&set.to_string()).unwrap());
    assert!(pair.replica.scene().preview().is_none());
    let r = pair.replica.ratsnest();
    assert!(r.dynamic.is_empty());
    assert_eq!(r.lines, all_static(&pair.replica));
    assert!(pair.replica.preview_move(&fp.id, fp.x, fp.y).is_err());
}

/// R during a drag: the turn's change set ends the preview, and the drag previews again at the
/// same offset, so the lines start from where the turn put the pads.
#[test]
fn a_turn_during_the_drag() {
    let mut pair = Pair::open(ISSUE16182.0, ISSUE16182.1);
    let (fp, pads) = part_with_a_line(&pair.replica);
    let (x, y) = (fp.x + 5.0, fp.y + 3.0);
    let offset = Vector2I::new(5_000_000, 3_000_000);
    pair.replica.preview_move(&fp.id, x, y).unwrap();
    let before = moved_anchors(&pair.replica, &pads, offset);
    pair.edit(Command::RotateFootprint {
        id: fp.id.clone(),
        angle: fp.angle + 90.0,
    })
    .unwrap();
    // Until the drag previews again there is nothing to follow.
    assert!(pair.replica.ratsnest().dynamic.is_empty());
    pair.replica.preview_move(&fp.id, x, y).unwrap();
    assert_eq!(pair.replica.scene().preview().unwrap().offset(), offset);
    let lines = dynamic(&pair.replica);
    assert_eq!(lines, fresh_lines(&pair.replica, key(&fp.id), offset));
    let turned = moved_anchors(&pair.replica, &pads, offset);
    assert_ne!(turned, before, "the pads turned");
    let starts: Vec<Vector2I> = lines
        .iter()
        .filter(|(net, _, _)| !net.is_empty())
        .map(|(_, a, _)| *a)
        .collect();
    assert!(!starts.is_empty());
    assert!(starts.iter().all(|a| turned.contains(a)));
    assert!(starts.iter().any(|a| !before.contains(a)));
}

/// The time the drag's lines took is one figure, the latest, not a sum that grows when nothing
/// takes it, and it is 0 once taken until there is more.
#[test]
fn the_lines_time_is_the_latest_and_taken_once() {
    let mut pair = Pair::open(ISSUE16182.0, ISSUE16182.1);
    let (fp, _) = part_with_a_line(&pair.replica);
    let mut longest: f64 = 0.0;
    for i in 1..=200 {
        pair.replica
            .preview_move(&fp.id, fp.x + f64::from(i) * 0.05, fp.y)
            .unwrap();
        let start = lf_render::now_ms();
        pair.replica
            .preview_move(&fp.id, fp.x + f64::from(i) * 0.05, fp.y + 0.05)
            .unwrap();
        longest = longest.max(lf_render::now_ms() - start);
    }
    // Two hundred moves untaken: no more than the last move took.
    let taken = pair.replica.take_lines_ms();
    assert!(
        (0.0..=longest).contains(&taken),
        "{taken} ms, longest move {longest} ms"
    );
    assert_eq!(pair.replica.take_lines_ms(), 0.0);
}

/// Whether the local ratsnest tool left each static line's ends shown, by the items at its
/// ends, in the engine's order.
fn shown_ends(replica: &Replica) -> Vec<(ItemId, ItemId, bool, bool)> {
    replica
        .connectivity()
        .unconnected()
        .zip(&replica.ratsnest().lines)
        .map(|(l, r)| (l.from.id, l.to.id, r.a_shown, r.b_shown))
        .collect()
}

/// The ends each static line would show with `switched` the pads switched.
fn expected_ends(
    replica: &Replica,
    switched: &HashSet<ItemId>,
) -> Vec<(ItemId, ItemId, bool, bool)> {
    replica
        .connectivity()
        .unconnected()
        .map(|l| {
            (
                l.from.id,
                l.to.id,
                !switched.contains(&l.from.id),
                !switched.contains(&l.to.id),
            )
        })
        .collect()
}

#[test]
fn the_local_tool_switches_a_pad_or_a_footprint() {
    let mut pair = Pair::open(ISSUE16182.0, ISSUE16182.1);
    let r = &mut pair.replica;
    let (fp, pads) = part_with_a_line(r);
    let pad = r.connectivity().unconnected().next().unwrap().from.id;
    let none = HashSet::new();
    assert_eq!(shown_ends(r), expected_ends(r, &none));
    let generation = r.ratsnest_generation();

    // A pad switches its own lines, and back again.
    r.toggle_local_ratsnest(Some(&pad.to_string())).unwrap();
    let one: HashSet<ItemId> = [pad].into();
    assert_eq!(r.local_ratsnest_switched(), &one);
    assert_eq!(shown_ends(r), expected_ends(r, &one));
    assert!(shown_ends(r).iter().any(|e| !e.2 || !e.3));
    assert_eq!(
        r.ratsnest_generation(),
        generation + 1,
        "the lines are uploaded again"
    );
    r.toggle_local_ratsnest(Some(&pad.to_string())).unwrap();
    assert_eq!(shown_ends(r), expected_ends(r, &none));

    // A footprint switches every pad to the opposite of its first pad's setting.
    let fp_pads = match r.board().item(&key(&fp.id)) {
        Some(BoardItem::Footprint(f)) => f.pads.clone(),
        _ => unreachable!(),
    };
    r.toggle_local_ratsnest(Some(&fp.id)).unwrap();
    assert_eq!(r.local_ratsnest_switched(), &pads);
    assert_eq!(shown_ends(r), expected_ends(r, &pads));
    r.toggle_local_ratsnest(Some(&fp.id)).unwrap();
    assert!(r.local_ratsnest_switched().is_empty());
    // With only the first pad switched, the footprint puts them all back.
    assert!(fp_pads.len() > 1, "the part has more pads than its first");
    r.toggle_local_ratsnest(Some(&fp_pads[0].to_string()))
        .unwrap();
    assert_eq!(r.local_ratsnest_switched(), &HashSet::from([fp_pads[0]]));
    r.toggle_local_ratsnest(Some(&fp.id)).unwrap();
    assert!(r.local_ratsnest_switched().is_empty());

    // Nothing puts every pad back.
    r.toggle_local_ratsnest(Some(&fp.id)).unwrap();
    r.toggle_local_ratsnest(None).unwrap();
    assert!(r.local_ratsnest_switched().is_empty());
    assert_eq!(shown_ends(r), expected_ends(r, &none));

    // Only pads and footprints switch.
    let track = r
        .board()
        .items()
        .find_map(|(id, item)| matches!(item, BoardItem::Track(_)).then_some(*id))
        .expect("the board has a track");
    assert!(r.toggle_local_ratsnest(Some(&track.to_string())).is_err());
    assert!(r.toggle_local_ratsnest(Some("not-an-id")).is_err());
}

#[test]
fn the_switches_last_through_change_sets_for_the_pads_still_there() {
    let mut pair = Pair::open(ISSUE16182.0, ISSUE16182.1);
    let (fp, pads) = part_with_a_line(&pair.replica);
    pair.replica.toggle_local_ratsnest(Some(&fp.id)).unwrap();
    pair.edit(Command::MoveFootprint {
        id: fp.id.clone(),
        x: fp.x + 5.0,
        y: fp.y + 3.0,
    })
    .unwrap();
    assert_eq!(pair.replica.local_ratsnest_switched(), &pads);
    assert_eq!(
        shown_ends(&pair.replica),
        expected_ends(&pair.replica, &pads)
    );
    // The server's lines know nothing of them.
    let server = Ratsnest::from_connectivity(&pair.doc().board, &pair.engine());
    assert!(server.lines.iter().all(|l| l.a_shown && l.b_shown));

    // A snapshot keeps them too.
    pair.snapshot();
    assert_eq!(pair.replica.local_ratsnest_switched(), &pads);

    // A pad that goes takes its switch with it.
    let revision = pair.replica.revision() + 1;
    let set = json!({"revision": revision, "items": [{"id": fp.id, "deleted": true}]});
    assert!(pair.replica.apply_change_set(&set.to_string()).unwrap());
    assert!(pair.replica.local_ratsnest_switched().is_empty());
}

#[test]
fn a_new_ratsnest_mode_puts_every_pad_back() {
    let mut pair = Pair::open(ISSUE16182.0, ISSUE16182.1);
    let r = &mut pair.replica;
    let (fp, pads) = part_with_a_line(r);
    r.set_view(ViewOptions {
        ratsnest: RatsnestMode::All,
        ..ViewOptions::default()
    });
    r.toggle_local_ratsnest(Some(&fp.id)).unwrap();
    // Curved lines, or the same mode again, keep them.
    let view = *r.view();
    r.set_view(ViewOptions {
        ratsnest_curved: true,
        ..view
    });
    r.set_view(*r.view());
    assert_eq!(r.local_ratsnest_switched(), &pads);
    // All to Visible puts them back, as KiCad's appearance panel does.
    let view = *r.view();
    r.set_view(ViewOptions {
        ratsnest: RatsnestMode::Visible,
        ..view
    });
    assert!(r.local_ratsnest_switched().is_empty());
    assert_eq!(shown_ends(r), expected_ends(r, &HashSet::new()));
}

/// KiCad leaves a switched pad out of a drag's lines only with "Show ratsnest of selection"
/// off, which is on by default.
#[test]
fn a_switched_part_still_draws_its_drag_lines() {
    let mut pair = Pair::open(ISSUE16182.0, ISSUE16182.1);
    let (fp, _) = part_with_a_line(&pair.replica);
    pair.replica.toggle_local_ratsnest(Some(&fp.id)).unwrap();
    pair.replica
        .preview_move(&fp.id, fp.x + 5.0, fp.y + 3.0)
        .unwrap();
    let expected = fresh_lines(
        &pair.replica,
        key(&fp.id),
        Vector2I::new(5_000_000, 3_000_000),
    );
    assert!(!expected.is_empty());
    assert_eq!(dynamic(&pair.replica), expected);
}

/// A box shown fills the view, with a margin, about its middle; the corners may come either
/// way round.
#[test]
fn show_box_frames_the_box() {
    let mut replica = loaded();
    replica.show_box(130.0, 90.0, 110.0, 80.0).unwrap();
    let camera = replica.camera();
    let mm = 1_000_000.0;
    assert!((camera.center_iu.0 - 120.0 * mm).abs() < 1.0, "{camera:?}");
    assert!((camera.center_iu.1 - 85.0 * mm).abs() < 1.0, "{camera:?}");
    // 20 mm across 800 pixels is the tighter fit, with a twentieth each side.
    assert!(
        (camera.iu_per_px - 22.0 * mm / 800.0).abs() < 1.0,
        "{camera:?}"
    );
    assert!(replica.show_box(f64::NAN, 0.0, 1.0, 1.0).is_err());
}

/// A box round one spot is widened to 5 mm about it, and a thin one only the thin way.
#[test]
fn show_box_of_one_spot_is_at_least_5_mm_across() {
    let mut replica = loaded();
    let mm = 1_000_000.0;
    replica.show_box(100.0, 50.0, 100.0, 50.0).unwrap();
    let camera = replica.camera();
    assert!((camera.center_iu.0 - 100.0 * mm).abs() < 1.0, "{camera:?}");
    assert!((camera.center_iu.1 - 50.0 * mm).abs() < 1.0, "{camera:?}");
    // 600 pixels high is the tighter way: 5 mm and the margin.
    let (w, h) = replica.viewport();
    assert!(camera.iu_per_px * w.min(h) >= 5.0 * mm, "{camera:?}");
    assert!(
        (camera.iu_per_px - 5.5 * mm / 600.0).abs() < 1.0,
        "{camera:?}"
    );
    // A line 40 mm long keeps its length; its height is 5 mm.
    replica.show_box(80.0, 50.0, 120.0, 50.0).unwrap();
    assert!((replica.camera().iu_per_px - 44.0 * mm / 800.0).abs() < 1.0);
}

/// After an edit, only the nets whose missing connections changed are reported, with the
/// counts `nets` gives, and each change once.
#[test]
fn an_edit_reports_only_the_nets_it_changed() {
    let mut pair = Pair::open(ISSUE16182.0, ISSUE16182.1);
    assert_eq!(
        pair.replica.take_unconnected_changes().nets.len(),
        0,
        "none after a snapshot"
    );
    let end = pair
        .replica
        .connectivity()
        .unconnected()
        .next()
        .unwrap()
        .from
        .id;
    let fp = pair.doc().board.items().find_map(|(id, item)| match item {
        BoardItem::Footprint(f) if f.pads.contains(&end) => Some(id.to_string()),
        _ => None,
    });
    let before = lf_wasm::inspect::nets(&pair.replica, None).unwrap();
    pair.edit(Command::MoveFootprint {
        id: fp.unwrap(),
        x: 120.0,
        y: 80.0,
    })
    .unwrap();
    let after = lf_wasm::inspect::nets(&pair.replica, None).unwrap();
    let changes = pair.replica.take_unconnected_changes();
    assert!(!changes.nets.is_empty());
    assert_eq!(
        changes.total,
        pair.replica.connectivity().unconnected_count()
    );
    let counts = |list: &serde_json::Value| -> std::collections::BTreeMap<String, u64> {
        list["nets"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| {
                (
                    n["name"].as_str().unwrap().to_string(),
                    n["unconnected"].as_u64().unwrap(),
                )
            })
            .collect()
    };
    let (before, after) = (counts(&before), counts(&after));
    for (name, count) in &changes.nets {
        assert_eq!(after[name], *count as u64, "{name}");
    }
    // Every net whose count moved is among them.
    for (name, count) in &after {
        if before.get(name) != Some(count) {
            assert!(changes.nets.contains_key(name), "{name}");
        }
    }
    assert!(changes.nets.len() < after.len());
    assert_eq!(
        pair.replica.take_unconnected_changes().nets.len(),
        0,
        "given once"
    );
}

/// The bookkeeping an edit adds for the counts is small on a large board.
#[test]
#[cfg_attr(debug_assertions, ignore = "VCU118 is timed in a release build")]
fn the_counts_cost_an_edit_little_on_vcu118() {
    let pair = Pair::open(VCU118_DIR, VCU118_FILE);
    let connectivity = pair.replica.connectivity();
    let mut times: Vec<f64> = (0..15)
        .map(|_| {
            let start = std::time::Instant::now();
            std::hint::black_box(lf_wasm::replica::missing_by_net(connectivity));
            start.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    println!("missing connections by net on VCU118: median {median:.3} ms");
    assert!(median < 2.0, "{median} ms");
}

/// Hidden nets go to the renderer with the lines, once per change, and still count.
#[test]
fn hidden_nets_hide_lines_but_still_count() {
    let mut pair = Pair::open(ISSUE16182.0, ISSUE16182.1);
    let net = pair.replica.ratsnest().lines[0].net.clone();
    let before = lf_wasm::inspect::nets(&pair.replica, None).unwrap();
    let generation = pair.replica.ratsnest_generation();
    let hidden: std::collections::BTreeSet<String> =
        [net.clone(), "NO_SUCH_NET".to_string()].into();
    pair.replica.set_hidden_nets(hidden.clone());
    assert_eq!(pair.replica.ratsnest().hidden_nets, hidden);
    assert_eq!(pair.replica.ratsnest_generation(), generation + 1);
    pair.replica.set_hidden_nets(hidden.clone());
    assert_eq!(
        pair.replica.ratsnest_generation(),
        generation + 1,
        "the same nets"
    );
    assert_eq!(lf_wasm::inspect::nets(&pair.replica, None).unwrap(), before);
    // They last through a snapshot of the board.
    pair.snapshot();
    assert_eq!(pair.replica.ratsnest().hidden_nets, hidden);
    pair.replica.set_hidden_nets(Default::default());
    assert!(pair.replica.ratsnest().hidden_nets.is_empty());
    assert_eq!(pair.replica.ratsnest_generation(), generation + 2);
}

/// The first pad of each of the first two footprints, as `REF.PAD`.
fn two_pads(pair: &Pair) -> (String, String) {
    let board = &pair.doc().board;
    let mut pads = pair.replica.footprints().into_iter().filter_map(|fp| {
        let Some(BoardItem::Footprint(f)) =
            lf_board::Kiid::parse(&fp.id).and_then(|id| board.item(&id))
        else {
            return None;
        };
        let pad = f.pads.first()?;
        match board.item(pad) {
            Some(BoardItem::Pad(p)) if !p.number.is_empty() => {
                Some(format!("{}.{}", fp.reference, p.number))
            }
            _ => None,
        }
    });
    (pads.next().unwrap(), pads.next().unwrap())
}

fn new_net(pad: &str, net: &str) -> Command {
    serde_json::from_value(json!({
        "command": "set_properties",
        "ids": [pad],
        "properties": {"Net": net},
        "create_nets": true,
    }))
    .unwrap()
}

fn net_names(board: &lf_board::Board) -> Vec<String> {
    board.nets.iter().map(|n| n.name.clone()).collect()
}

#[test]
fn a_new_net_reaches_the_replica() {
    let mut pair = Pair::open(
        "../../vendor/kicad/demos/pic_programmer",
        "pic_programmer.kicad_pcb",
    );
    let (pad, _) = two_pads(&pair);
    pair.edit(new_net(&pad, "NEW_NET")).unwrap();
    assert_eq!(
        net_names(pair.replica.board()),
        net_names(&pair.doc().board)
    );
    assert!(net_names(pair.replica.board()).contains(&"NEW_NET".to_string()));
    pair.assert_agree("a pad on a new net");
}

/// A net that an undo takes off the server leaves the replica too, so a net made afterwards
/// gets the server's number; a redo brings it back as the server has it.
#[test]
fn an_undone_net_leaves_the_replica() {
    let mut pair = Pair::open(
        "../../vendor/kicad/demos/pic_programmer",
        "pic_programmer.kicad_pcb",
    );
    let (first, second) = two_pads(&pair);
    pair.edit(new_net(&first, "NET_N")).unwrap();
    pair.edit(Command::Undo).unwrap();
    assert!(!net_names(pair.replica.board()).contains(&"NET_N".to_string()));
    assert_eq!(
        net_names(pair.replica.board()),
        net_names(&pair.doc().board)
    );
    pair.assert_agree("after the undo");
    pair.edit(new_net(&second, "NET_M")).unwrap();
    assert_eq!(
        net_names(pair.replica.board()),
        net_names(&pair.doc().board)
    );
    pair.assert_agree("a second new net");

    pair.edit(Command::Undo).unwrap();
    pair.edit(Command::Redo).unwrap();
    assert_eq!(
        net_names(pair.replica.board()),
        net_names(&pair.doc().board)
    );
    pair.assert_agree("after a redo");
}

fn net_command(command: Value) -> Command {
    serde_json::from_value(command).unwrap()
}

/// The net of every item on the board, by key.
fn item_nets(board: &lf_board::Board) -> Vec<(ItemId, Option<String>)> {
    board
        .items()
        .map(|(k, i)| (*k, i.net().map(str::to_string)))
        .collect()
}

/// A renamed net keeps its place in the replica's list and its items follow; a deleted one
/// leaves the list and its items lose it. Undo and redo of both reach the replica too, and a
/// net made afterwards gets the server's number.
#[test]
fn a_renamed_and_deleted_net_reaches_the_replica() {
    let mut pair = Pair::open(
        "../../vendor/kicad/demos/pic_programmer",
        "pic_programmer.kicad_pcb",
    );
    let check = |pair: &Pair, what: &str| {
        assert_eq!(
            net_names(pair.replica.board()),
            net_names(&pair.doc().board),
            "{what}"
        );
        assert_eq!(
            item_nets(pair.replica.board()),
            item_nets(&pair.doc().board),
            "{what}"
        );
        pair.assert_agree(what);
    };
    pair.edit(net_command(
        json!({"command": "rename_net", "net": "/DATA-RB7", "name": "/DATA"}),
    ))
    .unwrap();
    assert!(net_names(pair.replica.board()).contains(&"/DATA".to_string()));
    check(&pair, "after a rename");
    pair.edit(net_command(
        json!({"command": "delete_net", "net": "GND", "include_locked": true}),
    ))
    .unwrap();
    assert!(!net_names(pair.replica.board()).contains(&"GND".to_string()));
    check(&pair, "after a delete");
    let (pad, _) = two_pads(&pair);
    pair.edit(new_net(&pad, "NET_AFTER")).unwrap();
    check(&pair, "a new net after the delete");
    pair.edit(Command::Undo).unwrap();
    pair.edit(Command::Undo).unwrap();
    check(&pair, "after the delete's undo");
    pair.edit(Command::Undo).unwrap();
    check(&pair, "after the rename's undo");
    pair.edit(Command::Redo).unwrap();
    pair.edit(Command::Redo).unwrap();
    check(&pair, "after both redos");
    // Both in one batch.
    pair.edit(net_command(json!({"command": "batch", "commands": [
        {"command": "rename_net", "net": "VCC", "name": "VDD"},
        {"command": "delete_net", "net": "/CLOCK-RB6", "include_locked": true},
    ]})))
    .unwrap();
    check(&pair, "after a batch");
    // A batch that deletes a net from the middle of the list and then fails changes nothing,
    // and the next edit still numbers the nets as the replica does.
    let nets = net_names(&pair.doc().board);
    assert!(nets.iter().position(|n| n == "/pic_sockets/VCC_PIC") < Some(nets.len() - 1));
    assert!(
        pair.edit(net_command(json!({"command": "batch", "commands": [
            {"command": "delete_net", "net": "/pic_sockets/VCC_PIC", "include_locked": true},
            {"command": "rename_net", "net": "NO_SUCH_NET", "name": "X"},
        ]})))
        .is_none()
    );
    assert_eq!(net_names(&pair.doc().board), nets);
    let (_, second) = two_pads(&pair);
    pair.edit(new_net(&second, "NET_LATER")).unwrap();
    check(&pair, "an edit after a failed batch");
}

/// Two clients, each with its own replica, take turns adding items and changing them. After
/// each step both replicas hold the server's items and agree with its engine.
#[test]
fn two_clients_agree_after_adds_changes_and_deletes() {
    let mut pair = Pair::open(
        "../../vendor/kicad/demos/pic_programmer",
        "pic_programmer.kicad_pcb",
    );
    let mut other = Replica::new((800.0, 600.0));
    let (text, nets) = snapshot_of(&pair.doc().board);
    other
        .load_snapshot(&text, pair.doc().revision(), "{}", "{}", &nets)
        .unwrap();
    let client = |name: &str| Origin::Agent {
        client: name.into(),
    };
    let step = |pair: &mut Pair, other: &mut Replica, who: &str, command: Value| -> Value {
        let command: Command = serde_json::from_value(command).unwrap();
        let (result, set) = pair
            .ws
            .execute(Envelope::new(command), client(who))
            .unwrap_or_else(|e| panic!("{who}: {e:?}"));
        let json = serde_json::to_string(&set.expect("a change")).unwrap();
        assert!(pair.replica.apply_change_set(&json).unwrap());
        assert!(other.apply_change_set(&json).unwrap());
        result
    };
    // Each item by its ID, as a board read back from the server's transport text holds it, so
    // what the transport leaves out (a drill-less via's drill) compares alike.
    let items = |board: &lf_board::Board| -> Vec<(ItemId, BoardItem)> {
        let board = read_board(&write_board_transport(board).unwrap()).unwrap();
        let mut items: Vec<(ItemId, BoardItem)> =
            board.items().map(|(k, item)| (*k, item.clone())).collect();
        items.sort_by_key(|(k, _)| *k);
        items
    };
    let check = |pair: &Pair, other: &Replica, what: &str| {
        let server = items(&pair.doc().board);
        assert!(items(pair.replica.board()) == server, "{what}: the items");
        assert!(
            items(other.board()) == server,
            "{what}: the other client's items"
        );
        assert_eq!(
            net_names(other.board()),
            net_names(&pair.doc().board),
            "{what}"
        );
        pair.assert_agree(what);
        pair.assert_agrees_with(other, what);
    };

    // A track on GND and a via by its properties, from the first client.
    let added = step(
        &mut pair,
        &mut other,
        "a",
        json!({"command": "add_items", "items": [
            {"sexpr": "(segment (start 100 80) (end 110 80) (width 0.25) (layer \"F.Cu\") (net \"GND\") (uuid \"0a1ce213-315a-410d-b535-00fcd4bfc037\"))"},
            {"kind": "via", "properties": {"Position X": 110, "Position Y": 80, "Net": "GND"}},
        ]}),
    );
    check(&pair, &other, "after the first adds");
    let track = added["added"][0].as_str().unwrap().to_string();
    let via = added["added"][1].as_str().unwrap().to_string();

    // The second client widens the track and moves the via onto a new net.
    step(
        &mut pair,
        &mut other,
        "b",
        json!({"command": "set_properties", "ids": [track], "properties": {"Width": 0.4}}),
    );
    check(&pair, &other, "after the second client's change");
    step(
        &mut pair,
        &mut other,
        "b",
        json!({"command": "set_properties", "ids": [via], "properties": {"Net": "NEW_NET"}, "create_nets": true}),
    );
    check(&pair, &other, "after a new net");

    // The first client adds a footprint from another board, and a line.
    let source = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../vendor/kicad/demos/ecc83/ecc83-pp.kicad_pcb"),
    )
    .unwrap();
    let start = source.find("\t(footprint \"Footprints:C_Disc").unwrap();
    let end = start + source[start..].find("\n\t)\n").unwrap() + 3;
    // With a user field, which a delete hides.
    let with_mpn = source[start..end].replacen(
        "(property \"Datasheet\"",
        "(property \"MPN\" \"X1\" (at 0 0 90) (layer \"F.Fab\") \
         (uuid \"cccccccc-0000-4000-8000-000000000001\") \
         (effects (font (size 1 1) (thickness 0.15))))\n\t\t(property \"Datasheet\"",
        1,
    );
    let pasted = step(
        &mut pair,
        &mut other,
        "a",
        json!({"command": "add_items", "create_nets": true, "items": [
            {"sexpr": with_mpn},
            {"kind": "shape", "properties": {"Start X": 90, "Start Y": 70, "End X": 95, "End Y": 70}},
        ]}),
    );
    check(&pair, &other, "after a pasted footprint");
    let footprint = pasted["added"][0].as_str().unwrap().to_string();
    let mpn = {
        let board = &pair.doc().board;
        let Some(BoardItem::Footprint(fp)) = board.item(&ItemId::parse(&footprint).unwrap()) else {
            panic!("a footprint");
        };
        fp.fields
            .iter()
            .find(
                |f| matches!(board.item(f), Some(BoardItem::Field(field)) if field.name() == "MPN"),
            )
            .unwrap()
            .to_string()
    };

    // Undo and redo reach both clients too.
    step(&mut pair, &mut other, "b", json!({"command": "undo"}));
    check(&pair, &other, "after an undo");
    step(&mut pair, &mut other, "a", json!({"command": "redo"}));
    check(&pair, &other, "after a redo");

    // A group of two lines, then deletes: a track, a pad, a footprint and a group member.
    let line = |id: &str, y: f64| {
        format!(
            "(gr_line (start 100 {y}) (end 110 {y}) (stroke (width 0.1) (type solid)) \
             (layer \"F.SilkS\") (uuid \"{id}\"))"
        )
    };
    let grouped = step(
        &mut pair,
        &mut other,
        "a",
        json!({"command": "add_items", "items": [
            {"sexpr": line("aaaaaaaa-0000-4000-8000-000000000001", 60.0)},
            {"sexpr": line("aaaaaaaa-0000-4000-8000-000000000002", 62.0)},
            {"sexpr": "(group \"pair\" (uuid \"aaaaaaaa-0000-4000-8000-000000000003\") (members \"aaaaaaaa-0000-4000-8000-000000000001\" \"aaaaaaaa-0000-4000-8000-000000000002\"))"},
        ]}),
    );
    check(&pair, &other, "after a group");
    let member = grouped["added"][0].as_str().unwrap().to_string();
    let group = ItemId::parse(grouped["added"][2].as_str().unwrap()).unwrap();
    let same_group = |pair: &Pair, other: &Replica, what: &str| {
        let theirs = pair.doc().board.item(&group);
        assert_eq!(pair.replica.board().item(&group), theirs, "{what}");
        assert_eq!(other.board().item(&group), theirs, "{what}");
    };
    step(
        &mut pair,
        &mut other,
        "b",
        json!({"command": "delete_items", "ids": [track]}),
    );
    check(&pair, &other, "after a track is deleted");
    step(
        &mut pair,
        &mut other,
        "a",
        json!({"command": "delete_items", "ids": ["U1.1"]}),
    );
    check(&pair, &other, "after a pad is deleted");
    step(
        &mut pair,
        &mut other,
        "b",
        json!({"command": "delete_items", "ids": [mpn]}),
    );
    check(&pair, &other, "after a field is hidden");
    let hidden = |board: &lf_board::Board| match board.item(&ItemId::parse(&mpn).unwrap()) {
        Some(BoardItem::Field(f)) => !f.text.text.visible,
        _ => panic!("no field"),
    };
    assert!(hidden(&pair.doc().board));
    assert!(hidden(pair.replica.board()) && hidden(other.board()));
    let field = ItemId::parse(&mpn).unwrap();
    for (who, command, there) in [
        (
            "a",
            json!({"command": "delete_items", "ids": [mpn], "remove_fields": true}),
            false,
        ),
        ("b", json!({"command": "undo"}), true),
        ("a", json!({"command": "redo"}), false),
    ] {
        step(&mut pair, &mut other, who, command);
        check(&pair, &other, "after a field is removed, undone or redone");
        for board in [&pair.doc().board, pair.replica.board(), other.board()] {
            assert_eq!(board.item(&field).is_some(), there);
        }
    }
    step(
        &mut pair,
        &mut other,
        "b",
        json!({"command": "delete_items", "ids": [footprint]}),
    );
    check(&pair, &other, "after a footprint is deleted");
    step(
        &mut pair,
        &mut other,
        "a",
        json!({"command": "delete_items", "ids": [member]}),
    );
    check(&pair, &other, "after a group member is deleted");
    same_group(&pair, &other, "after a group member is deleted");
    // The other member too: the group is left empty, which the server writes as nothing.
    let last = grouped["added"][1].as_str().unwrap().to_string();
    step(
        &mut pair,
        &mut other,
        "b",
        json!({"command": "delete_items", "ids": [last]}),
    );
    check(&pair, &other, "after a group is emptied");
    same_group(&pair, &other, "after a group is emptied");
    match pair.doc().board.item(&group) {
        Some(BoardItem::Group(g)) => assert!(g.members.is_empty()),
        _ => panic!("the group stays"),
    }
    for (who, what) in [
        ("a", "undo"),
        ("b", "undo"),
        ("a", "undo"),
        ("b", "redo"),
        ("a", "redo"),
        ("b", "redo"),
    ] {
        step(&mut pair, &mut other, who, json!({ "command": what }));
        check(&pair, &other, &format!("after a delete's {what} by {who}"));
        same_group(&pair, &other, &format!("after a delete's {what} by {who}"));
    }
}

/// The members of the group or generator `id` on `board`.
fn members_of(board: &lf_board::Board, id: &ItemId) -> Vec<lf_board::Kiid> {
    match board.item(id) {
        Some(BoardItem::Group(g)) => g.members.clone(),
        Some(BoardItem::Generator(g)) => g.members.clone(),
        other => panic!("{id} is not a group or generator: {other:?}"),
    }
}

/// Deleting every member of a via stack takes the stack too, as a microvia stack
/// `RequiresMembers`, and the replica drops it as well. Via stitching doesn't require members:
/// emptied, it stays, which the server writes as nothing, and the replica's copy loses its
/// members too and still agrees.
#[test]
fn an_emptied_generator_loses_its_members_in_the_replica() {
    let mut pair = Pair::open(
        "../../vendor/kicad/qa/data/downgrade/regressions/via_generators",
        "via_generators.kicad_pcb",
    );
    let stack = key("2aa82e2b-3f7b-4a67-a896-dcf74cf8449f");
    assert!(!members_of(&pair.doc().board, &stack).is_empty());
    pair.edit(Command::DeleteItems {
        ids: vec![
            "160d98eb-f7f5-497f-83ec-6ef6efd2b21d".into(),
            "db0a7ca5-93d7-47e5-aaee-bb6a2ed9bada".into(),
        ],
        include_locked: None,
        remove_fields: None,
    })
    .expect("the delete is taken");
    assert!(pair.doc().board.item(&stack).is_none(), "the stack goes");
    assert!(
        pair.replica.board().item(&stack).is_none(),
        "the replica's stack"
    );
    pair.assert_agree("emptied stack");

    let stitch = key("7db29924-0d40-495c-a264-6342acc2d214");
    let vias = members_of(&pair.doc().board, &stitch);
    assert!(!vias.is_empty());
    pair.edit(Command::DeleteItems {
        ids: vias.iter().map(|v| v.to_string()).collect(),
        include_locked: Some(true),
        remove_fields: None,
    })
    .expect("the delete is taken");
    assert!(members_of(&pair.doc().board, &stitch).is_empty());
    assert_eq!(
        pair.replica.board().item(&stitch),
        pair.doc().board.item(&stitch),
        "the generator"
    );
    assert!(members_of(pair.replica.board(), &stitch).is_empty());
    pair.assert_agree("emptied stitching");
}

/// As above, for a group.
#[test]
fn an_emptied_group_loses_its_members_in_the_replica() {
    let mut pair = Pair::open(
        "../../vendor/kicad/qa/data/downgrade/regressions/group_placement",
        "group_placement.kicad_pcb",
    );
    let (group, members) = pair
        .doc()
        .board
        .items()
        .find_map(|(id, item)| match item {
            BoardItem::Group(g) if !g.members.is_empty() => Some((*id, g.members.clone())),
            _ => None,
        })
        .expect("a group with members");
    pair.edit(Command::DeleteItems {
        ids: members.iter().map(|m| m.to_string()).collect(),
        include_locked: Some(true),
        remove_fields: None,
    })
    .expect("the delete is taken");
    assert!(members_of(&pair.doc().board, &group).is_empty());
    assert_eq!(
        pair.replica.board().item(&group),
        pair.doc().board.item(&group),
        "the group"
    );
    assert!(members_of(pair.replica.board(), &group).is_empty());
    pair.assert_agree("emptied group");
}

/// The project's text variables and net settings as the server reads them, as JSON for a
/// snapshot.
fn project_of(doc: &Document) -> (String, String) {
    let (variables, net_settings) = read_from_project(doc);
    (
        serde_json::to_string(&variables).unwrap(),
        serde_json::to_string(&net_settings).unwrap(),
    )
}

/// The text variables and net settings the server's board reads, as a snapshot gives them:
/// none for a board with no project file.
fn read_from_project(doc: &Document) -> (BTreeMap<String, String>, NetSettings) {
    doc.project_settings().map_or_else(Default::default, |p| {
        (p.text_variables.clone(), p.net_settings.clone())
    })
}

/// A Board Setup change, its undo and its redo reach the replica: after each, it reads the
/// same text variables, net settings and board setup as the server.
fn replica_follows_setup(mut pair: Pair, first: &[(&str, &str)]) {
    let doc = pair.doc();
    let (text, nets) = snapshot_of(&doc.board);
    let (variables, net_settings) = project_of(doc);
    let revision = doc.revision();
    pair.replica
        .load_snapshot(&text, revision, &variables, &net_settings, &nets)
        .unwrap();
    let agree = |pair: &Pair, what: &str| {
        let (variables, net_settings) = read_from_project(pair.doc());
        assert_eq!(
            pair.replica.text_variables(),
            &variables,
            "{what}: the text variables"
        );
        assert_eq!(
            pair.replica.net_settings(),
            &net_settings,
            "{what}: the net settings"
        );
        // As a snapshot gives it: the replica text names a layer as the current format does.
        let snapshot = read_board(&write_board_transport(&pair.doc().board).unwrap()).unwrap();
        assert_eq!(
            pair.replica.board().setup(),
            snapshot.setup(),
            "{what}: the board's setup"
        );
        pair.assert_agree(what);
    };
    agree(&pair, "the snapshot");
    let first: BTreeMap<String, String> = first
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect();
    assert_eq!(pair.replica.text_variables(), &first);
    let command: Command = serde_json::from_value(json!({
        "command": "set_board_setup", "page": "text_variables",
        "fields": {"variables": [{"name": "REV", "value": "A"}]}
    }))
    .unwrap();
    let set = pair.run(command).expect("a change set");
    assert!(
        set.setup
            .as_ref()
            .is_some_and(|s| s.board.is_some() && s.project.is_some())
    );
    assert!(
        pair.replica
            .apply_change_set(&serde_json::to_string(&set).unwrap())
            .unwrap()
    );
    assert_eq!(
        pair.replica.text_variables().get("REV").map(String::as_str),
        Some("A")
    );
    agree(&pair, "after the change");
    let set = pair.run(Command::Undo).unwrap();
    assert!(
        pair.replica
            .apply_change_set(&serde_json::to_string(&set).unwrap())
            .unwrap()
    );
    assert_eq!(pair.replica.text_variables(), &first);
    agree(&pair, "after the undo");
    let set = pair.run(Command::Redo).unwrap();
    assert!(
        pair.replica
            .apply_change_set(&serde_json::to_string(&set).unwrap())
            .unwrap()
    );
    agree(&pair, "after the redo");
}

#[test]
fn the_replica_follows_board_setup_changes_and_their_undo() {
    replica_follows_setup(
        Pair::open("../lf-api/tests/fixtures", "nets.kicad_pcb"),
        &[],
    );
}

/// A copy of the nets fixture's board in its own folder, with `pro` as a legacy `.pro` beside it
/// when given, and no `.kicad_pro`.
fn without_project(name: &str, pro: Option<&str>) -> Pair {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join("replica-setup")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("../lf-api/tests/fixtures");
    std::fs::copy(fixtures.join("nets.kicad_pcb"), dir.join("nets.kicad_pcb")).unwrap();
    if let Some(pro) = pro {
        std::fs::write(dir.join("nets.pro"), pro).unwrap();
    }
    Pair::open(dir.to_str().unwrap(), "nets.kicad_pcb")
}

/// A change to the embedded files, and its undo, reach the replica.
#[test]
fn the_replica_follows_the_embedded_files() {
    let mut pair = without_project("embedded", None);
    let doc = pair.doc();
    let (text, nets) = snapshot_of(&doc.board);
    let (variables, net_settings) = project_of(doc);
    let revision = doc.revision();
    pair.replica
        .load_snapshot(&text, revision, &variables, &net_settings, &nets)
        .unwrap();
    for command in [
        json!({"command": "set_board_setup", "page": "embedded_files",
               "fields": {"embed_fonts": true,
                          "files": [{"name": "a.txt", "data_base64": "YWJj"}]}}),
        json!({"command": "undo"}),
        json!({"command": "redo"}),
    ] {
        let set = pair
            .run(serde_json::from_value(command).unwrap())
            .expect("a change set");
        pair.replica
            .apply_change_set(&serde_json::to_string(&set).unwrap())
            .unwrap();
        assert_eq!(pair.replica.board().embedded(), pair.doc().board.embedded());
        pair.assert_agree("after the change");
    }
}

/// With no project file, the undo puts back what the board read when it opened (nothing),
/// not KiCad's default project, and the replica follows that.
#[test]
fn the_replica_follows_board_setup_on_a_board_with_no_project() {
    replica_follows_setup(without_project("none", None), &[]);
}

/// A legacy `.pro`'s text variables are read by the board until the project changes, and again
/// after the undo.
#[test]
fn the_replica_follows_board_setup_on_a_board_with_a_legacy_project() {
    replica_follows_setup(
        without_project("legacy", Some("[text_variables]\n1=BOARD:Mine\n")),
        &[("BOARD", "Mine")],
    );
}

/// A change set with a board header that can't be read leaves the replica as it was, stale.
#[test]
fn an_unreadable_setup_makes_the_replica_stale() {
    let mut replica = loaded();
    let before = replica.board().setup();
    let set = json!({"revision": 4, "items": [], "setup": {"board": "(kicad_pcb (layers"}});
    assert!(replica.apply_change_set(&set.to_string()).is_err());
    assert!(replica.is_stale());
    assert_eq!(replica.board().setup(), before);
}

/// A board with its own net classes, as only an old file has, and a via with no drill of its
/// own on a net of the `Wide` class, with a track to it.
const LEGACY_CLASSES_BOARD: &str = "(kicad_pcb (version 20260206) (generator \"pcbnew\") \
    (generator_version \"10.0\") (general (thickness 1.6)) (paper \"A4\")
    (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))
    (net_class \"Default\" \"\" (via_dia 0.8) (via_drill 0.4))
    (net_class \"Wide\" \"wide\" (clearance 0.3) (via_dia 1.6) (via_drill 1.0) (add_net \"POWER\"))
    (via (at 10 10) (size 1.6) (layers \"F.Cu\" \"B.Cu\") (net \"POWER\")
      (uuid \"00000000-0000-4000-8000-000000000001\"))
    (segment (start 10 10) (end 20 10) (width 0.25) (layer \"F.Cu\") (net \"POWER\")
      (uuid \"00000000-0000-4000-8000-000000000002\")))";

/// The snapshot the server sends: its text, the net settings the board reads from the project,
/// whether it reads its classes from them, and its nets.
fn snapshot_with_classes(doc: &Document, replica: &mut Replica) {
    let (text, nets) = snapshot_of(&doc.board);
    let (variables, net_settings) = project_of(doc);
    replica
        .load_snapshot_with_classes(
            &text,
            doc.revision(),
            &variables,
            &net_settings,
            &nets,
            Some(doc.board.project_net_settings().is_some()),
        )
        .unwrap();
}

/// On an old board with classes of its own and no project file, the replica reads its nets'
/// classes from where the server's board does: its own file's until a class changes, the
/// project's after, and its own again after the undo. A via with no drill of its own has the
/// server's drill throughout.
#[test]
fn the_replica_reads_an_old_boards_classes_where_the_server_does() {
    replica_reads_old_classes("replica-legacy-classes", None);
}

/// The same with a legacy `.pro` beside the board: the board reads the project the `.pro`
/// migrates into, which holds the board's own classes, so the via's drill is its class's.
#[test]
fn the_replica_reads_an_old_boards_classes_beside_a_legacy_pro_where_the_server_does() {
    replica_reads_old_classes(
        "replica-legacy-classes-pro",
        Some("[text_variables]\n1=BOARD:Mine\n"),
    );
}

fn replica_reads_old_classes(name: &str, pro: Option<&str>) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("legacy.kicad_pcb"), LEGACY_CLASSES_BOARD).unwrap();
    if let Some(pro) = pro {
        std::fs::write(dir.join("legacy.pro"), pro).unwrap();
    }
    let mut pair = Pair::open(dir.to_str().unwrap(), "legacy.kicad_pcb");
    snapshot_with_classes(&pair.ws.documents()[0], &mut pair.replica);
    let drill = |board: &lf_board::Board| {
        lf_board::effective_shape::net_class_drills(board, Some("POWER")).0
    };
    let agree = |pair: &Pair, what: &str, mm: f64| {
        let server = &pair.doc().board;
        assert_eq!(
            pair.replica.board().project_net_settings().is_some(),
            server.project_net_settings().is_some(),
            "{what}: where the classes come from"
        );
        assert_eq!(drill(server), Some((mm * 1e6).round() as i32), "{what}");
        assert_eq!(
            drill(pair.replica.board()),
            drill(server),
            "{what}: the drill"
        );
        pair.assert_agree(what);
    };
    agree(&pair, "the snapshot", 1.0);
    let command: Command = serde_json::from_value(json!({
        "command": "set_board_setup", "page": "net_classes",
        "fields": {
            "classes": [{"name": "Big", "via_hole": 0.9}, {"name": "Wide"}, {"name": "Default"}],
            "patterns": [{"pattern": "POWER", "net_class": "Big"}]
        }
    }))
    .unwrap();
    pair.edit(command).expect("the class change is taken");
    agree(&pair, "after the change", 0.9);
    // A snapshot of the changed board reads the project's classes too.
    let mut fresh = Replica::new((800.0, 600.0));
    snapshot_with_classes(pair.doc(), &mut fresh);
    assert_eq!(
        drill(fresh.board()),
        drill(&pair.doc().board),
        "a new snapshot"
    );
    pair.assert_agrees_with(&fresh, "a new snapshot");
    pair.edit(Command::Undo).expect("the undo is taken");
    agree(&pair, "after the undo", 1.0);
    pair.edit(Command::Redo).expect("the redo is taken");
    agree(&pair, "after the redo", 0.9);
}

/// An old board with design settings and classes of its own beside a project file: the server
/// reads the board's own settings, as KiCad does, and the replica, given the snapshot, agrees
/// with it, and again after a change to the project and its undo.
#[test]
fn the_replica_reads_an_old_boards_settings_beside_a_project_file() {
    replica_reads_old_settings("old-board-setup");
}

/// The same beside the project KiCad's project manager migrated from the board's legacy `.pro`,
/// whose design settings the board's replace.
#[test]
fn the_replica_reads_an_old_boards_settings_beside_a_migrated_project_file() {
    replica_reads_old_settings("old-board-migrated");
}

fn replica_reads_old_settings(stem: &str) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("replica-{stem}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/edits");
    for ext in ["kicad_pcb", "kicad_pro"] {
        let file = format!("{stem}.{ext}");
        std::fs::copy(corpus.join(&file), dir.join(&file)).unwrap();
    }
    let mut pair = Pair::open(dir.to_str().unwrap(), &format!("{stem}.kicad_pcb"));
    snapshot_with_classes(&pair.ws.documents()[0], &mut pair.replica);
    let agree = |pair: &Pair, what: &str| {
        let (variables, net_settings) = read_from_project(pair.doc());
        assert_eq!(pair.replica.text_variables(), &variables, "{what}");
        assert_eq!(pair.replica.net_settings(), &net_settings, "{what}");
        assert_eq!(
            pair.replica.board().project_net_settings().is_some(),
            pair.doc().board.project_net_settings().is_some(),
            "{what}: where the classes come from"
        );
        pair.assert_agree(what);
    };
    agree(&pair, "the snapshot");
    let command: Command = serde_json::from_value(json!({
        "command": "set_board_setup", "page": "pre_defined_sizes",
        "fields": {"tracks": [{"width": 0.4}]}
    }))
    .unwrap();
    pair.edit(command).expect("the change is taken");
    agree(&pair, "after the change");
    pair.edit(Command::Undo).expect("the undo is taken");
    agree(&pair, "after the undo");
}

/// A drill chart that lists vias with no drill of their own at their class's hole: after a
/// class change, its undo and its redo, the replica holds the chart the server rebuilt with
/// the classes its board then has.
#[test]
fn the_replica_follows_a_drill_chart_through_a_class_change() {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("replica-drill-chart-classes");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/qa/data/pcbnew");
    let text = std::fs::read_to_string(data.join("api_kitchen_sink.kicad_pcb")).unwrap();
    std::fs::write(
        dir.join("sink.kicad_pcb"),
        text.replace("(size 0.6)\n\t\t(drill 0.3)", "(size 0.6)"),
    )
    .unwrap();
    std::fs::copy(
        data.join("api_kitchen_sink.kicad_pro"),
        dir.join("sink.kicad_pro"),
    )
    .unwrap();
    let mut pair = Pair::open(dir.to_str().unwrap(), "sink.kicad_pcb");
    snapshot_with_classes(&pair.ws.documents()[0], &mut pair.replica);
    let chart = |board: &lf_board::Board| {
        board
            .items()
            .find_map(|(_, item)| match item {
                BoardItem::DrillChart(chart) => Some(
                    chart
                        .table
                        .cells
                        .iter()
                        .map(|c| c.text_box.text.text.clone())
                        .collect::<Vec<_>>(),
                ),
                _ => None,
            })
            .expect("a drill chart")
    };
    let command: Command = serde_json::from_value(json!({
        "command": "set_board_setup", "page": "net_classes",
        "fields": {"classes": [{"name": "Default", "via_hole": 0.45}]}
    }))
    .unwrap();
    for (step, listed) in [
        (command, true),
        (Command::Undo, false),
        (Command::Redo, true),
    ] {
        pair.edit(step).expect("the step is taken");
        let server = chart(&pair.doc().board);
        assert_eq!(server.iter().any(|c| c == "0.45 mm"), listed, "{server:?}");
        assert_eq!(chart(pair.replica.board()), server, "the replica's chart");
        pair.assert_agree("drill chart");
    }
}

/// A batch whose step after a class change sets tracks and vias to their classes' values:
/// after the batch, its undo and its redo, the replica's copper is the server's.
#[test]
fn the_replica_follows_a_batch_that_reads_a_class_change() {
    let mut pair = Pair::open("../../vendor/kicad/qa/data/pcbnew", "issue18878.kicad_pcb");
    snapshot_with_classes(&pair.ws.documents()[0], &mut pair.replica);
    let batch: Command = serde_json::from_value(json!({
        "command": "batch", "commands": [
            {"command": "set_board_setup", "page": "net_classes",
             "fields": {"classes": [
                 {"name": "Default", "track_width": 0.4, "via_size": 0.9, "via_hole": 0.35},
                 {"name": "netclass_01"}, {"name": "netclass_02"}
             ]}},
            {"command": "edit_tracks_and_vias", "set": "net_class"}
        ]
    }))
    .unwrap();
    let widths = |board: &lf_board::Board| {
        let mut widths: Vec<(String, i32)> = board
            .items()
            .filter_map(|(id, item)| match item {
                BoardItem::Track(t) => Some((id.to_string(), t.width)),
                BoardItem::Via(v) => Some((id.to_string(), v.drill())),
                _ => None,
            })
            .collect();
        widths.sort();
        widths
    };
    for (step, what) in [
        (batch, "the batch"),
        (Command::Undo, "the undo"),
        (Command::Redo, "the redo"),
    ] {
        pair.edit(step).expect("the step is taken");
        assert_eq!(
            widths(pair.replica.board()),
            widths(&pair.doc().board),
            "{what}"
        );
        pair.assert_agree(what);
    }
    assert!(
        widths(&pair.doc().board)
            .iter()
            .any(|(_, w)| *w == (0.4e6 as i32))
    );
}

/// The formatting page's dash and gap ratios are the board's: after the change, its undo and
/// its redo, the replica's board has the server's.
#[test]
fn the_replica_follows_the_formatting_pages_dash_ratios() {
    let mut pair = Pair::open("../lf-api/tests/fixtures", "nets.kicad_pcb");
    let doc = pair.doc();
    let (text, nets) = snapshot_of(&doc.board);
    let (variables, net_settings) = project_of(doc);
    let revision = doc.revision();
    pair.replica
        .load_snapshot(&text, revision, &variables, &net_settings, &nets)
        .unwrap();
    let ratios = |board: &lf_board::Board| {
        let plot = &board.design_settings.plot_params;
        (plot.dashed_line_dash_ratio, plot.dashed_line_gap_ratio)
    };
    let command: Command = serde_json::from_value(json!({
        "command": "set_board_setup", "page": "formatting",
        "fields": {"dash_length": 6.0, "gap_length": 1.5}
    }))
    .unwrap();
    for (step, want) in [
        (command, (6.0, 1.5)),
        (Command::Undo, (12.0, 3.0)),
        (Command::Redo, (6.0, 1.5)),
    ] {
        let set = pair.run(step).expect("a change set");
        assert!(
            pair.replica
                .apply_change_set(&serde_json::to_string(&set).unwrap())
                .unwrap()
        );
        assert_eq!(ratios(&pair.doc().board), want);
        assert_eq!(ratios(pair.replica.board()), want);
        pair.assert_agree("formatting");
    }
}

/// Dropping a four-layer board to two copper layers removes the items on the inner layers in
/// the same change set as the new layer table; the replica follows it, its undo and its redo,
/// and agrees with the server after each, as it does after a rename.
#[test]
fn the_replica_follows_a_change_of_copper_layers_and_its_undo() {
    let mut pair = Pair::open("../lf-api/tests/fixtures", "inner_layers.kicad_pcb");
    let agree = |pair: &Pair, what: &str| {
        let snapshot = read_board(&write_board_transport(&pair.doc().board).unwrap()).unwrap();
        assert_eq!(
            pair.replica.board().setup(),
            snapshot.setup(),
            "{what}: the board's setup"
        );
        let mut mine: Vec<String> = pair
            .replica
            .board()
            .items()
            .map(|(id, _)| id.to_string())
            .collect();
        let mut theirs: Vec<String> = pair
            .doc()
            .board
            .items()
            .map(|(id, _)| id.to_string())
            .collect();
        mine.sort();
        theirs.sort();
        assert_eq!(mine, theirs, "{what}: the items");
    };
    // An undo puts the removed items back in their places on the server, but a change set
    // doesn't say where, so the replica adds them last and its engine ranks them later: after
    // one, the replica's copper and missing connections agree, but not its order.
    let joined = |pair: &Pair, what: &str| {
        agree(pair, what);
        let lines = |c: &Connectivity| -> Vec<(String, ItemId, ItemId)> {
            let mut lines: Vec<_> = c
                .unconnected()
                .map(|l| {
                    let (a, b) = (l.from.id.min(l.to.id), l.from.id.max(l.to.id));
                    (c.net_name(l.net).to_string(), a, b)
                })
                .collect();
            lines.sort();
            lines
        };
        assert_eq!(
            lines(pair.replica.connectivity()),
            lines(&pair.engine()),
            "{what}: the missing connections"
        );
    };
    let agree = |pair: &Pair, what: &str| {
        agree(pair, what);
        pair.assert_agree(what);
    };
    agree(&pair, "the snapshot");
    let apply = |pair: &mut Pair, set: ChangeSet| {
        assert!(
            pair.replica
                .apply_change_set(&serde_json::to_string(&set).unwrap())
                .unwrap()
        );
    };
    let command: Command = serde_json::from_value(json!({
        "command": "set_board_setup", "page": "board_editor_layers",
        "fields": {"copper_layers": 2}
    }))
    .unwrap();
    let set = pair.run(command).expect("a change set");
    assert!(set.setup.as_ref().is_some_and(|s| s.board.is_some()));
    apply(&mut pair, set);
    assert_eq!(pair.replica.board().layers.copper_layer_count(), 2);
    agree(&pair, "after dropping to two layers");
    let set = pair.run(Command::Undo).unwrap();
    apply(&mut pair, set);
    assert_eq!(pair.replica.board().layers.copper_layer_count(), 4);
    joined(&pair, "after the undo");
    let set = pair.run(Command::Redo).unwrap();
    apply(&mut pair, set);
    agree(&pair, "after the redo");
    let set = pair.run(Command::Undo).unwrap();
    apply(&mut pair, set);
    let command: Command = serde_json::from_value(json!({
        "command": "set_board_setup", "page": "board_editor_layers",
        "fields": {"layers": [{"layer": "In1.Cu", "name": "Ground"}]}
    }))
    .unwrap();
    let set = pair.run(command).expect("a change set");
    apply(&mut pair, set);
    joined(&pair, "after a rename");
}

/// User layers with gaps: the replica follows the rows that make them, their undo and redo, and
/// the page read with its count given back changes nothing.
#[test]
fn the_replica_follows_user_layers_with_gaps() {
    let mut pair = Pair::open("../lf-api/tests/fixtures", "inner_layers.kicad_pcb");
    let apply = |pair: &mut Pair, command: Command| {
        let set = pair.run(command).expect("a change set");
        assert!(
            pair.replica
                .apply_change_set(&serde_json::to_string(&set).unwrap())
                .unwrap()
        );
    };
    let gaps: Command = serde_json::from_value(json!({
        "command": "set_board_setup", "page": "board_editor_layers",
        "fields": {"layers": [
            {"layer": "User.1", "enabled": false},
            {"layer": "User.3", "enabled": true},
            {"layer": "User.5", "enabled": true}
        ]}
    }))
    .unwrap();
    apply(&mut pair, gaps);
    pair.assert_agree("after the gaps");
    apply(&mut pair, Command::Undo);
    pair.assert_agree("after the undo");
    apply(&mut pair, Command::Redo);
    pair.assert_agree("after the redo");
    assert_eq!(pair.replica.board().layers.user_defined_layer_count(), 2);
    let echo: Command = serde_json::from_value(json!({
        "command": "set_board_setup", "page": "board_editor_layers",
        "fields": {"user_defined_layers": 2}
    }))
    .unwrap();
    assert!(pair.run(echo).is_none(), "the count read changes nothing");
    pair.assert_agree("after the count given back");
}

/// The stackup, finish, mask and paste, and drill chart pages change the board's setup, which
/// the replica reads (the vias' tenting and the mask's expansion for what it draws on the mask
/// layers, the drill symbols' size): it follows each change, its undo and its redo.
#[test]
fn the_replica_follows_the_stackup_finish_mask_and_drill_chart_pages() {
    let mut pair = Pair::open("../lf-api/tests/fixtures", "inner_layers.kicad_pcb");
    let agree = |pair: &Pair, what: &str| {
        let snapshot = read_board(&write_board_transport(&pair.doc().board).unwrap()).unwrap();
        assert_eq!(
            pair.replica.board().setup(),
            snapshot.setup(),
            "{what}: the board's setup"
        );
        pair.assert_agree(what);
    };
    let apply = |pair: &mut Pair, command: Value| {
        let command: Command = serde_json::from_value(command).unwrap();
        let set = pair.run(command).expect("a change set");
        assert!(
            pair.replica
                .apply_change_set(&serde_json::to_string(&set).unwrap())
                .unwrap()
        );
    };
    let pages = [
        json!({"command": "set_board_setup", "page": "physical_stackup",
               "fields": {"layers": [{"layer": "Dielectric 2", "thickness": 1.1}]}}),
        json!({"command": "set_board_setup", "page": "board_finish",
               "fields": {"tent_vias_front": false, "copper_finish": "ENIG"}}),
        json!({"command": "set_board_setup", "page": "solder_mask_paste",
               "fields": {"solder_mask_expansion": 0.05}}),
        json!({"command": "set_board_setup", "page": "drill_chart",
               "fields": {"symbol_size": 2.0, "symbol_line_width": 0.2}}),
    ];
    agree(&pair, "the snapshot");
    for command in &pages {
        apply(&mut pair, command.clone());
        agree(&pair, &format!("after {}", command["page"]));
    }
    for n in 0..pages.len() {
        apply(&mut pair, json!({"command": "undo"}));
        agree(&pair, &format!("after undo {n}"));
    }
    for n in 0..pages.len() {
        apply(&mut pair, json!({"command": "redo"}));
        agree(&pair, &format!("after redo {n}"));
    }
}

/// A new user field and a new model list reach the replica through their change sets, and it
/// describes the footprint as the server does.
#[test]
fn the_replica_follows_a_new_field_and_a_model_change() {
    let mut pair = Pair::open(
        "../../vendor/kicad/demos/pic_programmer",
        "pic_programmer.kicad_pcb",
    );
    let u2 = "00000000-0000-0000-0000-00005a212ad4";
    let command = |value: Value| serde_json::from_value::<Envelope>(value).unwrap().command;
    for step in [
        json!({"command": "add_items", "items": [
            {"kind": "field", "parent": "U2", "properties": {"Name": "MPN", "Text": "a"}}
        ]}),
        json!({"command": "set_footprint_models", "id": "U2", "models": [
            {"filename": "a.step", "rotation": [0.0, 0.0, 90.0]}
        ]}),
        json!({"command": "undo"}),
        json!({"command": "redo"}),
    ] {
        pair.edit(command(step.clone()))
            .expect("the server takes it");
        let server = |pair: &mut Pair, value: Value| {
            pair.ws
                .execute(Envelope::new(command(value)), agent())
                .unwrap()
                .0
        };
        let theirs = server(&mut pair, json!({"command": "get_item", "id": u2}));
        let mine = lf_wasm::inspect::describe(&pair.replica, u2, "").unwrap();
        assert_eq!(mine["properties"], theirs["properties"], "{step}");
        assert_eq!(mine["models"], theirs["footprint"]["models"], "{step}");
        let theirs = server(
            &mut pair,
            json!({"command": "describe_properties", "id": u2}),
        );
        let mine = lf_wasm::inspect::describe_properties(&pair.replica, u2, "").unwrap();
        assert_eq!(mine, theirs, "{step}");
    }
    let mine = lf_wasm::inspect::describe(&pair.replica, u2, "").unwrap();
    assert_eq!(mine["models"][0]["filename"], "a.step");
    assert!(
        mine["properties"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["name"] == "MPN" && p["value"] == "a")
    );
}

/// A zone's new settings reach the replica through the change set, and the replica gives them
/// as the server does, so a dialog can read them locally.
#[test]
fn the_replica_follows_a_zones_new_settings() {
    let mut pair = Pair::open(
        "../../vendor/kicad/demos/pic_programmer",
        "pic_programmer.kicad_pcb",
    );
    let command = |value: Value| serde_json::from_value::<Envelope>(value).unwrap().command;
    let found = lf_wasm::inspect::find(&pair.replica, r#"{"kinds": ["zone"]}"#, "").unwrap();
    let zone = found["items"][0]["id"].as_str().unwrap().to_string();
    let step = json!({"command": "set_zone_settings", "id": zone,
                      "settings": {"name": "pour", "min_width_mm": 0.3}});
    pair.edit(command(step)).expect("the server takes it");
    let mine = lf_wasm::inspect::describe(&pair.replica, &zone, "").unwrap();
    assert_eq!(mine["zone_settings"]["name"], "pour");
    assert_eq!(mine["zone_settings"]["min_width_mm"], 0.3);
}

/// The track and via dialog's look before a net change: the pads and copper of the old net
/// that a track touches come with it, and nothing else is shorted by moving them all.
#[test]
fn a_tracks_net_change_names_what_it_touches() {
    let pair = Pair::open(
        "../../vendor/kicad/demos/pic_programmer",
        "pic_programmer.kicad_pcb",
    );
    let found = lf_wasm::inspect::find(&pair.replica, r#"{"kinds": ["track"]}"#, "").unwrap();
    let track = found["items"][0]["id"].as_str().unwrap();
    let ids = json!([track]).to_string();
    let mine = lf_wasm::inspect::describe(&pair.replica, track, "").unwrap();
    let net = mine["net"].as_str().unwrap();
    let same = lf_wasm::inspect::net_change(&pair.replica, &ids, net).unwrap();
    assert_eq!(same["shorting"], json!([]));
    assert_eq!(same["pads"], json!([]));
    let moved = lf_wasm::inspect::net_change(&pair.replica, &ids, "").unwrap();
    assert!(
        !moved["connected"].as_array().unwrap().is_empty(),
        "{moved}"
    );
    assert!(!moved["pads"].as_array().unwrap().is_empty(), "{moved}");
    assert!(moved["pads"][0]["reference"].as_str().unwrap().len() > 1);
}

/// A board for the net change look: a GND pad with a track on no net and a GND track on it,
/// a VCC track and a GND track that cross mid-segment, and a free VCC via on a second GND pad.
fn crossings() -> Replica {
    let uuid = |n: u32| format!("(uuid \"acacacac-0000-4000-8000-{n:012}\")");
    let pad = |n: u32, reference: &str, x: u32| {
        format!(
            "(footprint \"test:pad\" (layer \"F.Cu\") {} (at {x} 10) \
             (property \"Reference\" \"{reference}\" (at 0 0) (layer \"F.SilkS\") {}) \
             (pad \"1\" smd rect (at 0 0) (size 2 2) (layers \"F.Cu\") (net 1 \"GND\") {}))",
            uuid(n),
            uuid(n + 1),
            uuid(n + 2),
        )
    };
    let track = |n: u32, from: (u32, u32), to: (u32, u32), net: u32| {
        format!(
            "(segment (start {} {}) (end {} {}) (width 0.25) (layer \"F.Cu\") (net {net}) {})",
            from.0,
            from.1,
            to.0,
            to.1,
            uuid(n),
        )
    };
    let text = format!(
        "(kicad_pcb (version 20241229) (generator \"pcbnew\") (generator_version \"9.0\") \
         (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (1 \"F.Mask\" user) \
         (5 \"F.SilkS\" user) (25 \"Edge.Cuts\" user)) \
         (net 0 \"\") (net 1 \"GND\") (net 2 \"VCC\") (net 3 \"SIG\") {} {} {} {} {} {} \
         (via (at 50 10) (size 0.8) (drill 0.4) (layers \"F.Cu\" \"B.Cu\") (free yes) \
         (net 2) {}))",
        pad(10, "J1", 10),
        pad(20, "J2", 50),
        track(1, (10, 10), (20, 10), 0),
        track(2, (10, 10), (10, 20), 1),
        track(3, (30, 0), (40, 10), 2),
        track(4, (30, 10), (40, 0), 1),
        uuid(5),
    );
    let mut replica = Replica::new((800.0, 600.0));
    replica.load_snapshot(&text, 0, "{}", "{}", "").unwrap();
    replica
}

/// The net change look at item `n` of [`crossings`].
fn looked(n: u32, net: &str) -> Value {
    let ids = json!([format!("acacacac-0000-4000-8000-{n:012}")]).to_string();
    lf_wasm::inspect::net_change(&crossings(), &ids, net).unwrap()
}

/// As `GetConnectedItems` without `IGNORE_NETS`: nothing joins a track on no net, so the GND
/// pad it lies on only shorts it, and no other GND copper goes with it.
#[test]
fn a_net_change_stays_on_the_tracks_own_net() {
    assert_eq!(
        looked(1, "VCC"),
        json!({"connected": [], "shorting": ["GND"], "pads": []})
    );
}

/// The look collides shapes, whatever the connectivity links: tracks crossing mid-segment,
/// and a free via on a pad, which the connectivity never joins to another net.
#[test]
fn a_net_change_names_the_shorts_the_shapes_make() {
    assert_eq!(looked(3, "SIG")["shorting"], json!(["GND"]));
    assert_eq!(looked(5, "SIG")["shorting"], json!(["GND"]));
}

/// As KiCad's `FlashLayer`: a via that drops unconnected rings has its ring on an inner layer
/// where its own net connects to it, and only its hole where nothing does.
#[test]
fn a_net_change_collides_a_vias_ring_where_it_is_flashed() {
    let uuid = |n: u32| format!("(uuid \"acacacac-0000-4000-8000-{n:012}\")");
    let track = |n: u32, from: &str, to: &str, layer: &str, net: u32| {
        format!(
            "(segment (start {from}) (end {to}) (width 0.25) (layer \"{layer}\") (net {net}) {})",
            uuid(n),
        )
    };
    // The via's ring is 0.8 mm out and its hole 0.2 mm, and each GND track passes 0.6 mm off.
    let text = format!(
        "(kicad_pcb (version 20241229) (generator \"pcbnew\") (generator_version \"9.0\") \
         (layers (0 \"F.Cu\" signal) (4 \"In1.Cu\" signal) (6 \"In2.Cu\" signal) \
         (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user)) \
         (net 0 \"\") (net 1 \"GND\") (net 2 \"VCC\") (net 3 \"SIG\") \
         (via (at 10 10) (size 1.6) (drill 0.4) (layers \"F.Cu\" \"B.Cu\") \
         (remove_unused_layers yes) (keep_end_layers yes) (net 2) {}) {} {} {})",
        uuid(1),
        track(2, "10 10", "10 20", "In1.Cu", 2),
        track(3, "8 9.4", "12 9.4", "In1.Cu", 1),
        track(4, "8 9.4", "12 9.4", "In2.Cu", 1),
    );
    let mut replica = Replica::new((800.0, 600.0));
    replica.load_snapshot(&text, 0, "{}", "{}", "").unwrap();
    let shorted = |n: u32| {
        let ids = json!([format!("acacacac-0000-4000-8000-{n:012}")]).to_string();
        lf_wasm::inspect::net_change(&replica, &ids, "SIG").unwrap()["shorting"].clone()
    };
    assert_eq!(shorted(3), json!(["VCC"]));
    assert_eq!(shorted(4), json!([]));
}

/// A new padstack reaches the replica through its change set, and the replica gives it as the
/// server does, so a dialog can read it locally.
#[test]
fn the_replica_follows_a_new_padstack() {
    let mut pair = Pair::open(
        "../../vendor/kicad/demos/pic_programmer",
        "pic_programmer.kicad_pcb",
    );
    let pad = "9a28a224-d529-43c3-a5a2-2254f4c1c34e";
    let command = |value: Value| serde_json::from_value::<Envelope>(value).unwrap().command;
    let server = |pair: &mut Pair, value: Value| {
        pair.ws
            .execute(Envelope::new(command(value)), agent())
            .unwrap()
            .0
    };
    let get = json!({"command": "get_item", "id": pad});
    let mut wanted = server(&mut pair, get.clone())["padstack"].clone();
    wanted["mode"] = json!("custom");
    let mut back = wanted["copper_layers"][0].clone();
    back["layer"] = json!("B.Cu");
    back["shape"] = json!("rectangle");
    wanted["copper_layers"].as_array_mut().unwrap().push(back);
    for step in [
        json!({"command": "set_padstack", "id": pad, "padstack": wanted}),
        json!({"command": "undo"}),
        json!({"command": "redo"}),
    ] {
        pair.edit(command(step.clone()))
            .expect("the server takes it");
        let theirs = server(&mut pair, get.clone());
        let mine = lf_wasm::inspect::describe(&pair.replica, pad, "").unwrap();
        assert_eq!(mine["padstack"], theirs["padstack"], "{step}");
    }
    let mine = lf_wasm::inspect::describe(&pair.replica, pad, "").unwrap();
    assert_eq!(mine["padstack"]["mode"], "custom");

    // The dialog's preview draws a padstack the board doesn't have, and leaves the board.
    let mut drawn = mine["padstack"].clone();
    drawn["copper_layers"][1]["size_mm"] = json!({"x": 4.0, "y": 4.0});
    let preview = lf_wasm::inspect::preview_pad(&pair.replica, pad, &drawn.to_string()).unwrap();
    assert_eq!(preview["layers"][1]["layer"], "B.Cu");
    let width = |layer: usize| {
        let ring = preview["layers"][layer]["polygons"][0].as_array().unwrap();
        let xs = ring.iter().map(|p| p["x"].as_f64().unwrap());
        xs.clone().fold(f64::MIN, f64::max) - xs.fold(f64::MAX, f64::min)
    };
    assert!((width(1) - 4.0).abs() < 0.02 && (width(0) - 2.4).abs() < 0.03);
    let after = lf_wasm::inspect::describe(&pair.replica, pad, "").unwrap();
    assert_eq!(after["padstack"], mine["padstack"]);
}

#[test]
fn the_replica_reports_fill_stale_as_get_item_does() {
    // The demo's B.Cu zone.
    const ZONE: &str = "00000000-0000-0000-0000-00005b22134f";
    let mut pair = Pair::open(
        "../../vendor/kicad/demos/pic_programmer",
        "pic_programmer.kicad_pcb",
    );
    let check = |pair: &mut Pair, expected: bool| {
        let command: Command =
            serde_json::from_value(json!({"command": "get_item", "id": ZONE})).unwrap();
        let (theirs, _) = pair.ws.execute(Envelope::new(command), agent()).unwrap();
        let mine = lf_wasm::inspect::describe(&pair.replica, ZONE, "").unwrap();
        assert_eq!(theirs["fill_stale"], json!(expected));
        assert_eq!(mine["fill_stale"], theirs["fill_stale"]);
    };
    let apply = |pair: &mut Pair, command: Value| {
        let set = pair
            .run(serde_json::from_value(command).unwrap())
            .expect("a change set");
        let set = serde_json::to_string(&set).unwrap();
        assert!(pair.replica.apply_change_set(&set).unwrap());
    };
    check(&mut pair, false);
    apply(
        &mut pair,
        json!({"command": "add_items", "items": [
            {"sexpr": "(segment (start 100 100) (end 110 100) (width 0.25) (layer \"B.Cu\") (net \"\"))"}
        ]}),
    );
    check(&mut pair, true);
    apply(&mut pair, json!({"command": "undo"}));
    check(&mut pair, true);
    // A new snapshot's text holds no flag: the replica takes the list again.
    pair.snapshot();
    check(&mut pair, true);
}

/// A renderer drawing offscreen, or `None` (having said why) when there is no GPU adapter,
/// unless `LEADFRAME_REQUIRE_RENDER` is set (as on CI), when it fails.
fn offscreen(what: &str) -> Option<lf_render::Renderer> {
    match pollster::block_on(lf_render::Renderer::new_offscreen((200, 150))) {
        Ok(renderer) => Some(renderer),
        Err(why) => {
            let required =
                std::env::var("LEADFRAME_REQUIRE_RENDER").is_ok_and(|v| !v.is_empty() && v != "0");
            assert!(!required, "LEADFRAME_REQUIRE_RENDER is set but: {why}");
            println!("skipping {what}: {why}");
            None
        }
    }
}

/// Draws the replica's board with `renderer` and gives the bytes of meshes it wrote to the GPU.
fn drawn_bytes(renderer: &mut lf_render::Renderer, replica: &Replica) -> u64 {
    let before = renderer.uploaded_bytes();
    renderer
        .draw(
            replica.scene(),
            replica.camera(),
            replica.mask(),
            replica.view(),
            replica.emphasis(),
        )
        .unwrap();
    renderer.uploaded_bytes() - before
}

/// Copies `footprints` small footprints (resistors, capacitors and inductors) and `copper`
/// tracks and vias, each the nearest the middle of the footprints' positions, and pastes them
/// off to the side, as the browser's paste timings do. Gives the change set's items, the bytes
/// of meshes the frame before the paste wrote and the bytes the frame after it wrote.
fn paste_and_draw(
    dir: &str,
    file: &str,
    footprints: usize,
    copper: usize,
) -> Option<(usize, u64, u64)> {
    let mut pair = Pair::open(dir, file);
    // Pad numbers and net names are laid out for the view and go to the GPU whole: they are
    // left out.
    for names in [
        "Pad numbers",
        "Pad net names",
        "Via net names",
        "Track net names",
    ] {
        pair.replica.set_layer_visible(names, false).unwrap();
    }
    let mut renderer = offscreen(&format!("the paste's uploads on {file}"))?;
    let board_bytes = drawn_bytes(&mut renderer, &pair.replica);
    let mut call = |command: Value| -> Value {
        let command: Command = serde_json::from_value(command).unwrap();
        pair.ws
            .execute(Envelope::new(command), agent())
            .unwrap_or_else(|e| panic!("{e:?}"))
            .0
    };
    let listed = call(json!({"command": "list_footprints"}));
    let found = call(json!({"command": "find_items", "kinds": ["track", "via"], "limit": 10000}));
    let at = |v: &Value| {
        (
            v["position_mm"]["x"].as_f64().unwrap(),
            v["position_mm"]["y"].as_f64().unwrap(),
        )
    };
    let all = listed["footprints"].as_array().unwrap();
    let xs: Vec<f64> = all.iter().map(|f| at(f).0).collect();
    let ys: Vec<f64> = all.iter().map(|f| at(f).1).collect();
    let span = |v: &[f64]| {
        (v.iter().copied().fold(f64::MAX, f64::min) + v.iter().copied().fold(f64::MIN, f64::max))
            / 2.0
    };
    let middle = (span(&xs), span(&ys));
    let nearest = |items: Vec<&Value>, n: usize| -> Vec<String> {
        let mut items: Vec<(f64, String)> = items
            .into_iter()
            .map(|i| {
                let (x, y) = at(i);
                (
                    (x - middle.0).hypot(y - middle.1),
                    i["id"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        items.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        items.into_iter().take(n).map(|(_, id)| id).collect()
    };
    let small = all
        .iter()
        .filter(|f| {
            let r = f["reference"].as_str().unwrap_or("");
            r.len() > 1
                && r.starts_with(['R', 'C', 'L'])
                && r[1..].bytes().all(|b| b.is_ascii_digit())
        })
        .collect();
    let mut ids = nearest(small, footprints);
    ids.extend(nearest(
        found["items"].as_array().unwrap().iter().collect(),
        copper,
    ));
    let copied = call(json!({"command": "copy_items", "ids": ids, "x": middle.0, "y": middle.1}));
    let text = copied["text"].as_str().unwrap().to_string();
    let set = pair
        .run(
            serde_json::from_value(
                json!({"command": "paste", "text": text, "x": middle.0 + 20.0, "y": middle.1}),
            )
            .unwrap(),
        )
        .expect("the paste changes the board");
    let json = serde_json::to_string(&set).unwrap();
    assert!(pair.replica.apply_change_set(&json).unwrap());
    let paste_bytes = drawn_bytes(&mut renderer, &pair.replica);
    Some((set.items.len(), board_bytes, paste_bytes))
}

/// The frame after a paste writes to the GPU what the paste added, and the runs it blanked, not
/// every layer it drew on again.
#[test]
fn a_paste_uploads_what_it_adds_not_the_layers() {
    let Some((items, board, paste)) = paste_and_draw(
        "../../vendor/kicad/demos/pic_programmer",
        "pic_programmer.kicad_pcb",
        5,
        20,
    ) else {
        return;
    };
    assert_eq!(items, 25);
    println!("pic_programmer: the board wrote {board} bytes, the paste {paste}");
    assert!(
        paste * 10 < board,
        "the paste wrote {paste} bytes, the board {board}"
    );
}

/// A thousand items pasted on VCU118, the largest board in KiCad's test data, write about what
/// they add: a whole upload of the layers they draw on is some 400 MB.
#[test]
#[cfg_attr(debug_assertions, ignore = "VCU118 is checked in a release build")]
fn a_thousand_items_pasted_on_vcu118_upload_what_they_add() {
    let Some((items, board, paste)) = paste_and_draw(VCU118_DIR, VCU118_FILE, 100, 900) else {
        return;
    };
    assert!(items >= 1000, "{items} items");
    println!("VCU118: the board wrote {board} bytes, the paste {paste}");
    assert!(
        paste * 20 < board,
        "the paste wrote {paste} bytes, the board {board}"
    );
}
