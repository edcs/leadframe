// Ported from KiCad: none (Leadframe's own conformance gate)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! How much of each corpus board the model still keeps as raw S-expressions.

use std::collections::BTreeMap;

use lf_conformance::manifest::workspace_root;
use lf_conformance::pending::{Difference, check_pending};
use lf_conformance::{Allowlist, Manifest, oracle};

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

/// A board saved before KiCad 10.0's final format, with every item family typed, is written in
/// the current format, and KiCad's own re-save of that output changes nothing. That shows the
/// writer's upgrade of an old file is already what KiCad 11 would save. Boards that still hold
/// raw nodes are left out: the raw text of an old file is not in the current format. The
/// oracle's re-save is cached under the hash of our output, as the oracle runner does.
///
/// Every covered board differs today, so each is listed under `[resave_pending]` in
/// `corpus/allowlist.toml` with its class, as under `[conversion_pending]`. The test fails
/// when a listed board starts to match and when an unlisted one differs.
#[test]
fn old_format_boards_resave_cleanly() {
    let root = workspace_root();
    let manifest = Manifest::load(&root).unwrap();
    let cli = oracle::find_cli_from_env();
    let (mut checked, mut skipped, mut with_raw) = (0, 0, 0);
    let mut failures = Vec::new();
    let mut observed = BTreeMap::new();
    let pending = Allowlist::load(&root).unwrap().resave_pending;
    for entry in manifest.boards.iter().filter(|e| !e.current_format) {
        let text = std::fs::read_to_string(root.join(&entry.path)).unwrap();
        let Ok(board) = lf_pcb_io::read_board(&text) else {
            with_raw += 1;
            continue;
        };
        if board.raw_node_count() > 0 {
            with_raw += 1;
            continue;
        }
        let ours = match lf_pcb_io::write_board(&board) {
            Ok(t) => t,
            Err(e) => {
                failures.push(format!("{}: cannot write: {e}", entry.path));
                continue;
            }
        };
        let theirs = match (oracle::expected_text(&root, ours.as_bytes()).unwrap(), &cli) {
            (Some(t), _) => t,
            (None, None) => {
                skipped += 1;
                continue;
            }
            (None, Some(cli)) => match oracle::upgrade_bytes(&root, ours.as_bytes(), cli) {
                Ok(t) => t,
                Err(e) => {
                    failures.push(format!("{}: {e}", entry.path));
                    continue;
                }
            },
        };
        checked += 1;
        let difference = (ours != theirs).then(|| {
            let line = ours
                .lines()
                .zip(theirs.lines())
                .position(|(a, b)| a != b)
                .unwrap_or_else(|| ours.lines().count().min(theirs.lines().count()));
            Difference::at(&theirs, line + 1, &ours)
        });
        observed.insert(entry.path.clone(), difference);
    }
    let matching = observed.values().filter(|d| d.is_none()).count();
    println!(
        "old-format boards: {checked} checked, {matching} re-saved identically, {} listed in resave_pending, {with_raw} left out as unreadable or with raw nodes, {skipped} skipped",
        checked - matching
    );
    oracle::check_skips(skipped, oracle::require_oracle_from_env()).unwrap();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    if skipped == 0 {
        if let Err(e) = check_pending("resave_pending", &pending, &observed) {
            panic!("{e}");
        }
    }
}
