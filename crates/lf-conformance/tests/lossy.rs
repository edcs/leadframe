// Ported from KiCad: none (Leadframe's own conformance gate)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The check that decides, when a board is opened, whether saving it would lose data.

use std::collections::BTreeMap;
use std::sync::Mutex;

use lf_conformance::manifest::workspace_root;
use lf_conformance::{Allowlist, Manifest};

/// The file version KiCad 6.0 wrote (`SEXPR_BOARD_FILE_VERSION` then). A board older than this
/// can hold nodes the board model has no type for.
const FIRST_KICAD_6_FORMAT: u32 = 20211014;

/// Every corpus board the writer can save (it reads, and one from KiCad 6.0 on holds no raw
/// node) is
/// one the lossy check lets save, unless it is listed under `[lossy_refused]` in
/// `corpus/allowlist.toml` with the reason. A listed board that the check starts to accept
/// fails too, so the list stays exact.
#[test]
fn lossy_check_refuses_only_listed_boards() {
    let root = workspace_root();
    let manifest = Manifest::load(&root).unwrap();
    let listed = Allowlist::load(&root).unwrap().lossy_refused;
    let entries: Vec<_> = manifest.boards.iter().collect();
    let next = Mutex::new(0usize);
    let refused = Mutex::new(BTreeMap::new());
    let checked = Mutex::new(0usize);
    let unreadable = Mutex::new(Vec::new());
    // A few boards at a time: the largest take a couple of gigabytes each in a debug build.
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                loop {
                    let i = {
                        let mut n = next.lock().unwrap();
                        *n += 1;
                        *n - 1
                    };
                    let Some(entry) = entries.get(i) else { break };
                    let text = std::fs::read_to_string(root.join(&entry.path)).unwrap();
                    let board = match lf_pcb_io::read_board(&text) {
                        Ok(board) => board,
                        Err(e) => {
                            unreadable
                                .lock()
                                .unwrap()
                                .push(format!("{}: cannot read: {e}", entry.path));
                            continue;
                        }
                    };
                    drop(text);
                    // Only a board from before KiCad 6.0 can hold nodes the model doesn't type.
                    if entry.version < FIRST_KICAD_6_FORMAT && board.raw_node_count() > 0 {
                        continue;
                    }
                    *checked.lock().unwrap() += 1;
                    if let Some(reason) = lf_api::document::lossy_reason(&board) {
                        refused.lock().unwrap().insert(entry.path.clone(), reason);
                    }
                }
            });
        }
    });
    let refused = refused.into_inner().unwrap();
    println!(
        "lossy check: {} boards checked, {} refused",
        checked.into_inner().unwrap(),
        refused.len()
    );
    let mut problems = unreadable.into_inner().unwrap();
    for (path, reason) in &refused {
        if !listed.contains_key(path) {
            problems.push(format!("{path}: refused but not listed: {reason}"));
        }
    }
    for path in listed.keys() {
        if !refused.contains_key(path) {
            problems.push(format!("{path}: listed but now accepted; remove it"));
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
