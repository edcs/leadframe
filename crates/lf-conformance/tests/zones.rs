// Ported from KiCad: none (checks the board model's zones against kicad-cli's output)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The zones of every corpus board, board and footprint, as the reader and writer give them,
//! against the zones in the oracle's output for the same file. Other families can still differ
//! in a board, so only the zone blocks are compared, in file order.

use lf_conformance::manifest::workspace_root;
use lf_conformance::{Manifest, oracle};

/// The zone blocks of a KiCad-formatted board: those on the board (one tab deep) and those in a
/// footprint (two tabs deep), each with the text from `(zone` to its closing parenthesis.
fn zone_blocks(text: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut current: Option<(String, String)> = None;
    for line in text.lines() {
        if let Some((close, block)) = &mut current {
            block.push_str(line);
            block.push('\n');
            if line == close {
                blocks.push(std::mem::take(block));
                current = None;
            }
        } else if line == "\t(zone" || line == "\t\t(zone" {
            let indent = &line[..line.len() - "(zone".len()];
            current = Some((format!("{indent})"), format!("{line}\n")));
        }
    }
    blocks
}

/// True when the block has a direct `uuid` child.
fn has_uuid(block: &str) -> bool {
    let indent: String = block
        .lines()
        .next()
        .map(|l| l.chars().take_while(|c| *c == '\t').collect())
        .unwrap_or_default();
    let prefix = format!("{indent}\t(uuid ");
    block.lines().any(|l| l.starts_with(&prefix))
}

/// A block without its direct `uuid` line: KiCad makes up a UUID for a zone that has none.
fn without_uuid(block: &str) -> String {
    let indent: String = block
        .lines()
        .next()
        .map(|l| l.chars().take_while(|c| *c == '\t').collect())
        .unwrap_or_default();
    let prefix = format!("{indent}\t(uuid ");
    block
        .lines()
        .filter(|l| !l.starts_with(&prefix))
        .map(|l| format!("{l}\n"))
        .collect()
}

#[test]
fn zones_match_the_oracle() {
    let root = workspace_root();
    let manifest = Manifest::load(&root).unwrap();
    let (mut checked, mut zones, mut skipped) = (0, 0, 0);
    let mut failures = Vec::new();
    for entry in manifest.current_format() {
        let input = std::fs::read(root.join(&entry.path)).unwrap();
        let Some(expected) = oracle::expected_text(&root, &input).unwrap() else {
            skipped += 1;
            continue;
        };
        let text = String::from_utf8_lossy(&input).into_owned();
        let board = match lf_pcb_io::read_board(&text) {
            Ok(b) => b,
            Err(e) => {
                failures.push(format!("{}: {e}", entry.path));
                continue;
            }
        };
        let actual = match lf_pcb_io::write_board(&board) {
            Ok(t) => t,
            Err(e) => {
                failures.push(format!("{}: {e}", entry.path));
                continue;
            }
        };
        let (ours, theirs) = (zone_blocks(&actual), zone_blocks(&expected));
        // KiCad makes up a UUID for each zone the input gave none, and for those alone.
        let mut unnumbered = zone_blocks(&text).iter().filter(|b| !has_uuid(b)).count();
        checked += 1;
        zones += theirs.len();
        if ours.len() != theirs.len() {
            failures.push(format!(
                "{}: {} zone(s), the oracle has {}",
                entry.path,
                ours.len(),
                theirs.len()
            ));
            continue;
        }
        for (i, (a, b)) in ours.iter().zip(&theirs).enumerate() {
            // A zone the input gave no UUID gets one from KiCad that nothing can reproduce.
            let mut same = a == b;
            if !same && unnumbered > 0 && !has_uuid(a) && *a == without_uuid(b) {
                unnumbered -= 1;
                same = true;
            }
            if !same {
                let line = a
                    .lines()
                    .zip(b.lines())
                    .position(|(x, y)| x != y)
                    .unwrap_or(0);
                failures.push(format!(
                    "{}: zone {i} differs at line {}: ours {:?}, the oracle's {:?}",
                    entry.path,
                    line + 1,
                    a.lines().nth(line),
                    b.lines().nth(line)
                ));
                break;
            }
        }
    }
    oracle::check_skips(skipped, oracle::require_oracle_from_env()).unwrap();
    println!("zones: {zones} zone(s) in {checked} board(s) compared");
    assert!(zones > 0, "no zone was compared");
    assert!(
        failures.is_empty(),
        "{} board(s) differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
