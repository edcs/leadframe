// Ported from KiCad: qa/tests/pcbnew/test_fp_lib_differ.cpp (IdenticalLibrariesDiffEmpty, FootprintChangesCarryDrawableBBoxes, FootprintElementsFindTheEditedPad, FootprintElementsFindAMovedPolygonCorner, DiffReportsWhilePairingOneFootprintsPads), qa/tests/pcbnew/test_footprint.cpp (FootprintParityToleratesDriftedGraphics) @ e3efa3e
// Deliberate differences: KiCad's tests run its library differ; these run the same edits through `FootprintNeedsUpdate`, the comparison an update uses, so where the differ lists a change these say whether the footprint needs an update. A footprint moved on the board needs none, and a pad's clearance override needs none either, as `FootprintNeedsUpdate` checks a pad's overrides only when it reports. The differ's JSON, ordering, cancelling and progress cases have no counterpart.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `footprint_needs_update` and `compare_pads` on KiCad's own library fixtures.

use std::path::{Path, PathBuf};

use lf_board::footprint_parity::{compare_pads, footprint_needs_update};
use lf_board::{Board, BoardItem, ItemId};
use lf_geom::{EdaAngle, FlipDirection, Vector2I, mm_to_iu};

fn qa_data() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../vendor/kicad/qa/data")
}

fn resistor_library() -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> =
        std::fs::read_dir(qa_data().join("libraries/Resistor_SMD.pretty"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "kicad_mod"))
            .collect();
    files.sort();
    files
}

fn read(path: &Path) -> (Board, ItemId) {
    let text = std::fs::read_to_string(path).unwrap();
    let board = lf_pcb_io::read_footprint(&text).unwrap();
    let id = board
        .items()
        .find_map(|(id, item)| matches!(item, BoardItem::Footprint(_)).then_some(*id))
        .unwrap();
    (board, id)
}

fn qfn() -> PathBuf {
    qa_data().join("pcbnew/issue24045/QFN-24_L4.0-W4.0-P0.50-BL-EP2.6.kicad_mod")
}

fn pad_keys(board: &Board, id: &ItemId) -> Vec<ItemId> {
    match board.item(id) {
        Some(BoardItem::Footprint(fp)) => fp.pads.clone(),
        _ => panic!("no footprint"),
    }
}

#[test]
fn identical_footprints_need_no_update() {
    let files = resistor_library();
    assert!(!files.is_empty());
    for file in files {
        let (placed, id) = read(&file);
        let (library, _) = read(&file);
        assert!(
            !footprint_needs_update(&placed, id, &library),
            "{}",
            file.display()
        );
        assert!(!compare_pads(&placed, &id, &library, &library_id(&library)).any());
    }
}

fn library_id(board: &Board) -> ItemId {
    board
        .items()
        .find_map(|(id, item)| matches!(item, BoardItem::Footprint(_)).then_some(*id))
        .unwrap()
}

#[test]
fn a_footprint_placed_anywhere_still_matches_its_library() {
    for file in resistor_library() {
        let (mut placed, id) = read(&file);
        let (library, _) = read(&file);
        placed.move_footprint(&id, Vector2I::new(1000, 0)).unwrap();
        assert!(!footprint_needs_update(&placed, id, &library));
        placed
            .set_footprint_position(&id, Vector2I::new(25_400_000, 12_700_000))
            .unwrap();
        placed
            .set_footprint_orientation(&id, EdaAngle::ANGLE_90)
            .unwrap();
        placed
            .flip_footprint(
                &id,
                Vector2I::new(25_400_000, 12_700_000),
                FlipDirection::LeftRight,
            )
            .unwrap();
        assert!(
            !footprint_needs_update(&placed, id, &library),
            "{}",
            file.display()
        );
    }
}

#[test]
fn a_pads_clearance_override_alone_needs_no_update() {
    let file = &resistor_library()[0];
    let (mut placed, id) = read(file);
    let (library, _) = read(file);
    let pad = pad_keys(&placed, &id)[0];
    placed.edit_item(&pad, |item| {
        if let BoardItem::Pad(p) = item {
            p.padstack
                .copper_layer_mut(lf_board::PcbLayerId::F_CU)
                .clearance = Some(mm_to_iu(0.3));
        }
    });
    assert!(!footprint_needs_update(&placed, id, &library));
}

#[test]
fn a_moved_polygon_corner_needs_an_update() {
    let (mut placed, id) = read(&qfn());
    let (library, _) = read(&qfn());
    let drawings = match placed.item(&id) {
        Some(BoardItem::Footprint(fp)) => fp.drawings.clone(),
        _ => panic!(),
    };
    let polygon = drawings
        .iter()
        .rev()
        .find(|k| {
            matches!(placed.item(k), Some(BoardItem::Shape(s)) if s.kind == lf_board::ShapeKind::Poly)
        })
        .copied()
        .unwrap();
    placed.edit_item(&polygon, |item| {
        if let BoardItem::Shape(s) = item {
            let p = &mut s.poly.polys[0][0].points[2];
            *p = *p + Vector2I::new(50_000, 50_000);
        }
    });
    assert!(footprint_needs_update(&placed, id, &library));
}

#[test]
fn moved_pads_need_an_update() {
    let (mut placed, id) = read(&qfn());
    let (library, lib_id) = read(&qfn());
    for pad in pad_keys(&placed, &id) {
        placed.edit_item(&pad, |item| {
            if let BoardItem::Pad(p) = item {
                p.lib_pos = p.lib_pos + Vector2I::new(100_000, 0);
            }
        });
    }
    assert!(footprint_needs_update(&placed, id, &library));
    let pads = pad_keys(&placed, &id).len();
    assert_eq!(compare_pads(&placed, &id, &library, &lib_id).moved, pads);
}

#[test]
fn a_changed_attribute_or_pad_count_needs_an_update() {
    let file = &resistor_library()[0];
    let (library, _) = read(file);

    let (mut placed, id) = read(file);
    placed.edit_item(&id, |item| {
        if let BoardItem::Footprint(fp) = item {
            fp.attributes ^= lf_board::footprint::FP_EXCLUDE_FROM_BOM;
        }
    });
    assert!(footprint_needs_update(&placed, id, &library));

    let (mut placed, id) = read(file);
    let pad = pad_keys(&placed, &id)[0];
    placed.edit_item(&id, |item| {
        if let BoardItem::Footprint(fp) = item {
            fp.pads.retain(|k| *k != pad);
        }
    });
    placed.remove_owned_item(&pad);
    assert!(footprint_needs_update(&placed, id, &library));
}

/// A footprint of two courtyard lines that share a start x and a silkscreen rectangle, with
/// `start_x` for the second line's start x and the rectangle given as `rect`.
fn drift_footprint(start_x: &str, rect: &str) -> (Board, ItemId) {
    let text = format!(
        "(footprint \"T\" (layer \"F.Cu\")\n\
         (fp_line (start -0.9 0.55) (end -0.9 1.7) (stroke (width 0.05) (type solid)) (layer \"F.CrtYd\"))\n\
         (fp_line (start {start_x} 1.7) (end 0.9 1.7) (stroke (width 0.05) (type solid)) (layer \"F.CrtYd\"))\n\
         {rect}\n)"
    );
    let board = lf_pcb_io::read_footprint(&text).unwrap();
    let id = library_id(&board);
    (board, id)
}

/// After KiCad's `FootprintParityToleratesDriftedGraphics` (test_footprint.cpp): a line whose
/// start drifted by 1 nm, which flips the order the lines sort in, and a rectangle that came
/// back from a turn as a polygon skewed by 1 nm still match the library.
#[test]
fn graphics_drifted_within_the_tolerance_need_no_update() {
    let rect = "(fp_rect (start -1.48 -0.73) (end 1.48 0.73) (stroke (width 0.05) (type solid)) \
                (fill no) (layer \"F.SilkS\"))";
    let (library, _) = drift_footprint("-0.9", rect);
    let (same, id) = drift_footprint("-0.9", rect);
    assert!(!footprint_needs_update(&same, id, &library));

    let skewed = "(fp_poly (pts (xy -1.480001 -0.73) (xy 1.48 -0.729999) (xy 1.480001 0.73) \
                  (xy -1.48 0.729999)) (stroke (width 0.05) (type solid)) (fill no) \
                  (layer \"F.SilkS\"))";
    let (drifted, id) = drift_footprint("-0.900001", skewed);
    assert!(!footprint_needs_update(&drifted, id, &library));

    // Past the tolerance, the line differs.
    let (moved, id) = drift_footprint("-0.9001", rect);
    assert!(footprint_needs_update(&moved, id, &library));
}
