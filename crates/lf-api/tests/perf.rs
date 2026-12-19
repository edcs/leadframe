// Ported from KiCad: none (a timing test for Leadframe's edit path)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! In a release build, moving one footprint of VCU118 through the command layer, which commits
//! it to the history (the generated tables are refreshed after it) and updates the query index,
//! must take a median of under 5 ms. A scan of every item in either step costs most of that
//! on this board. Run it with `cargo test --release -p lf-api --test perf -- --ignored`.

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
/// owners and members through the board's indices, not by looking at every item. No command
/// adds items yet, so this drives the history and the engine as `Document` does.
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
