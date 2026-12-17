// Ported from KiCad: none (Leadframe's check of `hit_test` against pcbnew/pad.cpp, pcbnew/pcb_track.cpp and common/eda_shape.cpp)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Which points are on an item.

#![cfg(not(target_arch = "wasm32"))]

use lf_board::hit_test::hit_test;
use lf_board::{Board, BoardItem};
use lf_geom::{Vector2I, mm_to_iu};

/// A board that holds `items`. `inner` is its inner layers.
fn board(inner: &str, items: &str) -> Board {
    let text = format!(
        "(kicad_pcb (version 20260206) (layers (0 \"F.Cu\" signal) {inner} (2 \"B.Cu\" signal))
         {items})"
    );
    lf_pcb_io::read_board(&text).expect("the board reads")
}

/// Whether the only item of `board`, or the only pad of its footprint, is hit at a place in
/// millimetres.
fn hit(board: &Board, x: f64, y: f64) -> bool {
    let p = Vector2I::new(mm_to_iu(x), mm_to_iu(y));
    let items: Vec<&BoardItem> = board.items().map(|(_, item)| item).collect();
    let fp = items.iter().find_map(|item| match item {
        BoardItem::Footprint(fp) => Some(&**fp),
        _ => None,
    });
    let mut others = items
        .iter()
        .filter(|item| !matches!(item, BoardItem::Footprint(_) | BoardItem::Field(_)));
    let item = others.next().expect("an item");
    hit_test(board, item, fp, p)
}

fn pad(body: &str) -> Board {
    let pad = format!("(pad \"1\" {body} (net \"A\"))");
    board(
        "",
        &format!("(footprint \"lib:part\" (layer \"F.Cu\") (at 0 0) {pad})"),
    )
}

#[test]
fn a_pad_is_hit_in_its_copper_or_its_hole() {
    // A circle, whose polygon is cut just inside it.
    let b = pad("smd circle (at 0 0) (size 2 2) (layers \"F.Cu\")");
    assert!(hit(&b, 0.0, 0.0) && hit(&b, 0.99, 0.0) && !hit(&b, 1.01, 0.0));
    // Its copper is beside its hole.
    let b = pad("thru_hole rect (at 10 0) (size 1 1) (drill 0.8 (offset 3 0)) (layers \"*.Cu\")");
    assert!(hit(&b, 10.0, 0.0) && hit(&b, 10.39, 0.0) && !hit(&b, 10.6, 0.0));
    assert!(hit(&b, 12.6, 0.0) && hit(&b, 13.4, 0.0) && !hit(&b, 13.6, 0.0));
    // Away from its place, with no hole.
    let b = pad("smd rect (at 20 0) (size 1 1) (drill (offset 3 0)) (layers \"F.Cu\")");
    assert!(hit(&b, 20.0, 0.0) && !hit(&b, 20.1, 0.0) && hit(&b, 23.0, 0.0));
    let b = pad(
        "smd custom (at 30 0) (size 1 1) (layers \"F.Cu\") (options (clearance outline) (anchor rect))
         (primitives (gr_poly (pts (xy 2 -1) (xy 4 -1) (xy 4 1) (xy 2 1)) (width 0) (fill yes)))",
    );
    assert!(hit(&b, 30.4, 0.0) && !hit(&b, 31.0, 0.0));
    assert!(hit(&b, 33.0, 0.0) && !hit(&b, 34.1, 0.0));
}

#[test]
fn a_track_is_hit_to_its_edge() {
    let b = board(
        "",
        "(segment (start 0 0) (end 10 0) (width 0.2) (layer \"F.Cu\") (net \"A\"))",
    );
    assert!(hit(&b, 5.0, 0.1) && !hit(&b, 5.0, 0.100_001));
    assert!(hit(&b, -0.1, 0.0) && !hit(&b, -0.100_001, 0.0));
}

#[test]
fn an_arc_is_hit_round_its_sweep() {
    // Half a circle over the top, drawn either way.
    for (start, end) in [(-5, 5), (5, -5)] {
        let b = board(
            "",
            &format!(
                "(arc (start {start} 0) (mid 0 -5) (end {end} 0) (width 0.2) (layer \"F.Cu\")
                 (net \"A\"))"
            ),
        );
        assert!(hit(&b, 0.0, -5.1) && !hit(&b, 0.0, -5.2) && !hit(&b, 0.0, -4.8));
        assert!(hit(&b, 3.0, -4.0) && hit(&b, -3.0, -4.0));
        // Not on the other half, but past an end by half the width.
        assert!(!hit(&b, 0.0, 5.0) && !hit(&b, 3.0, 4.0));
        assert!(hit(&b, 5.0, 0.1) && !hit(&b, 5.0, 0.2));
    }
}

#[test]
fn a_via_is_hit_on_the_layers_it_reaches() {
    let through = board(
        "",
        "(via (at 0 0) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"B.Cu\") (net \"A\"))",
    );
    assert!(hit(&through, 0.3, 0.0) && !hit(&through, 0.300_001, 0.0));

    let sizes = |kind: &str, layers: &str| {
        format!(
            "(via {kind} (at 0 0) (size 1) (drill 0.2) (layers {layers})
             (padstack (mode front_inner_back) (layer \"Inner\" (size 0.5))
              (layer \"B.Cu\" (size 2))) (net \"A\"))"
        )
    };
    let reach = |inner: &str, via: String| {
        let b = board(inner, &via);
        let places = [1.0, 0.5, 0.25];
        places.into_iter().find(|x| hit(&b, *x, 0.0))
    };
    let inner = "(4 \"In1.Cu\" signal) (6 \"In2.Cu\" signal)";
    let blind = |layers| reach(inner, sizes("blind", layers));
    assert_eq!(blind("\"In1.Cu\" \"In2.Cu\""), Some(0.25));
    assert_eq!(blind("\"F.Cu\" \"In1.Cu\""), Some(0.5));
    assert_eq!(blind("\"In1.Cu\" \"B.Cu\""), Some(1.0));
    // A through via reaches every layer.
    assert_eq!(reach(inner, sizes("", "\"F.Cu\" \"B.Cu\"")), Some(1.0));
}

/// A place, whether the line is there, and whether the filled shape is.
type Place = (f64, f64, bool, bool);

#[test]
fn a_shape_is_hit_on_its_line_or_anywhere_when_it_is_filled() {
    let shape = |body: &str, fill: &str| {
        board(
            "",
            &format!(
                "({body} (stroke (width 0.2) (type solid)) (fill {fill}) (layer \"F.Cu\")
                 (net \"A\"))"
            ),
        )
    };
    let cases: [(&str, &[Place]); 6] = [
        (
            "gr_circle (center 0 0) (end 5 0)",
            &[
                (0.0, 0.0, false, true),
                (0.0, 5.1, true, true),
                (0.0, 5.2, false, false),
            ],
        ),
        (
            "gr_rect (start 0 0) (end 10 5)",
            &[
                (5.0, 2.0, false, true),
                (5.0, -0.09, true, true),
                (5.0, -0.2, false, false),
            ],
        ),
        // Filled, the round corner is hit as if it were square.
        (
            "gr_rect (start 0 0) (end 10 5) (radius 2)",
            &[
                (5.0, 2.0, false, true),
                (0.1, 0.1, false, true),
                (0.6, 0.6, true, true),
            ],
        ),
        (
            "gr_poly (pts (xy 0 0) (xy 10 0) (xy 10 10))",
            &[
                (8.0, 2.0, false, true),
                (5.0, 0.0, true, true),
                (2.0, 8.0, false, false),
            ],
        ),
        // Filled, the whole sector is hit, to the centre.
        (
            "gr_arc (start -5 0) (mid 0 -5) (end 5 0)",
            &[
                (0.0, -5.0, true, true),
                (0.0, -0.5, false, true),
                (0.0, 0.5, false, false),
            ],
        ),
        (
            "gr_arc (start 5 0) (mid 0 5) (end -5 0)",
            &[
                (0.0, 5.0, true, true),
                (0.0, 0.5, false, true),
                (0.0, -5.0, false, false),
            ],
        ),
    ];
    for (body, places) in cases {
        let (line, filled) = (shape(body, "no"), shape(body, "yes"));
        for (x, y, on_line, on_fill) in places {
            assert_eq!(hit(&line, *x, *y), *on_line, "{body} at {x}, {y}");
            assert_eq!(
                hit(&filled, *x, *y),
                *on_fill,
                "{body}, filled, at {x}, {y}"
            );
        }
    }
    // Hatched, an area is hit anywhere inside it, and an arc on its line only.
    let circle = shape("gr_circle (center 0 0) (end 5 0)", "hatch");
    assert!(hit(&circle, 0.1, 0.2) && hit(&circle, 5.1, 0.0) && !hit(&circle, 5.2, 0.0));
    let arc = shape("gr_arc (start -5 0) (mid 0 -5) (end 5 0)", "hatch");
    assert!(hit(&arc, 0.0, -5.1) && !hit(&arc, 0.0, -2.0));
    let curve = shape("gr_curve (pts (xy 0 0) (xy 0 5) (xy 10 5) (xy 10 0))", "no");
    assert!(hit(&curve, 5.0, 3.75) && !hit(&curve, 5.0, 3.0));
    let line = shape("gr_line (start 0 0) (end 10 10)", "no");
    assert!(hit(&line, 5.0, 5.1) && !hit(&line, 5.0, 5.2));
    let ring = shape(
        "gr_ellipse (center 0 0) (major_radius 5) (minor_radius 2) (rotation_angle 0)",
        "no",
    );
    assert!(hit(&ring, 0.0, 2.05) && !hit(&ring, 0.0, 0.0));
}
