// Ported from KiCad: none (checks the board model's footprint transform against kicad-cli's position export and re-save)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Moves and turns a back-side footprint of a demo board, saves it, and asks kicad-cli where the
//! footprint and its pads are. Skips when kicad-cli isn't installed, unless `LEADFRAME_REQUIRE_ORACLE` is set.

mod common;

use common::{by_reference, check_footprint_with_kicad, csv_cells, footprint};
use lf_conformance::manifest::workspace_root;
use lf_conformance::oracle::{find_cli_from_env, require_oracle_from_env};
use lf_geom::{EdaAngle, Vector2I};
use lf_pcb_io::read_board;

#[test]
fn csv_cells_keep_quoted_commas() {
    assert_eq!(
        csv_cells(r#""R1","10k, 1%","R_0603",1.000000,-2.000000,90.000000,top"#),
        [
            "R1",
            "10k, 1%",
            "R_0603",
            "1.000000",
            "-2.000000",
            "90.000000",
            "top"
        ]
    );
    assert_eq!(csv_cells(r#""say ""hi""",x"#), [r#"say "hi""#, "x"]);
}

#[test]
fn rotate_back_footprint() {
    let Some(cli) = find_cli_from_env() else {
        assert!(
            !require_oracle_from_env(),
            "kicad-cli not found and LEADFRAME_REQUIRE_ORACLE is set"
        );
        println!("skipped rotate_back_footprint: kicad-cli not found");
        return;
    };
    let text = std::fs::read_to_string(
        workspace_root().join("vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb"),
    )
    .unwrap();
    let mut board = read_board(&text).unwrap();
    let id = by_reference(&board, "JP1");
    // Both moved and turned, so the export checks the position and the rotation.
    let moved = Vector2I::new(150_500_000, 100_250_000);
    board.set_footprint_position(&id, moved).unwrap();
    board
        .set_footprint_orientation(&id, EdaAngle(90.0))
        .unwrap();
    let fp = footprint(&board, &id);
    assert!(fp.is_flipped());
    assert_eq!(fp.position(), moved);
    assert!(!fp.pads.is_empty());
    let pads = check_footprint_with_kicad(&cli, &board, "JP1", "rotate_back_footprint");
    // Both pads are on the back, turned with the footprint.
    assert_eq!(pads.len(), 2);
    assert!(pads.iter().all(|p| p.access == 2 && p.rotation == 270));
}
