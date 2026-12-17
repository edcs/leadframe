// Ported from KiCad: none (Leadframe's check of the dimension shapes against KiCad's plot)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The shapes `dimension_drawing` works out, against the ones KiCad plots.
//!
//! `fixtures/dimensions.kicad_pcb` holds the dimensions of
//! `qa/data/pcbnew/api_kitchen_sink.kicad_pcb` and more of each type, one type to a layer, and
//! a footprint turned by 30 degrees with an aligned dimension on F.Fab and an orthogonal one on
//! B.Fab. It is the file `kicad-cli pcb upgrade --force` wrote, which a second upgrade leaves
//! unchanged. Each `fixtures/dimensions-<layer>.svg` is
//! `kicad-cli pcb export svg --mode-single --exclude-drawing-sheet -l <layer>` of it, with the
//! date taken out of its title. In this format KiCad reads the points of a footprint's
//! dimension as board points (`SetStart` takes them out of the footprint's frame), so the
//! footprint's dimensions sit where their numbers say on the board, not turned with it;
//! Leadframe's reader does the same, and the drawing goes through the footprint's transform to
//! the same place.

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_board::pcb_dimension_update::{DimShape, dimension_drawing};
use lf_board::{Board, BoardItem, Dimension, DimensionKind, ItemId};
use lf_geom::{TransformTrs, Vector2I};
use lf_pcb_io::{read_board, write_board};

/// KiCad's plot rounds to 0.1 µm; the shapes must agree to 1 µm.
const TOLERANCE_NM: f64 = 1000.0;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn fixture_board() -> Board {
    read_board(&std::fs::read_to_string(fixtures().join("dimensions.kicad_pcb")).unwrap()).unwrap()
}

/// Every dimension of the board with the transform of the footprint it is in.
fn dimensions(board: &Board) -> Vec<(ItemId, Dimension, Option<TransformTrs>)> {
    let mut owner = std::collections::HashMap::new();
    for (_, item) in board.items() {
        if let BoardItem::Footprint(fp) = item {
            for d in &fp.drawings {
                owner.insert(*d, fp.transform);
            }
        }
    }
    board
        .items()
        .filter_map(|(id, item)| match item {
            BoardItem::Dimension(d) => Some((*id, (**d).clone(), owner.get(id).copied())),
            _ => None,
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Plotted {
    Segment((f64, f64), (f64, f64)),
    Circle((f64, f64), f64),
}

/// The segments and circles of a plot, in nanometres, leaving out the strokes of text.
fn plotted(layer: &str) -> Vec<Plotted> {
    let svg = std::fs::read_to_string(fixtures().join(format!("dimensions-{layer}.svg"))).unwrap();
    let mut out = Vec::new();
    let mut in_text = false;
    let number = |s: &str| s.trim().parse::<f64>().unwrap() * 1e6;
    let mut lines = svg.lines();
    while let Some(line) = lines.next() {
        if line.starts_with("<g class=\"stroked-text\">") {
            in_text = true;
        }
        if in_text {
            if line.starts_with("</g>") {
                in_text = false;
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("<path d=\"M") {
            let next = lines.next().unwrap();
            // A segment is a move and one line; anything longer is a filled shape.
            let Some(to) = next.strip_prefix('L') else {
                continue;
            };
            let a: Vec<f64> = rest.split_whitespace().map(number).collect();
            let b: Vec<f64> = to.split_whitespace().map(number).collect();
            out.push(Plotted::Segment((a[0], a[1]), (b[0], b[1])));
        } else if let Some(rest) = line.strip_prefix("<circle ") {
            let attr = |name: &str| {
                let start = rest.find(&format!("{name}=\"")).unwrap() + name.len() + 2;
                number(&rest[start..start + rest[start..].find('"').unwrap()])
            };
            out.push(Plotted::Circle((attr("cx"), attr("cy")), attr("r")));
        }
    }
    out
}

fn ours(shape: &DimShape) -> Plotted {
    let p = |v: Vector2I| (f64::from(v.x), f64::from(v.y));
    match *shape {
        DimShape::Segment { start, end } => Plotted::Segment(p(start), p(end)),
        DimShape::Circle { center, radius } => Plotted::Circle(p(center), f64::from(radius)),
    }
}

fn near(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() <= TOLERANCE_NM && (a.1 - b.1).abs() <= TOLERANCE_NM
}

fn same(a: &Plotted, b: &Plotted) -> bool {
    match (a, b) {
        (Plotted::Segment(a0, a1), Plotted::Segment(b0, b1)) => {
            (near(*a0, *b0) && near(*a1, *b1)) || (near(*a0, *b1) && near(*a1, *b0))
        }
        (Plotted::Circle(ac, ar), Plotted::Circle(bc, br)) => {
            near(*ac, *bc) && (ar - br).abs() <= TOLERANCE_NM
        }
        _ => false,
    }
}

/// The shapes of every dimension of `kind` on `layer` are, one for one, the shapes KiCad
/// plotted on that layer.
fn check(kind: DimensionKind, layer: &str, in_footprint: bool) -> usize {
    let board = fixture_board();
    let mut computed = Vec::new();
    for (_, dim, fp) in dimensions(&board) {
        if dim.kind != kind || dim.text.layer.name() != layer || fp.is_some() != in_footprint {
            continue;
        }
        computed.extend(dimension_drawing(&dim, fp.as_ref()).shapes.iter().map(ours));
    }
    let mut expected = plotted(layer);
    assert!(!expected.is_empty(), "nothing plotted on {layer}");
    let mut unmatched = Vec::new();
    for shape in &computed {
        match expected.iter().position(|e| same(shape, e)) {
            Some(i) => {
                expected.swap_remove(i);
            }
            None => unmatched.push(*shape),
        }
    }
    assert!(
        unmatched.is_empty() && expected.is_empty(),
        "{layer}: computed but not plotted {unmatched:?}; plotted but not computed {expected:?}"
    );
    computed.len()
}

#[test]
fn aligned_shapes_match_kicad() {
    assert!(check(DimensionKind::Aligned, "F.SilkS", false) >= 30);
    assert!(check(DimensionKind::Aligned, "F.Fab", true) >= 7);
}

#[test]
fn orthogonal_shapes_match_kicad() {
    assert!(check(DimensionKind::Orthogonal, "Dwgs.User", false) >= 20);
    assert!(check(DimensionKind::Orthogonal, "B.Fab", true) >= 7);
}

#[test]
fn leader_shapes_match_kicad() {
    // A rectangle frame, a circle, no frame, and an arrow that ends inside the frame.
    assert!(check(DimensionKind::Leader, "Cmts.User", false) >= 20);
}

#[test]
fn center_shapes_match_kicad() {
    assert_eq!(check(DimensionKind::Center, "Eco1.User", false), 4);
}

#[test]
fn radial_shapes_match_kicad() {
    assert!(check(DimensionKind::Radial, "Eco2.User", false) >= 10);
}

/// The text a dimension shows, in its units and precision, with its prefix and suffix; and
/// the drawing leaves the stored dimension as it was.
#[test]
fn value_text_units_and_precision() {
    let board = fixture_board();
    let mut texts: Vec<String> = dimensions(&board)
        .iter()
        .filter(|(_, d, _)| d.kind != DimensionKind::Center)
        .map(|(_, d, fp)| {
            let drawing = dimension_drawing(d, fp.as_ref());
            // The file holds the text as KiCad's last `Update` left it.
            assert_eq!(drawing.value_text, d.text.text.text);
            assert_eq!(drawing.text_pos, d.text_pos(fp.as_ref()));
            drawing.value_text
        })
        .collect();
    texts.sort();
    for expected in [
        "246.1 mils",
        "26.6177 mm",
        "26.5000 mm",
        "R 2.1506 mm",
        "Leader",
    ] {
        assert!(
            texts.iter().any(|t| t == expected),
            "{expected} in {texts:?}"
        );
    }

    let mm = |v: f64| (v * 1e6).round() as i32;
    let mut dim = Dimension::new(DimensionKind::Aligned);
    dim.start = Vector2I::new(0, 0);
    dim.end = Vector2I::new(mm(25.4), 0);
    // Inches, four places, the bare suffix: the constructor's defaults.
    assert_eq!(dimension_drawing(&dim, None).value_text, "1.0000 in");
    dim.precision = 2;
    dim.units_format = 2;
    assert_eq!(dimension_drawing(&dim, None).value_text, "1.00 (in)");
    dim.set_units_mode(1);
    dim.units_format = 1;
    dim.precision = 0;
    assert_eq!(dimension_drawing(&dim, None).value_text, "1000 mils");
    dim.set_units_mode(2);
    dim.units_format = 0;
    dim.precision = 3;
    dim.end = Vector2I::new(mm(10.25), 0);
    dim.prefix = "L=".to_string();
    dim.suffix = " max".to_string();
    assert_eq!(dimension_drawing(&dim, None).value_text, "L=10.250 max");
    dim.suppress_zeroes = true;
    assert_eq!(dimension_drawing(&dim, None).value_text, "L=10.25 max");
    dim.override_text_enabled = true;
    dim.override_text = "fit".to_string();
    assert_eq!(dimension_drawing(&dim, None).value_text, "L=fit max");
}

/// The footprints of a board file that hold a dimension, as a board of their own with what
/// the file has before its first footprint: its header, layers, setup and nets.
fn footprints_with_dimensions(path: &Path) -> String {
    let text = std::fs::read_to_string(path).unwrap();
    let mut header = String::new();
    let mut blocks = String::new();
    let mut block: Option<String> = None;
    let mut seen_footprint = false;
    for line in text.lines() {
        if line.starts_with("\t(footprint ") {
            seen_footprint = true;
            block = Some(String::new());
        }
        if let Some(b) = &mut block {
            b.push_str(line);
            b.push('\n');
            if line == "\t)" {
                let b = block.take().unwrap();
                if b.contains("\n\t\t(dimension") {
                    blocks.push_str(&b);
                }
            }
        } else if !seen_footprint {
            header.push_str(line);
            header.push('\n');
        }
    }
    format!("{header}{blocks})\n")
}

/// The two boards the lossy check refuses for their dimensions. KiCad writes the text of a
/// footprint's dimension in the board frame and reads it back as the library frame; `Update`
/// works the position out again only for an aligned or orthogonal dimension whose text isn't
/// placed by hand, so the others move on a save and a load. The shapes port doesn't change
/// that, because the position it uses is the one the file holds: both boards still save with
/// a loss, and stay listed under `[lossy_refused]`.
#[test]
fn jetson_and_nfc_outcome() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/demos");
    for board in [
        "jetson-agx-thor-baseboard/jetson-agx-thor-baseboard.kicad_pcb",
        "royalblue54L_feather/nfc_antenna/RoyalBlue54L-NFC-Antenna/RoyalBlue54L-NFC-Antenna.kicad_pcb",
    ] {
        let first = read_board(&footprints_with_dimensions(&root.join(board))).unwrap();
        let again = read_board(&write_board(&first).unwrap()).unwrap();
        let before = dimensions(&first);
        let after = dimensions(&again);
        assert!(!before.is_empty(), "{board}");
        let mut moved = 0;
        for (id, dim, fp) in &before {
            let drawing = dimension_drawing(dim, fp.as_ref());
            // The drawing keeps the text where the file put it.
            assert_eq!(drawing.text_pos, dim.text_pos(fp.as_ref()), "{board} {id}");
            let (_, back, back_fp) = after.iter().find(|(i, _, _)| i == id).unwrap();
            if back.text_pos(back_fp.as_ref()) != dim.text_pos(fp.as_ref()) {
                moved += 1;
            }
        }
        assert!(
            moved > 0,
            "{board}: no dimension text moves, so it saves losslessly now"
        );
    }
}
