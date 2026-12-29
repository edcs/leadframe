// Ported from KiCad: none (a timing test for Leadframe's edit path)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! In a release build, moving one footprint of VCU118 through the command layer, which commits
//! it to the history (the generated tables are refreshed after it) and updates the query index,
//! must take a median of under 5 ms. A scan of every item in either step costs most of that
//! on this board. Setting one property of one item must take a median of under 50 ms, and adding
//! one track through `add_items`, deleting one through `delete_items`, and deleting one pad and
//! undoing that, under 5 ms, also for a pad of U1, the board's largest footprint with 2104
//! pads. Turning U1 must take a median of under 50 ms, as must changing the text of an
//! outline-font text on the Jetson AGX Thor baseboard, laid out again in its font (with
//! `LEADFRAME_REQUIRE_FONTS` set, as it needs Lato), and building a freshly read board's indices
//! under 200 ms. A search of KiCad's stock footprint library, once it is read, must take a
//! median of under 100 ms. Run them with `cargo test --release -p lf-api --test perf --
//! --ignored`.

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};
use std::time::Instant;

use lf_api::{Command, Envelope, Workspace};
use lf_board::BoardItem;
use lf_commit::Origin;
use serde_json::json;

const CEILING_MS: f64 = 5.0;
const NAME: &str = "8851_HW-U1-VCU118_REV2-0_071417";

fn origin() -> Origin {
    Origin::Agent {
        client: "perf".into(),
    }
}

/// A scratch directory, removed when dropped, so the test leaves no board copy behind whether
/// it passes or fails.
struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A copy of VCU118 with its project in `target/tmp/lf-api/<name>`, opened, with its query index
/// built, and the scratch directory that removes the copy when dropped. The scratch is declared
/// before the workspace by the caller, so it is dropped after it.
fn opened_vcu118(name: &str) -> (Scratch, Workspace) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let scratch = Scratch(dir.clone());
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0");
    for ext in ["kicad_pcb", "kicad_pro"] {
        std::fs::copy(
            src.join(format!("{NAME}.{ext}")),
            dir.join(format!("{NAME}.{ext}")),
        )
        .unwrap();
    }
    let mut ws = Workspace::new(&dir);
    let open = Command::OpenBoard {
        path: format!("{NAME}.kicad_pcb"),
    };
    ws.execute(Envelope::new(open), origin()).unwrap();
    // The first query waits for the index, so the edits below update it.
    let find: Command = serde_json::from_value(
        json!({"command": "find_items", "kinds": ["footprint"], "limit": 1}),
    )
    .unwrap();
    ws.execute(Envelope::new(find), origin()).unwrap();
    (scratch, ws)
}

const PROPERTY_CEILING_MS: f64 = 50.0;

/// The median time of 50 `set_properties` calls that change one property of `id`, each undone
/// before the next. Only the set is timed.
fn median_set_ms(ws: &mut Workspace, id: &str, property: &str, value: f64) -> f64 {
    let set: Command = serde_json::from_value(json!({
        "command": "set_properties",
        "ids": [id],
        "properties": {property: value},
    }))
    .unwrap();
    let mut times = Vec::new();
    // One warm-up, then 50.
    for _ in 0..51 {
        let start = Instant::now();
        let (result, _) = ws.execute(Envelope::new(set.clone()), origin()).unwrap();
        times.push(start.elapsed().as_secs_f64() * 1000.0);
        assert!(
            !result["changed"].as_array().unwrap().is_empty(),
            "{result}"
        );
        ws.execute(Envelope::new(Command::Undo), origin()).unwrap();
    }
    let mut times = times.split_off(1);
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

/// Setting one property of one item of VCU118, by UUID and by `REF.PAD`, takes a median of
/// under 50 ms: the call stages only the item, and finds a pad without looking at every item.
#[test]
#[ignore = "a timing test: run it in a release build"]
fn set_property_vcu118() {
    let (_scratch, mut ws) = opened_vcu118("perf-set-property");
    let board = &ws.documents()[0].board;
    let (track, width) = board
        .items()
        .find_map(|(id, item)| match item {
            BoardItem::Track(t) => Some((id.to_string(), f64::from(t.width) / 1e6)),
            _ => None,
        })
        .unwrap();
    // A pad whose footprint's reference and whose number are each one of a kind, and that
    // KiCad's pad checks pass, as some of this imported board's holes don't.
    let reference = |fp: &lf_board::Footprint| lf_api::view::field_text(board, fp, "Reference");
    let mut counts = std::collections::HashMap::new();
    for (_, item) in board.items() {
        if let BoardItem::Footprint(fp) = item {
            *counts.entry(reference(fp)).or_insert(0) += 1;
        }
    }
    let (pad_ref, size) = board
        .items()
        .find_map(|(_, item)| {
            let BoardItem::Footprint(fp) = item else {
                return None;
            };
            let name = reference(fp);
            if name.is_empty() || counts[&name] != 1 {
                return None;
            }
            let pads: Vec<(&lf_board::ItemId, &lf_board::Pad)> = fp
                .pads
                .iter()
                .filter_map(|p| match board.item(p) {
                    Some(BoardItem::Pad(pad)) => Some((p, &**pad)),
                    _ => None,
                })
                .collect();
            let (first_id, first) = *pads.first()?;
            let unique = pads
                .iter()
                .filter(|(_, p)| p.number == first.number)
                .count()
                == 1;
            let item = board.item(first_id)?;
            let unique = unique && lf_props::check_pad(board, first_id, item).is_ok();
            (unique && !first.number.is_empty()).then(|| {
                let size = first.padstack.size(lf_board::PcbLayerId::F_CU).x;
                (format!("{name}.{}", first.number), f64::from(size) / 1e6)
            })
        })
        .unwrap();

    let by_uuid = median_set_ms(&mut ws, &track, "Width", width + 0.05);
    println!("VCU118 set_properties on a track by UUID: {by_uuid:.3} ms median");
    let by_ref = median_set_ms(&mut ws, &pad_ref, "Size X", size + 0.05);
    println!("VCU118 set_properties on {pad_ref} by REF.PAD: {by_ref:.3} ms median");
    for (what, median) in [("a track by UUID", by_uuid), ("a pad by REF.PAD", by_ref)] {
        assert!(
            median < PROPERTY_CEILING_MS,
            "setting a property of {what} took a median of {median:.3} ms, over \
             {PROPERTY_CEILING_MS} ms"
        );
    }
}

#[test]
#[ignore = "a timing test: run it in a release build"]
fn vcu118_footprint_move_commit_time() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/lf-api/perf");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // Declared before the workspace, so it is dropped after it.
    let _scratch = Scratch(dir.clone());
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0");
    for ext in ["kicad_pcb", "kicad_pro"] {
        std::fs::copy(
            src.join(format!("{NAME}.{ext}")),
            dir.join(format!("{NAME}.{ext}")),
        )
        .unwrap();
    }
    let mut ws = Workspace::new(&dir);
    let open = Command::OpenBoard {
        path: format!("{NAME}.kicad_pcb"),
    };
    ws.execute(Envelope::new(open), origin()).unwrap();

    // The first query waits for the index, so the moves below update it.
    let find: Command = serde_json::from_value(
        json!({"command": "find_items", "kinds": ["footprint"], "limit": 1}),
    )
    .unwrap();
    ws.execute(Envelope::new(find), origin()).unwrap();

    let footprints: Vec<(String, f64, f64)> = ws.documents()[0]
        .board
        .items()
        .filter_map(|(id, item)| match item {
            BoardItem::Footprint(fp) => {
                let at = fp.position();
                Some((id.to_string(), f64::from(at.x) / 1e6, f64::from(at.y) / 1e6))
            }
            _ => None,
        })
        .take(31)
        .collect();
    assert!(footprints.len() > 30, "VCU118 has many footprints");

    let mut times = Vec::new();
    for (id, x, y) in &footprints {
        let command = Command::MoveFootprint {
            id: id.clone(),
            x: *x,
            y: y + 0.5,
        };
        let start = Instant::now();
        ws.execute(Envelope::new(command), origin()).unwrap();
        times.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    // The first move is a warm-up.
    let mut times = times.split_off(1);
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    println!("VCU118 footprint move, commit and index: {median:.3} ms median");
    assert!(
        median < CEILING_MS,
        "a footprint move took a median of {median:.3} ms, over {CEILING_MS} ms"
    );
}

/// Committing one new track to VCU118, with the connectivity following it as the command layer
/// does, and undoing it, must take a median of under the move limit. Adding and removing check
/// owners and members through the board's indices, not by looking at every item. This drives
/// the history and the engine directly, as `Document` does.
#[test]
#[ignore = "a timing test: run it in a release build"]
fn add_and_delete_one_item_vcu118() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/{NAME}.kicad_pcb"
    ));
    let mut board = lf_pcb_io::read_board(&std::fs::read_to_string(path).unwrap()).unwrap();
    let (mut connectivity, _) = lf_connectivity::Connectivity::load_on(&mut board, 1);
    let mut history = lf_commit::History::default();
    let (_, existing) = board
        .items()
        .find(|(_, item)| matches!(item, BoardItem::Track(_)))
        .unwrap();
    let track = existing.clone();

    let mut times = Vec::new();
    for n in 0..31u8 {
        let id = lf_board::Kiid::from_bytes([0xE7, n, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1]);
        assert!(board.item(&id).is_none());
        let mut item = track.clone();
        item.set_file_uuid(Some(id));
        let start = Instant::now();
        history
            .commit_with(
                &mut board,
                lf_commit::Commit::add(vec![(id, item)]),
                |board, ids| {
                    connectivity.commit(board, ids);
                    Vec::new()
                },
            )
            .unwrap();
        let undone = history.undo(&mut board).unwrap();
        let ids: Vec<_> = undone.changes.iter().map(|c| c.id).collect();
        connectivity.update(&board, &ids);
        times.push(start.elapsed().as_secs_f64() * 1000.0);
        assert!(board.item(&id).is_none());
    }
    // The first add is a warm-up.
    let mut times = times.split_off(1);
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    println!("VCU118 add and undo of one track: {median:.3} ms median");
    assert!(
        median < CEILING_MS,
        "adding and undoing one track took a median of {median:.3} ms, over {CEILING_MS} ms"
    );
}

/// Adding one track to VCU118 through `add_items`, as an agent sends it, takes a median of
/// under the move limit: the call reads one item and commits it, with no look at every item.
#[test]
#[ignore = "a timing test: run it in a release build"]
fn add_items_one_track_vcu118() {
    let (_scratch, mut ws) = opened_vcu118("perf-add-items");
    let add: Command = serde_json::from_value(json!({
        "command": "add_items",
        "items": [{"sexpr": "(segment (start 10 10) (end 20 10) (width 0.2) (layer \"F.Cu\") \
                             (uuid \"0a1ce213-315a-410d-b535-00fcd4bfc037\"))"}],
    }))
    .unwrap();
    let mut times = Vec::new();
    // One warm-up, then 50.
    for _ in 0..51 {
        let start = Instant::now();
        let (result, _) = ws.execute(Envelope::new(add.clone()), origin()).unwrap();
        times.push(start.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(result["added"].as_array().unwrap().len(), 1, "{result}");
        ws.execute(Envelope::new(Command::Undo), origin()).unwrap();
    }
    let mut times = times.split_off(1);
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    println!("VCU118 add_items of one track: {median:.3} ms median");
    assert!(
        median < CEILING_MS,
        "adding one track took a median of {median:.3} ms, over {CEILING_MS} ms"
    );
}

/// Deleting one track of VCU118 through `delete_items`, as an agent sends it, takes a median of
/// under the move limit. Each round adds the track through `add_items` and times only the
/// delete.
#[test]
#[ignore = "a timing test: run it in a release build"]
fn delete_items_one_track_vcu118() {
    let (_scratch, mut ws) = opened_vcu118("perf-delete-items");
    let add: Command = serde_json::from_value(json!({
        "command": "add_items",
        "items": [{"sexpr": "(segment (start 10 10) (end 20 10) (width 0.2) (layer \"F.Cu\") \
                             (uuid \"0a1ce213-315a-410d-b535-00fcd4bfc037\"))"}],
    }))
    .unwrap();
    let mut times = Vec::new();
    // One warm-up, then 50.
    for _ in 0..51 {
        let (added, _) = ws.execute(Envelope::new(add.clone()), origin()).unwrap();
        let id = added["added"][0].as_str().unwrap().to_string();
        let delete: Command =
            serde_json::from_value(json!({"command": "delete_items", "ids": [id]})).unwrap();
        let start = Instant::now();
        let (result, _) = ws.execute(Envelope::new(delete), origin()).unwrap();
        times.push(start.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(result["changed"][0]["deleted"], true, "{result}");
    }
    let mut times = times.split_off(1);
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    println!("VCU118 delete_items of one track: {median:.3} ms median");
    assert!(
        median < CEILING_MS,
        "deleting one track took a median of {median:.3} ms, over {CEILING_MS} ms"
    );
}

/// Deleting one pad of VCU118 through `delete_items`, by `REF.PAD`, and undoing it, each take a
/// median of under the move limit: the pad leaves its footprint, and comes back, without the
/// query index working out the whole visit order again.
#[test]
#[ignore = "a timing test: run it in a release build"]
fn delete_items_one_pad_vcu118() {
    let (_scratch, mut ws) = opened_vcu118("perf-delete-pad");
    let nets: Command =
        serde_json::from_value(json!({"command": "list_nets", "net": "GND"})).unwrap();
    let (gnd, _) = ws.execute(Envelope::new(nets), origin()).unwrap();
    let refs: Vec<String> = gnd["nets"][0]["pad_refs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r.as_str().unwrap().to_string())
        .collect();
    // A pad from the middle of the list, as a footprint's other pads sit on either side of it;
    // the first after it that can be deleted.
    let delete = |pad: &str| -> Command {
        serde_json::from_value(json!({"command": "delete_items", "ids": [pad]})).unwrap()
    };
    let pad = refs[refs.len() / 2..]
        .iter()
        .find(|pad| {
            let ok = ws.execute(Envelope::new(delete(pad)), origin()).is_ok();
            if ok {
                ws.execute(Envelope::new(Command::Undo), origin()).unwrap();
            }
            ok
        })
        .expect("a pad on GND that can be deleted")
        .clone();
    let mut deletes = Vec::new();
    let mut undos = Vec::new();
    // One warm-up, then 50.
    for _ in 0..51 {
        let start = Instant::now();
        let (result, _) = ws.execute(Envelope::new(delete(&pad)), origin()).unwrap();
        deletes.push(start.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(result["changed"][0]["kind"], "footprint", "{result}");
        let start = Instant::now();
        ws.execute(Envelope::new(Command::Undo), origin()).unwrap();
        undos.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    let median = |times: &mut Vec<f64>| {
        let mut times = times.split_off(1);
        times.sort_by(f64::total_cmp);
        times[times.len() / 2]
    };
    let (delete, undo) = (median(&mut deletes), median(&mut undos));
    println!("VCU118 delete_items of one pad ({pad}): {delete:.3} ms median, undo {undo:.3} ms");
    assert!(
        delete < CEILING_MS,
        "deleting one pad took a median of {delete:.3} ms, over {CEILING_MS} ms"
    );
    assert!(
        undo < CEILING_MS,
        "undoing a pad's delete took a median of {undo:.3} ms, over {CEILING_MS} ms"
    );
}

/// Building the owner, member and reference indices of a freshly read VCU118 takes under
/// 200 ms. The limit is the slowest GitHub runner seen, 134.7 ms, plus half: runners vary by a
/// third from run to run, where leto takes about 70 ms.
#[test]
#[ignore = "a timing test: run it in a release build"]
fn board_index_build_vcu118() {
    const INDEX_CEILING_MS: f64 = 200.0;
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!(
        "../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/{NAME}.kicad_pcb"
    ));
    let board = lf_pcb_io::read_board(&std::fs::read_to_string(path).unwrap()).unwrap();
    let start = Instant::now();
    board.index();
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    println!("VCU118 board index build: {ms:.3} ms");
    assert!(
        ms < INDEX_CEILING_MS,
        "building VCU118's indices took {ms:.3} ms, over {INDEX_CEILING_MS} ms"
    );
}

/// Turning U1 of VCU118, a footprint of 2104 pads, through `set_properties` takes a median of
/// under 50 ms, as the call turns the footprint and its children.
#[test]
#[ignore = "a timing test: run it in a release build"]
fn set_orientation_large_footprint_vcu118() {
    let (_scratch, mut ws) = opened_vcu118("perf-set-orientation");
    let mut times = Vec::new();
    // One warm-up, then 50, alternating between two angles so each call is a real change (U1
    // already sits at 0 or 90 degrees).
    for n in 0..51 {
        let angle = if n % 2 == 0 { 33.0 } else { 66.0 };
        let set: Command = serde_json::from_value(json!({
            "command": "set_properties",
            "ids": ["U1"],
            "properties": {"Orientation": angle},
        }))
        .unwrap();
        let start = Instant::now();
        let (result, _) = ws.execute(Envelope::new(set), origin()).unwrap();
        times.push(start.elapsed().as_secs_f64() * 1000.0);
        assert!(
            !result["changed"].as_array().unwrap().is_empty(),
            "{result}"
        );
    }
    let mut times = times.split_off(1);
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    println!("VCU118 set_properties Orientation on U1: {median:.3} ms median");
    assert!(
        median < PROPERTY_CEILING_MS,
        "turning U1 took a median of {median:.3} ms, over {PROPERTY_CEILING_MS} ms"
    );
}

/// Changing the text of a board text in Lato on the Jetson AGX Thor baseboard through
/// `set_properties`, which lays it out again in the font the system's lookup finds, takes a
/// median of under 50 ms.
#[test]
#[ignore = "a timing test: run it in a release build"]
fn set_properties_text_on_an_outline_font_item() {
    if std::env::var_os("LEADFRAME_REQUIRE_FONTS").is_none() {
        eprintln!("skipping: set LEADFRAME_REQUIRE_FONTS to run it with the fonts CI installs");
        return;
    }
    const JETSON: &str = "jetson-agx-thor-baseboard";
    let dir =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/lf-api/perf-outline-text");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let _scratch = Scratch(dir.clone());
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos")
        .join(JETSON);
    for ext in ["kicad_pcb", "kicad_pro"] {
        std::fs::copy(
            src.join(format!("{JETSON}.{ext}")),
            dir.join(format!("{JETSON}.{ext}")),
        )
        .unwrap();
    }
    let mut ws = Workspace::new(&dir);
    ws.set_fonts(std::sync::Arc::new(lf_font::SystemFonts::new()));
    let open = Command::OpenBoard {
        path: format!("{JETSON}.kicad_pcb"),
    };
    ws.execute(Envelope::new(open), origin()).unwrap();
    let (id, text) = ws.documents()[0]
        .board
        .items()
        .find_map(|(id, item)| match item {
            BoardItem::Text(t) if t.text.attributes.font_name == "Lato" => {
                Some((id.to_string(), t.text.text.clone()))
            }
            _ => None,
        })
        .expect("a board text in Lato");
    let mut times = Vec::new();
    // One warm-up, then 50, alternating between two texts so each call is a real change.
    for n in 0..51 {
        let value = if n % 2 == 0 {
            format!("{text} A")
        } else {
            format!("{text} B")
        };
        let set: Command = serde_json::from_value(json!({
            "command": "set_properties",
            "ids": [id],
            "properties": {"Text": value},
        }))
        .unwrap();
        let start = Instant::now();
        let (result, _) = ws.execute(Envelope::new(set), origin()).unwrap();
        times.push(start.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(result["fonts_used"]["Lato"], "Lato", "{result}");
    }
    let mut times = times.split_off(1);
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    println!("Jetson set_properties Text on a Lato text: {median:.3} ms median");
    assert!(
        median < PROPERTY_CEILING_MS,
        "changing an outline-font text took a median of {median:.3} ms, over \
         {PROPERTY_CEILING_MS} ms"
    );
}

/// Deleting one pad of U1, VCU118's largest footprint with 2104 pads, through `delete_items`, and
/// undoing it, each take a median of under the move limit: the change costs the pad, not every
/// pad of its footprint.
#[test]
#[ignore = "a timing test: run it in a release build"]
fn delete_items_one_pad_of_a_large_footprint_vcu118() {
    let (_scratch, mut ws) = opened_vcu118("perf-delete-large-pad");
    let delete: Command =
        serde_json::from_value(json!({"command": "delete_items", "ids": ["U1.A3"]})).unwrap();
    let mut deletes = Vec::new();
    let mut undos = Vec::new();
    // One warm-up, then 50.
    for _ in 0..51 {
        let start = Instant::now();
        let (result, _) = ws.execute(Envelope::new(delete.clone()), origin()).unwrap();
        deletes.push(start.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(result["changed"][0]["kind"], "footprint", "{result}");
        let start = Instant::now();
        ws.execute(Envelope::new(Command::Undo), origin()).unwrap();
        undos.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    let median = |times: &mut Vec<f64>| {
        let mut times = times.split_off(1);
        times.sort_by(f64::total_cmp);
        times[times.len() / 2]
    };
    let (delete, undo) = (median(&mut deletes), median(&mut undos));
    println!("VCU118 delete_items of U1.A3: {delete:.3} ms median, undo {undo:.3} ms");
    assert!(
        delete < CEILING_MS,
        "deleting a pad of U1 took a median of {delete:.3} ms, over {CEILING_MS} ms"
    );
    assert!(
        undo < CEILING_MS,
        "undoing a pad's delete on U1 took a median of {undo:.3} ms, over {CEILING_MS} ms"
    );
}

const PASTE_CEILING_MS: f64 = 1000.0;

/// Pasting 1000 items of VCU118 (100 footprints and 900 tracks and vias), copied with
/// `copy_items`, takes a median of at most 1 s through `paste`.
#[test]
#[ignore = "a timing test: run it in a release build"]
fn paste_1000_items_vcu118() {
    let (_scratch, mut ws) = opened_vcu118("perf-paste");
    let board = &ws.documents()[0].board;
    let (mut footprints, mut copper) = (Vec::new(), Vec::new());
    for child in &board.children {
        let lf_board::BoardChild::Item(id) = child else {
            continue;
        };
        match board.item(id) {
            Some(BoardItem::Footprint(_)) if footprints.len() < 100 => {
                footprints.push(id.to_string());
            }
            Some(BoardItem::Track(_) | BoardItem::Via(_)) if copper.len() < 900 => {
                copper.push(id.to_string());
            }
            _ => {}
        }
    }
    let ids: Vec<String> = footprints.into_iter().chain(copper).collect();
    assert_eq!(ids.len(), 1000);
    let copy: Command =
        serde_json::from_value(json!({"command": "copy_items", "ids": ids})).unwrap();
    let (result, _) = ws.execute(Envelope::new(copy), origin()).unwrap();
    let text = result["text"].as_str().unwrap().to_string();
    let paste: Command =
        serde_json::from_value(json!({"command": "paste", "text": text, "x": 300, "y": 300}))
            .unwrap();
    let mut times = Vec::new();
    // One warm-up, then 7, each undone.
    for _ in 0..8 {
        let start = Instant::now();
        let (result, _) = ws.execute(Envelope::new(paste.clone()), origin()).unwrap();
        times.push(start.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(result["added"].as_array().unwrap().len(), 1000);
        ws.execute(Envelope::new(Command::Undo), origin()).unwrap();
    }
    let mut times = times.split_off(1);
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    println!("VCU118 paste of 1000 items: {median:.3} ms median");
    assert!(
        median <= PASTE_CEILING_MS,
        "pasting 1000 items took a median of {median:.3} ms, over {PASTE_CEILING_MS} ms"
    );
}

const SEARCH_CEILING_MS: f64 = 100.0;

/// KiCad's own footprint library on this machine, when it is installed there.
const STOCK_FOOTPRINTS: &str = "/usr/share/kicad-nightly/footprints";
const STOCK_TEMPLATE: &str = "/usr/share/kicad-nightly/template";

/// A search over the whole stock library, once it is read, takes a median of under 100 ms
/// through `search_footprints`, over twenty queries. The first search reads the library; its
/// time is printed, with no limit.
#[test]
#[ignore = "a timing test: run it in a release build"]
fn search_over_the_stock_library() {
    if !Path::new(STOCK_FOOTPRINTS).is_dir()
        || !Path::new(STOCK_TEMPLATE).join("fp-lib-table").is_file()
    {
        println!("skipped: KiCad's stock library isn't at {STOCK_FOOTPRINTS}");
        return;
    }
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/lf-api/perf-search");
    let _ = std::fs::remove_dir_all(&dir);
    // An empty settings directory, so the global table is KiCad's first-run one, which names
    // the stock table.
    std::fs::create_dir_all(dir.join("settings")).unwrap();
    let _scratch = Scratch(dir.clone());
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for ext in ["kicad_pcb", "kicad_pro"] {
        std::fs::copy(
            src.join(format!("nets.{ext}")),
            dir.join(format!("nets.{ext}")),
        )
        .unwrap();
    }
    let mut ws = Workspace::new(&dir);
    ws.set_libraries(std::sync::Arc::new(lf_library::Libraries::new(
        lf_library::LibraryConfig {
            settings_dir: Some(dir.join("settings")),
            install_footprint_dir: Some(PathBuf::from(STOCK_FOOTPRINTS)),
            template_dir: Some(PathBuf::from(STOCK_TEMPLATE)),
            env: Default::default(),
            notice: None,
        },
    )));
    let open = Command::OpenBoard {
        path: "nets.kicad_pcb".into(),
    };
    ws.execute(Envelope::new(open), origin()).unwrap();

    let search = |query: &str| -> Command {
        serde_json::from_value(json!({"command": "search_footprints", "query": query})).unwrap()
    };
    let start = Instant::now();
    let (all, _) = ws.execute(Envelope::new(search("")), origin()).unwrap();
    let cold = start.elapsed().as_secs_f64() * 1000.0;
    let total = all["total"].as_u64().unwrap();
    assert!(total > 10_000, "the stock library has {total} footprints");
    println!("stock library: {total} footprints, read by the first search in {cold:.0} ms");

    let queries = [
        "0603",
        "R_0805",
        "SOIC-8",
        "pinheader 2x05",
        "usb c",
        "LED",
        "QFN-32 5x5",
        "crystal",
        "TO-220",
        "SOT-23",
        "",
        "C_0402_1005Metric",
        "Resistor_SMD:R_1206_3216Metric",
        "tssop*20",
        "/^r_0[0-9]{3}_/",
        "pins>=40",
        "mounting hole m3",
        "connector jst ph",
        "bga 0.8",
        "testpoint",
    ];
    let mut times = Vec::new();
    for query in queries {
        let start = Instant::now();
        ws.execute(Envelope::new(search(query)), origin()).unwrap();
        times.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    times.sort_by(f64::total_cmp);
    let median = times[times.len() / 2];
    println!(
        "stock library search: {median:.3} ms median, {:.3} ms slowest",
        times[times.len() - 1]
    );
    assert!(
        median < SEARCH_CEILING_MS,
        "a search took a median of {median:.3} ms, over {SEARCH_CEILING_MS} ms"
    );
}
