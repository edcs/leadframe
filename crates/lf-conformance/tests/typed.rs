// Ported from KiCad: none (Leadframe's own conformance gate)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! How much of each corpus board the model still keeps as raw S-expressions.

use std::collections::BTreeMap;

use lf_conformance::Manifest;
use lf_conformance::manifest::workspace_root;

/// Every board in tiers 1 and 2 reads with no raw node left, so every item family is typed.
/// Tier 2 is the kicad-yaml examples, which `cargo xtask corpus` builds into `target/` when
/// kicad-yaml is next to the workspace; without it the tier is empty and skipped. Run with
/// `--ignored` to print what is left.
#[test]
#[ignore = "raw heads remain: generated, embedded_fonts, dimension, constraint, group, point, embedded_files, image, table, barcode, drill_map, drill_chart, target"]
fn demos_fully_typed() {
    let root = workspace_root();
    let mut boards = Manifest::load(&root).unwrap().boards;
    let tier2 = Manifest::load_tier2(&root).unwrap();
    if tier2.boards.is_empty() {
        println!("tier 2 skipped: no kicad-yaml boards built (run `cargo xtask corpus`)");
    }
    boards.extend(tier2.boards);
    let mut heads: BTreeMap<String, usize> = BTreeMap::new();
    let mut untyped_boards = Vec::new();
    for entry in boards.iter().filter(|e| e.tier == 1 || e.tier == 2) {
        let text = std::fs::read_to_string(root.join(&entry.path)).unwrap();
        match lf_pcb_io::read_board(&text) {
            Err(e) => untyped_boards.push(format!("{}: cannot read: {e}", entry.path)),
            Ok(board) => {
                assert_eq!(board.raw_node_count(), board.raw_node_heads().len());
                let found = board.raw_node_heads();
                if !found.is_empty() {
                    untyped_boards.push(format!("{}: {} raw node(s)", entry.path, found.len()));
                }
                for head in found {
                    *heads.entry(head).or_default() += 1;
                }
            }
        }
    }
    if !heads.is_empty() || !untyped_boards.is_empty() {
        println!("{}", untyped_boards.join("\n"));
        println!("raw nodes left, by head:");
        for (head, n) in &heads {
            println!("  {head}: {n}");
        }
    }
    assert!(
        untyped_boards.is_empty(),
        "{} board(s) are not fully typed; see `cargo xtask census`",
        untyped_boards.len()
    );
}
