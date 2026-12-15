// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

use lf_conformance::manifest::workspace_root;
use lf_conformance::{
    Manifest, Outcome, check_board, check_self_roundtrip, format_failure, oracle, raw_writer,
};

fn manifest() -> Manifest {
    Manifest::load(&workspace_root()).expect("corpus/manifest.toml (run `cargo xtask corpus`)")
}

/// Fails with a report for every board that isn't a pass or an allowlisted failure.
fn assert_all(results: Vec<(lf_conformance::Entry, Outcome)>) {
    let failures: Vec<String> = results
        .iter()
        .filter(|(_, o)| matches!(o, Outcome::Fail { .. }))
        .map(|(e, o)| format_failure(e, o))
        .collect();
    assert!(
        failures.is_empty(),
        "{} board(s) differ:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

#[test]
fn manifest_has_current_format_boards() {
    assert!(manifest().current_format().count() > 0);
}

#[test]
fn raw_self_roundtrip_current_format() {
    let results = manifest()
        .current_format()
        .map(|e| (e.clone(), check_self_roundtrip(e, &raw_writer)))
        .collect();
    assert_all(results);
}

#[test]
fn raw_roundtrip_matches_oracle() {
    let root = workspace_root();
    let manifest = manifest();
    let mut results = Vec::new();
    let mut skipped = 0;
    for entry in manifest.current_format() {
        let input = std::fs::read(root.join(&entry.path)).unwrap();
        if !oracle::expected_path(&root, &input).exists() {
            skipped += 1;
            continue;
        }
        results.push((entry.clone(), check_board(entry, &raw_writer)));
    }
    if skipped > 0 {
        println!(
            "skipped {skipped} board(s) with no oracle output; run `cargo xtask oracle` with kicad-cli installed"
        );
    }
    assert_all(results);
}
