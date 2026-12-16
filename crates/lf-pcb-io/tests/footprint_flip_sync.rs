// Ported from KiCad: qa/tests/pcbnew/test_footprint_transform_sync.cpp (FootprintFlipPreservesChildRectUnderRotation, FootprintFlipPreservesChildSegmentUnderRotation, FootprintFlipPreservesChildCircleUnderRotation, FootprintFlipPreservesChildArcUnderRotation, FootprintFlipPreservesChildPolyUnderRotation, FootprintFlipPreservesChildBezierUnderRotation, FootprintFlipPreservesChildPointUnderRotation, FootprintFlipPreservesPCBTextUnderRotation, DoubleFlipIsIdentityScaledRotated, FlipLeftRightKeepsChildrenCoincident, BarcodeSurvivesFootprintFlipRoundTrip, DimensionLibCoordsSurviveFootprintFlipRoundTrip, TableFlipMirrorsAboutFootprintAnchor, TableFlipKeepsRowNumberingInReadingOrder, TableFlipReversesColumnsAndNotRows; buildCoincidentFootprint, FLIPPED_TABLE_CASE, cellsBox) @ 2608f6001b
// Deliberate differences: the KiCad cases build footprints in memory and set each child's board position, which the child turns into library values; these read a board from file text that gives the library values. A footprint child here keeps its library values and works out its board values from the footprint's transform, so "the library values" and "the board values" are checked through the same item. Where KiCad checks a few fields of a barcode or a dimension after two flips, these also check the whole item is as it was.
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use lf_board::{Board, BoardChild, BoardItem, Footprint, ItemId, Table};
use lf_geom::{Box2I, EdaAngle, FlipDirection, TransformTrs, Vector2I};
use lf_pcb_io::read_board;

const MM: i32 = 1_000_000;

/// A length in nanometres as a file gives it, in millimetres.
fn mm(nm: i32) -> String {
    let sign = if nm < 0 { "-" } else { "" };
    let abs = nm.unsigned_abs();
    format!("{sign}{}.{:06}", abs / 1_000_000, abs % 1_000_000)
}

/// A board holding one footprint with `transform` (the inside of a `(transform ...)` node) and
/// `children`.
fn board(transform: &str, children: &str) -> Board {
    let text = format!(
        "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")\n\
         (general (thickness 1.6)) (paper \"A4\")\n\
         (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal) (1 \"F.Mask\" user) (3 \"B.Mask\" user) \
         (13 \"F.Paste\" user) (15 \"B.Paste\" user) (5 \"F.SilkS\" user \"F.Silkscreen\") \
         (7 \"B.SilkS\" user \"B.Silkscreen\") (17 \"Dwgs.User\" user \"User.Drawings\") \
         (35 \"F.Fab\" user) (37 \"B.Fab\" user))\n\
         (footprint \"Lib:Part\" (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-000000000001\")\n\
         (transform {transform})\n{children}))\n"
    );
    read_board(&text).unwrap()
}

fn only_footprint(board: &Board) -> ItemId {
    board
        .children
        .iter()
        .find_map(|c| match c {
            BoardChild::Item(id) if matches!(board.item(id), Some(BoardItem::Footprint(_))) => {
                Some(*id)
            }
            _ => None,
        })
        .unwrap()
}

fn footprint(board: &Board) -> &Footprint {
    match board.item(&only_footprint(board)) {
        Some(BoardItem::Footprint(fp)) => fp,
        _ => unreachable!(),
    }
}

/// The footprint's first drawing, pad or point that `pick` accepts, picked out.
fn child<T>(board: &Board, pick: impl Fn(&BoardItem) -> Option<T>) -> T {
    let fp = footprint(board);
    fp.drawings
        .iter()
        .chain(&fp.pads)
        .chain(&fp.points)
        .find_map(|id| board.item(id).and_then(&pick))
        .expect("no such child")
}

/// Flips the footprint about its own position.
fn flip(board: &mut Board, direction: FlipDirection) {
    let id = only_footprint(board);
    let at = footprint(board).transform.translate;
    board.flip_footprint(&id, at, direction).unwrap();
}

/// The `FootprintFlipPreserves…UnderRotation` cases: a footprint at (30, 20) turned a quarter
/// turn holds `children`; one flip top to bottom about its position has to change what `probe`
/// reads. Gives what `probe` read before the flips and after a second one.
fn flip_twice<T: PartialEq + std::fmt::Debug>(
    children: &str,
    probe: impl Fn(&Board) -> T,
) -> (T, T) {
    let mut b = board("(translate 30 20) (rotate 90) (scale 1 1)", children);
    let before = probe(&b);
    flip(&mut b, FlipDirection::TopBottom);
    assert_ne!(probe(&b), before, "nothing changed after one flip");
    flip(&mut b, FlipDirection::TopBottom);
    (before, probe(&b))
}

/// [`flip_twice`], with the second flip giving back exactly what the first changed.
fn flip_preserves<T: PartialEq + std::fmt::Debug>(children: &str, probe: impl Fn(&Board) -> T) {
    let (before, after) = flip_twice(children, probe);
    assert_eq!(after, before);
}

fn shape_points(board: &Board) -> Vec<Vector2I> {
    child(board, |item| match item {
        BoardItem::Shape(s) => Some(vec![s.start, s.end, s.arc_mid, s.bezier_c1, s.bezier_c2]),
        _ => None,
    })
}

const SHAPE_TAIL: &str = "(stroke (width 0.1) (type solid)) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-000000000002\")";

#[test]
fn flip_preserves_a_child_rectangle_under_rotation() {
    flip_preserves(
        &format!("(fp_rect (start 1 1) (end 5 3) (fill no) {SHAPE_TAIL})"),
        shape_points,
    );
}

#[test]
fn flip_preserves_a_child_segment_under_rotation() {
    flip_preserves(
        &format!("(fp_line (start 1 1) (end 5 3) {SHAPE_TAIL})"),
        shape_points,
    );
}

#[test]
fn flip_preserves_a_child_circle_under_rotation() {
    flip_preserves(
        &format!("(fp_circle (center 2 2) (end 3 2) (fill no) {SHAPE_TAIL})"),
        shape_points,
    );
}

/// The library mid point mirrors with the ends, so two flips give back the one the file gave.
#[test]
fn flip_preserves_a_child_arc_under_rotation() {
    flip_preserves(
        &format!("(fp_arc (start 1 0) (mid 0.707107 0.707107) (end 0 1) {SHAPE_TAIL})"),
        shape_points,
    );
}

/// One flip has to move the vertices, so a flip that left a polygon alone would fail; two
/// give them back within a nanometre.
#[test]
fn flip_preserves_a_child_polygon_under_rotation() {
    let (before, after) = flip_twice(
        &format!("(fp_poly (pts (xy 1 1) (xy 5 1) (xy 3 4)) (fill no) {SHAPE_TAIL})"),
        |b| {
            child(b, |item| match item {
                BoardItem::Shape(s) => Some(s.poly.outline(0).points.clone()),
                _ => None,
            })
        },
    );
    assert_eq!(after.len(), before.len());
    for (a, b) in after.iter().zip(&before) {
        assert!(
            (a.x - b.x).abs() <= 1 && (a.y - b.y).abs() <= 1,
            "{a:?} is not {b:?}"
        );
    }
}

#[test]
fn flip_preserves_a_child_bezier_under_rotation() {
    flip_preserves(
        &format!("(fp_curve (pts (xy 1 1) (xy 2 4) (xy 4 0) (xy 5 3)) {SHAPE_TAIL})"),
        shape_points,
    );
}

#[test]
fn flip_preserves_a_child_point_under_rotation() {
    flip_preserves(
        "(point (at 2 1) (size 0.5) (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-000000000002\"))",
        |b| {
            let t = footprint(b).transform;
            child(b, |item| match item {
                BoardItem::Point(p) => Some(p.position(Some(&t))),
                _ => None,
            })
        },
    );
}

#[test]
fn flip_preserves_a_text_under_rotation() {
    flip_preserves(
        "(fp_text user \"X\" (at 2 1 0) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-000000000002\") (effects (font (size 1 1) (thickness 0.15))))",
        |b| {
            let t = footprint(b).transform;
            child(b, |item| match item {
                BoardItem::Text(text) => Some(text.fp_text_pos(&t)),
                _ => None,
            })
        },
    );
}

/// `buildCoincidentFootprint`: a footprint at (50, 50) turned 30 degrees and scaled by
/// `scale`, holding a pad, a segment's start, a text and a point all at the board point
/// (53, 51).
fn coincident_footprint(scale: (f64, f64)) -> Board {
    let t = TransformTrs {
        translate: Vector2I::new(50 * MM, 50 * MM),
        rotate: EdaAngle(30.0),
        scale_x: scale.0,
        scale_y: scale.1,
    };
    let lib = t.inverse_apply(Vector2I::new(53 * MM, 51 * MM));
    let (x, y) = (mm(lib.x), mm(lib.y));
    let end_x = mm(t.inverse_apply(Vector2I::new(54 * MM, 51 * MM)).x);
    let end_y = mm(t.inverse_apply(Vector2I::new(54 * MM, 51 * MM)).y);
    let children = format!(
        "(pad \"1\" smd rect (at {x} {y}) (size 1 1) (layers \"F.Cu\" \"F.Paste\" \"F.Mask\") (uuid \"00000000-0000-0000-0000-000000000002\"))\n\
         (fp_line (start {x} {y}) (end {end_x} {end_y}) (stroke (width 0.1) (type solid)) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-000000000003\"))\n\
         (fp_text user \"X\" (at {x} {y} 0) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-000000000004\") (effects (font (size 1 1) (thickness 0.15))))\n\
         (point (at {x} {y}) (size 0.5) (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-000000000005\"))"
    );
    board(
        &format!(
            "(translate 50 50) (rotate 30) (scale {} {})",
            scale.0, scale.1
        ),
        &children,
    )
}

/// The board positions of the coincident footprint's pad, segment start, text and point.
fn coincident_positions(b: &Board) -> [Vector2I; 4] {
    let t = footprint(b).transform;
    [
        child(b, |i| match i {
            BoardItem::Pad(p) => Some(p.fp_position(&t)),
            _ => None,
        }),
        child(b, |i| match i {
            BoardItem::Shape(s) => Some(t.apply(s.start)),
            _ => None,
        }),
        child(b, |i| match i {
            BoardItem::Text(text) => Some(text.fp_text_pos(&t)),
            _ => None,
        }),
        child(b, |i| match i {
            BoardItem::Point(p) => Some(p.position(Some(&t))),
            _ => None,
        }),
    ]
}

/// `CHECK_ALL_COINCIDENT`: the pad, the text and the point sit on the segment's start.
fn check_all_coincident(b: &Board, when: &str) {
    let [pad, seg, text, point] = coincident_positions(b);
    assert_eq!(pad, seg, "{when}: pad vs seg");
    assert_eq!(text, seg, "{when}: text vs seg");
    assert_eq!(point, seg, "{when}: point vs seg");
}

#[test]
fn flip_left_right_keeps_children_coincident() {
    let mut b = coincident_footprint((1.0, 1.0));
    check_all_coincident(&b, "before");
    flip(&mut b, FlipDirection::LeftRight);
    check_all_coincident(&b, "after a left-right flip");
}

#[test]
fn double_flip_is_identity_scaled_rotated() {
    for direction in [FlipDirection::TopBottom, FlipDirection::LeftRight] {
        let mut b = coincident_footprint((2.0, 1.5));
        let before = coincident_positions(&b);
        flip(&mut b, direction);
        flip(&mut b, direction);
        assert_eq!(coincident_positions(&b), before, "{direction:?}");
    }
}

#[test]
fn barcode_survives_footprint_flip_round_trip() {
    let mut b = board(
        "(translate 20 10) (rotate 30) (scale 1 1)",
        "(barcode (at 2 1 -15) (layer \"F.SilkS\") (size 3 3) (text \"12345\") (text_height 1.5) (type qr) (ecc_level M) (hide no) (knockout no) (uuid \"00000000-0000-0000-0000-000000000002\"))",
    );
    let barcode = |b: &Board| {
        child(b, |i| match i {
            BoardItem::Barcode(bc) => Some((**bc).clone()),
            _ => None,
        })
    };
    let t = footprint(&b).transform;
    let before = barcode(&b);
    let (pos, angle) = (before.position(Some(&t)), before.angle(Some(&t)));
    flip(&mut b, FlipDirection::TopBottom);
    let t1 = footprint(&b).transform;
    assert_ne!(
        barcode(&b).position(Some(&t1)),
        pos,
        "the barcode didn't move"
    );
    flip(&mut b, FlipDirection::TopBottom);
    let t2 = footprint(&b).transform;
    let after = barcode(&b);
    assert_eq!(after.lib_pos, before.lib_pos);
    assert!((after.lib_angle.0 - before.lib_angle.0).abs() < 1e-9);
    assert_eq!(after.position(Some(&t2)), pos);
    assert!((after.angle(Some(&t2)).0 - angle.0).abs() < 1e-9);
    assert_eq!(after, before);
}

#[test]
fn dimension_lib_coords_survive_footprint_flip_round_trip() {
    let mut b = board(
        "(translate 20 10) (rotate 30) (scale 1 1)",
        "(dimension (type aligned) (layer \"Dwgs.User\") (uuid \"00000000-0000-0000-0000-000000000002\") (pts (xy 1 2) (xy 5 3)) (height 2) (format (prefix \"\") (suffix \"\") (units 2) (units_format 1) (precision 3)) (style (thickness 0.1) (arrow_length 1.27) (text_position_mode 0) (arrow_direction outward) (extension_height 0.58642) (extension_offset 0) (keep_text_aligned no)) (gr_text \"4.1231\" (at 3 0 -15) (layer \"Dwgs.User\") (uuid \"00000000-0000-0000-0000-000000000003\") (effects (font (size 1 1) (thickness 0.15)))))",
    );
    let dimension = |b: &Board| {
        child(b, |i| match i {
            BoardItem::Dimension(d) => Some((**d).clone()),
            _ => None,
        })
    };
    let t = footprint(&b).transform;
    let before = dimension(&b);
    let (start, end) = (before.board_start(Some(&t)), before.board_end(Some(&t)));
    let angle = before.text.fp_text_angle(&t);
    flip(&mut b, FlipDirection::TopBottom);
    let t1 = footprint(&b).transform;
    assert_ne!(
        dimension(&b).board_start(Some(&t1)),
        start,
        "the start didn't move"
    );
    flip(&mut b, FlipDirection::TopBottom);
    let t2 = footprint(&b).transform;
    let after = dimension(&b);
    assert_eq!((after.start, after.end), (before.start, before.end));
    assert!((after.text.fp_text_angle(&t2).0 - angle.0).abs() < 1e-9);
    assert_eq!(after.board_start(Some(&t2)), start);
    assert_eq!(after.board_end(Some(&t2)), end);
    assert_eq!(after, before);
}

/// A footprint at (100, 50) holding a table on the front silkscreen whose cells start at the
/// footprint's anchor, `widths` across and `heights` down, each cell's text given by `name`.
fn table_board(widths: &[i32], heights: &[i32], name: impl Fn(usize, usize) -> String) -> Board {
    let mut cells = String::new();
    let mut y = 0;
    for (row, h) in heights.iter().enumerate() {
        let mut x = 0;
        for (col, w) in widths.iter().enumerate() {
            cells += &format!(
                "(table_cell \"{}\" (span 1 1) (start {} {}) (end {} {}) (margins 0.5 0.5 0.5 0.5) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-0000000001{row}{col}\") (effects (font (size 1 1) (thickness 0.15)) (justify left)))",
                name(row, col),
                mm(x),
                mm(y),
                mm(x + w),
                mm(y + h),
            );
            x += w;
        }
        y += h;
    }
    let list = |v: &[i32]| v.iter().map(|n| mm(*n)).collect::<Vec<_>>().join(" ");
    board(
        "(translate 100 50) (rotate 0) (scale 1 1)",
        &format!(
            "(table (uuid \"00000000-0000-0000-0000-000000000002\") (layer \"F.SilkS\") (column_count {}) (border (external yes) (header yes) (stroke (width 0.127) (type solid))) (separators (rows yes) (cols yes) (stroke (width 0.127) (type solid))) (column_widths {}) (row_heights {}) (cells {cells}))",
            widths.len(),
            list(widths),
            list(heights),
        ),
    )
}

/// `FLIPPED_TABLE_CASE`: one column, two rows, "PCB1234" over "Rev A00".
fn flipped_table_case() -> Board {
    table_board(&[5_969_000], &[1_397_000, 1_397_000], |row, _| {
        if row == 0 { "PCB1234" } else { "Rev A00" }.into()
    })
}

fn table(b: &Board) -> Table {
    child(b, |i| match i {
        BoardItem::Table(t) => Some((**t).clone()),
        _ => None,
    })
}

/// `cellsBox`: the box round every cell's corners, on the board.
fn cells_box(b: &Board) -> Box2I {
    let t = footprint(b).transform;
    let corners: Vec<Vector2I> = table(b)
        .cells
        .iter()
        .flat_map(|c| {
            [
                t.apply(c.text_box.shape.start),
                t.apply(c.text_box.shape.end),
            ]
        })
        .collect();
    let (min_x, max_x) = (
        corners.iter().map(|p| p.x).min().unwrap(),
        corners.iter().map(|p| p.x).max().unwrap(),
    );
    let (min_y, max_y) = (
        corners.iter().map(|p| p.y).min().unwrap(),
        corners.iter().map(|p| p.y).max().unwrap(),
    );
    Box2I::new(
        Vector2I::new(min_x, min_y),
        Vector2I::new(max_x - min_x, max_y - min_y),
    )
}

#[test]
fn table_flip_mirrors_about_footprint_anchor() {
    for direction in [FlipDirection::TopBottom, FlipDirection::LeftRight] {
        let mut b = flipped_table_case();
        let anchor = footprint(&b).transform.translate;
        let before = cells_box(&b);
        flip(&mut b, direction);
        let after = cells_box(&b);
        let origin = match direction {
            FlipDirection::LeftRight => {
                Vector2I::new(2 * anchor.x - before.end().x, before.origin.y)
            }
            FlipDirection::TopBottom => {
                Vector2I::new(before.origin.x, 2 * anchor.y - before.end().y)
            }
        };
        let expected = Box2I::new(origin, before.size);
        assert_eq!(
            (after.origin, after.end()),
            (expected.origin, expected.end()),
            "{direction:?}"
        );
    }
}

#[test]
fn table_flip_keeps_row_numbering_in_reading_order() {
    for direction in [FlipDirection::TopBottom, FlipDirection::LeftRight] {
        let mut b = flipped_table_case();
        flip(&mut b, direction);
        let cells = table(&b).cells;
        assert_eq!(cells[0].text_box.text.text, "PCB1234", "{direction:?}");
        assert_eq!(cells[1].text_box.text.text, "Rev A00", "{direction:?}");
    }
}

/// A single column table can't show the columns turning round, so this one has three.
#[test]
fn table_flip_reverses_columns_and_not_rows() {
    let widths = [8 * MM, 4 * MM, 6 * MM];
    let heights = [1_400_000, 2_200_000];
    let name = |row: usize, col: usize| format!("{}{}", (b'A' + col as u8) as char, row + 1);
    for direction in [FlipDirection::TopBottom, FlipDirection::LeftRight] {
        let mut b = table_board(&widths, &heights, name);
        flip(&mut b, direction);
        let t = table(&b);
        for row in 0..2 {
            for col in 0..3 {
                assert_eq!(
                    t.cells[row * 3 + col].text_box.text.text,
                    name(row, 2 - col),
                    "{direction:?} row {row} col {col}"
                );
            }
        }
    }
}
