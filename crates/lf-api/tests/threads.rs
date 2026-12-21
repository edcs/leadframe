// Ported from KiCad: none (Leadframe's work shared between threads)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Edits to a large footprint spread their work over threads: the query index, the engine, the
//! change set's text and the stale-zone search. On wasm32 it all runs on one thread. These tests
//! make the same edits to U1 of VCU118 on one thread and on four, and compare what they leave.

#![cfg(not(target_arch = "wasm32"))]

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Mutex;

use lf_api::{Command, Document, Envelope};
use lf_commit::Origin;
use serde_json::{Value, json};

/// The thread count is global to the process, so these tests take turns.
static TURNS: Mutex<()> = Mutex::new(());

const NAME: &str = "8851_HW-U1-VCU118_REV2-0_071417";

/// What the edits leave after each step.
struct Run {
    doc: Document,
    /// The change set of each step, as it goes to clients.
    sets: Vec<Value>,
    /// The stale zones after each step.
    stale: Vec<BTreeSet<String>>,
}

/// A zone over the whole board, put in the file, on every copper layer, for the edits to leave stale.
const ZONE: &str = r#"(zone (net 0) (net_name "") (layers "*.Cu") (uuid "00000000-0000-0000-0000-00000000aaaa") (hatch edge 0.5)
    (connect_pads (clearance 0.5)) (min_thickness 0.25)
    (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5))
    (polygon (pts (xy -500 -500) (xy 1500 -500) (xy 1500 1500) (xy -500 1500))))"#;

fn open(threads: usize, dir: &str) -> Run {
    lf_board::threads::force_threads(threads);
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-threads")
        .join(dir);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::copy(
        source.join(format!("{NAME}.kicad_pro")),
        dir.join(format!("{NAME}.kicad_pro")),
    )
    .unwrap();
    // The zone goes in the file, so that it has the same ID in every run.
    let mut text = std::fs::read_to_string(source.join(format!("{NAME}.kicad_pcb"))).unwrap();
    let end = text.rfind(')').unwrap();
    text.insert_str(end, ZONE);
    std::fs::write(dir.join(format!("{NAME}.kicad_pcb")), text).unwrap();
    let doc = Document::open(&dir.join(format!("{NAME}.kicad_pcb")), NAME.into()).unwrap();
    Run {
        doc,
        sets: Vec::new(),
        stale: Vec::new(),
    }
}

fn step(run: &mut Run, threads: usize, command: Value) {
    lf_board::threads::force_threads(threads);
    // Each step's marks stand alone.
    run.doc.stale_zones.clear();
    let command: Command = serde_json::from_value(command).unwrap();
    let (_, set) = run
        .doc
        .execute(
            Envelope::new(command),
            Origin::Agent {
                client: "test".into(),
            },
        )
        .unwrap();
    run.doc.refresh_unconnected();
    run.sets.push(serde_json::to_value(set).unwrap());
    run.stale.push(
        run.doc
            .stale_zones
            .iter()
            .map(|id| id.to_string())
            .collect(),
    );
}

/// The edits: turn U1, delete one of its pads, undo and redo each.
const EDITS: [&str; 7] = ["turn", "delete", "undo", "undo", "redo", "redo", "undo"];

fn edit(run: &mut Run, threads: usize, what: &str) {
    let command = match what {
        "turn" => json!({
            "command": "set_properties", "ids": ["U1"], "properties": {"Orientation": 33}
        }),
        "delete" => json!({"command": "delete_items", "ids": ["U1.A3"]}),
        other => json!({ "command": other }),
    };
    step(run, threads, command);
}

/// Makes the edits on one thread and on four, step by step, calling `compare` after each.
fn both(compare: impl Fn(&str, &Run, &Run)) {
    let _turn = TURNS.lock().unwrap_or_else(|e| e.into_inner());
    let mut one = open(1, "one");
    let mut four = open(4, "four");
    compare("opened", &one, &four);
    for what in EDITS {
        edit(&mut one, 1, what);
        edit(&mut four, 4, what);
        compare(what, &one, &four);
    }
    lf_board::threads::force_threads(0);
}

/// The stale-zone search that runs beside the index marks the zones the serial search does.
#[test]
fn the_threaded_stale_zone_search_marks_what_the_serial_one_does() {
    let marked = std::cell::Cell::new(0);
    both(|what, one, four| {
        assert_eq!(
            one.stale.last(),
            four.stale.last(),
            "stale zones after {what}"
        );
        marked.set(marked.get() + one.stale.last().map_or(0, |s| s.len()));
    });
    assert!(
        marked.get() > 0,
        "no step left a zone stale, so this checks nothing"
    );
}

/// With one thread, as wasm32 has, the index, the engine, the change sets and the stale zones
/// are those four threads give.
#[test]
fn one_thread_and_four_leave_the_same_index_engine_text_and_zones() {
    both(|what, one, four| {
        let (a, b) = (&one.doc, &four.doc);
        let differences = a.inspector().differences(b.inspector());
        assert!(
            differences.is_empty(),
            "query index after {what}: {differences:?}"
        );
        assert!(
            a.connectivity() == b.connectivity(),
            "connectivity after {what}"
        );
        assert_eq!(one.sets.last(), four.sets.last(), "change set after {what}");
        assert_eq!(
            one.stale.last(),
            four.stale.last(),
            "stale zones after {what}"
        );
    });
}
