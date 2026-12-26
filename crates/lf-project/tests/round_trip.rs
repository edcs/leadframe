// Ported from KiCad: none (Leadframe's conformance check against the project oracle)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Every project in the set reads and writes back as KiCad's own resave writes it, and is
//! rewritten by a save that changes nothing exactly when KiCad rewrites it.
//!
//! The project oracle (`cargo xtask project-oracle`) caches KiCad's forced resave of each
//! project, the tree KiCad stores. A project with no cached resave is a skip, and
//! `LEADFRAME_REQUIRE_ORACLE` turns skips into a failure.

use std::path::Path;

use lf_conformance::oracle::{REQUIRE_ORACLE_VAR, require_oracle_from_env};
use lf_conformance::project::{expected_project, project_set};
use lf_conformance::workspace_root;
use lf_project::ProjectFile;

/// The projects KiCad's plain `SaveDocument`, with no edit, leaves alone (the project oracle's
/// measurement); it rewrites every other project in the set. Of these, only
/// `multichannel_mixer` and `padvia` equal their forced resave: KiCad doesn't count the other
/// projects' migrations as a change.
const LEFT_ALONE: &[&str] = &[
    "vendor/kicad/demos/multichannel/multichannel_mixer.kicad_pro",
    "vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pro",
    "vendor/kicad/qa/data/pcbnew/api_kitchen_sink.kicad_pro",
    "vendor/kicad/qa/data/pcbnew/issue24900/TestProject.kicad_pro",
    "vendor/kicad/qa/data/pcbnew/issue25265.kicad_pro",
    "vendor/kicad/qa/data/pcbnew/issue25303.kicad_pro",
    "vendor/kicad/qa/data/pcbnew/odbpp/two_board_islands.kicad_pro",
    "vendor/kicad/qa/data/pcbnew/padvia.kicad_pro",
    "vendor/kicad/qa/data/pcbnew/stitch_fp_rulearea.kicad_pro",
    "corpus/edits/net-class-add/after.kicad_pro",
    "corpus/edits/net-class-default-track-width/after.kicad_pro",
    "corpus/edits/net-class-demo-add/after.kicad_pro",
    "corpus/edits/net-class-demo-default-track-width/after.kicad_pro",
    "corpus/edits/net-class-demo-pattern-add/after.kicad_pro",
    "corpus/edits/net-class-pattern-add/after.kicad_pro",
    "corpus/edits/setup-component-classes/after.kicad_pro",
    "corpus/edits/setup-defaults/after.kicad_pro",
    "corpus/edits/setup-drill-chart/after.kicad_pro",
    "corpus/edits/setup-finish/after.kicad_pro",
    "corpus/edits/setup-formatting/after.kicad_pro",
    "corpus/edits/setup-layers-2/after.kicad_pro",
    "corpus/edits/setup-layers-4/after.kicad_pro",
    "corpus/edits/setup-layers-rename/after.kicad_pro",
    "corpus/edits/setup-layers-stackup-2/after.kicad_pro",
    "corpus/edits/setup-layers-stackup-4/after.kicad_pro",
    "corpus/edits/setup-mask-paste/after.kicad_pro",
    "corpus/edits/setup-microvia-stacks/after.kicad_pro",
    "corpus/edits/setup-new-board-4/after.kicad_pro",
    "corpus/edits/setup-sizes/after.kicad_pro",
    "corpus/edits/setup-stackup/after.kicad_pro",
    "corpus/edits/text-variable-add/after.kicad_pro",
];

/// Projects whose board holds net classes or design settings in the pre-KiCad 6 form. KiCad
/// moves them into the project when the board is loaded with it, so these are compared through
/// the document's load and save (lf-api's `project_save` and `board_setup` tests) rather than
/// here.
const BOARD_SETTINGS: &[&str] = &[
    "vendor/kicad/qa/data/pcbnew/issue18839.kicad_pro",
    "vendor/kicad/qa/data/pcbnew/line_ending_drc/line_ending_drc_fail.kicad_pro",
    "vendor/kicad/qa/data/pcbnew/line_ending_drc/line_ending_drc_pass.kicad_pro",
    "vendor/kicad/qa/data/pcbnew/line_ending_zone_flood/line_ending_zone_flood.kicad_pro",
    "corpus/edits/old-board-migrated.kicad_pro",
    "corpus/edits/old-board-setup.kicad_pro",
];

fn relative(path: &Path) -> String {
    path.strip_prefix(workspace_root())
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// The first line where `a` and `b` differ, for a message.
fn first_difference(a: &str, b: &str) -> String {
    for (n, (x, y)) in a.lines().zip(b.lines()).enumerate() {
        if x != y {
            return format!("line {}: wrote {x:?}, KiCad wrote {y:?}", n + 1);
        }
    }
    format!(
        "one is a prefix of the other ({} and {} lines)",
        a.lines().count(),
        b.lines().count()
    )
}

#[test]
fn the_left_alone_list_names_projects_in_the_set() {
    let set: Vec<String> = project_set().iter().map(|p| relative(p)).collect();
    for path in LEFT_ALONE.iter().chain(BOARD_SETTINGS) {
        assert!(
            set.iter().any(|p| p == path),
            "{path} isn't in the project set"
        );
    }
}

#[test]
fn every_cached_project_round_trips() {
    let require = require_oracle_from_env();
    let mut failures = Vec::new();
    let mut compared = 0;
    let mut skipped = Vec::new();

    for path in project_set() {
        let name = relative(&path);
        if BOARD_SETTINGS.contains(&name.as_str()) {
            println!(
                "{name}: compared through lf-api's document: its board's own settings move into the project"
            );
            continue;
        }
        let Some(expected) = expected_project(&path) else {
            skipped.push(name);
            continue;
        };
        let expected = String::from_utf8(expected).expect("KiCad writes UTF-8");
        let text = std::fs::read_to_string(&path).unwrap();
        let file_name = path.file_name().unwrap().to_string_lossy().into_owned();
        let project = match ProjectFile::parse(&text, &file_name) {
            Ok(p) => p,
            Err(e) => {
                failures.push(format!("{name}: {}", e.message));
                continue;
            }
        };
        compared += 1;

        let written = project.to_text();
        if written != expected {
            failures.push(format!("{name}: {}", first_difference(&written, &expected)));
        }

        // A plain save writes when KiCad counts a change and the bytes differ from the file.
        let rewritten = project.needs_write() && written != text;
        let kicad_rewrites = !LEFT_ALONE.contains(&name.as_str());
        if rewritten != kicad_rewrites {
            failures.push(format!(
                "{name}: a save that changes nothing {} the project, KiCad's {}",
                if rewritten { "rewrites" } else { "leaves" },
                if kicad_rewrites {
                    "rewrites it"
                } else {
                    "leaves it"
                },
            ));
        }
    }

    for name in &skipped {
        println!("{name}: skipped: no cached resave; run `cargo xtask project-oracle`");
    }
    assert!(
        failures.is_empty(),
        "{} of {compared} projects differ from KiCad:\n{}",
        failures.len(),
        failures.join("\n")
    );
    assert!(
        !(require && !skipped.is_empty()),
        "{} project(s) have no cached resave and {REQUIRE_ORACLE_VAR} is set",
        skipped.len()
    );
    assert!(
        compared > 0 || !skipped.is_empty(),
        "no project was compared, though none was skipped"
    );
}
