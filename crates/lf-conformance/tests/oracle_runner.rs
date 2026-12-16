// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Proves the oracle runner's plumbing with a fake kicad-cli, without KiCad installed.

use std::fs;
use std::path::Path;

use lf_conformance::Entry;
use lf_conformance::oracle;

#[test]
fn runner_copies_upgrades_stores_by_hash_and_records_version() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let cli = fixtures.join("fake-kicad-cli.sh");
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/oracle-runner-test");
    fs::remove_dir_all(&root).ok();
    fs::create_dir_all(root.join("boards")).unwrap();
    let board = "(kicad_pcb (version 20261031) (generator \"x\"))\n";
    fs::write(root.join("boards/a.kicad_pcb"), board).unwrap();
    let entry = Entry {
        path: "boards/a.kicad_pcb".into(),
        tier: 1,
        version: 20261031,
        current_format: true,
        source: "test".into(),
    };

    let summary = oracle::run(&root, &[&entry], &cli).unwrap();
    assert_eq!(summary.generated, 1);

    let stored = oracle::expected_path(&root, board.as_bytes());
    assert_eq!(fs::read_to_string(&stored).unwrap(), board);
    let record = fs::read_to_string(root.join("target/oracle/oracle.toml")).unwrap();
    assert!(record.contains("fake-kicad-cli 0.0.0"), "{record}");

    let again = oracle::run(&root, &[&entry], &cli).unwrap();
    assert_eq!((again.generated, again.cached), (0, 1));
    fs::remove_dir_all(&root).ok();
}

#[test]
fn runner_reports_a_failing_cli() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp/oracle-runner-missing");
    fs::create_dir_all(&root).unwrap();
    let err = oracle::run(&root, &[], Path::new("/nonexistent/kicad-cli")).unwrap_err();
    assert!(err.contains("version"), "{err}");
    fs::remove_dir_all(&root).ok();
}
