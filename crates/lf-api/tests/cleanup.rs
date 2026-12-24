// Ported from KiCad: qa/tests/pcbnew/test_tracks_cleaner.cpp (FailedToCleanRegressionTests, TrackCleanerRegressionTests) @ 717864d
// Deliberate differences: KiCad fills the zones before it cleans; the boards' stored fills are used here, as Leadframe never fills zones. `TrackCleanerRegressionTests` runs the cleaner twice as a dry run and then runs the DRC; here the second run changes the board, and the missing connections are compared before and after it, which is what the DRC check is for.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `cleanup_tracks_and_vias`.

#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;

use lf_api::{ApiError, Command, Envelope, ErrorCode, Workspace};
use lf_board::{Board, BoardItem, Kiid};
use lf_commit::Origin;
use serde_json::{Value, json};

/// A fresh copy of the QA board `qa` and its project, if it has one, changed by `board`, opened.
fn open_copy(name: &str, qa: &str, board: impl FnOnce(String) -> String) -> Workspace {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/qa/data/pcbnew");
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-cleanup")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = format!("{qa}.kicad_pcb");
    let text = std::fs::read_to_string(src.join(&file)).unwrap();
    std::fs::write(dir.join(&file), board(text)).unwrap();
    for ext in ["kicad_pro", "pro"] {
        let file = format!("{qa}.{ext}");
        if src.join(&file).exists() {
            std::fs::copy(src.join(&file), dir.join(&file)).unwrap();
        }
    }
    let mut ws = Workspace::new(dir);
    run(
        &mut ws,
        json!({"command": "open_board", "path": format!("{qa}.kicad_pcb")}),
    )
    .unwrap();
    ws
}

fn qa(name: &str, qa: &str) -> Workspace {
    open_copy(name, qa, |b| b)
}

fn run(ws: &mut Workspace, command: Value) -> Result<Value, ApiError> {
    let command: Command = serde_json::from_value(command).unwrap();
    ws.execute(
        Envelope::new(command),
        Origin::Agent {
            client: "test".into(),
        },
    )
    .map(|(v, _)| v)
}

fn board(ws: &Workspace) -> &Board {
    &ws.documents()[0].board
}

/// The cleanup command with KiCad's six options, in the QA table's order.
fn cleanup(options: [bool; 6], dry_run: bool) -> Value {
    let [shorts, vias, tracks, dangling, in_pads, dangling_vias] = options;
    json!({
        "command": "cleanup_tracks_and_vias",
        "delete_shorts": shorts,
        "delete_redundant_vias": vias,
        "merge_segments": tracks,
        "delete_dangling": dangling,
        "delete_tracks_in_pads": in_pads,
        "delete_dangling_vias": dangling_vias,
        "dry_run": dry_run,
    })
}

/// `command` with `ignore_zone_fills` set.
fn ignoring_fills(mut command: Value) -> Value {
    command["ignore_zone_fills"] = json!(true);
    command
}

/// `text` without its zones' `(filled_polygon ...)` nodes.
fn strip_fills(text: String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text.as_str();
    while let Some(at) = rest.find("(filled_polygon") {
        out.push_str(&rest[..at]);
        let mut depth = 0;
        let mut end = at;
        for (i, c) in rest[at..].char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = at + i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

fn items(result: &Value) -> &Vec<Value> {
    result["items"].as_array().unwrap()
}

/// `FailedToCleanRegressionTests`: certain cleanup items are found and listed.
#[test]
fn failed_to_clean_regressions() {
    //                        short    redundant redundant dangling tracks   dangling
    //                        circuits vias      tracks    tracks   in pads  vias     expected
    let table: [(&str, [bool; 6], usize); 6] = [
        ("issue2904", [false, false, false, true, false, false], 9),
        ("issue5093", [false, false, false, false, true, false], 117),
        ("issue7004", [false, true, false, false, false, true], 25),
        ("issue8883", [true, true, true, true, false, true], 81),
        ("issue10916", [false, false, true, false, false, false], 0),
        ("issue19574", [false, false, true, false, false, false], 2),
    ];
    let mut failures = Vec::new();
    for (file, options, expected) in table {
        let mut ws = qa(&format!("regression-{file}"), file);
        let dry = run(&mut ws, cleanup(options, true)).unwrap();
        let again = run(&mut ws, cleanup(options, true)).unwrap();
        let (dry, again) = (items(&dry).len(), items(&again).len());
        if dry != expected || again != expected {
            failures.push(format!("{file}: {dry} and {again}, not {expected}"));
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// `TrackCleanerRegressionTests`: two dry runs list the same items, and the board has no missing
/// connection after them, as KiCad's DRC check asks. The cleanup itself then leaves none missing.
#[test]
fn track_cleaner_regressions() {
    let mut ws = qa("regression-issue4257", "issue4257");
    let before = run(&mut ws, json!({"command": "list_unconnected"})).unwrap();
    let dry = run(&mut ws, cleanup([true; 6], true)).unwrap();
    let again = run(&mut ws, cleanup([true; 6], true)).unwrap();
    assert_eq!(items(&dry), items(&again));
    let unchanged = run(&mut ws, json!({"command": "list_unconnected"})).unwrap();
    assert_eq!(unchanged["total"], 0, "{unchanged}");
    let real = run(&mut ws, cleanup([true; 6], false)).unwrap();
    assert!(!items(&real).is_empty(), "{real}");
    let after = run(&mut ws, json!({"command": "list_unconnected"})).unwrap();
    assert_eq!(before["total"], after["total"], "{before}\n{after}");
}

/// Only "Delete tracks unconnected at one end".
const DANGLING: [bool; 6] = [false, false, false, true, false, false];

#[test]
fn dry_run_changes_nothing_and_lists_the_same_items() {
    let mut ws = qa("dry-run", "issue2904");
    let before = board(&ws).clone();
    let dry = run(&mut ws, cleanup(DANGLING, true)).unwrap();
    assert!(dry.get("revision").is_none(), "{dry}");
    assert_eq!(dry["changed"], json!([]), "{dry}");
    assert!(!items(&dry).is_empty(), "{dry}");
    assert!(board(&ws) == &before, "a dry run changed the board");
    assert_eq!(ws.documents()[0].revision(), 0);

    let real = run(&mut ws, cleanup(DANGLING, false)).unwrap();
    assert_eq!(real["revision"], 1, "{real}");
    assert_eq!(items(&dry), items(&real));
    for item in items(&real) {
        assert_eq!(
            item["reason"], "Remove track not connected at both ends",
            "{item}"
        );
        assert_eq!(item["kind"], "track", "{item}");
        let id = Kiid::parse(item["id"].as_str().unwrap()).unwrap();
        assert!(
            board(&ws).item(&id).is_none(),
            "{item} is still on the board"
        );
    }
    // The F.Cu fill around the deleted copper isn't recomputed, only marked stale.
    assert!(!ws.documents()[0].stale_zones.is_empty());
    let changed = real["changed"].as_array().unwrap();
    assert_eq!(changed.len(), items(&real).len(), "{real}");
    assert!(changed.iter().all(|c| c["deleted"] == true), "{real}");

    // The cleanup left the GND fill stale, so a second one is refused unless told to use it.
    let e = run(&mut ws, cleanup(DANGLING, false)).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
    assert!(e.message.contains("stale"), "{e:?}");
    // Nothing is left to clean.
    let again = run(&mut ws, ignoring_fills(cleanup(DANGLING, false))).unwrap();
    assert_eq!(items(&again), &Vec::<Value>::new(), "{again}");
    assert_eq!(again["revision"], 1, "{again}");
}

/// A cleanup that deletes a group's member takes it out of the group, and undo puts
/// both back.
#[test]
fn cleaned_group_member_leaves_its_group_and_undo_restores() {
    let mut ws = qa("group", "issue2904");
    let dry = run(&mut ws, cleanup(DANGLING, true)).unwrap();
    let dangling = items(&dry)[0]["id"].as_str().unwrap().to_string();
    let kept = board(&ws)
        .items()
        .find(|(id, item)| {
            matches!(item, BoardItem::Track(_))
                && !items(&dry).iter().any(|i| i["id"] == id.to_string())
        })
        .map(|(id, _)| id.to_string())
        .unwrap();
    run(
        &mut ws,
        json!({"command": "group_items", "ids": [dangling, kept], "name": "pair"}),
    )
    .unwrap();
    let members = |ws: &Workspace| -> Vec<String> {
        let groups: Vec<Vec<String>> = board(ws)
            .items()
            .filter_map(|(_, item)| match item {
                BoardItem::Group(g) if g.name == "pair" => {
                    Some(g.members.iter().map(ToString::to_string).collect())
                }
                _ => None,
            })
            .collect();
        assert_eq!(groups.len(), 1, "{groups:?}");
        groups[0].clone()
    };
    let grouped = members(&ws);
    assert!(grouped.contains(&dangling) && grouped.contains(&kept));
    let grouped_board = board(&ws).clone();

    // Grouping left the fill near the tracks stale.
    let cleaned = run(&mut ws, ignoring_fills(cleanup(DANGLING, false))).unwrap();
    assert!(
        items(&cleaned).iter().any(|i| i["id"] == dangling),
        "{cleaned}"
    );
    assert_eq!(members(&ws), vec![kept.clone()]);
    let id = Kiid::parse(&dangling).unwrap();
    assert!(board(&ws).item(&id).is_none());

    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert_eq!(members(&ws), grouped);
    assert!(board(&ws).item(&id).is_some());
    assert!(
        board(&ws) == &grouped_board,
        "undo didn't restore the board"
    );
}

/// KiCad's cleaner leaves locked tracks and vias alone.
#[test]
fn locked_tracks_are_left_alone() {
    let mut ws = qa("locked", "issue2904");
    let dry = run(&mut ws, cleanup(DANGLING, true)).unwrap();
    let first = items(&dry)[0]["id"].as_str().unwrap().to_string();
    run(
        &mut ws,
        json!({"command": "set_properties", "ids": [first], "properties": {"Locked": true}}),
    )
    .unwrap();
    // Locking left the fill near the track stale.
    let cleaned = run(&mut ws, ignoring_fills(cleanup(DANGLING, false))).unwrap();
    assert!(
        !items(&cleaned).iter().any(|i| i["id"] == first),
        "{cleaned}"
    );
    assert!(board(&ws).item(&Kiid::parse(&first).unwrap()).is_some());
}

#[test]
fn cleanup_goes_in_a_batch_but_a_dry_run_doesnt() {
    let mut ws = qa("batch", "issue2904");
    let e = run(
        &mut ws,
        json!({"command": "batch", "commands": [
            {"command": "cleanup_tracks_and_vias", "dry_run": true}
        ]}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::BatchFailed, "{e:?}");
    assert!(e.message.contains("dry_run"), "{e:?}");
    assert_eq!(ws.documents()[0].revision(), 0);

    let done = run(
        &mut ws,
        json!({"command": "batch", "commands": [
            {"command": "cleanup_tracks_and_vias", "delete_shorts": false,
             "delete_redundant_vias": false, "delete_dangling_vias": false,
             "merge_segments": false}
        ]}),
    )
    .unwrap();
    assert_eq!(done["revision"], 1, "{done}");
    assert_eq!(done["changed"].as_array().unwrap().len(), 9, "{done}");
}

/// A merge lengthens the track that stays and deletes the other, and undo puts both back.
#[test]
fn merging_lengthens_one_track_and_deletes_the_other() {
    let mut ws = qa("merge", "issue19574");
    let before = board(&ws).clone();
    let merge = [false, false, true, false, false, false];
    let done = run(&mut ws, cleanup(merge, false)).unwrap();
    let merged = items(&done);
    assert_eq!(merged.len(), 2, "{done}");
    assert!(
        merged
            .iter()
            .all(|i| i["reason"] == "Merge co-linear tracks"),
        "{done}"
    );
    let changed = done["changed"].as_array().unwrap();
    for item in merged {
        let id = Kiid::parse(item["id"].as_str().unwrap()).unwrap();
        let (Some(BoardItem::Track(was)), Some(BoardItem::Track(now))) =
            (before.item(&id), board(&ws).item(&id))
        else {
            panic!("{item} isn't a track on both boards");
        };
        let length = |t: &lf_board::Track| {
            (f64::from(t.end.x - t.start.x)).hypot(f64::from(t.end.y - t.start.y))
        };
        assert!(length(now) > length(was), "{item}: {was:?} -> {now:?}");
        assert!(
            changed
                .iter()
                .any(|c| c["id"] == item["id"] && c["deleted"] == false),
            "{done}"
        );
    }
    assert_eq!(
        changed.iter().filter(|c| c["deleted"] == true).count(),
        2,
        "{done}"
    );
    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert!(board(&ws) == &before, "undo didn't restore the board");
}

/// Every option at once, as the `cleanup` edit pair runs it: one revision, and undo puts the
/// board back.
#[test]
fn every_option_cleans_in_one_step_and_undo_restores() {
    let mut ws = qa("every-option", "issue8883");
    let before = board(&ws).clone();
    let dry = run(&mut ws, cleanup([true; 6], true)).unwrap();
    let done = run(&mut ws, cleanup([true; 6], false)).unwrap();
    assert_eq!(done["revision"], 1, "{done}");
    assert!(!items(&done).is_empty(), "{done}");
    assert!(!items(&dry).is_empty(), "{dry}");
    for item in items(&done) {
        let id = Kiid::parse(item["id"].as_str().unwrap()).unwrap();
        let merged = item["reason"] == "Merge co-linear tracks";
        assert!(merged || board(&ws).item(&id).is_none(), "{item}");
    }
    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert!(board(&ws) == &before, "undo didn't restore the board");
}

/// KiCad refills zones before it cleans. Leadframe can't, so a cleanup against a board whose
/// zones have no fill, which would delete the vias and tracks that join them, is refused unless
/// the caller asks for it. With the fills, the cleanup finds what it did before.
#[test]
fn unfilled_zones_refuse_the_cleanup() {
    let defaults = json!({"command": "cleanup_tracks_and_vias"});
    let dry = json!({"command": "cleanup_tracks_and_vias", "dry_run": true});

    let mut ws = qa("filled", "issue7325");
    let found = run(&mut ws, dry.clone()).unwrap();
    let count = |reason: &str| {
        items(&found)
            .iter()
            .filter(|i| i["reason"] == reason)
            .count()
    };
    assert_eq!(count("Merge co-linear tracks"), 4, "{found}");
    assert_eq!(
        count("Remove track not connected at both ends"),
        1,
        "{found}"
    );
    assert_eq!(items(&found).len(), 5, "{found}");

    let mut ws = open_copy("unfilled", "issue7325", strip_fills);
    let before = board(&ws).clone();
    for command in [&defaults, &dry] {
        let e = run(&mut ws, command.clone()).unwrap_err();
        assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
        assert!(e.message.contains("unfilled"), "{e:?}");
        assert!(e.message.contains("ignore_zone_fills"), "{e:?}");
    }
    let e = run(
        &mut ws,
        json!({"command": "batch", "commands": [defaults.clone()]}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::BatchFailed, "{e:?}");
    assert!(board(&ws) == &before, "a refused cleanup changed the board");
    assert_eq!(ws.documents()[0].revision(), 0);

    // Asked for, it cleans against no fills, and finds the vias that join the zones dangling.
    let unfilled = run(&mut ws, ignoring_fills(dry)).unwrap();
    let dangling_vias = items(&unfilled)
        .iter()
        .filter(|i| i["reason"] == "Remove via connected on less than 2 layers")
        .count();
    assert!(dangling_vias > 100, "{unfilled}");
}

/// In a batch, a fill an earlier step left stale refuses the cleanup too.
#[test]
fn a_fill_an_earlier_step_left_stale_refuses_the_cleanup() {
    let mut ws = qa("stale-in-batch", "issue2904");
    let dry = run(&mut ws, cleanup(DANGLING, true)).unwrap();
    let first = items(&dry)[0]["id"].as_str().unwrap().to_string();
    let lock = json!({"command": "set_properties", "ids": [first], "properties": {"Locked": true}});
    let e = run(
        &mut ws,
        json!({"command": "batch", "commands": [lock, cleanup(DANGLING, false)]}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::BatchFailed, "{e:?}");
    assert!(e.message.contains("stale"), "{e:?}");
    assert_eq!(ws.documents()[0].revision(), 0);
    let done = run(
        &mut ws,
        json!({"command": "batch", "commands": [lock, ignoring_fills(cleanup(DANGLING, false))]}),
    )
    .unwrap();
    assert_eq!(done["revision"], 1, "{done}");
}
