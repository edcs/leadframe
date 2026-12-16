// Ported from KiCad: none (checks the board model's footprint transform against kicad-cli's position export and re-save)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Moves and turns a back-side footprint of a demo board, saves it, and asks kicad-cli where the
//! footprint is. Skips when kicad-cli isn't installed, unless `LEADFRAME_REQUIRE_ORACLE` is set.

use std::path::Path;
use std::process::Command;

use lf_board::{Board, BoardChild, BoardItem, ItemId};
use lf_conformance::manifest::workspace_root;
use lf_conformance::oracle::{find_cli_from_env, require_oracle_from_env};
use lf_geom::{EdaAngle, Vector2I};
use lf_pcb_io::{read_board, write_board};

/// The key of the footprint whose reference is `reference`.
fn by_reference(board: &Board, reference: &str) -> ItemId {
    board
        .children
        .iter()
        .find_map(|c| {
            let BoardChild::Item(id) = c else {
                return None;
            };
            let Some(BoardItem::Footprint(fp)) = board.item(id) else {
                return None;
            };
            fp.fields
                .iter()
                .any(|f| {
                    matches!(board.item(f), Some(BoardItem::Field(field))
                        if field.name() == "Reference" && field.text.text.text == reference)
                })
                .then_some(*id)
        })
        .unwrap_or_else(|| panic!("no footprint {reference}"))
}

fn run(cli: &Path, args: &[&str], file: &Path) {
    let out = Command::new(cli).args(args).arg(file).output().unwrap();
    assert!(
        out.status.success(),
        "kicad-cli {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// One row of the CSV that `kicad-cli pcb export pos --format csv` writes, by column name.
///
/// `PLACE_FILE_EXPORTER::GenPositionData` writes this header and quotes the first three
/// columns:
///
/// ```text
/// Ref,Val,Package,PosX,PosY,Rot,Side
/// "JP1","JUMPER","SolderJumper-2_P1.3mm_Open_TrianglePad1.0x1.5mm",148.082000,-97.790000,90.000000,bottom
/// ```
///
/// PosX is the footprint's x in mm (`%f`), PosY its y negated, Rot
/// `GetOrientation().AsDegrees()`, and Side `top` or `bottom`.
fn row(csv: &str, reference: &str) -> Vec<(String, String)> {
    let mut lines = csv.lines();
    let header = csv_cells(lines.next().unwrap());
    for line in lines {
        let named: Vec<(String, String)> = header.iter().cloned().zip(csv_cells(line)).collect();
        if named.iter().any(|(h, v)| h == "Ref" && v == reference) {
            return named;
        }
    }
    panic!("no {reference} in\n{csv}");
}

/// The cells of one CSV line. A quoted cell may hold commas, and `""` inside quotes is a
/// quote.
fn csv_cells(line: &str) -> Vec<String> {
    let mut cells = Vec::new();
    let mut cell = String::new();
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                cell.push('"');
                chars.next();
            }
            '"' => quoted = !quoted,
            ',' if !quoted => cells.push(std::mem::take(&mut cell)),
            c => cell.push(c),
        }
    }
    cells.push(cell);
    cells
}

fn cell<'a>(row: &'a [(String, String)], name: &str) -> &'a str {
    &row.iter()
        .find(|(h, _)| h == name)
        .unwrap_or_else(|| panic!("no column {name}"))
        .1
}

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
    let root = workspace_root();
    let text = std::fs::read_to_string(
        root.join("vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb"),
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
    let Some(BoardItem::Footprint(fp)) = board.item(&id) else {
        panic!()
    };
    assert!(fp.is_flipped());
    let (pos, rot) = (fp.position(), fp.orientation());
    assert_eq!(pos, moved);
    let ours = write_board(&board).unwrap();

    let dir = root.join("target/tmp/rotate_back_footprint");
    std::fs::create_dir_all(&dir).unwrap();
    let saved = dir.join("board.kicad_pcb");
    std::fs::write(&saved, &ours).unwrap();
    let csv_path = dir.join("board.csv");
    let csv_arg = csv_path.to_str().unwrap();
    run(
        &cli,
        &[
            "pcb", "export", "pos", "--format", "csv", "--units", "mm", "--side", "both", "-o",
            csv_arg,
        ],
        &saved,
    );
    let csv = std::fs::read_to_string(&csv_path).unwrap();
    let jp1 = row(&csv, "JP1");
    let number = |name: &str| cell(&jp1, name).parse::<f64>().unwrap();
    assert!((number("PosX") - f64::from(pos.x) / 1e6).abs() < 1e-6);
    assert!((number("PosY") + f64::from(pos.y) / 1e6).abs() < 1e-6);
    assert!((number("Rot") - rot.0).abs() < 1e-6);
    assert_eq!(cell(&jp1, "Side"), "bottom");

    // KiCad saves our file back unchanged.
    let resaved = dir.join("resaved.kicad_pcb");
    std::fs::write(&resaved, &ours).unwrap();
    run(&cli, &["pcb", "upgrade", "--force"], &resaved);
    assert_eq!(std::fs::read_to_string(&resaved).unwrap(), ours);
    std::fs::remove_dir_all(&dir).ok();
}
