// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! KiCad's Board Setup dialog shows what Leadframe set. For each check in
//! `corpus/setup-checks`, Leadframe sets the page on a copy of the check's board and saves, and
//! the save must be the `board.kicad_pcb` and `board.kicad_pro` that KiCad's board editor
//! opened when `cargo xtask kicad-refs --only setup-checks` ran. Then what KiCad showed on the
//! page (`shown.txt`) must be what was set, and the files KiCad saved after OK
//! (`resaved.kicad_pcb`, `resaved.kicad_pro`) must be Leadframe's. A check whose KiCad output
//! isn't there yet is skipped with a message, unless `LEADFRAME_REQUIRE_ORACLE` is set. The test
//! needs no KiCad: kicad-refs commits what it read.

use std::fs;

use lf_conformance::setup_checks::{self, SetupCheck};
use lf_conformance::workspace_root;

fn required() -> bool {
    std::env::var("LEADFRAME_REQUIRE_ORACLE").is_ok_and(|v| !v.is_empty() && v != "0")
}

/// The check's file `file`, or `None` when kicad-refs hasn't written it.
fn kicad_output(check: &SetupCheck, file: &str) -> Option<String> {
    let path = workspace_root()
        .join("corpus/setup-checks")
        .join(&check.name)
        .join(file);
    fs::read_to_string(path).ok()
}

#[test]
fn kicad_s_board_setup_shows_what_leadframe_set() {
    let root = workspace_root();
    let checks = setup_checks::load_checks(&root.join("corpus")).expect("reading the checks");
    assert!(!checks.is_empty(), "corpus/setup-checks holds no checks");
    // Every page Leadframe offers has a check.
    let pages: Vec<&str> = checks
        .iter()
        .flat_map(|c| &c.leadframe)
        .filter_map(|c| c.get("page").and_then(|p| p.as_str()))
        .collect();
    for page in lf_api::setup::PAGES.iter().map(|p| p.name) {
        assert!(
            checks.iter().any(|c| c.name == page) && pages.contains(&page),
            "no check sets the page {page:?}: add corpus/setup-checks/{page}"
        );
    }

    let mut failures = Vec::new();
    let mut skipped = Vec::new();
    for check in &checks {
        let name = &check.name;
        let mut wanted = Vec::new();
        if check.read {
            wanted.push(setup_checks::SHOWN);
        }
        if check.resave {
            wanted.extend([setup_checks::RESAVED_BOARD, setup_checks::RESAVED_PROJECT]);
        }
        wanted.extend([setup_checks::BOARD, setup_checks::PROJECT]);
        let missing: Vec<&str> = wanted
            .iter()
            .copied()
            .filter(|f| kicad_output(check, f).is_none())
            .collect();
        if !missing.is_empty() {
            assert!(
                !required(),
                "{name}: KiCad's output {missing:?} isn't there and LEADFRAME_REQUIRE_ORACLE is \
                 set; run `cargo xtask kicad-refs --only setup-checks/{name}`"
            );
            skipped.push(name.as_str());
            continue;
        }
        let read = |file: &str| kicad_output(check, file).expect("checked above");

        // KiCad must have opened what Leadframe writes now.
        let (board, project) = match setup_checks::leadframe_files(&root, check) {
            Ok(files) => files,
            Err(e) => {
                failures.push(format!("{name}: {e:#}"));
                continue;
            }
        };
        if board != read(setup_checks::BOARD) || project != read(setup_checks::PROJECT) {
            failures.push(format!(
                "{name}: Leadframe's save is no longer the board KiCad opened; run `cargo xtask \
                 kicad-refs --only setup-checks/{name}` to show KiCad the new one"
            ));
            continue;
        }
        if check.read {
            let shown = setup_checks::parse_shown(&read(setup_checks::SHOWN))
                .unwrap_or_else(|e| panic!("{name}: {e:#}"));
            if let Err(errors) = setup_checks::check_shown(check, &shown) {
                failures.extend(errors.into_iter().map(|e| format!("{name}: {e}")));
            }
        }
        if check.resave {
            let resaved = setup_checks::check_resaved(
                &board,
                &project,
                &read(setup_checks::RESAVED_BOARD),
                &read(setup_checks::RESAVED_PROJECT),
            );
            if let Err(errors) = resaved {
                failures.extend(errors.into_iter().map(|e| format!("{name}: {e}")));
            }
        }
    }
    if !skipped.is_empty() {
        println!(
            "skipped, as KiCad hasn't read them: {}; run `cargo xtask kicad-refs --only \
             setup-checks`",
            skipped.join(", ")
        );
    }
    assert!(
        failures.is_empty(),
        "KiCad's Board Setup doesn't show what Leadframe set:\n{}",
        failures.join("\n")
    );
}
