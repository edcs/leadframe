// Ported from KiCad: none (tests for Leadframe's board outline and holes)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The board outline and its holes: Edge.Cuts chained into outlines and cutouts, the pieces
//! that don't close, footprint Edge.Cuts, and the drilled holes by class, in a frame.

use std::collections::{BTreeMap, BTreeSet};

use lf_board::Board;
use lf_inspect::Geometry;
use lf_inspect::frame::{BoxMm, Frame, Origin, PointMm, ResolvedFrame};
use lf_inspect::outline::{BoardOutline, HoleClass, OutlineError, OutlineOptions, board_outline};

/// 1 nm in millimetres.
const NM: f64 = 1e-6;

fn vendor(path: &str) -> String {
    let path = format!("{}/../../vendor/kicad/{path}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

fn read(text: &str) -> Board {
    lf_pcb_io::read_board(text).expect("the test board reads")
}

fn page(board: &Board) -> ResolvedFrame {
    Frame::default().resolve(board)
}

fn outline(board: &Board, opts: &OutlineOptions) -> BoardOutline {
    board_outline(board, opts, &page(board)).expect("the options are valid")
}

fn classes(set: &[HoleClass]) -> BTreeSet<HoleClass> {
    set.iter().copied().collect()
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= NM,
        "{actual} differs from {expected} by more than 1 nm"
    );
}

fn close_point(actual: PointMm, x: f64, y: f64) {
    close(actual.x, x);
    close(actual.y, y);
}

/// A point as a key, to the nanometre.
fn key(p: PointMm) -> (i64, i64) {
    ((p.x * 1e6).round() as i64, (p.y * 1e6).round() as i64)
}

/// Every `(head ...)` list in a file's text whose body mentions `needle`, with its body.
fn lists<'a>(text: &'a str, head: &str, needle: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let open = format!("({head}");
    let mut from = 0;
    while let Some(at) = text[from..].find(&open) {
        let start = from + at;
        let after = text.as_bytes()[start + open.len()];
        from = start + open.len();
        if !after.is_ascii_whitespace() {
            continue;
        }
        let mut depth = 0;
        let mut end = start;
        for (i, b) in text[start..].bytes().enumerate() {
            match b {
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = start + i + 1;
                        break;
                    }
                }
                _ => {}
            }
        }
        let body = &text[start..end];
        if body.contains(needle) {
            out.push(body);
        }
    }
    out
}

/// The numbers after `(name ` in a list's body.
fn numbers(body: &str, name: &str) -> Vec<f64> {
    let open = format!("({name} ");
    let at = body
        .find(&open)
        .unwrap_or_else(|| panic!("{name} in {body}"));
    let rest = &body[at + open.len()..];
    rest[..rest.find(')').unwrap()]
        .split_whitespace()
        .map(|n| n.parse().unwrap())
        .collect()
}

#[test]
fn pic_programmer_outline_matches_edge_cuts() {
    let text = vendor("demos/pic_programmer/pic_programmer.kicad_pcb");
    let board = read(&text);
    let got = outline(&board, &OutlineOptions::default());

    // Every Edge.Cuts line's ends, from the file's own text.
    let edges = lists(&text, "gr_line", "\"Edge.Cuts\"");
    assert_eq!(edges.len(), 5);
    let mut ends = BTreeSet::new();
    for e in &edges {
        for name in ["start", "end"] {
            let n = numbers(e, name);
            ends.insert(key(PointMm { x: n[0], y: n[1] }));
        }
    }

    assert_eq!(got.outlines.len(), 1);
    assert!(got.outlines[0].cutouts.is_empty());
    let outer: BTreeSet<_> = got.outlines[0].outer.iter().map(|p| key(*p)).collect();
    assert_eq!(outer, ends);
    assert_eq!(got.outlines[0].outer.len(), ends.len());
    assert!(got.open_segments.is_empty());
    assert_eq!(got.shapes.len(), 5);
    assert!(
        got.shapes
            .iter()
            .all(|s| matches!(s.geometry, Geometry::Segment { .. }))
    );
    assert_eq!(
        got.bbox_mm,
        Some(BoxMm {
            x_min: 73.66,
            y_min: 40.64,
            x_max: 233.68,
            y_max: 139.7
        })
    );
    close(got.tolerance_mm, 0.005);
    close(got.thickness_mm, 1.6);

    // The NPTH pads, from the file: every one is a hole, those in the mounting-hole footprints
    // as `mounting`.
    let npth = lists(&text, "pad", "np_thru_hole").len();
    assert_eq!(got.holes.len(), npth);
    assert!(!got.truncated);
    let mounting: Vec<_> = got
        .holes
        .iter()
        .filter(|h| h.class == HoleClass::Mounting)
        .collect();
    assert_eq!(
        mounting.len(),
        lists(&text, "footprint", "\"MountingHole:").len()
    );
    for h in &mounting {
        assert_eq!(h.drill.shape, "circle");
        close(h.drill.size_mm.x, 4.3);
        assert!(h.owner_ref.is_some());
    }

    // In a frame from the lower-left corner with Y up, the board starts at the origin.
    let frame = Frame {
        origin: Origin::Point(73.66, 139.7),
        y_up: true,
    }
    .resolve(&board);
    let up = board_outline(&board, &OutlineOptions::default(), &frame).unwrap();
    let b = up.bbox_mm.unwrap();
    close(b.x_min, 0.0);
    close(b.y_min, 0.0);
    close(b.x_max, 160.02);
    close(b.y_max, 99.06);
    for p in &up.outlines[0].outer {
        assert!(p.x > -NM && p.y > -NM, "{p:?} is outside the board");
    }
    for (a, b) in got.holes.iter().zip(&up.holes) {
        close_point(
            b.position_mm,
            a.position_mm.x - 73.66,
            139.7 - a.position_mm.y,
        );
    }
}

#[test]
fn vcu118_npth_holes_match_file() {
    let text = vendor(
        "qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb",
    );
    let board = read(&text);

    // The default classes: VCU118 (an Allegro import) has no NPTH pads and no mounting-hole
    // footprints at all, so it lists no holes; `cm5_minima_npth_holes_match_file` checks NPTH
    // holes on a board that has them.
    let got = outline(&board, &OutlineOptions::default());
    assert!(lists(&text, "pad", "np_thru_hole").is_empty());
    assert!(lists(&text, "footprint", "\"MountingHole:").is_empty());
    assert!(got.holes.is_empty());
    assert!(!got.truncated);
    assert!(got.open_segments.is_empty(), "{:?}", got.open_segments);
    assert!(!got.outlines.is_empty());
    assert_eq!(got.outlines.len(), 1);
    assert!(got.outlines[0].cutouts.is_empty());
    let edges = [
        lists(&text, "gr_line", "\"Edge.Cuts\""),
        lists(&text, "gr_arc", "\"Edge.Cuts\""),
    ]
    .concat();
    assert_eq!(got.shapes.len(), edges.len());
    // Every line end is a corner of the outline; the arcs bulge inside the lines' extent.
    let outer: BTreeSet<_> = got.outlines[0].outer.iter().map(|p| key(*p)).collect();
    for e in lists(&text, "gr_line", "\"Edge.Cuts\"") {
        for name in ["start", "end"] {
            let n = numbers(e, name);
            assert!(outer.contains(&key(PointMm { x: n[0], y: n[1] })));
        }
    }
    assert_eq!(
        got.bbox_mm,
        Some(BoxMm {
            x_min: -7.375,
            y_min: -164.0,
            x_max: 230.125,
            y_max: 9.175
        })
    );

    // Every class: each drilled pad and each via in the file, vias in file order after pads.
    let all = OutlineOptions {
        include: classes(&[
            HoleClass::Npth,
            HoleClass::Mounting,
            HoleClass::Pth,
            HoleClass::Via,
        ]),
        limit: 10_000,
        ..OutlineOptions::default()
    };
    let got = outline(&board, &all);
    let vias = lists(&text, "via", "(drill ");
    let drilled_pads = lists(&text, "pad", "(drill ")
        .into_iter()
        .filter(|p| numbers(p, "drill").iter().any(|d| *d > 0.0))
        .count();
    assert_eq!(got.holes.len(), drilled_pads + vias.len());
    assert!(!got.truncated);
    let got_vias: Vec<_> = got
        .holes
        .iter()
        .filter(|h| h.class == HoleClass::Via)
        .collect();
    assert_eq!(got_vias.len(), vias.len());
    for (hole, via) in got_vias.iter().zip(&vias) {
        let at = numbers(via, "at");
        close_point(hole.position_mm, at[0], at[1]);
        close(hole.drill.size_mm.x, numbers(via, "drill")[0]);
        assert_eq!(hole.owner_ref, None);
    }
    assert!(
        got.holes[..drilled_pads]
            .iter()
            .all(|h| h.class != HoleClass::Via)
    );
}

const EMPTY: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user)))
"#;

#[test]
fn no_edge_cuts_is_empty() {
    let board = read(EMPTY);
    let got = outline(&board, &OutlineOptions::default());
    assert!(got.outlines.is_empty());
    assert!(got.shapes.is_empty());
    assert!(got.open_segments.is_empty());
    assert!(got.holes.is_empty());
    assert_eq!(got.bbox_mm, None);
    assert!(!got.truncated);
    close(got.thickness_mm, 1.6);
}

/// A 20 by 10 rectangle of lines, its last line ending `gap` short of the first's start.
fn rectangle_with_gap(gap: f64) -> String {
    format!(
        r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (general (thickness 1.2))
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (gr_line (start 0 0) (end 20 0) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts")
    (uuid "00000000-0000-0000-0000-000000000001"))
  (gr_line (start 20 0) (end 20 10) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts")
    (uuid "00000000-0000-0000-0000-000000000002"))
  (gr_line (start 20 10) (end 0 10) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts")
    (uuid "00000000-0000-0000-0000-000000000003"))
  (gr_line (start 0 10) (end 0 {gap}) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts")
    (uuid "00000000-0000-0000-0000-000000000004")))
"#
    )
}

#[test]
fn gap_reports_open_segments() {
    // A 0.1 mm gap: nothing closes, and the four lines come back as one open run.
    let board = read(&rectangle_with_gap(0.1));
    let got = outline(&board, &OutlineOptions::default());
    assert!(got.outlines.is_empty());
    assert_eq!(got.shapes.len(), 4);
    assert_eq!(got.open_segments.len(), 1);
    let open = &got.open_segments[0];
    let ids: BTreeSet<_> = open.ids.iter().cloned().collect();
    let want: BTreeSet<_> = (1..=4)
        .map(|n| format!("00000000-0000-0000-0000-00000000000{n}"))
        .collect();
    assert_eq!(ids, want);
    let ends = [open.points[0], *open.points.last().unwrap()];
    let ends: BTreeSet<_> = ends.into_iter().map(key).collect();
    assert_eq!(
        ends,
        [
            key(PointMm { x: 0.0, y: 0.0 }),
            key(PointMm { x: 0.0, y: 0.1 })
        ]
        .into_iter()
        .collect()
    );
    assert_eq!(
        got.bbox_mm,
        Some(BoxMm {
            x_min: 0.0,
            y_min: 0.0,
            x_max: 20.0,
            y_max: 10.0
        })
    );
    close(got.thickness_mm, 1.2);

    // KiCad's chaining epsilon is 0.01 mm: a 0.005 mm gap closes, 0.02 mm doesn't.
    let board = read(&rectangle_with_gap(0.005));
    let got = outline(&board, &OutlineOptions::default());
    assert_eq!(got.outlines.len(), 1);
    assert_eq!(got.outlines[0].outer.len(), 4);
    assert!(got.open_segments.is_empty());
    let board = read(&rectangle_with_gap(0.02));
    assert!(
        outline(&board, &OutlineOptions::default())
            .outlines
            .is_empty()
    );
}

/// A 20 by 10 stadium (two lines and two half-circle arcs, one drawn backwards) with a round
/// cutout of radius 2 and a bezier-edged slot.
const STADIUM: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (gr_line (start 0 0) (end 20 0) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts")
    (uuid "00000000-0000-0000-0000-000000000001"))
  (gr_arc (start 20 10) (mid 25 5) (end 20 0) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts")
    (uuid "00000000-0000-0000-0000-000000000002"))
  (gr_line (start 20 10) (end 0 10) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts")
    (uuid "00000000-0000-0000-0000-000000000003"))
  (gr_arc (start 0 10) (mid -5 5) (end 0 0) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts")
    (uuid "00000000-0000-0000-0000-000000000004"))
  (gr_circle (center 6 5) (end 8 5) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts")
    (uuid "00000000-0000-0000-0000-000000000005"))
  (gr_curve (pts (xy 12 4) (xy 13 3) (xy 15 3) (xy 16 4)) (stroke (width 0.05) (type solid))
    (layer "Edge.Cuts") (uuid "00000000-0000-0000-0000-000000000006"))
  (gr_line (start 16 4) (end 12 4) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts")
    (uuid "00000000-0000-0000-0000-000000000007")))
"#;

/// The most a chord from `a` to `b` strays from a circle of `radius` about `c`.
fn sagitta(a: PointMm, b: PointMm, c: (f64, f64), radius: f64) -> f64 {
    let mid = ((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
    radius - (mid.0 - c.0).hypot(mid.1 - c.1)
}

#[test]
fn arcs_and_circle_cutout() {
    let board = read(STADIUM);
    for tolerance in [0.005, 0.05] {
        let opts = OutlineOptions {
            tolerance_mm: tolerance,
            ..OutlineOptions::default()
        };
        let got = outline(&board, &opts);
        close(got.tolerance_mm, tolerance);
        assert!(got.open_segments.is_empty(), "{:?}", got.open_segments);
        assert_eq!(got.outlines.len(), 1);
        let o = &got.outlines[0];
        assert_eq!(o.cutouts.len(), 2);

        // The outer edge: points on the lines or the arcs, no chord further from an arc than
        // the tolerance.
        let on_arc = |p: PointMm| {
            let c = if p.x > 10.0 { 20.0 } else { 0.0 };
            ((p.x - c).hypot(p.y - 5.0) - 5.0).abs() <= NM
        };
        for p in &o.outer {
            let on_line =
                (p.y.abs() <= NM || (p.y - 10.0).abs() <= NM) && p.x >= -NM && p.x <= 20.0 + NM;
            assert!(on_line || on_arc(*p), "{p:?} is off the outline");
        }
        let n = o.outer.len();
        for i in 0..n {
            let (a, b) = (o.outer[i], o.outer[(i + 1) % n]);
            if on_arc(a) && on_arc(b) && (a.x > 10.0) == (b.x > 10.0) && (a.x - 10.0).abs() > 9.0 {
                let c = if a.x > 10.0 { 20.0 } else { 0.0 };
                assert!(
                    sagitta(a, b, (c, 5.0), 5.0) <= tolerance + NM,
                    "{a:?} to {b:?}"
                );
            }
        }

        // The round cutout, its points on the circle.
        let round = o
            .cutouts
            .iter()
            .find(|c| {
                c.iter()
                    .all(|p| ((p.x - 6.0).hypot(p.y - 5.0) - 2.0).abs() <= NM)
            })
            .expect("the circle is a cutout");
        for i in 0..round.len() {
            let (a, b) = (round[i], round[(i + 1) % round.len()]);
            assert!(sagitta(a, b, (6.0, 5.0), 2.0) <= tolerance + NM);
        }

        // The slot: the bezier and its closing line.
        let slot = o
            .cutouts
            .iter()
            .find(|c| {
                c.iter()
                    .all(|p| p.x >= 12.0 - NM && p.x <= 16.0 + NM && p.y < 4.5)
            })
            .expect("the bezier slot is a cutout");
        assert!(slot.len() > 4);

        // The box is the exact extent of the arcs, not of their flattened points.
        assert_eq!(
            got.bbox_mm,
            Some(BoxMm {
                x_min: -5.0,
                y_min: 0.0,
                x_max: 25.0,
                y_max: 10.0
            })
        );
        assert_eq!(got.shapes.len(), 7);
        assert!(matches!(got.shapes[1].geometry, Geometry::Arc { .. }));
    }

    // A finer tolerance cuts the arcs into more pieces.
    let coarse = outline(
        &board,
        &OutlineOptions {
            tolerance_mm: 0.05,
            ..OutlineOptions::default()
        },
    );
    let fine = outline(&board, &OutlineOptions::default());
    assert!(fine.outlines[0].outer.len() > coarse.outlines[0].outer.len());
}

/// A board outline drawn half on the board and half in a turned footprint, a footprint whose
/// Edge.Cuts circle has its pads around it (a cutout, as KiCad makes it), and a footprint whose
/// Edge.Cuts rectangle has no pads (it joins the board's own chaining and nests as a cutout).
const FOOTPRINT_EDGES: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (footprint "Test:Corner" (layer "F.Cu") (uuid "00000000-0000-0000-0000-0000000000a0") (at 40 0 90)
    (property "Reference" "EDGE1" (at 0 0 0) (layer "F.SilkS") (uuid "00000000-0000-0000-0000-0000000000a1")
      (effects (font (size 1 1) (thickness 0.15))))
    (fp_line (start 0 0) (end -30 0) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts")
      (uuid "00000000-0000-0000-0000-0000000000a2"))
    (fp_line (start -30 0) (end -30 -40) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts")
      (uuid "00000000-0000-0000-0000-0000000000a3")))
  (footprint "Test:Hole" (layer "F.Cu") (uuid "00000000-0000-0000-0000-0000000000b0") (at 10 10)
    (property "Reference" "H1" (at 0 0 0) (layer "F.SilkS") (uuid "00000000-0000-0000-0000-0000000000b1")
      (effects (font (size 1 1) (thickness 0.15))))
    (fp_circle (center 0 0) (end 2 0) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts")
      (uuid "00000000-0000-0000-0000-0000000000b2"))
    (pad "1" smd rect (at 4 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")
      (uuid "00000000-0000-0000-0000-0000000000b3")))
  (footprint "Test:Window" (layer "F.Cu") (uuid "00000000-0000-0000-0000-0000000000c0") (at 30 20)
    (property "Reference" "W1" (at 0 0 0) (layer "F.SilkS") (uuid "00000000-0000-0000-0000-0000000000c1")
      (effects (font (size 1 1) (thickness 0.15))))
    (fp_rect (start -2 -1) (end 2 1) (stroke (width 0.05) (type solid)) (fill no) (layer "Edge.Cuts")
      (uuid "00000000-0000-0000-0000-0000000000c2")))
  (gr_line (start 0 30) (end 0 0) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts")
    (uuid "00000000-0000-0000-0000-000000000001"))
  (gr_line (start 0 0) (end 40 0) (stroke (width 0.05) (type solid)) (layer "Edge.Cuts")
    (uuid "00000000-0000-0000-0000-000000000002")))
"#;

#[test]
fn footprint_edge_cuts_join_outline() {
    let board = read(FOOTPRINT_EDGES);
    let got = outline(&board, &OutlineOptions::default());
    assert!(got.open_segments.is_empty(), "{:?}", got.open_segments);
    assert_eq!(got.outlines.len(), 1);
    let o = &got.outlines[0];
    // The footprint turned 90 degrees: its lines run from (40, 0) to (40, 30) and to (0, 30).
    let outer: BTreeSet<_> = o.outer.iter().map(|p| key(*p)).collect();
    let want: BTreeSet<_> = [(0.0, 0.0), (40.0, 0.0), (40.0, 30.0), (0.0, 30.0)]
        .into_iter()
        .map(|(x, y)| key(PointMm { x, y }))
        .collect();
    assert_eq!(outer, want);
    assert_eq!(o.cutouts.len(), 2);
    assert!(o.cutouts.iter().any(|c| {
        c.iter()
            .all(|p| ((p.x - 10.0).hypot(p.y - 10.0) - 2.0).abs() <= NM)
    }));
    let window: BTreeSet<_> = [(28.0, 19.0), (32.0, 19.0), (32.0, 21.0), (28.0, 21.0)]
        .into_iter()
        .map(|(x, y)| key(PointMm { x, y }))
        .collect();
    assert!(
        o.cutouts
            .iter()
            .any(|c| c.iter().map(|p| key(*p)).collect::<BTreeSet<_>>() == window)
    );
    // Shapes in footprints come back placed on the board, footprints first as KiCad visits
    // them.
    assert_eq!(got.shapes.len(), 6);
    match &got.shapes[0].geometry {
        Geometry::Segment { start, end, .. } => {
            close_point(*start, 40.0, 0.0);
            close_point(*end, 40.0, 30.0);
        }
        g => panic!("{g:?}"),
    }
    assert_eq!(got.shapes[5].id, "00000000-0000-0000-0000-000000000002");
    assert_eq!(
        got.bbox_mm,
        Some(BoxMm {
            x_min: 0.0,
            y_min: 0.0,
            x_max: 40.0,
            y_max: 30.0
        })
    );
}

/// A mounting hole, a connector with a turned oblong plated hole (its pad shape offset from
/// its hole) and an NPTH peg, and a via.
const HOLES: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (setup (aux_axis_origin 10 50))
  (net 0 "")
  (footprint "MountingHole:MountingHole_3.2mm_M3" (layer "F.Cu") (uuid "00000000-0000-0000-0000-0000000000a0") (at 20 20)
    (property "Reference" "H1" (at 0 0 0) (layer "F.SilkS") (uuid "00000000-0000-0000-0000-0000000000a1")
      (effects (font (size 1 1) (thickness 0.15))))
    (attr exclude_from_pos_files exclude_from_bom)
    (pad "" np_thru_hole circle (at 0 0) (size 3.2 3.2) (drill 3.2) (layers "*.Cu" "*.Mask")
      (uuid "00000000-0000-0000-0000-0000000000a2")))
  (footprint "Connector:Jack" (layer "F.Cu") (uuid "00000000-0000-0000-0000-0000000000b0") (at 30 40 90)
    (property "Reference" "J1" (at 0 0 0) (layer "F.SilkS") (uuid "00000000-0000-0000-0000-0000000000b1")
      (effects (font (size 1 1) (thickness 0.15))))
    (pad "1" thru_hole oval (at 2 0 90) (size 3 2) (drill oval 2 1 (offset 0.5 0)) (layers "*.Cu" "*.Mask")
      (uuid "00000000-0000-0000-0000-0000000000b2"))
    (pad "" np_thru_hole circle (at -3 0 90) (size 1.5 1.5) (drill 1.5) (layers "*.Cu" "*.Mask")
      (uuid "00000000-0000-0000-0000-0000000000b3"))
    (pad "2" smd rect (at 0 3) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")
      (uuid "00000000-0000-0000-0000-0000000000b4")))
  (via (at 15 45) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net 0)
    (uuid "00000000-0000-0000-0000-0000000000c0")))
"#;

#[test]
fn include_pth_and_vias() {
    let board = read(HOLES);

    // By default, the mounting hole and the NPTH peg, in board order.
    let got = outline(&board, &OutlineOptions::default());
    let summary: Vec<_> = got
        .holes
        .iter()
        .map(|h| (h.class, h.owner_ref.clone()))
        .collect();
    assert_eq!(
        summary,
        vec![
            (HoleClass::Mounting, Some("H1".to_string())),
            (HoleClass::Npth, Some("J1".to_string())),
        ]
    );
    close_point(got.holes[0].position_mm, 20.0, 20.0);
    close(got.holes[0].drill.size_mm.x, 3.2);
    // The peg at (-3, 0) in a footprint turned 90 degrees anticlockwise on screen.
    close_point(got.holes[1].position_mm, 30.0, 43.0);

    // Plated holes and vias only.
    let opts = OutlineOptions {
        include: classes(&[HoleClass::Pth, HoleClass::Via]),
        ..OutlineOptions::default()
    };
    let got = outline(&board, &opts);
    assert_eq!(got.holes.len(), 2);
    let pth = &got.holes[0];
    assert_eq!(pth.class, HoleClass::Pth);
    assert_eq!(pth.owner_ref.as_deref(), Some("J1"));
    assert_eq!(pth.drill.shape, "oblong");
    close(pth.drill.size_mm.x, 2.0);
    close(pth.drill.size_mm.y, 1.0);
    close(pth.drill.rotation_deg, 90.0);
    // The hole's centre is the pad's position; the offset moves only the copper.
    close_point(pth.position_mm, 30.0, 38.0);
    let via = &got.holes[1];
    assert_eq!(via.class, HoleClass::Via);
    assert_eq!(via.owner_ref, None);
    assert_eq!(via.drill.shape, "circle");
    close(via.drill.size_mm.x, 0.3);
    close(via.drill.size_mm.y, 0.3);
    close_point(via.position_mm, 15.0, 45.0);

    // In the aux frame with Y up.
    let frame = Frame {
        origin: Origin::Aux,
        y_up: true,
    }
    .resolve(&board);
    let up = board_outline(&board, &opts, &frame).unwrap();
    close_point(up.holes[1].position_mm, 5.0, 5.0);
    close(up.holes[0].drill.rotation_deg, 90.0);
}

/// The drill in a pad's text: its shape and its first size (`None` without a drill token).
fn pad_drill(pad: &str) -> Option<(&'static str, f64)> {
    let at = pad.find("(drill ")?;
    let rest = &pad[at + "(drill ".len()..];
    let rest = &rest[..rest.find(['(', ')']).unwrap()];
    let mut words = rest.split_whitespace().peekable();
    let oval = words.peek() == Some(&"oval");
    if oval {
        words.next();
    }
    let sizes: Vec<f64> = words.map(|w| w.parse().unwrap()).collect();
    let shape = if oval && sizes.len() == 2 && sizes[0] != sizes[1] {
        "oblong"
    } else {
        "circle"
    };
    Some((shape, sizes[0]))
}

/// A drilled pad as the file gives it: its board position from the footprint's `(at x y
/// angle)` and the pad's own `(at x y)` (KiCad's `RotatePoint`, anticlockwise on a Y-down
/// screen), its drill, its footprint's reference, and its class: in a footprint named
/// `MountingHole...` the largest hole is `mounting`, every other hole is `npth` or `pth` by its
/// pad type. In file order.
struct FileHole {
    class: HoleClass,
    at: PointMm,
    shape: &'static str,
    size: f64,
    reference: String,
}

fn file_holes(text: &str) -> Vec<FileHole> {
    let mut out = Vec::new();
    for fp in lists(text, "footprint", "") {
        let name = fp.split('"').nth(1).unwrap();
        let mounting = name.starts_with("MountingHole:")
            || name
                .split(':')
                .nth(1)
                .is_some_and(|n| n.starts_with("MountingHole"));
        let at = numbers(fp, "at");
        let angle = at.get(2).copied().unwrap_or(0.0).to_radians();
        let reference = fp
            .split("(property \"Reference\" \"")
            .nth(1)
            .map(|r| r[..r.find('"').unwrap()].to_string())
            .unwrap_or_default();
        let mut holes = Vec::new();
        for pad in lists(fp, "pad", "") {
            let class = match pad.split_whitespace().nth(2) {
                Some("thru_hole") => HoleClass::Pth,
                Some("np_thru_hole") => HoleClass::Npth,
                _ => continue,
            };
            let Some((shape, size)) = pad_drill(pad) else {
                continue;
            };
            if size <= 0.0 {
                continue;
            }
            let local = numbers(pad, "at");
            let (c, s) = (angle.cos(), angle.sin());
            let at = PointMm {
                x: at[0] + local[0] * c + local[1] * s,
                y: at[1] - local[0] * s + local[1] * c,
            };
            holes.push(FileHole {
                class,
                at,
                shape,
                size,
                reference: reference.clone(),
            });
        }
        if mounting {
            let largest = holes.iter().map(|h| h.size).fold(0.0, f64::max);
            for h in holes.iter_mut().filter(|h| h.size == largest) {
                h.class = HoleClass::Mounting;
            }
        }
        out.extend(holes);
    }
    out
}

fn same_hole(hole: &lf_inspect::Hole, want: &FileHole) {
    assert_eq!(hole.class, want.class);
    near(hole.position_mm, want.at);
    assert_eq!(hole.drill.shape, want.shape);
    close(hole.drill.size_mm.x, want.size);
    assert_eq!(hole.owner_ref.as_deref(), Some(want.reference.as_str()));
}

/// Within 2 nm: the board holds positions to the nanometre.
fn near(actual: PointMm, expected: PointMm) {
    assert!(
        (actual.x - expected.x).abs() <= 2.0 * NM && (actual.y - expected.y).abs() <= 2.0 * NM,
        "{actual:?} isn't {expected:?}"
    );
}

const CM5_MINIMA: &str = "demos/cm5_minima/CM5_MINIMA_3.kicad_pcb";

#[test]
fn cm5_minima_npth_holes_match_file() {
    let text = vendor(CM5_MINIMA);
    let board = read(&text);
    let all = file_holes(&text);
    let want: Vec<&FileHole> = all
        .iter()
        .filter(|h| matches!(h.class, HoleClass::Npth | HoleClass::Mounting))
        .collect();
    assert!(
        want.iter().filter(|h| h.class == HoleClass::Npth).count() >= 10,
        "cm5_minima has its NPTH pads"
    );
    assert!(want.iter().any(|h| h.class == HoleClass::Mounting));
    let got = outline(&board, &OutlineOptions::default());
    assert_eq!(got.holes.len(), want.len());
    for (hole, want) in got.holes.iter().zip(want) {
        same_hole(hole, want);
    }
}

#[test]
fn cm5_minima_pth_positions_match_file() {
    let text = vendor(CM5_MINIMA);
    let board = read(&text);
    let all = file_holes(&text);
    let want: Vec<&FileHole> = all.iter().filter(|h| h.class == HoleClass::Pth).collect();
    // Among them, the shield pads of the USB-C sockets, turned 180 degrees.
    assert!(
        lists(&text, "footprint", "thru_hole oval")
            .iter()
            .any(|fp| numbers(fp, "at").get(2) == Some(&180.0))
    );
    let opts = OutlineOptions {
        include: classes(&[HoleClass::Pth]),
        limit: 10_000,
        ..OutlineOptions::default()
    };
    let got = outline(&board, &opts);
    assert!(!got.truncated);
    assert_eq!(got.holes.len(), want.len());
    for (hole, want) in got.holes.iter().zip(want) {
        same_hole(hole, want);
    }
}

/// KiCad's `MountingHole_3.2mm_M3_Pad_Via`: a 3.2 mm plated hole ringed by eight 0.7 mm vias,
/// all pad 1.
const PAD_VIA: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user))
  (footprint "MountingHole:MountingHole_3.2mm_M3_Pad_Via" (layer "F.Cu") (uuid "00000000-0000-0000-0000-0000000000a0") (at 50 50)
    (property "Reference" "H2" (at 0 -4.2 0) (layer "F.SilkS") (uuid "00000000-0000-0000-0000-0000000000a1")
      (effects (font (size 1 1) (thickness 0.15))))
    (attr exclude_from_pos_files exclude_from_bom)
    (pad "1" thru_hole circle (at -2.4 0) (size 1.2 1.2) (drill 0.7) (layers "*.Cu" "*.Mask") (uuid "00000000-0000-0000-0000-0000000000b1"))
    (pad "1" thru_hole circle (at -1.697056 -1.697056) (size 1.2 1.2) (drill 0.7) (layers "*.Cu" "*.Mask") (uuid "00000000-0000-0000-0000-0000000000b2"))
    (pad "1" thru_hole circle (at -1.697056 1.697056) (size 1.2 1.2) (drill 0.7) (layers "*.Cu" "*.Mask") (uuid "00000000-0000-0000-0000-0000000000b3"))
    (pad "1" thru_hole circle (at 0 -2.4) (size 1.2 1.2) (drill 0.7) (layers "*.Cu" "*.Mask") (uuid "00000000-0000-0000-0000-0000000000b4"))
    (pad "1" thru_hole circle (at 0 0) (size 6.4 6.4) (drill 3.2) (layers "*.Cu" "*.Mask") (uuid "00000000-0000-0000-0000-0000000000b0"))
    (pad "1" thru_hole circle (at 0 2.4) (size 1.2 1.2) (drill 0.7) (layers "*.Cu" "*.Mask") (uuid "00000000-0000-0000-0000-0000000000b5"))
    (pad "1" thru_hole circle (at 1.697056 -1.697056) (size 1.2 1.2) (drill 0.7) (layers "*.Cu" "*.Mask") (uuid "00000000-0000-0000-0000-0000000000b6"))
    (pad "1" thru_hole circle (at 1.697056 1.697056) (size 1.2 1.2) (drill 0.7) (layers "*.Cu" "*.Mask") (uuid "00000000-0000-0000-0000-0000000000b7"))
    (pad "1" thru_hole circle (at 2.4 0) (size 1.2 1.2) (drill 0.7) (layers "*.Cu" "*.Mask") (uuid "00000000-0000-0000-0000-0000000000b8"))))
"#;

#[test]
fn mounting_hole_with_vias_lists_one_mounting_hole() {
    let board = read(PAD_VIA);
    let got = outline(&board, &OutlineOptions::default());
    assert_eq!(got.holes.len(), 1);
    let h = &got.holes[0];
    assert_eq!(h.class, HoleClass::Mounting);
    close_point(h.position_mm, 50.0, 50.0);
    close(h.drill.size_mm.x, 3.2);
    assert_eq!(h.owner_ref.as_deref(), Some("H2"));

    // The ring of vias is plated holes of the footprint, listed when asked for.
    let opts = OutlineOptions {
        include: classes(&[HoleClass::Pth]),
        ..OutlineOptions::default()
    };
    let vias = outline(&board, &opts).holes;
    assert_eq!(vias.len(), 8);
    for v in &vias {
        assert_eq!(v.class, HoleClass::Pth);
        close(v.drill.size_mm.x, 0.7);
        let r = (v.position_mm.x - 50.0).hypot(v.position_mm.y - 50.0);
        assert!((r - 2.4).abs() < 1e-5, "{v:?}");
    }
}

#[test]
fn limit_truncates() {
    let board = read(HOLES);
    let all = classes(&[
        HoleClass::Npth,
        HoleClass::Mounting,
        HoleClass::Pth,
        HoleClass::Via,
    ]);
    let with = |limit: usize| OutlineOptions {
        include: all.clone(),
        limit,
        ..OutlineOptions::default()
    };
    let got = outline(&board, &with(2));
    assert_eq!(got.holes.len(), 2);
    assert!(got.truncated);
    assert_eq!(got.holes[0].class, HoleClass::Mounting);
    let got = outline(&board, &with(4));
    assert_eq!(got.holes.len(), 4);
    assert!(!got.truncated);
    let got = outline(&board, &with(0));
    assert!(got.holes.is_empty());
    assert!(got.truncated);

    let defaults = OutlineOptions::default();
    assert_eq!(defaults.limit, 500);
    assert_eq!(
        defaults.include,
        classes(&[HoleClass::Npth, HoleClass::Mounting])
    );
    assert_eq!(
        board_outline(&board, &with(10_001), &page(&board)).unwrap_err(),
        OutlineError::LimitTooLarge(10_001)
    );
    assert!(board_outline(&board, &with(10_000), &page(&board)).is_ok());
    for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        let opts = OutlineOptions {
            tolerance_mm: bad,
            ..OutlineOptions::default()
        };
        assert!(matches!(
            board_outline(&board, &opts, &page(&board)),
            Err(OutlineError::BadTolerance(_))
        ));
    }

    // Options read from JSON fill what they leave out with the defaults.
    let opts: OutlineOptions = serde_json::from_str(r#"{"include": ["pth", "via"]}"#).unwrap();
    assert_eq!(opts.include, classes(&[HoleClass::Pth, HoleClass::Via]));
    assert_eq!(opts.limit, 500);
    close(opts.tolerance_mm, 0.005);
    let _: BTreeMap<String, serde_json::Value> =
        serde_json::from_value(serde_json::to_value(&got).unwrap()).unwrap();
}

/// The board outline and a courtyard share one flattening: the same curve, once on Edge.Cuts
/// and once on a turned footprint's courtyard, comes back as the same points.
#[test]
fn a_courtyard_and_the_outline_agree_on_the_same_arc() {
    let board = read(
        r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (25 "Edge.Cuts" user) (31 "F.CrtYd" user "F.Courtyard"))
  (gr_arc (start 15 10) (mid 20 5) (end 25 10) (stroke (width 0.1) (type solid)) (layer "Edge.Cuts") (uuid "00000000-0000-0000-0000-000000000001"))
  (gr_arc (start 25 10) (mid 20 15) (end 15 10) (stroke (width 0.1) (type solid)) (layer "Edge.Cuts") (uuid "00000000-0000-0000-0000-000000000002"))
  (footprint "Test:Round" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000003") (at 20 10 90)
    (fp_arc (start 0 5) (mid 5 0) (end 0 -5) (stroke (width 0.05) (type solid)) (layer "F.CrtYd") (uuid "00000000-0000-0000-0000-000000000004"))
    (fp_arc (start 0 -5) (mid -5 0) (end 0 5) (stroke (width 0.05) (type solid)) (layer "F.CrtYd") (uuid "00000000-0000-0000-0000-000000000005"))))"#,
    );
    let edge = outline(&board, &OutlineOptions::default());
    assert_eq!(edge.outlines.len(), 1, "{edge:?}");
    let fp = board
        .items()
        .find_map(|(id, item)| matches!(item, lf_board::BoardItem::Footprint(_)).then_some(*id))
        .unwrap();
    let Some(Geometry::Footprint { courtyard, .. }) = lf_inspect::geometry::item_geometry(
        &board,
        &fp,
        &page(&board),
        &lf_inspect::GeometryOptions::default(),
    ) else {
        panic!("a footprint's geometry");
    };
    assert_eq!(courtyard.front.len(), 1, "{courtyard:?}");
    let points = |ring: &[PointMm]| ring.iter().map(|p| key(*p)).collect::<BTreeSet<_>>();
    let (a, b) = (
        points(&edge.outlines[0].outer),
        points(&courtyard.front[0].outline),
    );
    assert!(a.len() > 16, "{} points", a.len());
    assert_eq!(a, b);
}
