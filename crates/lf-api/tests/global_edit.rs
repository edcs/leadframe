// Ported from KiCad: none (Leadframe's public command interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `edit_tracks_and_vias` and `edit_text_and_graphics`.

#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;

use lf_api::{ApiError, Command, Envelope, ErrorCode, Workspace};
use lf_board::{Board, BoardItem, ItemId, PcbLayerId};
use lf_commit::Origin;
use lf_geom::mm_to_iu;
use serde_json::{Value, json};

/// A QA board with tracks of many widths on both copper layers, vias of two sizes and a project
/// with three net classes: `Default` (track 0.15, via 0.5/0.2) and `netclass_01` and
/// `netclass_02`, which set nothing of their own.
const QA: &str = "issue18878";
/// A net of `netclass_01`, with tracks 0.2 mm wide on F.Cu and B.Cu and two vias.
const MOSI: &str = "SPI1_MOSI";
/// A `Default` net with tracks 0.6 mm wide and vias 0.7/0.3.
const OA2: &str = "Net-(IC4-OA2-Pad10)";

/// A fresh copy of the QA board and its project, opened.
fn qa(name: &str) -> Workspace {
    qa_with(name, |b| b, |_| {})
}

/// [`qa`], with the board's text changed by `board` and the project by `project` first.
fn qa_with(
    name: &str,
    board: impl FnOnce(String) -> String,
    project: impl FnOnce(&mut Value),
) -> Workspace {
    open_copy(name, QA, board, project)
}

/// A fresh copy of the QA board `qa` and its project, if it has one, changed by `board` and `project`, opened.
fn open_copy(
    name: &str,
    qa: &str,
    board: impl FnOnce(String) -> String,
    project: impl FnOnce(&mut Value),
) -> Workspace {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/qa/data/pcbnew");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-global-edit")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = format!("{qa}.kicad_pcb");
    let text = std::fs::read_to_string(src.join(&file)).unwrap();
    std::fs::write(dir.join(&file), board(text)).unwrap();
    let file = format!("{qa}.kicad_pro");
    let has_project = src.join(&file).exists();
    if has_project {
        let mut json: Value =
            serde_json::from_str(&std::fs::read_to_string(src.join(&file)).unwrap()).unwrap();
        project(&mut json);
        std::fs::write(dir.join(&file), json.to_string()).unwrap();
    }
    let mut ws = Workspace::new(dir);
    let opened = run(
        &mut ws,
        json!({"command": "open_board", "path": format!("{qa}.kicad_pcb")}),
    )
    .unwrap();
    assert_eq!(opened["lossless_save"], true, "{opened}");
    assert_eq!(opened["project_loaded"], has_project, "{opened}");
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

/// A track, arc or via as the test reads it.
#[derive(Debug, Clone, PartialEq)]
struct Copper {
    id: ItemId,
    via: bool,
    net: String,
    layer: PcbLayerId,
    width: i32,
    drill: i32,
}

fn copper(board: &Board) -> Vec<Copper> {
    let mut found: Vec<Copper> = board
        .items()
        .filter_map(|(id, item)| {
            let (via, net, layer, width, drill) = match item {
                BoardItem::Track(t) => (false, &t.net, t.layer, t.width, 0),
                BoardItem::Arc(a) => (false, &a.track.net, a.track.layer, a.track.width, 0),
                BoardItem::Via(v) => (
                    true,
                    &v.net,
                    v.layer(),
                    v.width(PcbLayerId::F_CU),
                    v.drill(),
                ),
                _ => return None,
            };
            Some(Copper {
                id: *id,
                via,
                net: net.clone().unwrap_or_default(),
                layer,
                width,
                drill,
            })
        })
        .collect();
    found.sort_by_key(|c| c.id);
    found
}

fn ids(result: &Value, key: &str) -> Vec<String> {
    let mut v: Vec<String> = result[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| match c {
            Value::String(s) => s.clone(),
            other => other["id"].as_str().unwrap().to_string(),
        })
        .collect();
    v.sort();
    v
}

/// Tracks of one net take the width; the other nets' tracks and every via stay.
#[test]
fn set_width_on_one_net() {
    let mut ws = qa("set_width_on_one_net");
    let before = copper(board(&ws));
    let result = run(
        &mut ws,
        json!({
            "command": "edit_tracks_and_vias",
            "filter": {"net": MOSI},
            "set": {"track_width": 0.25},
        }),
    )
    .unwrap();
    assert_eq!(result["revision"], 1, "{result}");
    assert_eq!(result["skipped"], json!([]), "{result}");
    let after = copper(board(&ws));
    let mut expected = Vec::new();
    for (b, a) in before.iter().zip(&after) {
        if b.net == MOSI && !b.via {
            assert_eq!(a.width, mm_to_iu(0.25), "{a:?}");
            expected.push(b.id.to_string());
        } else {
            assert_eq!(a, b);
        }
    }
    assert_eq!(expected.len(), 14);
    expected.sort();
    assert_eq!(ids(&result, "changed"), expected);

    // A net the board lacks is refused.
    let e = run(
        &mut ws,
        json!({
            "command": "edit_tracks_and_vias",
            "filter": {"net": "NOPE"},
            "set": {"track_width": 0.25},
        }),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
}

/// In a batch, a step after a net class change reads the classes as that change left them:
/// "Set to net class values" gives every track the new `Default` width and every via its new
/// size, as the same steps one after the other do.
#[test]
fn a_batch_step_after_a_class_change_reads_the_new_classes() {
    let classes = json!({
        "command": "set_board_setup", "page": "net_classes",
        "fields": {"classes": [
            {"name": "Default", "track_width": 0.4, "via_size": 0.9, "via_hole": 0.35},
            {"name": "netclass_01"}, {"name": "netclass_02"}
        ]}
    });
    let set = json!({"command": "edit_tracks_and_vias", "set": "net_class"});
    let mut ws = qa("a_batch_step_after_a_class_change");
    run(
        &mut ws,
        json!({"command": "batch", "commands": [classes.clone(), set.clone()]}),
    )
    .unwrap();
    let batched = copper(board(&ws));
    for c in &batched {
        if c.via {
            assert_eq!((c.width, c.drill), (mm_to_iu(0.9), mm_to_iu(0.35)), "{c:?}");
        } else {
            assert_eq!(c.width, mm_to_iu(0.4), "{c:?}");
        }
    }
    let mut ws = qa("a_batch_step_after_a_class_change_one_by_one");
    run(&mut ws, classes).unwrap();
    run(&mut ws, set).unwrap();
    assert_eq!(copper(board(&ws)), batched);
}

/// "Set to net class / custom rule values": every track takes its class's width and every via
/// its class's diameter and drill. The QA board's classes leave their values to `Default`.
#[test]
fn set_to_net_class_values() {
    let mut ws = qa("set_to_net_class_values");
    let before = copper(board(&ws));
    let result = run(
        &mut ws,
        json!({"command": "edit_tracks_and_vias", "set": "net_class"}),
    )
    .unwrap();
    assert_eq!(result["revision"], 1, "{result}");
    let after = copper(board(&ws));
    let mut changed = Vec::new();
    for (b, a) in before.iter().zip(&after) {
        if b.via {
            assert_eq!((a.width, a.drill), (mm_to_iu(0.5), mm_to_iu(0.2)), "{a:?}");
        } else {
            assert_eq!(a.width, mm_to_iu(0.15), "{a:?}");
        }
        assert_eq!((a.net.as_str(), a.layer), (b.net.as_str(), b.layer));
        if a != b {
            changed.push(b.id.to_string());
        }
    }
    changed.sort();
    assert_eq!(ids(&result, "changed"), changed);
    assert!(
        before
            .iter()
            .any(|c| c.net == OA2 && c.via && c.width == mm_to_iu(0.7))
    );

    // The net class filter matches a net whose classes include the one named.
    let mut ws = qa("set_to_net_class_values_filtered");
    let result = run(
        &mut ws,
        json!({
            "command": "edit_tracks_and_vias",
            "filter": {"net_class": "netclass_01", "vias": false},
            "set": {"track_width": 0.3},
        }),
    )
    .unwrap();
    let after = copper(board(&ws));
    let spi: Vec<&Copper> = after
        .iter()
        .filter(|c| !c.via && c.net.starts_with("SPI1_"))
        .collect();
    assert!(!spi.is_empty());
    assert!(spi.iter().all(|c| c.width == mm_to_iu(0.3)), "{spi:?}");
    assert_eq!(ids(&result, "changed").len(), spi.len());
    let e = run(
        &mut ws,
        json!({
            "command": "edit_tracks_and_vias",
            "filter": {"net_class": "Nope"},
            "set": "net_class",
        }),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
}

/// The layer and width filters both hold, and a layer change moves only tracks.
#[test]
fn filter_by_layer_and_width() {
    let mut ws = qa("filter_by_layer_and_width");
    let before = copper(board(&ws));
    let result = run(
        &mut ws,
        json!({
            "command": "edit_tracks_and_vias",
            "filter": {"layer": "B.Cu", "track_width": 0.2, "via_diameter": 0.7},
            "set": {"track_width": 0.3, "via_size": 0.6, "via_drill": 0.25, "layer": "F.Cu"},
        }),
    )
    .unwrap();
    let after = copper(board(&ws));
    let mut tracks = 0;
    for (b, a) in before.iter().zip(&after) {
        if !b.via && b.layer == PcbLayerId::B_CU && b.width == mm_to_iu(0.2) {
            assert_eq!(
                (a.width, a.layer),
                (mm_to_iu(0.3), PcbLayerId::F_CU),
                "{a:?}"
            );
            tracks += 1;
        } else {
            // Every via starts on F.Cu, so the layer filter leaves them all.
            assert_eq!(a, b);
        }
    }
    assert_eq!(tracks, 25);
    assert_eq!(ids(&result, "changed").len(), 25);

    // Vias by diameter: only those 0.7 wide take the new size and drill.
    let result = run(
        &mut ws,
        json!({
            "command": "edit_tracks_and_vias",
            "filter": {"tracks": false, "via_diameter": 0.7},
            "set": {"via_size": 0.6, "via_drill": 0.25},
        }),
    )
    .unwrap();
    let vias: Vec<Copper> = copper(board(&ws)).into_iter().filter(|c| c.via).collect();
    let resized: Vec<&Copper> = vias.iter().filter(|c| c.net == OA2).collect();
    assert_eq!(resized.len(), 4);
    for v in &vias {
        let expected = if v.net == OA2 {
            (mm_to_iu(0.6), mm_to_iu(0.25))
        } else {
            (mm_to_iu(0.5), mm_to_iu(0.2))
        };
        assert_eq!((v.width, v.drill), expected, "{v:?}");
    }
    assert_eq!(ids(&result, "changed").len(), 4);

    // A layer that isn't copper is refused, and so is a drill as wide as the via.
    for set in [
        json!({"layer": "F.SilkS"}),
        json!({"via_size": 0.4, "via_drill": 0.4}),
        // A via size and a drill come together, as each of KiCad's via sizes gives both.
        json!({"via_drill": 0.2}),
        json!({"via_size": 0.3}),
        json!({"track_width": 0}),
    ] {
        let e = run(
            &mut ws,
            json!({"command": "edit_tracks_and_vias", "set": set.clone()}),
        )
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{set}: {e:?}");
    }
    for (set, missing) in [
        (json!({"via_size": 0.3}), "set.via_drill"),
        (json!({"via_drill": 0.2}), "set.via_size"),
    ] {
        let e = run(
            &mut ws,
            json!({"command": "edit_tracks_and_vias", "set": set.clone()}),
        )
        .unwrap_err();
        assert!(e.message.contains(missing), "{set}: {e:?}");
    }
}

/// A locked track is left as it is and listed in `skipped`; `include_locked` edits it too.
#[test]
fn locked_tracks_are_skipped_and_listed() {
    let mut ws = qa("locked_tracks_are_skipped_and_listed");
    let before = copper(board(&ws));
    let mosi: Vec<&Copper> = before.iter().filter(|c| c.net == MOSI && !c.via).collect();
    let locked = mosi[0].id.to_string();
    run(
        &mut ws,
        json!({"command": "set_properties", "ids": [locked], "properties": {"Locked": true}}),
    )
    .unwrap();
    let edit = json!({
        "command": "edit_tracks_and_vias",
        "filter": {"net": MOSI},
        "set": {"track_width": 0.25},
    });
    let result = run(&mut ws, edit.clone()).unwrap();
    assert_eq!(result["revision"], 2, "{result}");
    assert_eq!(result["skipped"], json!([locked]), "{result}");
    assert_eq!(ids(&result, "changed").len(), mosi.len() - 1);
    let after = copper(board(&ws));
    let kept = after.iter().find(|c| c.id.to_string() == locked).unwrap();
    assert_eq!(kept.width, mosi[0].width);

    // A locked track the edit wouldn't change isn't listed.
    let result = run(&mut ws, edit.clone()).unwrap();
    assert_eq!(result["revision"], 2, "{result}");
    assert_eq!(result["skipped"], json!([locked]), "{result}");
    let result = run(
        &mut ws,
        json!({
            "command": "edit_tracks_and_vias",
            "filter": {"net": MOSI},
            "set": {"track_width": mosi[0].width as f64 / 1e6},
        }),
    )
    .unwrap();
    assert_eq!(result["skipped"], json!([]), "{result}");

    let mut with = edit;
    with["include_locked"] = json!(true);
    let result = run(&mut ws, with).unwrap();
    assert_eq!(result["skipped"], json!([]), "{result}");
    let changed = ids(&result, "changed");
    assert_eq!(changed.len(), mosi.len(), "{result}");
    assert!(changed.contains(&locked), "{result}");
    let after = copper(board(&ws));
    let edited = after.iter().find(|c| c.id.to_string() == locked).unwrap();
    assert_eq!(edited.width, mm_to_iu(0.25));
}

/// The edit goes in a batch with another command, as one revision that one undo takes back;
/// `selected_items` limits it to the items named and the members of groups named.
#[test]
fn edit_tracks_goes_in_a_batch() {
    let mut ws = qa("edit_tracks_goes_in_a_batch");
    let before = copper(board(&ws));
    let oa2: Vec<String> = before
        .iter()
        .filter(|c| c.net == OA2 && !c.via)
        .map(|c| c.id.to_string())
        .collect();
    let picked = vec![oa2[0].clone(), oa2[1].clone()];
    let grouped = run(
        &mut ws,
        json!({"command": "group_items", "ids": picked, "name": "Picked"}),
    )
    .unwrap();
    let group = grouped["group"].as_str().unwrap().to_string();

    // A group named stands for its members.
    let result = run(
        &mut ws,
        json!({"command": "edit_tracks_and_vias",
               "filter": {"selected_items": [group]},
               "set": {"track_width": 0.8}}),
    )
    .unwrap();
    assert_eq!(ids(&result, "changed"), {
        let mut p = picked.clone();
        p.sort();
        p
    });
    let undone = run(&mut ws, json!({"command": "undo"})).unwrap();
    assert_eq!(copper(board(&ws)), before);

    let result = run(
        &mut ws,
        json!({"command": "batch", "commands": [
            {"command": "edit_tracks_and_vias",
             "filter": {"selected_items": [picked[0]]},
             "set": {"track_width": 0.8}},
            {"command": "edit_tracks_and_vias",
             "filter": {"net": OA2},
             "set": "net_class"},
        ]}),
    )
    .unwrap();
    assert_eq!(
        result["revision"],
        undone["revision"].as_u64().unwrap() + 1,
        "{result}"
    );
    let after = copper(board(&ws));
    for (b, a) in before.iter().zip(&after) {
        if b.net == OA2 {
            let expected = if b.via { mm_to_iu(0.5) } else { mm_to_iu(0.15) };
            assert_eq!(a.width, expected, "{a:?}");
        } else {
            assert_eq!(a, b);
        }
    }
    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert_eq!(copper(board(&ws)), before);

    let e = run(
        &mut ws,
        json!({"command": "edit_tracks_and_vias",
               "filter": {"selected_items": ["NOPE1"]},
               "set": {"track_width": 0.8}}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound, "{e:?}");
}

/// The net class path takes each value from the highest-priority class that sets it, a
/// differential pair's diff pair width, and nothing under the board's minimums; a microvia
/// takes its class's microvia size, on either path.
#[test]
fn net_class_values_follow_priority_pairs_and_minimums() {
    // The two op-amp outputs' nets become a differential pair.
    let pair = |text: String| {
        text.replace("Net-(IC4-OA2-Pad10)", "OA_P")
            .replace("Net-(IC4-OA1-Pad2)", "OA_N")
    };
    let mut ws = qa_with(
        "net_class_values_follow_priority_pairs_and_minimums",
        pair,
        |p| {
            let classes = p["net_settings"]["classes"].as_array_mut().unwrap();
            classes[0]["diff_pair_width"] = json!(0.18);
            classes[0]["microvia_diameter"] = json!(0.35);
            classes[0]["microvia_drill"] = json!(0.12);
            classes[1]["track_width"] = json!(0.3);
            classes[2]["track_width"] = json!(0.25);
            // SPI1_MOSI is in both classes; netclass_02's priority 0 outranks netclass_01's 1.
            p["net_settings"]["netclass_assignments"]["SPI1_MOSI"] =
                json!(["netclass_01", "netclass_02"]);
            p["board"]["design_settings"]["rules"]["min_via_diameter"] = json!(0.55);
        },
    );
    let before = copper(board(&ws));
    let micro = before
        .iter()
        .find(|c| c.via && c.net == "OA_P")
        .unwrap()
        .id
        .to_string();
    run(
        &mut ws,
        json!({"command": "set_properties", "ids": [micro],
               "properties": {"Via Type": "Micro"}}),
    )
    .unwrap();
    run(
        &mut ws,
        json!({"command": "edit_tracks_and_vias", "set": "net_class"}),
    )
    .unwrap();
    for c in copper(board(&ws)) {
        let id = c.id.to_string();
        let expected = if id == micro {
            (mm_to_iu(0.35), mm_to_iu(0.12))
        } else if c.via {
            (mm_to_iu(0.55), mm_to_iu(0.2))
        } else if c.net == "OA_P" || c.net == "OA_N" {
            (mm_to_iu(0.18), 0)
        } else if c.net == MOSI {
            (mm_to_iu(0.25), 0)
        } else if c.net.starts_with("SPI1_") {
            (mm_to_iu(0.3), 0)
        } else if c.net == "Net-(IC7-~{IN})" {
            (mm_to_iu(0.25), 0)
        } else {
            (mm_to_iu(0.15), 0)
        };
        assert_eq!((c.width, c.drill), expected, "{c:?}");
    }

    // Given a via size, a microvia still takes its class's.
    let result = run(
        &mut ws,
        json!({"command": "edit_tracks_and_vias", "set": {"via_size": 0.8, "via_drill": 0.4}}),
    )
    .unwrap();
    for c in copper(board(&ws)).into_iter().filter(|c| c.via) {
        let expected = if c.id.to_string() == micro {
            (mm_to_iu(0.35), mm_to_iu(0.12))
        } else {
            (mm_to_iu(0.8), mm_to_iu(0.4))
        };
        assert_eq!((c.width, c.drill), expected, "{c:?}");
    }
    assert!(!ids(&result, "changed").contains(&micro), "{result}");
}

/// A small QA board with two footprints (references on F.SilkS, values and `${REFERENCE}` text
/// on F.Fab, lines on F.SilkS, F.Fab and F.CrtYd) and three texts and two lines on F.Cu.
const TEXT_QA: &str = "orientation_drc";

fn text_qa(name: &str) -> Workspace {
    open_copy(name, TEXT_QA, |b| b, |_| {})
}

/// A text, field or shape as the test reads it.
#[derive(Debug, Clone, PartialEq)]
struct Drawn {
    id: ItemId,
    kind: &'static str,
    /// The text, or the field's name for a field.
    what: String,
    layer: PcbLayerId,
    size: (i32, i32),
    thickness: i32,
    italic: bool,
    width: i32,
}

fn drawn(board: &Board) -> Vec<Drawn> {
    let mut found: Vec<Drawn> = board
        .items()
        .filter_map(|(id, item)| {
            let (kind, what, layer, text, width) = match item {
                BoardItem::Text(t) => ("text", t.text.text.clone(), t.layer, Some(&t.text), 0),
                BoardItem::Field(f) => ("field", f.name(), f.text.layer, Some(&f.text.text), 0),
                BoardItem::Shape(s) => ("shape", String::new(), s.layer, None, s.stroke.width),
                _ => return None,
            };
            let a = text.map(|t| t.attributes.clone()).unwrap_or_default();
            Some(Drawn {
                id: *id,
                kind,
                what,
                layer,
                size: if text.is_some() {
                    (a.size.x, a.size.y)
                } else {
                    (0, 0)
                },
                thickness: if text.is_some() { a.stroke_width } else { 0 },
                italic: a.italic,
                width,
            })
        })
        .collect();
    found.sort_by_key(|d| d.id);
    found
}

/// Layer defaults: each silk item takes the silk class's text size, thickness and line width
/// from the project; nothing on another layer changes.
#[test]
fn silk_text_to_layer_defaults() {
    let mut ws = open_copy(
        "silk_text_to_layer_defaults",
        TEXT_QA,
        |b| b,
        |p| {
            let d = &mut p["board"]["design_settings"]["defaults"];
            d["silk_text_size_v"] = json!(0.8);
            d["silk_text_italic"] = json!(true);
        },
    );
    let before = drawn(board(&ws));
    let result = run(
        &mut ws,
        json!({"command": "edit_text_and_graphics",
               "filter": {"layer": "F.SilkS"}, "set": "layer_defaults"}),
    )
    .unwrap();
    assert_eq!(result["revision"], 1, "{result}");
    assert_eq!(result["skipped"], json!([]), "{result}");
    let after = drawn(board(&ws));
    let mut silk = 0;
    for (b, a) in before.iter().zip(&after) {
        if b.layer != PcbLayerId::F_SILKS {
            assert_eq!(a, b);
            continue;
        }
        silk += 1;
        match b.kind {
            "field" => {
                assert_eq!(a.size, (mm_to_iu(1.0), mm_to_iu(0.8)), "{a:?}");
                assert_eq!(a.thickness, mm_to_iu(0.1), "{a:?}");
                assert!(a.italic, "{a:?}");
            }
            "shape" => assert_eq!(a.width, mm_to_iu(0.1), "{a:?}"),
            _ => panic!("{a:?}"),
        }
    }
    assert_eq!(silk, 6);
    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert_eq!(drawn(board(&ws)), before);

    // The whole board: the fab text takes the fab defaults; the board text keeps its bold.
    let result = run(
        &mut ws,
        json!({"command": "edit_text_and_graphics", "set": "layer_defaults"}),
    )
    .unwrap();
    assert_eq!(result["skipped"], json!([]), "{result}");
    for d in drawn(board(&ws)) {
        if d.what == "${REFERENCE}" || d.what == "Datasheet" {
            assert_eq!(d.size, (mm_to_iu(1.0), mm_to_iu(1.0)), "{d:?}");
            assert_eq!(d.thickness, mm_to_iu(0.15), "{d:?}");
        }
    }
    assert!(board(&ws).items().all(|(_, item)| match item {
        BoardItem::Text(t) if t.layer == PcbLayerId::F_CU => t.text.attributes.bold,
        _ => true,
    }));
}

/// `references` alone picks every footprint's reference and its `${REFERENCE}` text; the sizes
/// are checked as the dialog checks them.
#[test]
fn reference_size_on_every_footprint() {
    let mut ws = text_qa("reference_size_on_every_footprint");
    let before = drawn(board(&ws));
    let result = run(
        &mut ws,
        json!({"command": "edit_text_and_graphics",
               "filter": {"references": true},
               "set": {"text_width": 1.2, "text_height": 1.3}}),
    )
    .unwrap();
    assert_eq!(result["changed"].as_array().unwrap().len(), 2, "{result}");
    let after = drawn(board(&ws));
    let mut changed = 0;
    for (b, a) in before.iter().zip(&after) {
        if b.what == "Reference" || b.what == "${REFERENCE}" {
            changed += 1;
            assert_eq!(a.size, (mm_to_iu(1.2), mm_to_iu(1.3)), "{a:?}");
            assert_eq!(a.thickness, b.thickness, "{a:?}");
        } else {
            assert_eq!(a, b);
        }
    }
    assert_eq!(changed, 4);

    for (set, message) in [
        (
            json!({"text_width": 0.0}),
            "Text width must be at least 0.001 mm.",
        ),
        (
            json!({"text_height": 251.0}),
            "Text height must be less than 250 mm.",
        ),
        (
            json!({"text_thickness": 0.2, "auto_thickness": true}),
            "set.text_thickness",
        ),
        (json!({"layer": "In7.Cu"}), "set.layer"),
    ] {
        let e = run(
            &mut ws,
            json!({"command": "edit_text_and_graphics", "set": set}),
        )
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
        assert!(e.message.contains(message), "{e:?}");
    }
    let e = run(
        &mut ws,
        json!({"command": "edit_text_and_graphics",
               "filter": {"layer": "Nope"}, "set": {"italic": true}}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
}

/// A line width on one layer changes only that layer's shapes; a locked one is left alone and
/// listed, unless `include_locked`. The footprint filters match their patterns.
#[test]
fn line_width_on_one_layer() {
    let mut ws = text_qa("line_width_on_one_layer");
    let before = drawn(board(&ws));
    let crtyd: Vec<&Drawn> = before
        .iter()
        .filter(|d| d.layer == PcbLayerId::F_CRTYD)
        .collect();
    assert_eq!(crtyd.len(), 8);
    let locked = crtyd[0].id.to_string();
    run(
        &mut ws,
        json!({"command": "set_properties", "ids": [locked], "properties": {"Locked": true}}),
    )
    .unwrap();
    let edit = json!({"command": "edit_text_and_graphics",
                      "filter": {"layer": "F.CrtYd"}, "set": {"line_width": 0.07}});
    let result = run(&mut ws, edit.clone()).unwrap();
    assert_eq!(result["skipped"].as_array().unwrap().len(), 1, "{result}");
    assert_eq!(result["skipped"][0]["id"], json!(locked), "{result}");
    assert!(
        result["skipped"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("locked"),
        "{result}"
    );
    let after = drawn(board(&ws));
    for (b, a) in before.iter().zip(&after) {
        if b.layer == PcbLayerId::F_CRTYD && b.id.to_string() != locked {
            assert_eq!(a.width, mm_to_iu(0.07), "{a:?}");
        } else {
            assert_eq!(a, b);
        }
    }
    let mut with_locked = edit.clone();
    with_locked["include_locked"] = json!(true);
    let result = run(&mut ws, with_locked).unwrap();
    assert_eq!(result["skipped"], json!([]), "{result}");
    assert_eq!(ids(&result, "changed").len(), 1, "{result}");

    // By parent reference and library link, as wildcards ignoring case.
    let result = run(
        &mut ws,
        json!({"command": "edit_text_and_graphics",
               "filter": {"layer": "F.Fab", "reference": "r2", "footprint": "Resistor_SMD:*0805*"},
               "set": {"line_width": 0.09}}),
    )
    .unwrap();
    assert_eq!(result["changed"].as_array().unwrap().len(), 1, "{result}");
    let fab: Vec<i32> = drawn(board(&ws))
        .iter()
        .filter(|d| d.layer == PcbLayerId::F_FAB && d.kind == "shape")
        .map(|d| d.width)
        .collect();
    assert_eq!(
        fab.iter().filter(|w| **w == mm_to_iu(0.09)).count(),
        4,
        "{fab:?}"
    );
    let result = run(
        &mut ws,
        json!({"command": "edit_text_and_graphics",
               "filter": {"footprint": "Other:*"}, "set": {"line_width": 0.09}}),
    )
    .unwrap();
    // Board items pass the footprint filters, as in KiCad.
    assert_eq!(result["changed"].as_array().unwrap().len(), 2, "{result}");
    assert!(
        result["changed"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["kind"] == "shape"),
        "{result}"
    );
}

/// `TRIGGERS ASSERT` of the text QA board set in Arial.
fn in_arial(text: String) -> String {
    let at = text.find("(gr_text \"TRIGGERS ASSERT\"").unwrap();
    let bold = at + text[at..].find("(bold yes)").unwrap();
    let mut text = text;
    text.insert_str(bold, "(face \"Arial\")\n\t\t\t\t");
    text
}

fn fonts_installed() -> bool {
    if std::env::var_os("LEADFRAME_REQUIRE_FONTS").is_none() {
        eprintln!("skipping: set LEADFRAME_REQUIRE_FONTS to run it with the fonts CI installs");
        return false;
    }
    true
}

/// The render cache of the board text `id`.
fn text_cache(ws: &Workspace, id: &ItemId) -> Option<lf_board::RenderCache> {
    match board(ws).item(id) {
        Some(BoardItem::Text(t)) => t.text.render_cache.clone(),
        _ => panic!("{id} is not a board text"),
    }
}

/// With a font lookup, outline-font text changes with the stroke-font text beside it and is
/// laid out again in the same commit; one undo puts its old glyphs back.
#[test]
fn outline_font_text_is_laid_out_again() {
    if !fonts_installed() {
        return;
    }
    let mut ws = open_copy(
        "outline_font_text_is_laid_out_again",
        TEXT_QA,
        in_arial,
        |_| {},
    );
    ws.set_fonts(std::sync::Arc::new(lf_font::SystemFonts::new()));
    let face = drawn(board(&ws))
        .into_iter()
        .find(|d| d.what == "TRIGGERS ASSERT")
        .unwrap();
    let before = text_cache(&ws, &face.id).expect("laid out as it was read");
    let result = run(
        &mut ws,
        json!({"command": "edit_text_and_graphics",
               "filter": {"board_text": true}, "set": {"text_height": 2.0}}),
    )
    .unwrap();
    assert_eq!(result["skipped"], json!([]), "{result}");
    assert!(
        ids(&result, "changed").contains(&face.id.to_string()),
        "{result}"
    );
    assert!(result["fonts_used"]["Arial"].is_string(), "{result}");
    let after = text_cache(&ws, &face.id).expect("laid out again");
    assert_ne!(after, before);
    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert_eq!(text_cache(&ws, &face.id), Some(before.clone()));
    // A size the outline text already has changes nothing.
    let result = run(
        &mut ws,
        json!({"command": "edit_text_and_graphics",
               "filter": {"selected_items": [face.id.to_string()]},
               "set": {"text_height": 1.5}}),
    )
    .unwrap();
    assert_eq!(result["changed"], json!([]), "{result}");
    assert_eq!(text_cache(&ws, &face.id), Some(before));
    // Stroke-font text takes an outline font and is laid out in it.
    let result = run(
        &mut ws,
        json!({"command": "edit_text_and_graphics",
               "filter": {"board_text": true}, "set": {"font": "Arial"}}),
    )
    .unwrap();
    assert_eq!(result["skipped"], json!([]), "{result}");
    let changed = ids(&result, "changed");
    assert_eq!(changed.len(), 2, "{result}");
    for id in changed {
        let id = lf_board::Kiid::parse(&id).unwrap();
        assert!(text_cache(&ws, &id).is_some(), "{id}");
    }
}

/// Without a font lookup, an outline-font text whose size would change is left alone and
/// listed with a reason that names its font; the stroke-font texts beside it change.
#[test]
fn outline_font_text_is_skipped_with_a_reason() {
    let mut ws = open_copy(
        "outline_font_text_is_skipped_with_a_reason",
        TEXT_QA,
        in_arial,
        |_| {},
    );
    let before = drawn(board(&ws));
    let face = before
        .iter()
        .find(|d| d.what == "TRIGGERS ASSERT")
        .unwrap()
        .clone();
    let result = run(
        &mut ws,
        json!({"command": "edit_text_and_graphics",
               "filter": {"board_text": true}, "set": {"text_height": 2.0}}),
    )
    .unwrap();
    assert_eq!(result["skipped"].as_array().unwrap().len(), 1, "{result}");
    assert_eq!(result["skipped"][0]["id"], json!(face.id.to_string()));
    assert!(
        result["skipped"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("Arial"),
        "{result}"
    );
    let after = drawn(board(&ws));
    for (b, a) in before.iter().zip(&after) {
        if b.kind == "text" && b.what != "${REFERENCE}" && b.id != face.id {
            assert_eq!(a.size.1, mm_to_iu(2.0), "{a:?}");
        } else {
            assert_eq!(a, b);
        }
    }
    // A change that keeps the render cache, such as the layer, goes through.
    let result = run(
        &mut ws,
        json!({"command": "edit_text_and_graphics",
               "filter": {"board_text": true}, "set": {"layer": "B.Cu"}}),
    )
    .unwrap();
    assert_eq!(result["skipped"], json!([]), "{result}");
    assert_eq!(ids(&result, "changed").len(), 3, "{result}");
    // A size the outline text already has changes nothing, so it isn't skipped.
    let result = run(
        &mut ws,
        json!({"command": "edit_text_and_graphics",
               "filter": {"selected_items": [face.id.to_string()]},
               "set": {"text_height": 1.5}}),
    )
    .unwrap();
    assert_eq!(result["skipped"], json!([]), "{result}");
    assert_eq!(result["changed"], json!([]), "{result}");
    // An outline font on stroke-font text would need its glyphs laid out, in a font the
    // server can't find.
    let result = run(
        &mut ws,
        json!({"command": "edit_text_and_graphics",
               "filter": {"board_text": true}, "set": {"font": "Arial"}}),
    )
    .unwrap();
    assert_eq!(result["changed"], json!([]), "{result}");
    let skipped = ids(&result, "skipped");
    assert_eq!(skipped.len(), 2, "{result}");
    assert!(!skipped.contains(&face.id.to_string()), "{result}");
    assert!(
        result["skipped"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("Arial"),
        "{result}"
    );
}

/// A text whose file names the stroke font, as `KiCad Font` or the legacy `Default Font`, is
/// stroke text: without a font lookup it can't take an outline font either.
#[test]
fn named_stroke_font_text_cant_take_an_outline_font() {
    let named = |text: String| {
        let mut text = text;
        for (title, face) in [
            ("(gr_text \"TRIGGERS ASSERT\"", "KiCad Font"),
            ("(gr_text \"DOESN'T TRIGGER ASSERT\"", "Default Font"),
        ] {
            let at = text.find(title).unwrap();
            let bold = at + text[at..].find("(bold yes)").unwrap();
            text.insert_str(bold, &format!("(face \"{face}\")\n\t\t\t\t"));
        }
        text
    };
    let mut ws = open_copy(
        "named_stroke_font_text_cant_take_an_outline_font",
        TEXT_QA,
        named,
        |_| {},
    );
    let before = drawn(board(&ws));
    let result = run(
        &mut ws,
        json!({"command": "edit_text_and_graphics",
               "filter": {"board_text": true}, "set": {"font": "Arial"}}),
    )
    .unwrap();
    assert_eq!(result["changed"], json!([]), "{result}");
    assert_eq!(ids(&result, "skipped").len(), 3, "{result}");
    assert_eq!(drawn(board(&ws)), before);
}

/// Two edits in a batch are one revision and one undo step.
#[test]
fn edit_graphics_goes_in_a_batch() {
    let mut ws = text_qa("edit_graphics_goes_in_a_batch");
    let before = drawn(board(&ws));
    let result = run(
        &mut ws,
        json!({"command": "batch", "commands": [
            {"command": "edit_text_and_graphics",
             "filter": {"board_graphics": true}, "set": {"line_width": 0.3}},
            {"command": "edit_text_and_graphics",
             "filter": {"values": true}, "set": {"italic": true, "visible": false}},
        ]}),
    )
    .unwrap();
    assert_eq!(result["revision"], 1, "{result}");
    let after = drawn(board(&ws));
    for (b, a) in before.iter().zip(&after) {
        if b.kind == "shape" && b.layer == PcbLayerId::F_CU {
            assert_eq!(a.width, mm_to_iu(0.3), "{a:?}");
        } else if b.what == "Value" {
            assert!(a.italic, "{a:?}");
        } else {
            assert_eq!(a, b);
        }
    }
    let hidden = board(&ws).items().any(|(_, item)| {
        matches!(item, BoardItem::Field(f) if f.name() == "Value" && !f.text.text.visible)
    });
    assert!(hidden);
    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert_eq!(drawn(board(&ws)), before);
}

/// Dimensions already at the defaults stay as they are; a line width sets their line
/// thickness, and the layer defaults set it back. "Center on footprint" moves footprint text to
/// the middle of its footprint.
#[test]
fn dimensions_and_centred_text() {
    let mut ws = open_copy("dimensions_and_centred_text", "issue25680", |b| b, |_| {});
    let thickness = |ws: &Workspace| -> Vec<i32> {
        board(ws)
            .items()
            .filter_map(|(_, item)| match item {
                BoardItem::Dimension(d) => Some(d.line_thickness),
                _ => None,
            })
            .collect()
    };
    assert_eq!(thickness(&ws), vec![mm_to_iu(0.1); 6]);
    let defaults = json!({"command": "edit_text_and_graphics",
                          "filter": {"board_dimensions": true}, "set": "layer_defaults"});
    let result = run(&mut ws, defaults.clone()).unwrap();
    assert_eq!(result["changed"], json!([]), "{result}");
    let result = run(
        &mut ws,
        json!({"command": "edit_text_and_graphics",
               "filter": {"board_dimensions": true}, "set": {"line_width": 0.2}}),
    )
    .unwrap();
    assert_eq!(result["changed"].as_array().unwrap().len(), 6, "{result}");
    assert_eq!(thickness(&ws), vec![mm_to_iu(0.2); 6]);
    run(&mut ws, defaults).unwrap();
    assert_eq!(thickness(&ws), vec![mm_to_iu(0.1); 6]);

    // R1's reference moves well off the body, so the box with text and the one without have
    // different centres; KiCad centres on the one without (`GetCenter`).
    let far = |text: String| text.replacen("(at 0 -1.65 90)", "(at 0 -5 90)", 1);
    let mut ws = open_copy("dimensions_and_centred_text_qa", TEXT_QA, far, |_| {});
    let value_id = "896f005c-ce62-432a-8aa3-df96d7f8e230";
    let (fp_id, centre) = {
        let b = board(&ws);
        let (fp_id, _) = b
            .items()
            .find(|(_, item)| {
                matches!(item, BoardItem::Footprint(fp)
                    if fp.fields.iter().any(|f| f.to_string() == value_id))
            })
            .unwrap();
        let no_text = lf_board::item_box::item_box(b, fp_id, true, &|_| None).unwrap();
        (*fp_id, no_text.center())
    };
    let result = run(
        &mut ws,
        json!({"command": "edit_text_and_graphics",
               "filter": {"values": true, "selected_items": ["R1"]},
               "set": {"center_on_footprint": true}}),
    )
    .unwrap();
    assert_eq!(result["changed"].as_array().unwrap().len(), 1, "{result}");
    let b = board(&ws);
    let Some(BoardItem::Footprint(fp)) = b.item(&fp_id) else {
        panic!("R1")
    };
    let value = b
        .items()
        .find_map(|(id, item)| match item {
            BoardItem::Field(f) if id.to_string() == value_id => {
                Some(f.text.fp_text_pos(&fp.transform))
            }
            _ => None,
        })
        .unwrap();
    assert_eq!(value, centre);
}

/// KiCad's `IsLocked()`: a locked footprint's fields and drawings aren't locked through it,
/// but a drawing locked itself is.
#[test]
fn locks_follow_kicad() {
    let mut ws = text_qa("locks_follow_kicad");
    let before = drawn(board(&ws));
    let silk: Vec<&Drawn> = before
        .iter()
        .filter(|d| d.layer == PcbLayerId::F_SILKS && d.kind == "shape")
        .collect();
    let locked_line = silk[0].id.to_string();
    run(
        &mut ws,
        json!({"command": "set_properties", "ids": ["R1", "R2", locked_line],
               "properties": {"Locked": true}}),
    )
    .unwrap();
    let result = run(
        &mut ws,
        json!({"command": "edit_text_and_graphics",
               "filter": {"layer": "F.SilkS"}, "set": "layer_defaults"}),
    )
    .unwrap();
    assert_eq!(result["skipped"].as_array().unwrap().len(), 1, "{result}");
    assert_eq!(result["skipped"][0]["id"], json!(locked_line), "{result}");
    for (b, a) in before.iter().zip(&drawn(board(&ws))) {
        if b.id.to_string() == locked_line {
            assert_eq!(a, b);
        } else if b.what == "Reference" {
            assert_eq!(a.thickness, mm_to_iu(0.1), "{a:?}");
        } else if b.layer == PcbLayerId::F_SILKS {
            assert_eq!(a.width, mm_to_iu(0.1), "{a:?}");
        }
    }
}
