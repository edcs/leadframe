// Ported from KiCad: none (helpers that ask kicad-cli where a board's footprints and pads are)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Saves a board, asks kicad-cli where one footprint and its pads are, and checks the answers
//! against the board model. KiCad's re-save of the saved file must give back the same bytes.

use std::path::Path;
use std::process::Command;

use lf_board::{Board, BoardChild, BoardItem, Footprint, ItemId, PadShape, PcbLayerId};
use lf_conformance::manifest::workspace_root;
use lf_geom::{Vector2I, ki_round};
use lf_pcb_io::write_board;

/// The key of the footprint whose reference is `reference`.
pub fn by_reference(board: &Board, reference: &str) -> ItemId {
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

pub fn footprint<'a>(board: &'a Board, id: &ItemId) -> &'a Footprint {
    match board.item(id) {
        Some(BoardItem::Footprint(fp)) => fp,
        other => panic!("{other:?}"),
    }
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
pub fn csv_cells(line: &str) -> Vec<String> {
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

/// What an IPC-D-356 pad record says about a pad, in decimils.
#[derive(Debug, PartialEq, Eq)]
pub struct PadRecord {
    pub pin: String,
    pub access: i32,
    pub x: i32,
    pub y: i32,
    pub x_size: i32,
    pub y_size: i32,
    pub rotation: i32,
}

/// The pad records of `reference` in the IPC-D-356 file `kicad-cli pcb export ipcd356`
/// writes. `IPC356D_WRITER::writeRecords` puts the reference in columns 21 to 26 and the pin
/// in 28 to 31, then `A%02dX%+07dY%+07dX%04dY%04dR%03d` after the hole field.
pub fn pad_records(d356: &str, reference: &str) -> Vec<PadRecord> {
    let mut out = Vec::new();
    for line in d356.lines() {
        if !matches!(line.get(..3), Some("317" | "327" | "367")) {
            continue;
        }
        if line.get(20..26).map(str::trim) != Some(reference) {
            continue;
        }
        let pin = line[27..31].trim().to_string();
        let a = &line[32..][line[32..].find('A').unwrap()..];
        let num = |from: usize, len: usize| a[from..from + len].parse::<i32>().unwrap();
        out.push(PadRecord {
            pin,
            access: num(1, 2),
            x: num(4, 7),
            y: num(12, 7),
            x_size: num(20, 4),
            y_size: num(25, 4),
            rotation: num(30, 3),
        });
    }
    out.sort_by(|a, b| (&a.pin, a.x, a.y).cmp(&(&b.pin, b.x, b.y)));
    out
}

/// A board point as an IPC-D-356 record gives it: in decimils from the auxiliary origin, y up.
pub fn d356_point(board: &Board, pos: Vector2I) -> (i32, i32) {
    let (ox, oy) = board.design_settings.aux_origin;
    (
        iu_to_d356(pos.x - ox, 999_999),
        iu_to_d356(oy - pos.y, 999_999),
    )
}

/// `iu_to_d356`: nanometres to decimils, rounded and clamped.
fn iu_to_d356(iu: i32, clamp: i32) -> i32 {
    ki_round(f64::from(iu) / 2540.0).clamp(-clamp, clamp)
}

/// The pad records `IPC356D_WRITER::appendPadRecords` makes from the board model.
pub fn model_pad_records(board: &Board, id: &ItemId) -> Vec<PadRecord> {
    let fp = footprint(board, id);
    let t = fp.transform;
    let copper = board.layers.copper_layer_count() as i32;
    let access_layer = if fp.is_flipped() {
        PcbLayerId::B_CU
    } else {
        PcbLayerId::F_CU
    };
    let mut out: Vec<PadRecord> = fp
        .pads
        .iter()
        .map(|p| {
            let Some(BoardItem::Pad(pad)) = board.item(p) else {
                panic!("not a pad")
            };
            let layers = pad.layer_set();
            let access = match (
                layers.contains(PcbLayerId::F_CU),
                layers.contains(PcbLayerId::B_CU),
            ) {
                (true, true) => 0,
                (true, false) => 1,
                (false, true) => copper,
                (false, false) => panic!("an inner-layer pad"),
            };
            let pos = pad.fp_position(&t);
            let size = pad.size(access_layer, Some(&t));
            let mut rotation = (-pad.fp_orientation(&t).0) as i32;
            if rotation < 0 {
                rotation += 360;
            }
            let (x, y) = d356_point(board, pos);
            PadRecord {
                pin: pad.number.clone(),
                access,
                x,
                y,
                x_size: iu_to_d356(size.x, 9999),
                y_size: if pad.shape(access_layer) == PadShape::Circle {
                    0
                } else {
                    iu_to_d356(size.y, 9999)
                },
                rotation,
            }
        })
        .collect();
    out.sort_by(|a, b| (&a.pin, a.x, a.y).cmp(&(&b.pin, b.x, b.y)));
    out
}

/// Saves `board` under `target/tmp/<name>`, and checks with kicad-cli that the footprint
/// `reference` is where the model says, on the side it says, at its angle, with each pad
/// where the model puts it; and that KiCad saves the file back unchanged. Returns KiCad's
/// records of the footprint's pads.
pub fn check_footprint_with_kicad(
    cli: &Path,
    board: &Board,
    reference: &str,
    name: &str,
) -> Vec<PadRecord> {
    let id = by_reference(board, reference);
    let fp = footprint(board, &id);
    let (pos, rot) = (fp.position(), fp.orientation());
    let side = if fp.is_flipped() { "bottom" } else { "top" };
    let ours = write_board(board).unwrap();

    let dir = workspace_root().join("target/tmp").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    let saved = dir.join("board.kicad_pcb");
    std::fs::write(&saved, &ours).unwrap();

    let csv_path = dir.join("board.csv");
    let csv_arg = csv_path.to_str().unwrap();
    run(
        cli,
        &[
            "pcb", "export", "pos", "--format", "csv", "--units", "mm", "--side", "both", "-o",
            csv_arg,
        ],
        &saved,
    );
    let csv = std::fs::read_to_string(&csv_path).unwrap();
    let found = row(&csv, reference);
    let number = |name: &str| cell(&found, name).parse::<f64>().unwrap();
    assert!((number("PosX") - f64::from(pos.x) / 1e6).abs() < 1e-6);
    assert!((number("PosY") + f64::from(pos.y) / 1e6).abs() < 1e-6);
    assert!((number("Rot") - rot.0).abs() < 1e-6, "{found:?} {rot:?}");
    assert_eq!(cell(&found, "Side"), side);

    let d356_path = dir.join("board.d356");
    let d356_arg = d356_path.to_str().unwrap();
    run(cli, &["pcb", "export", "ipcd356", "-o", d356_arg], &saved);
    let d356 = std::fs::read_to_string(&d356_path).unwrap();
    let theirs = pad_records(&d356, reference);
    assert!(
        !theirs.is_empty(),
        "no pads of {reference} in the IPC-D-356 file"
    );
    assert_eq!(theirs, model_pad_records(board, &id));

    // KiCad saves our file back unchanged.
    let resaved = dir.join("resaved.kicad_pcb");
    std::fs::write(&resaved, &ours).unwrap();
    run(cli, &["pcb", "upgrade", "--force"], &resaved);
    assert_eq!(std::fs::read_to_string(&resaved).unwrap(), ours);
    std::fs::remove_dir_all(&dir).ok();
    theirs
}
