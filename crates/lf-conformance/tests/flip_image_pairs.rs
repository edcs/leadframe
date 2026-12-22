// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The `FlipItems` reference edits in `corpus/edits/flip-image*`, which have no Leadframe
//! command yet. Each is replayed on the board model as KiCad's API handler does it
//! (`handleFlipItems`): every named item flips about its own position, in the direction the
//! request gives (top to bottom when it gives none). The save must be KiCad's `after` byte for
//! byte, images and all.

use lf_board::{Board, BoardItem, ItemId, Kiid};
use lf_conformance::compare::{Outcome, diff, head_path};
use lf_conformance::edits::load_pairs;
use lf_conformance::manifest::workspace_root;
use lf_geom::{FlipDirection, Vector2I};
use serde_json::Value;

const FLIP_ITEMS: &str = "type.googleapis.com/kiapi.board.commands.FlipItems";

/// `BOARD_ITEM::GetPosition` for the kinds these pairs flip.
fn position(board: &Board, id: &ItemId) -> Vector2I {
    match board.item(id) {
        Some(BoardItem::Footprint(fp)) => fp.transform.translate,
        Some(BoardItem::ReferenceImage(image)) => image.pos,
        other => panic!("no position for {other:?}"),
    }
}

fn replay(board: &mut Board, request: &Value) {
    let direction = match request.get("direction").and_then(Value::as_str) {
        Some("BFD_LEFT_RIGHT") => FlipDirection::LeftRight,
        None | Some("BFD_TOP_BOTTOM") => FlipDirection::TopBottom,
        Some(other) => panic!("unknown direction {other}"),
    };
    for item in request["items"].as_array().expect("items") {
        let uuid = Kiid::parse(item["value"].as_str().unwrap()).unwrap();
        let ids = board.index().with_file_uuid(&uuid).to_vec();
        assert_eq!(ids.len(), 1, "{uuid:?}");
        let id = ids[0];
        let centre = position(board, &id);
        board
            .flip_items(&[id], centre, direction)
            .unwrap_or_else(|e| panic!("flipping {uuid:?}: {e}"));
    }
}

#[test]
fn image_flips_save_what_kicad_saves() {
    let corpus = workspace_root().join("corpus");
    let pairs: Vec<_> = load_pairs(&corpus)
        .unwrap()
        .into_iter()
        .filter(|p| p.name.starts_with("flip-image"))
        .collect();
    assert_eq!(pairs.len(), 3, "the flip-image pairs");
    let mut failures = Vec::new();
    for pair in &pairs {
        assert!(
            pair.leadframe.is_empty(),
            "{} replays as commands",
            pair.name
        );
        let dir = corpus.join("edits").join(&pair.name);
        let before = std::fs::read_to_string(dir.join("before.kicad_pcb")).unwrap();
        let after = std::fs::read_to_string(dir.join("after.kicad_pcb")).unwrap();
        let mut board = lf_pcb_io::read_board(&before).unwrap();
        for request in &pair.kicad {
            assert_eq!(request["@type"], FLIP_ITEMS, "{}", pair.name);
            replay(&mut board, request);
        }
        let ours = lf_pcb_io::save_board(&board).unwrap();
        if let Outcome::Fail {
            first_diff_line,
            expected,
            actual,
        } = diff(&after, &ours)
        {
            failures.push(format!(
                "{}: first difference at line {first_diff_line} ({})\n--- KiCad\n{expected}--- Leadframe\n{actual}",
                pair.name,
                head_path(&after, first_diff_line)
            ));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}
