// Ported from KiCad: none (checks the board model's footprint flip against kicad-cli's position and IPC-D-356 exports and re-save)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Flips top-side footprints of a demo board to the back, saves the board, and asks kicad-cli
//! where each footprint and its pads are. Skips when kicad-cli isn't installed, unless
//! `LEADFRAME_REQUIRE_ORACLE` is set.

mod common;

use common::{by_reference, check_footprint_with_kicad, d356_point, footprint};
use lf_board::BoardItem;
use lf_conformance::manifest::workspace_root;
use lf_conformance::oracle::{find_cli_from_env, require_oracle_from_env};
use lf_geom::{FlipDirection, Vector2I};
use lf_pcb_io::read_board;

#[test]
fn flip_footprint() {
    let Some(cli) = find_cli_from_env() else {
        assert!(
            !require_oracle_from_env(),
            "kicad-cli not found and LEADFRAME_REQUIRE_ORACLE is set"
        );
        println!("skipped flip_footprint: kicad-cli not found");
        return;
    };
    let text = std::fs::read_to_string(
        workspace_root().join("vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb"),
    )
    .unwrap();
    // Each has pads off its x axis and is turned half a turn, and flips about a point off its
    // anchor, so the flip moves it as well. P3's pads are turned a quarter turn of their own.
    for (reference, direction) in [
        ("Q2", FlipDirection::TopBottom),
        ("RV1", FlipDirection::LeftRight),
        ("P3", FlipDirection::TopBottom),
    ] {
        let mut board = read_board(&text).unwrap();
        let id = by_reference(&board, reference);
        let before = footprint(&board, &id).position();
        assert!(!footprint(&board, &id).is_flipped());
        let centre = before + Vector2I::new(2_540_000, -1_270_000);
        // Where each pad must land: its mirror image about the line through the centre.
        let fp = footprint(&board, &id);
        let t = fp.transform;
        let mirrored: Vec<(String, (i32, i32))> = fp
            .pads
            .iter()
            .map(|p| {
                let Some(BoardItem::Pad(pad)) = board.item(p) else {
                    panic!()
                };
                let at = pad.fp_position(&t);
                let image = match direction {
                    FlipDirection::TopBottom => Vector2I::new(at.x, 2 * centre.y - at.y),
                    FlipDirection::LeftRight => Vector2I::new(2 * centre.x - at.x, at.y),
                };
                (pad.number.clone(), d356_point(&board, image))
            })
            .collect();
        board.flip_footprint(&id, centre, direction).unwrap();
        let fp = footprint(&board, &id);
        assert!(fp.is_flipped());
        assert_ne!(fp.position(), before);
        let records = check_footprint_with_kicad(
            &cli,
            &board,
            reference,
            &format!("flip_footprint_{reference}"),
        );
        assert_eq!(records.len(), mirrored.len());
        for record in &records {
            let matches = mirrored
                .iter()
                .filter(|(pin, (x, y))| {
                    *pin == record.pin && (x - record.x).abs() <= 1 && (y - record.y).abs() <= 1
                })
                .count();
            assert_eq!(matches, 1, "{reference}: {record:?} isn't a mirrored pad");
            assert_ne!(
                record.access, 1,
                "{reference}: {record:?} is still on the front"
            );
        }
    }
}
