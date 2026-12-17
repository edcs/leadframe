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
