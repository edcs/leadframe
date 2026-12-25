// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The reference edits in `corpus/edits`: each pair's Leadframe commands, run on KiCad's
//! `before`, must save KiCad's `after` byte for byte. KiCad isn't needed; `cargo xtask
//! kicad-refs` made the files.

use lf_conformance::edits::{Compare, Driver, EditPair, Step, check_pair, load_pairs};
use lf_conformance::manifest::workspace_root;
use lf_conformance::scratch::scratch_dir;

#[test]
fn every_pair_replays() {
    let corpus = workspace_root().join("corpus");
    let edits = corpus.join("edits");
    let pairs = load_pairs(&corpus).expect("corpus/edits");
    assert!(!pairs.is_empty(), "no pairs in {}", edits.display());
    let failures: Vec<String> = pairs
        .iter()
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

/// A pending pair is skipped while its command doesn't exist, and fails once it does.
#[test]
fn a_pending_pair_waits_for_its_command() {
    let corpus = workspace_root().join("corpus");
    let edits = corpus.join("edits");
    let mut pair = load_pairs(&corpus)
        .unwrap()
        .into_iter()
        .find(|p| p.name == "text-variable-add")
        .expect("the text-variable-add pair");
    let dir = edits.join(&pair.name);
    pair.pending = Some("no_such_command".into());
    assert!(check_pair(&dir, &pair).is_ok());
    pair.pending = Some("open_board".into());
    let mismatch = check_pair(&dir, &pair).expect_err("a command that exists isn't pending");
    assert!(
        mismatch.detail.contains("`open_board`, which exists now"),
        "{mismatch}"
    );
}

/// A project pair compares the project Leadframe saves with KiCad's `after.kicad_pro`, as well
/// as the board. Here `move-footprint` runs with a project KiCad wrote itself, which a save
/// leaves as it is, as KiCad's does: it holds what KiCad would write.
#[test]
fn a_project_pair_compares_the_saved_project() {
    let corpus = workspace_root().join("corpus");
    let edits = corpus.join("edits");
    let mut pair = load_pairs(&corpus)
        .unwrap()
        .into_iter()
        .find(|p| p.name == "move-footprint")
        .expect("the move-footprint pair");
    pair.compare = Compare::Project;
    let project = std::fs::read_to_string(edits.join("text-variable-add/after.kicad_pro")).unwrap();
    let dir = scratch_dir("edit-pair-project");
    for file in ["before.kicad_pcb", "after.kicad_pcb"] {
        std::fs::copy(edits.join(&pair.name).join(file), dir.join(file)).unwrap();
    }
    std::fs::write(dir.join("before.kicad_pro"), &project).unwrap();
    std::fs::write(dir.join("after.kicad_pro"), &project).unwrap();
    check_pair(&dir, &pair).unwrap();
    // The replay worked on copies: the pair's own `before` is untouched.
    assert_eq!(
        std::fs::read_to_string(dir.join("before.kicad_pro")).unwrap(),
        project
    );

    let other = project.replace("\"REV\": \"A\"", "\"REV\": \"B\"");
    assert_ne!(other, project);
    std::fs::write(dir.join("after.kicad_pro"), other).unwrap();
    let mismatch = check_pair(&dir, &pair).expect_err("another project must not match");
    assert!(
        mismatch.detail.contains("the saved project differs"),
        "{mismatch}"
    );
}

/// A search pair fails when KiCad's chooser lists the footprints in another order: here its
/// first two swapped. Skipped where there is no footprint library to read, as the pair is.
#[test]
fn a_wrong_search_order_fails() {
    if let Err(why) = lf_conformance::footprints::harness_libraries() {
        println!("skipped: {why}");
        return;
    }
    let corpus = workspace_root().join("corpus");
    let edits = corpus.join("edits");
    let pair = load_pairs(&corpus)
        .unwrap()
        .into_iter()
        .find(|p| p.name == "search-0603")
        .expect("the search-0603 pair");
    let dir = scratch_dir("edit-pair-wrong-search");
    std::fs::copy(
        edits.join(&pair.name).join("before.kicad_pcb"),
        dir.join("before.kicad_pcb"),
    )
    .unwrap();
    let results = std::fs::read_to_string(edits.join(&pair.name).join("results.txt")).unwrap();
    let mut lines: Vec<&str> = results.lines().collect();
    assert_ne!(lines[0], lines[1]);
    lines.swap(0, 1);
    std::fs::write(dir.join("results.txt"), lines.join("\n") + "\n").unwrap();
    let mismatch = check_pair(&dir, &pair).expect_err("another order must not match");
    assert!(
        mismatch
            .detail
            .contains("the footprints found differ at line 1"),
        "{mismatch}"
    );
}

/// The GUI pairs that edit the board but give the editor no action or input of its own (a key,
/// a click, a menu): a GUI pair exists to edit through the board editor, which the headless
/// server can't.
fn without_actions(pairs: &[EditPair]) -> Vec<String> {
    pairs
        .iter()
        .filter(|p| p.driver == Driver::Gui && p.compare == Compare::Board)
        .filter(|p| {
            !p.kicad
                .iter()
                .any(|step| Step::of(step).is_ok_and(|s| s.is_editor_input()))
        })
        .map(|p| p.name.clone())
        .collect()
}

#[test]
fn gui_pairs_edit_through_the_editor() {
    let corpus = workspace_root().join("corpus");
    let pairs = load_pairs(&corpus).expect("corpus/edits");
    assert!(
        pairs.iter().any(|p| p.driver == Driver::Gui),
        "no pair is made with the GUI editor"
    );
    let missing = without_actions(&pairs);
    assert!(
        missing.is_empty(),
        "GUI pair(s) with no action or input step: {missing:?}"
    );

    // The check itself: a GUI pair that only selects is caught.
    let mut pair = pairs
        .iter()
        .find(|p| p.driver == Driver::Gui)
        .cloned()
        .unwrap();
    pair.kicad
        .retain(|step| !Step::of(step).is_ok_and(|s| s.is_editor_input()));
    assert_eq!(without_actions(&[pair.clone()]), [pair.name]);
}

/// Remove Unused Pads' "Restore All Layers" gives back the board as it was before the removal:
/// `remove-unused-pads-restore` starts from `remove-unused-pads`' after, and KiCad saves it as
/// that pair's before.
#[test]
fn restoring_unused_pad_layers_gives_the_board_back() {
    let edits = workspace_root().join("corpus/edits");
    let read = |path: &str| {
        std::fs::read_to_string(edits.join(path)).unwrap_or_else(|e| panic!("reading {path}: {e}"))
    };
    assert!(
        read("remove-unused-pads-restore/after.kicad_pcb")
            == read("remove-unused-pads/before.kicad_pcb"),
        "restoring the layers doesn't give back the board as it was"
    );
}

/// The re-save that sorts renamed new items refuses a board the reader rewrites: a text at a
/// negative angle, which the reader turns to 0-360, would otherwise match KiCad's save of the
/// normalised angle.
#[test]
fn the_resort_refuses_a_save_the_reader_rewrites() {
    let path = workspace_root().join("corpus/edits/add-text/before.kicad_pcb");
    let board = std::fs::read_to_string(&path).unwrap();
    assert!(lf_conformance::edits::resort(&board).is_ok());
    let turned = board.replacen("(at 81.5 55.5 0)", "(at 81.5 55.5 -90)", 1);
    assert!(
        turned != board,
        "the text to turn isn't in add-text's board"
    );
    let refused = lf_conformance::edits::resort(&turned).unwrap_err();
    assert!(refused.contains("more than the order"), "{refused}");
}

/// What the board editor's change lists call an item (`GetItemDescription`): a straight track
/// as `Track [<net>] on <layer>, length <mm> mm`, a via as `Via [<net>] on <top> - <bottom>`.
fn described(board: &lf_board::Board, id: &str) -> String {
    use lf_board::BoardItem;
    let key = lf_board::Kiid::parse(id).unwrap_or_else(|| panic!("{id} isn't a UUID"));
    let net = |net: &Option<String>| net.clone().unwrap_or_else(|| "<no net>".to_string());
    match board.item(&key) {
        Some(BoardItem::Track(track)) => {
            let (dx, dy) = (
                f64::from(track.end.x - track.start.x),
                f64::from(track.end.y - track.start.y),
            );
            format!(
                "Track [{}] on {}, length {:.4} mm",
                net(&track.net),
                board.layers.layer_name(track.layer),
                dx.hypot(dy) / 1e6
            )
        }
        Some(BoardItem::Via(via)) => {
            let (top, bottom) = via.layer_pair();
            format!(
                "Via [{}] on {} - {}",
                net(&via.net),
                board.layers.layer_name(top),
                board.layers.layer_name(bottom)
            )
        }
        other => panic!("{id} is {other:?}, which this test doesn't describe"),
    }
}

/// The Cleanup Tracks & Vias dialog's "Changes to be applied" list, as `cleanup` saved it from
/// KiCad (`changes.txt`), is the dry run's `items`: the same reasons, in the same order, each
/// naming the item Leadframe names. A merge lists the track that stays and then the one it takes
/// in, which Leadframe's item doesn't name: that line must be a track on the same net and layer.
#[test]
fn cleanup_lists_the_changes_kicad_lists() {
    let dir = workspace_root().join("corpus/edits/cleanup");
    let listed = std::fs::read_to_string(dir.join("changes.txt")).expect("cleanup/changes.txt");
    let mut groups: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in listed.lines() {
        if line.starts_with("Track ") || line.starts_with("Via ") {
            groups
                .last_mut()
                .expect("an item before any reason")
                .1
                .push(line);
        } else {
            groups.push((line, Vec::new()));
        }
    }

    let mut workspace = lf_api::Workspace::new(&dir);
    let mut result = serde_json::Value::Null;
    for command in [
        serde_json::json!({"command": "open_board", "path": "before.kicad_pcb"}),
        serde_json::json!({
            "command": "cleanup_tracks_and_vias",
            "delete_tracks_in_pads": true,
            "dry_run": true,
        }),
    ] {
        (result, _) = workspace
            .execute(
                serde_json::from_value(command).unwrap(),
                lf_commit::Origin::Server,
            )
            .unwrap();
    }
    let board = &workspace.documents()[0].board;
    let items = result["items"].as_array().expect("the dry run's items");
    assert_eq!(
        groups.len(),
        items.len(),
        "KiCad lists {} changes",
        groups.len()
    );
    let without_length = |line: &str| line.split(", length").next().unwrap().to_string();
    for (at, ((reason, lines), item)) in groups.iter().zip(items).enumerate() {
        assert_eq!(*reason, item["reason"], "change {at}");
        let ours = described(board, item["id"].as_str().unwrap());
        assert_eq!(
            lines.first().copied(),
            Some(ours.as_str()),
            "change {at} ({reason})"
        );
        if *reason == "Merge co-linear tracks" {
            assert_eq!(
                lines.len(),
                2,
                "change {at}: a merge names two tracks: {lines:?}"
            );
            assert_eq!(
                without_length(lines[1]),
                without_length(&ours),
                "change {at}"
            );
        } else {
            assert_eq!(lines.len(), 1, "change {at} names one item: {lines:?}");
        }
    }
}
