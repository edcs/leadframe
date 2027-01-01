// Ported from KiCad: none (Leadframe's check of the browser's box selection on the host)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;

use lf_wasm::inspect;
use lf_wasm::replica::Replica;
use serde_json::Value;

fn loaded() -> Replica {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    let mut replica = Replica::new((800.0, 600.0));
    replica
        .load_snapshot(&std::fs::read_to_string(path).unwrap(), 3, "{}", "{}", "")
        .unwrap();
    replica
}

/// `find` in the page frame, the items of one kind.
fn found(replica: &Replica, query: &str) -> Vec<Value> {
    inspect::find(replica, query, "").unwrap()["items"]
        .as_array()
        .unwrap()
        .clone()
}

fn boxed(replica: &Replica, [x1, y1, x2, y2]: [f64; 4], crossing: bool) -> Vec<String> {
    let got = inspect::items_in_box(replica, x1, y1, x2, y2, crossing).unwrap();
    serde_json::from_value(got).unwrap()
}

/// A footprint's ID and box in page mm.
fn footprint(replica: &Replica, reference: &str) -> (String, [f64; 4]) {
    for item in found(replica, r#"{"kinds":["footprint"],"limit":500}"#) {
        let id = item["id"].as_str().unwrap();
        let d = inspect::describe(replica, id, "").unwrap();
        let named = d["properties"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["name"] == "Reference" && p["value"] == reference);
        if named {
            let at = |k: &str| item["bbox_mm"][k].as_f64().unwrap();
            let b = [at("x_min"), at("y_min"), at("x_max"), at("y_max")];
            return (id.to_string(), b);
        }
    }
    panic!("the demo has no {reference}");
}

#[test]
fn items_in_box_takes_what_kicads_window_and_crossing_selection_take() {
    let replica = loaded();
    let (id, [x1, y1, x2, y2]) = footprint(&replica, "U1");
    let around = [x1 - 0.1, y1 - 0.1, x2 + 0.1, y2 + 0.1];

    let window = boxed(&replica, around, false);
    assert!(window.contains(&id), "the window takes U1: {window:?}");
    // A footprint's children come with it, so none of U1's is listed beside it.
    let mut pads = 0;
    for pad in found(&replica, r#"{"kinds":["pad","field","text"],"limit":2000}"#) {
        if pad["owner"].as_str() == Some(id.as_str()) {
            pads += 1;
            assert!(!window.iter().any(|w| pad["id"] == w.as_str()), "{pad}");
        }
    }
    assert!(pads > 0);
    // Corners given in either order name the same box.
    assert_eq!(
        boxed(
            &replica,
            [around[2], around[3], around[0], around[1]],
            false
        ),
        window
    );
    // A window over part of U1 takes U1 no more; a crossing box over the same part does.
    let part = [
        around[0],
        around[1],
        (around[0] + around[2]) / 2.0,
        around[3],
    ];
    assert!(!boxed(&replica, part, false).contains(&id));
    assert!(boxed(&replica, part, true).contains(&id));

    // A crossing box over the middle of a track takes the track; the window doesn't.
    let (track, mid) = found(&replica, r#"{"kinds":["track"],"limit":2000}"#)
        .iter()
        .find_map(|t| {
            let id = t["id"].as_str()?;
            let d = inspect::describe(&replica, id, "").unwrap();
            let g = &d["geometry"];
            (g["type"] == "segment" && g["length_mm"].as_f64()? > 5.0).then(|| {
                let c = |end: &str, axis: &str| g[end][axis].as_f64().unwrap();
                let mid = [
                    (c("start", "x") + c("end", "x")) / 2.0,
                    (c("start", "y") + c("end", "y")) / 2.0,
                ];
                (id.to_string(), mid)
            })
        })
        .expect("the demo has a long track");
    let small = [mid[0] - 0.2, mid[1] - 0.2, mid[0] + 0.2, mid[1] + 0.2];
    assert!(boxed(&replica, small, true).contains(&track));
    assert!(!boxed(&replica, small, false).contains(&track));

    // Empty board, and a corner that isn't a number.
    assert!(boxed(&replica, [-500.0, -500.0, -490.0, -490.0], true).is_empty());
    assert!(inspect::items_in_box(&replica, f64::NAN, 0.0, 1.0, 1.0, true).is_err());
}

/// The demo board with its footprints of these references in one group.
fn grouped(references: &[&str]) -> (Replica, Vec<String>) {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    let plain = loaded();
    let ids: Vec<String> = references.iter().map(|r| footprint(&plain, r).0).collect();
    let members: Vec<String> = ids.iter().map(|id| format!("\"{id}\"")).collect();
    let text = std::fs::read_to_string(path).unwrap();
    let end = text.rfind(')').unwrap();
    let group = format!(
        "\t(group \"\"\n\t\t(uuid \"{GROUP}\")\n\t\t(members {})\n\t)\n",
        members.join(" ")
    );
    let mut replica = Replica::new((800.0, 600.0));
    replica
        .load_snapshot(
            &format!("{}{group}{}", &text[..end], &text[end..]),
            3,
            "{}",
            "{}",
            "",
        )
        .unwrap();
    (replica, ids)
}

const GROUP: &str = "6b0e2f4a-1c3d-4e5f-8a9b-0c1d2e3f4a5b";

#[test]
fn a_box_takes_a_group_for_its_members_and_a_pad_when_it_takes_nothing_else() {
    let (replica, ids) = grouped(&["U1", "U2"]);
    let (_, u1) = footprint(&replica, "U1");
    let (_, u2) = footprint(&replica, "U2");
    let around = |boxes: &[[f64; 4]]| {
        boxes
            .iter()
            .fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |a, b| {
                [
                    a[0].min(b[0] - 1.0),
                    a[1].min(b[1] - 1.0),
                    a[2].max(b[2] + 1.0),
                    a[3].max(b[3] + 1.0),
                ]
            })
    };
    // A window around one member never takes it on its own, but its fields aren't members of
    // the group, so one the window takes still stands for the group, as in KiCad.
    let one = boxed(&replica, around(&[u1]), false);
    assert!(one.contains(&GROUP.to_string()), "{one:?}");
    assert!(!one.contains(&ids[0]), "{one:?}");
    // Around both, or across one, the group stands for them.
    for (area, crossing) in [(around(&[u1, u2]), false), (around(&[u1]), true)] {
        let got = boxed(&replica, area, crossing);
        assert!(got.contains(&GROUP.to_string()), "{got:?}");
        assert!(!got.contains(&ids[0]) && !got.contains(&ids[1]), "{got:?}");
    }

    // A window around one pad and nothing else takes the pad.
    let plain = loaded();
    let pad = found(&plain, r#"{"kinds":["pad"],"footprint":"U1","limit":1}"#).remove(0);
    let b = &pad["bbox_mm"];
    let at = |k: &str| b[k].as_f64().unwrap();
    let got = boxed(
        &plain,
        [at("x_min"), at("y_min"), at("x_max"), at("y_max")],
        false,
    );
    assert_eq!(got, [pad["id"].as_str().unwrap()]);
}

/// A drag from a zone's fill draws a box, so the click's answer says when a zone was hit on its
/// fill alone.
#[test]
fn a_zone_hit_away_from_its_outline_is_marked_as_fill() {
    let replica = loaded();
    let zone = found(&replica, r#"{"kinds":["zone"],"limit":1}"#).remove(0);
    let at = |x: f64, y: f64| {
        let p = replica.to_screen(x, y).unwrap();
        let got = inspect::selection_candidates(&replica, p[0], p[1]).unwrap();
        got["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|i| i["id"] == zone["id"])
            .map(|i| i["fill"] == true)
            .next()
    };
    let d = inspect::describe(&replica, zone["id"].as_str().unwrap(), "").unwrap();
    let corner = &d["geometry"]["outline"][0]["outline"][0];
    let corner = (corner["x"].as_f64().unwrap(), corner["y"].as_f64().unwrap());
    assert_eq!(at(corner.0, corner.1), Some(false));
    let b = &zone["bbox_mm"];
    let edge = |k: &str| b[k].as_f64().unwrap();
    let inside = (1..40)
        .flat_map(|i| (1..40).map(move |j| (f64::from(i) / 40.0, f64::from(j) / 40.0)))
        .find_map(|(u, v)| {
            let x = edge("x_min") + (edge("x_max") - edge("x_min")) * u;
            let y = edge("y_min") + (edge("y_max") - edge("y_min")) * v;
            at(x, y).filter(|fill| *fill)
        });
    assert_eq!(inside, Some(true));
}

/// The demo board with the footprints of these references locked.
fn locked(references: &[&str]) -> Replica {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    let plain = loaded();
    let mut text = std::fs::read_to_string(path).unwrap();
    for reference in references {
        let uuid = format!("(uuid \"{}\")", footprint(&plain, reference).0);
        assert!(text.contains(&uuid));
        text = text.replacen(&uuid, &format!("(locked yes)\n\t\t{uuid}"), 1);
    }
    let mut replica = Replica::new((800.0, 600.0));
    replica.load_snapshot(&text, 3, "{}", "{}", "").unwrap();
    replica
}

/// What a click at a board point selects or offers.
fn clicked(replica: &Replica, x: f64, y: f64) -> Vec<String> {
    let p = replica.to_screen(x, y).unwrap();
    inspect::selection_candidates(replica, p[0], p[1]).unwrap()["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["id"].as_str().unwrap().to_string())
        .collect()
}

#[test]
fn a_box_leaves_a_locked_footprint_and_its_pads() {
    let replica = locked(&["U1"]);
    let (u1, a) = footprint(&replica, "U1");
    let (u2, b) = footprint(&replica, "U2");
    let both = [
        a[0].min(b[0]) - 1.0,
        a[1].min(b[1]) - 1.0,
        a[2].max(b[2]) + 1.0,
        a[3].max(b[3]) + 1.0,
    ];
    let pads = found(
        &replica,
        r#"{"kinds":["pad"],"footprint":"U1","limit":100}"#,
    );
    for crossing in [false, true] {
        assert!(boxed(&loaded(), both, crossing).contains(&u1));
        let got = boxed(&replica, both, crossing);
        assert!(got.contains(&u2) && !got.contains(&u1), "{got:?}");
        // A box over one of its pads takes neither the pad nor the footprint.
        for pad in &pads {
            let at = |k: &str| pad["bbox_mm"][k].as_f64().unwrap();
            let around = [at("x_min"), at("y_min"), at("x_max"), at("y_max")];
            let got = boxed(&replica, around, crossing);
            assert!(!got.contains(&u1), "{got:?}");
            assert!(
                !pads
                    .iter()
                    .any(|p| got.iter().any(|g| p["id"] == g.as_str()))
            );
        }
    }
}

#[test]
fn a_click_leaves_a_locked_footprint_but_takes_its_pad() {
    let (plain, replica) = (loaded(), locked(&["U1"]));
    let (u1, b) = footprint(&plain, "U1");
    let (x, y) = (1..40)
        .flat_map(|i| (1..40).map(move |j| (f64::from(i) / 40.0, f64::from(j) / 40.0)))
        .map(|(u, v)| (b[0] + (b[2] - b[0]) * u, b[1] + (b[3] - b[1]) * v))
        .find(|(x, y)| clicked(&plain, *x, *y) == [u1.clone()])
        .expect("a click somewhere takes U1 alone");
    assert!(!clicked(&replica, x, y).contains(&u1));

    let pad = found(&plain, r#"{"kinds":["pad"],"footprint":"U1","limit":1}"#).remove(0);
    let at = &pad["position_mm"];
    let (x, y) = (at["x"].as_f64().unwrap(), at["y"].as_f64().unwrap());
    let id = pad["id"].as_str().unwrap().to_string();
    assert!(clicked(&replica, x, y).contains(&id));
}

#[test]
fn the_replica_describes_an_item_as_the_command_does() {
    let replica = loaded();
    let board = replica.board();
    let mut seen = std::collections::BTreeSet::new();
    for (id, item) in board.items() {
        let kind = lf_inspect::kind_name(item);
        if !seen.insert(kind) {
            continue;
        }
        let got = inspect::describe_properties(&replica, &id.to_string(), "").unwrap();
        let listed =
            lf_api::describe::describe_properties(board, lf_api::describe::Target::Item(id, item))
                .unwrap();
        assert_eq!(got, serde_json::to_value(&listed).unwrap(), "{kind}");
    }
    for kind in [
        "footprint",
        "pad",
        "track",
        "zone",
        "shape",
        "text",
        "field",
    ] {
        assert!(seen.contains(kind), "no {kind} among {seen:?}");
    }
    assert!(inspect::describe_properties(&replica, "no such item", "").is_err());
}

#[test]
fn the_stackup_for_a_new_copper_count_keeps_the_board_s_thickness() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../corpus/edits/setup-stackup/before.kicad_pcb"
    );
    let mut replica = Replica::new((800.0, 600.0));
    replica
        .load_snapshot(&std::fs::read_to_string(path).unwrap(), 3, "{}", "{}", "")
        .unwrap();
    let names = |count: usize| {
        let inner: Vec<String> = (1..count - 1).map(|n| format!("In{n}.Cu")).collect();
        let mut names = vec!["F.Mask".to_string(), "F.Cu".to_string()];
        names.extend(inner);
        names.extend(["B.Cu".to_string(), "B.Mask".to_string()]);
        serde_json::to_string(&names).unwrap()
    };
    let at = |old: usize, new: usize, rows: &str| {
        inspect::stackup_for_layers(&replica, &names(old), &names(new), rows).unwrap()
    };
    let cell = |page: &Value, layer: &str, cell: &str| {
        let rows = page["layers"].as_array().unwrap();
        rows.iter().find(|r| r["layer"] == layer).unwrap()[cell].clone()
    };
    let mm = |page: &Value| page["board_thickness"].as_f64().unwrap();

    let four = at(4, 4, "[]");
    let six = at(4, 6, "[]");
    assert_eq!(cell(&six, "In4.Cu", "thickness"), 0.035);
    assert!((mm(&six) - mm(&four)).abs() < 1e-5);

    // A thickness the dialog holds is what gets spread.
    let thicker = r#"[{"layer": "F.Cu", "thickness": 0.135}]"#;
    let edited = at(4, 6, thicker);
    assert!((mm(&edited) - mm(&four) - 0.1).abs() < 1e-5);
}

/// Select Connection pressed three times from `from`: everything connected.
fn connected(replica: &Replica, from: &str) -> Vec<String> {
    let mut got = vec![from.to_string()];
    for _ in 0..3 {
        let ids = serde_json::to_string(&got).unwrap();
        got = serde_json::from_value(
            inspect::expand_connection(replica, &ids).unwrap()["items"].clone(),
        )
        .unwrap();
    }
    got
}

#[test]
fn select_connection_leaves_out_a_locked_track_as_a_box_does() {
    let plain = loaded();
    let tracks: Vec<String> = found(&plain, r#"{"kinds":["track"],"limit":10000}"#)
        .iter()
        .map(|t| t["id"].as_str().unwrap().to_string())
        .collect();
    // A track joined to several others, and one of them to lock.
    let (from, all) = tracks
        .iter()
        .map(|t| (t.clone(), connected(&plain, t)))
        .find(|(_, all)| all.iter().filter(|id| tracks.contains(id)).count() >= 4)
        .expect("the demo has a net of several tracks");
    let lock = all
        .iter()
        .find(|id| **id != from && tracks.contains(id))
        .unwrap()
        .clone();
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    let uuid = format!("(uuid \"{lock}\")");
    let text = std::fs::read_to_string(path).unwrap().replacen(
        &uuid,
        &format!("(locked yes)\n\t\t{uuid}"),
        1,
    );
    let mut replica = Replica::new((800.0, 600.0));
    replica.load_snapshot(&text, 3, "{}", "{}", "").unwrap();
    let got = connected(&replica, &from);
    assert!(!got.contains(&lock), "{got:?}");
    assert!(got.iter().all(|id| all.contains(id)));
}

#[test]
fn locked_children_are_the_footprints_own_locked_items() {
    let plain = loaded();
    let (u1, _) = footprint(&plain, "U1");
    // Pads keep no lock of their own, so a drawing stands for the children.
    let line = found(&plain, r#"{"kinds":["shape"],"footprint":"U1","limit":1}"#).remove(0);
    let line = line["id"].as_str().unwrap().to_string();
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb");
    let uuid = format!("(uuid \"{line}\")");
    let text =
        std::fs::read_to_string(path)
            .unwrap()
            .replacen(&uuid, &format!("(locked yes) {uuid}"), 1);
    assert!(text.contains("(locked yes) (uuid"));
    let mut replica = Replica::new((800.0, 600.0));
    replica.load_snapshot(&text, 3, "{}", "{}", "").unwrap();
    let ids = serde_json::to_string(&[&u1]).unwrap();
    assert_eq!(
        inspect::locked_children(&replica, &ids).unwrap(),
        vec![line]
    );
    assert!(inspect::locked_children(&plain, &ids).unwrap().is_empty());
    // Only footprints have children.
    let track = found(&plain, r#"{"kinds":["track"],"limit":1}"#).remove(0);
    let ids = serde_json::to_string(&[track["id"].as_str().unwrap()]).unwrap();
    assert!(inspect::locked_children(&plain, &ids).unwrap().is_empty());
}
