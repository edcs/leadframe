// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The reference edits in `corpus/edits`: each pair's Leadframe commands, run on KiCad's
//! `before`, must save KiCad's `after` byte for byte. KiCad isn't needed; `cargo xtask
//! kicad-refs` made the files.
//!
//! A pair with no Leadframe commands is one whose edit has no command yet. Those are listed in
//! [`REPLAYED_ON_THE_BOARD`] and replayed on the board model by a test of their own; any other
//! pair must replay here.

use lf_conformance::edits::{Compare, Driver, EditPair, Step, check_pair, load_pairs};
use lf_conformance::manifest::workspace_root;
use lf_conformance::scratch::scratch_dir;

/// The pairs without Leadframe commands, and the test that replays each.
const REPLAYED_ON_THE_BOARD: &[(&str, &str)] = &[
    ("flip-image", "flip_image_pairs"),
    ("flip-image-footprint", "flip_image_pairs"),
    ("flip-image-left-right", "flip_image_pairs"),
];

#[test]
fn every_pair_replays() {
    let corpus = workspace_root().join("corpus");
    let edits = corpus.join("edits");
    let pairs = load_pairs(&corpus).expect("corpus/edits");
    assert!(!pairs.is_empty(), "no pairs in {}", edits.display());
    let failures: Vec<String> = pairs
        .iter()
        .filter(|pair| {
            let elsewhere = REPLAYED_ON_THE_BOARD
                .iter()
                .any(|(name, _)| *name == pair.name);
            // A listed pair that gains commands replays here instead.
            assert!(
                !elsewhere || pair.leadframe.is_empty(),
                "{} has `leadframe` commands now: take it out of REPLAYED_ON_THE_BOARD",
                pair.name
            );
            !elsewhere
        })
        .filter_map(|pair| check_pair(&edits.join(&pair.name), pair).err())
        .map(|mismatch| mismatch.to_string())
        .collect();
    assert!(
        failures.is_empty(),
        "{} of {} pair(s) differ:\n{}",
        failures.len(),
        pairs.len(),
        failures.join("\n")
    );
}

#[test]
fn a_wrong_after_fails() {
    let corpus = workspace_root().join("corpus");
    let edits = corpus.join("edits");
    let mut pair = load_pairs(&corpus)
        .unwrap()
        .into_iter()
        .find(|p| p.name == "move-footprint")
        .expect("the move-footprint pair");
    let dir = scratch_dir("edit-pair-wrong");
    for file in ["before.kicad_pcb", "after.kicad_pcb"] {
        std::fs::copy(edits.join(&pair.name).join(file), dir.join(file)).unwrap();
    }
    pair.leadframe[0]["x"] = serde_json::json!(121.0);
    let mismatch = check_pair(&dir, &pair).expect_err("a different move must not match");
    assert_eq!(mismatch.pair, "move-footprint");
    // The replay ran: the boards differ where the footprint sits.
    assert!(
        mismatch.detail.contains("first difference") && mismatch.detail.contains("footprint"),
        "{mismatch}"
    );
}

/// The GUI pairs that edit the board but name no `action` step: a GUI pair exists to run one of
/// the board editor's actions, which the headless server refuses.
fn without_actions(pairs: &[EditPair]) -> Vec<String> {
    pairs
        .iter()
        .filter(|p| p.driver == Driver::Gui && p.compare == Compare::Board)
        .filter(|p| {
            !p.kicad
                .iter()
                .any(|step| matches!(Step::of(step), Ok(Step::Action(_))))
        })
        .map(|p| p.name.clone())
        .collect()
}

#[test]
fn gui_pairs_name_their_actions() {
    let corpus = workspace_root().join("corpus");
    let pairs = load_pairs(&corpus).expect("corpus/edits");
    assert!(
        pairs.iter().any(|p| p.driver == Driver::Gui),
        "no pair is made with the GUI editor"
    );
    let missing = without_actions(&pairs);
    assert!(
        missing.is_empty(),
        "GUI pair(s) with no `action` step: {missing:?}"
    );

    // The check itself: a GUI pair that only selects is caught.
    let mut pair = pairs
        .iter()
        .find(|p| p.driver == Driver::Gui)
        .cloned()
        .unwrap();
    pair.kicad
        .retain(|step| !matches!(Step::of(step), Ok(Step::Action(_))));
    assert_eq!(without_actions(&[pair.clone()]), [pair.name]);
}
