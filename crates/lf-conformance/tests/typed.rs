// Ported from KiCad: none (Leadframe's own conformance gate)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! How much of each corpus board the model still keeps as raw S-expressions.

mod spread;

use std::collections::BTreeMap;

use lf_conformance::manifest::workspace_root;
use lf_conformance::pending::{Kind, Observation, check_pending};
use lf_conformance::resave_cache::adopt_matching_caches;
use lf_conformance::{Allowlist, Manifest, oracle};
use lf_font::SystemFonts;
use spread::spread_expecting;

/// Every board in tiers 1 and 2 reads with no raw node left, so every item family is typed.
/// Tier 2 is the kicad-yaml examples, which `cargo xtask corpus` builds into `target/` when
/// kicad-yaml is next to the workspace; without it the tier is empty and skipped. A failure lists what is left.
#[test]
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
/// the current format, and KiCad's own re-save of that output changes nothing but the nets it
/// spreads as it loads a board, which must be the ones Leadframe spreads, as many as
/// `[nets_reassigned]` says and none on a board that isn't there. That shows the
/// writer's upgrade of an old file is already what KiCad 11 would save. Every old-format board
/// must read with no raw nodes (the raw text of an old file is not in the current format), so
/// one that stops doing so fails the test. The
/// oracle's re-save is cached under the hash of our output, as the oracle runner does.
///
/// KiCad lays outline-font text out again in the installed fonts as it saves, so the board's
/// outline-font text is laid out again with the system's fonts before it is compared, and a
/// `render_cache` that fills KiCad's shape to within the text-shape tolerance counts as
/// equal: KiCad's bytes take its place, since KiCad fractures glyph holes and Leadframe
/// doesn't. Fonts depend on the machine, so boards with outline-font text are checked only
/// with `LEADFRAME_REQUIRE_FONTS` set, and skipped with a message otherwise.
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
    let allowlist = Allowlist::load(&root).unwrap();
    let (pending, reassigned) = (allowlist.resave_pending, allowlist.nets_reassigned);
    // Fonts depend on the machine: without `LEADFRAME_REQUIRE_FONTS`, boards with outline-font
    // text are skipped rather than laid out in whatever fonts this machine has.
    let fonts = std::env::var_os("LEADFRAME_REQUIRE_FONTS").map(|_| SystemFonts::new());
    let mut font_skipped = 0;
    let no_variables = BTreeMap::new();
    for path in reassigned.keys() {
        let old = |e: &lf_conformance::Entry| e.path == *path && !e.current_format;
        assert!(
            manifest.boards.iter().any(old),
            "[nets_reassigned] lists {path}, which is not an old-format board of the corpus"
        );
    }
    for entry in manifest.boards.iter().filter(|e| !e.current_format) {
        let text = std::fs::read_to_string(root.join(&entry.path)).unwrap();
        if fonts.is_none() && text.contains("(face \"") {
            eprintln!(
                "skipping {}: it has outline-font text; set LEADFRAME_REQUIRE_FONTS to check it \
                 with the fonts CI installs",
                entry.path
            );
            font_skipped += 1;
            continue;
        }
        // Every old-format board reads, fully typed: one that stops doing so fails here
        // rather than dropping out of the gate.
        let mut board = match lf_pcb_io::read_board(&text) {
            Ok(board) => board,
            Err(e) => {
                with_raw += 1;
                failures.push(format!("{}: cannot read: {e}", entry.path));
                continue;
            }
        };
        if board.raw_node_count() > 0 {
            with_raw += 1;
            failures.push(format!(
                "{}: keeps raw nodes: {:?}",
                entry.path,
                board.raw_node_heads()
            ));
            continue;
        }
        // KiCad is given the file's own nets, so that it has to spread them too.
        let given = match lf_pcb_io::write_board(&board) {
            Ok(t) => t,
            Err(e) => {
                failures.push(format!("{}: cannot write: {e}", entry.path));
                continue;
            }
        };
        let expected = reassigned.get(&entry.path).map_or(0, |r| r.count);
        if let Err(e) = spread_expecting(&mut board, expected) {
            failures.push(format!("{}: {e}", entry.path));
            continue;
        }
        // KiCad lays outline-font text out again as it saves, so Leadframe does too, as
        // it does when it reads a board with a font lookup.
        let laid_out = fonts.as_ref().map_or(0, |fonts| {
            board
                .relayout_outline_text(fonts, |b, p| p.resolved_text(b, &no_variables))
                .laid_out
        });
        let ours = if expected == 0 && laid_out == 0 {
            given.clone()
        } else {
            lf_pcb_io::write_board(&board).unwrap()
        };
        let theirs = match (
            oracle::expected_text(&root, given.as_bytes()).unwrap(),
            &cli,
        ) {
            (Some(t), _) => t,
            (None, None) => {
                skipped += 1;
                continue;
            }
            (None, Some(cli)) => match oracle::upgrade_bytes(&root, given.as_bytes(), cli) {
                Ok(t) => t,
                Err(e) => {
                    failures.push(format!("{}: {e}", entry.path));
                    continue;
                }
            },
        };
        checked += 1;
        // Glyph caches are compared by shape: one that fills KiCad's shape takes KiCad's bytes.
        let ours = adopt_matching_caches(&theirs, &ours);
        observed.insert(
            entry.path.clone(),
            Observation::observe(&theirs, &ours, &text, board.raw_node_heads()),
        );
    }
    let count = |kind| observed.values().filter(|o| o.kind == kind).count();
    println!(
        "old-format boards: {checked} checked, {} re-saved identically, {} identical but for UUIDs KiCad made up, {} differ, {with_raw} unreadable or with raw nodes, {skipped} skipped, {font_skipped} skipped for their fonts",
        count(Kind::Match),
        count(Kind::InventedUuidsOnly),
        count(Kind::Differs)
    );
    oracle::check_skips(skipped, oracle::require_oracle_from_env()).unwrap();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    if skipped == 0
        && font_skipped == 0
        && let Err(e) = check_pending("resave_pending", &pending, &observed)
    {
        panic!("{e}");
    }
}
