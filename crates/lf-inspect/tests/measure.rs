// Ported from KiCad: none (tests for Leadframe's measurements)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Measurements: the ruler's distance and angle between points and items, and the exact gap
//! between two items' shapes.

use lf_board::net_settings::NetSettings;
use lf_board::{Board, ItemId, Kiid, PcbLayerId};
use lf_geom::Vector2I;
use lf_inspect::Inspector;
use lf_inspect::frame::{Frame, Origin, PointMm};
use lf_inspect::measure::{MeasureError, MeasureTarget, Measurement, anchor, measure};

/// 1 nm in millimetres.
const NM: f64 = 1e-6;

fn uuid(n: u8) -> ItemId {
    Kiid::parse(&format!("00000000-0000-0000-0000-0000000000{n:02x}")).expect("a valid uuid")
}

fn item(n: u8) -> MeasureTarget {
    MeasureTarget::Item(uuid(n))
}

fn point(x: f64, y: f64) -> MeasureTarget {
    MeasureTarget::Point(PointMm { x, y })
}

fn read(text: &str) -> Board {
    lf_pcb_io::read_board(text).expect("the test board reads")
}

fn page(board: &Board) -> lf_inspect::ResolvedFrame {
    Frame::default().resolve(board)
}

fn gap(m: &Measurement) -> f64 {
    m.gap_mm.expect("an item to item measurement has a gap")
}

fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= NM,
        "{actual} differs from {expected} by more than 1 nm"
    );
}

const EMPTY: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal)))
"#;

#[test]
fn point_to_point_3_4_5() {
    let board = read(EMPTY);
    let m = measure(
        &board,
        &point(0.0, 0.0),
        &point(3.0, 4.0),
        None,
        &page(&board),
    )
    .unwrap();
    close(m.anchors.dx, 3.0);
    close(m.anchors.dy, 4.0);
    close(m.anchors.distance, 5.0);
    // Y points down on the page, so (3, 4) is below and to the right: clockwise as seen.
    close(m.anchors.angle_deg, -(4f64.atan2(3.0).to_degrees()));
    assert_eq!(m.bbox_centers, m.anchors);
    assert_eq!(m.gap_mm, None);
}

#[test]
fn angle_matches_ruler() {
    let board = read(EMPTY);
    // Up and to the right on screen: KiCad's ruler reads θ = 45°.
    let m = measure(
        &board,
        &point(0.0, 0.0),
        &point(1.0, -1.0),
        None,
        &page(&board),
    )
    .unwrap();
    close(m.anchors.angle_deg, 45.0);
    close(m.anchors.dx, 1.0);
    close(m.anchors.dy, -1.0);
    close(m.anchors.distance, 2f64.sqrt());

    // The same two points in a frame with Y up, from an origin elsewhere: the angle keeps its
    // sense, dy flips and the distance stays.
    let y_up = Frame {
        origin: Origin::Point(5.0, 5.0),
        y_up: true,
    }
    .resolve(&board);
    let m = measure(&board, &point(-5.0, 5.0), &point(-4.0, 6.0), None, &y_up).unwrap();
    close(m.anchors.angle_deg, 45.0);
    close(m.anchors.dx, 1.0);
    close(m.anchors.dy, 1.0);
    close(m.anchors.distance, 2f64.sqrt());

    // Straight left is 180°, straight down on screen −90°, in either frame.
    let m = measure(&board, &point(0.0, 0.0), &point(-2.0, 0.0), None, &y_up).unwrap();
    close(m.anchors.angle_deg, 180.0);
    let m = measure(&board, &point(0.0, 0.0), &point(0.0, -2.0), None, &y_up).unwrap();
    close(m.anchors.angle_deg, -90.0);
}

const TRACKS: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal))
  (segment (start 0 0) (end 10 0) (width 0.25) (layer "F.Cu")
    (uuid "00000000-0000-0000-0000-000000000001"))
  (segment (start 2 1) (end 8 1) (width 0.3) (layer "F.Cu")
    (uuid "00000000-0000-0000-0000-000000000002"))
  (segment (start 12 3) (end 15 7) (width 0.2) (layer "F.Cu")
    (uuid "00000000-0000-0000-0000-000000000003"))
  (segment (start 5 -1) (end 5 1.5) (width 0.1) (layer "F.Cu")
    (uuid "00000000-0000-0000-0000-000000000004")))
"#;

#[test]
fn gap_two_tracks() {
    let board = read(TRACKS);
    let frame = page(&board);
    // Parallel, 1 mm apart centre to centre, less half of each width.
    let m = measure(&board, &item(1), &item(2), None, &frame).unwrap();
    close(gap(&m), 1.0 - 0.125 - 0.15);
    // The anchors are the tracks' midpoints, (5, 0) and (5, 1).
    close(m.anchors.dx, 0.0);
    close(m.anchors.dy, 1.0);
    close(m.anchors.angle_deg, -90.0);
    assert_eq!(anchor(&board, &uuid(1)), Vector2I::new(5_000_000, 0));
    // The index gives the same anchor, and none for an item the board hasn't.
    let inspector = Inspector::new(&board, NetSettings::default());
    assert_eq!(
        inspector.anchor(&board, &uuid(1)),
        Some(Vector2I::new(5_000_000, 0))
    );
    assert_eq!(inspector.anchor(&board, &uuid(99)), None);
    // End to end, along neither track.
    let m = measure(&board, &item(1), &item(3), Some(PcbLayerId::F_CU), &frame).unwrap();
    close(gap(&m), 13f64.sqrt() - 0.125 - 0.1);
    // The gap doesn't depend on the order.
    let back = measure(&board, &item(3), &item(1), None, &frame).unwrap();
    close(gap(&back), gap(&m));
    close(back.anchors.distance, m.anchors.distance);
}

const ARC_AND_CIRCLES: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user))
  (gr_arc (start 10 0) (mid 0 10) (end -10 0) (stroke (width 0.2) (type solid)) (layer "F.SilkS")
    (uuid "00000000-0000-0000-0000-000000000001"))
  (gr_circle (center 0 20) (end 0 23) (stroke (width 0.1) (type solid)) (fill no) (layer "F.SilkS")
    (uuid "00000000-0000-0000-0000-000000000002"))
  (gr_circle (center 0 -20) (end 0 -17) (stroke (width 0.1) (type solid)) (fill no) (layer "F.SilkS")
    (uuid "00000000-0000-0000-0000-000000000003"))
  (gr_circle (center 0 0) (end 0 4) (stroke (width 0.1) (type solid)) (fill yes) (layer "F.SilkS")
    (uuid "00000000-0000-0000-0000-000000000004"))
  (arc (start 10 0) (mid 0 10) (end -10 0) (width 0.5) (layer "F.Cu")
    (uuid "00000000-0000-0000-0000-000000000005")))
"#;

#[test]
fn gap_arc_to_circle() {
    let board = read(ARC_AND_CIRCLES);
    let frame = page(&board);
    // The circle below the arc's middle: centre to centre 20, less both radii and half pens.
    let m = measure(&board, &item(1), &item(2), None, &frame).unwrap();
    close(gap(&m), 20.0 - 10.0 - 3.0 - 0.1 - 0.05);
    // The anchors are the two centres.
    close(m.anchors.dy, 20.0);
    close(m.anchors.distance, 20.0);
    // The circle above lies off the arc's sweep: the nearer end answers.
    let m = measure(&board, &item(1), &item(3), None, &frame).unwrap();
    close(gap(&m), 500f64.sqrt() - 3.0 - 0.1 - 0.05);
    // A filled disc inside the arc's circle, off its pen: the gap is to the arc's inner edge.
    let m = measure(&board, &item(1), &item(4), None, &frame).unwrap();
    close(gap(&m), 10.0 - 0.1 - (4.0 + 0.05));
    // A track arc of a width: the same circle 20 − 10 − 3 away, less its half width.
    let m = measure(&board, &item(5), &item(2), None, &frame).unwrap();
    close(gap(&m), 20.0 - 10.0 - 3.0 - 0.25 - 0.05);
    // A track arc's anchor is its centre, as `PCB_ARC::GetPosition` gives it.
    assert_eq!(anchor(&board, &uuid(5)), Vector2I::new(0, 0));
    assert_eq!(anchor(&board, &uuid(1)), Vector2I::new(0, 0));
}

const POLY_WITH_ARC: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user))
  (gr_poly (pts (arc (start 10 0) (mid 0 10) (end -10 0))) (stroke (width 0.2) (type solid))
    (fill yes) (layer "F.SilkS") (uuid "00000000-0000-0000-0000-000000000001"))
  (gr_circle (center 0 20) (end 0 23) (stroke (width 0.1) (type solid)) (fill no) (layer "F.SilkS")
    (uuid "00000000-0000-0000-0000-000000000002"))
  (gr_line (start 0 9.99) (end 0.001 9.99) (stroke (width 0.001) (type solid)) (layer "F.SilkS")
    (uuid "00000000-0000-0000-0000-000000000003")))
"#;

#[test]
fn gap_polygon_arc_is_exact() {
    let board = read(POLY_WITH_ARC);
    let frame = page(&board);
    // A half disc whose edge is an arc of radius 10: the circle of radius 3 about (0, 20) is
    // exactly 7 from it, less the two half pens. Flattened, the arc would sit inside the true
    // one and read more.
    let m = measure(&board, &item(1), &item(2), None, &frame).unwrap();
    close(gap(&m), 20.0 - 10.0 - 3.0 - 0.1 - 0.05);
    // A short line just inside the arc, more than a pen's width from it: inside the half disc,
    // whose only chord is the straight edge, so the arc alone bounds it there.
    let m = measure(&board, &item(1), &item(3), None, &frame).unwrap();
    assert_eq!(gap(&m), 0.0);
}

const OVERLAPS: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user))
  (segment (start 0 0) (end 10 0) (width 0.25) (layer "F.Cu")
    (uuid "00000000-0000-0000-0000-000000000001"))
  (segment (start 5 -1) (end 5 1.5) (width 0.1) (layer "F.Cu")
    (uuid "00000000-0000-0000-0000-000000000002"))
  (segment (start 0 0.3) (end 10 0.3) (width 0.4) (layer "F.Cu")
    (uuid "00000000-0000-0000-0000-000000000003"))
  (gr_poly (pts (xy 20 -10) (xy 40 -10) (xy 40 10) (xy 20 10)) (stroke (width 0) (type solid))
    (fill yes) (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000004"))
  (segment (start 29 0) (end 31 0) (width 0.1) (layer "F.Cu")
    (uuid "00000000-0000-0000-0000-000000000005")))
"#;

#[test]
fn gap_overlap_is_zero() {
    let board = read(OVERLAPS);
    let frame = page(&board);
    // Crossing tracks.
    let m = measure(&board, &item(1), &item(2), None, &frame).unwrap();
    assert_eq!(gap(&m), 0.0);
    // Parallel tracks whose copper overlaps.
    let m = measure(&board, &item(1), &item(3), None, &frame).unwrap();
    assert_eq!(gap(&m), 0.0);
    // A track wholly inside a filled polygon, far from its edges.
    let m = measure(&board, &item(4), &item(5), None, &frame).unwrap();
    assert_eq!(gap(&m), 0.0);
    let m = measure(&board, &item(5), &item(4), None, &frame).unwrap();
    assert_eq!(gap(&m), 0.0);
    // The polygon's anchor is its box's centre.
    assert_eq!(anchor(&board, &uuid(4)), Vector2I::new(30_000_000, 0));
}

const PADS: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user)
    (13 "F.Paste" user))
  (footprint "Test:P" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000010") (at 10 10)
    (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")
      (uuid "00000000-0000-0000-0000-000000000001"))
    (pad "2" thru_hole circle (at 3 0) (size 1 1) (drill 0.5) (layers "*.Cu" "*.Mask")
      (uuid "00000000-0000-0000-0000-000000000002"))
    (pad "3" smd roundrect (at 0 4) (size 2 1) (layers "F.Cu" "F.Paste" "F.Mask")
      (roundrect_rratio 0.25) (uuid "00000000-0000-0000-0000-000000000003"))
    (pad "4" smd oval (at 3 4) (size 1 2) (layers "F.Cu" "F.Paste" "F.Mask")
      (uuid "00000000-0000-0000-0000-000000000004")))
  (segment (start 15 5) (end 15 15) (width 0.2) (layer "B.Cu")
    (uuid "00000000-0000-0000-0000-000000000005"))
  (segment (start 14.5 5) (end 14.5 15) (width 0.2) (layer "F.Cu")
    (uuid "00000000-0000-0000-0000-000000000006")))
"#;

#[test]
fn gap_pad_polygons_on_layer() {
    let board = read(PADS);
    let frame = page(&board);
    // A square pad and a round one on the front copper: 3 apart, less half of each.
    let m = measure(&board, &item(1), &item(2), Some(PcbLayerId::F_CU), &frame).unwrap();
    close(gap(&m), 3.0 - 0.5 - 0.5);
    // A pad's anchor is its centre on the board.
    assert_eq!(
        anchor(&board, &uuid(2)),
        Vector2I::new(13_000_000, 10_000_000)
    );
    close(m.anchors.dx, 3.0);
    // The rounded rectangle's corner, exactly: its inner box reaches (0.75, 3.75) from the
    // footprint, then the corner radius of 0.25 and the round pad's radius of 0.5.
    let m = measure(&board, &item(3), &item(2), Some(PcbLayerId::F_CU), &frame).unwrap();
    close(
        gap(&m),
        (2.25f64.powi(2) + 3.75f64.powi(2)).sqrt() - 0.25 - 0.5,
    );
    // An oval, 1 wide and 2 tall, beside the rounded rectangle: 3 apart, less 1 and 0.5.
    let m = measure(&board, &item(3), &item(4), Some(PcbLayerId::F_CU), &frame).unwrap();
    close(gap(&m), 3.0 - 1.0 - 0.5);
    // The round pad to the back track, on the back copper only.
    let m = measure(&board, &item(2), &item(5), Some(PcbLayerId::B_CU), &frame).unwrap();
    close(gap(&m), 2.0 - 0.5 - 0.1);
    // With no layer, every shape counts: the front track is nearer.
    let m = measure(&board, &item(2), &item(6), None, &frame).unwrap();
    close(gap(&m), 1.5 - 0.5 - 0.1);
    // The footprint measures by its pads; its anchor is its position.
    let m = measure(
        &board,
        &item(0x10),
        &item(6),
        Some(PcbLayerId::F_CU),
        &frame,
    )
    .unwrap();
    close(gap(&m), 1.5 - 0.5 - 0.1);
    assert_eq!(
        anchor(&board, &uuid(0x10)),
        Vector2I::new(10_000_000, 10_000_000)
    );
    // The inspector measures the same, from its own index.
    let inspector = Inspector::new(&board, NetSettings::default());
    assert_eq!(
        inspector.measure(&board, &item(3), &item(2), Some(PcbLayerId::F_CU), &frame),
        measure(&board, &item(3), &item(2), Some(PcbLayerId::F_CU), &frame)
    );
}

#[test]
fn no_shared_layer_error() {
    let board = read(PADS);
    let frame = page(&board);
    // The square pad has no back copper.
    assert_eq!(
        measure(&board, &item(1), &item(5), Some(PcbLayerId::B_CU), &frame),
        Err(MeasureError::NoSharedLayer)
    );
    // The front track has none either.
    assert_eq!(
        measure(&board, &item(2), &item(6), Some(PcbLayerId::B_CU), &frame),
        Err(MeasureError::NoSharedLayer)
    );
    // An item the board doesn't have.
    let missing = uuid(0x7f);
    assert_eq!(
        measure(
            &board,
            &item(1),
            &MeasureTarget::Item(missing),
            None,
            &frame
        ),
        Err(MeasureError::UnknownItem(missing))
    );
    // A point has no layer to share: the layer doesn't matter.
    let m = measure(
        &board,
        &point(0.0, 0.0),
        &item(1),
        Some(PcbLayerId::B_CU),
        &frame,
    )
    .unwrap();
    assert_eq!(m.gap_mm, None);
}

/// The tier 1 boards of the corpus that come from KiCad's demos.
fn demo_boards() -> Vec<String> {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");
    let manifest = std::fs::read_to_string(format!("{root}/corpus/manifest.toml"))
        .expect("corpus/manifest.toml");
    let mut boards = Vec::new();
    let mut path: Option<String> = None;
    for line in manifest.lines() {
        let line = line.trim();
        if line == "[[board]]" {
            path = None;
        } else if let Some(p) = line.strip_prefix("path = ") {
            path = Some(p.trim_matches('"').to_string());
        } else if line == "tier = 1"
            && let Some(p) = &path
            && p.starts_with("vendor/kicad/demos/")
        {
            boards.push(format!("{root}/{p}"));
        }
    }
    boards
}

#[test]
fn measure_every_item_of_the_demos() {
    let boards = demo_boards();
    assert!(boards.len() >= 10, "found {} demo boards", boards.len());
    for path in boards {
        // The two largest boards (tens of megabytes) add time and no new kinds.
        if std::fs::metadata(&path).unwrap().len() > 20_000_000 {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let board = lf_pcb_io::read_board(&text).unwrap_or_else(|e| panic!("{path}: {e}"));
        let frame = page(&board);
        let inspector = Inspector::new(&board, NetSettings::default());
        let ids: Vec<ItemId> = board.items().map(|(id, _)| *id).collect();
        // Items against their neighbours, a few hundred pairs a board: either way round, the
        // same gap.
        let stride = (ids.len() / 300).max(1);
        for pair in ids.windows(2).step_by(stride) {
            let (a, b) = (MeasureTarget::Item(pair[0]), MeasureTarget::Item(pair[1]));
            let there = inspector.measure(&board, &a, &b, None, &frame).unwrap();
            let back = inspector.measure(&board, &b, &a, None, &frame).unwrap();
            assert_eq!(
                there.gap_mm.is_some(),
                back.gap_mm.is_some(),
                "{path}: {pair:?}"
            );
            if let (Some(gap), Some(back)) = (there.gap_mm, back.gap_mm) {
                assert!(gap.is_finite() && gap >= 0.0, "{path}: {pair:?}");
                assert!((gap - back).abs() <= NM, "{path}: {pair:?}");
            }
            close(there.anchors.distance, back.anchors.distance);
        }
    }
}

/// A four-layer board with a through via at the origin, 0.6 mm over a 0.3 mm hole, that removes
/// its unused inner layers; a track of its net on In1.Cu that ends on it; and a track of
/// another net on In2.Cu, starting a millimetre to its right.
const UNUSED_LAYERS: &str = r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.0")
  (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal))
  (via (at 0 0) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu")
    (remove_unused_layers yes) (keep_end_layers yes) (net "A")
    (uuid "00000000-0000-0000-0000-000000000001"))
  (segment (start 0 0) (end -5 0) (width 0.2) (layer "In1.Cu") (net "A")
    (uuid "00000000-0000-0000-0000-000000000002"))
  (segment (start 1 0) (end 5 0) (width 0.2) (layer "In2.Cu") (net "B")
    (uuid "00000000-0000-0000-0000-000000000003"))
  (segment (start 1 0) (end 5 0) (width 0.2) (layer "In1.Cu") (net "B")
    (uuid "00000000-0000-0000-0000-000000000004")))
"#;

#[test]
fn measure_ignores_copper_that_is_not_there() {
    let board = read(UNUSED_LAYERS);
    let frame = page(&board);
    let c = lf_connectivity::Connectivity::build(&board);
    let inspector = Inspector::with_text_variables(
        &board,
        c.flashing(),
        NetSettings::default(),
        Default::default(),
    );
    let m = |to: u8, layer: PcbLayerId| {
        inspector
            .measure(&board, &item(1), &item(to), Some(layer), &frame)
            .unwrap()
    };
    // On In2.Cu the via has no ring: the gap is to its hole, as KiCad's clearance test takes it.
    close(gap(&m(3, PcbLayerId(6))), 1.0 - 0.1 - 0.15);
    // On In1.Cu its ring is there.
    close(gap(&m(4, PcbLayerId::IN1_CU)), 1.0 - 0.1 - 0.3);
}

/// A four-layer board with a footprint at the origin holding a plated pad, 1.2 mm over a
/// 0.6 mm hole, that removes its unused inner layers and nothing connects to; and a track on
/// In2.Cu, starting two millimetres to its right.
const UNUSED_PAD: &str = r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.0")
  (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal))
  (footprint "Test:H" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000010") (at 0 0)
    (pad "1" thru_hole circle (at 0 0) (size 1.2 1.2) (drill 0.6) (layers "*.Cu")
      (remove_unused_layers yes) (keep_end_layers yes)
      (uuid "00000000-0000-0000-0000-000000000011")))
  (segment (start 2 0) (end 5 0) (width 0.2) (layer "In2.Cu") (net "B")
    (uuid "00000000-0000-0000-0000-000000000003")))
"#;

#[test]
fn measure_takes_a_plated_pad_without_copper_as_its_hole() {
    let board = read(UNUSED_PAD);
    let frame = page(&board);
    let c = lf_connectivity::Connectivity::build(&board);
    let inspector = Inspector::with_text_variables(
        &board,
        c.flashing(),
        NetSettings::default(),
        Default::default(),
    );
    let m = inspector
        .measure(&board, &item(0x11), &item(3), Some(PcbLayerId(6)), &frame)
        .unwrap();
    close(gap(&m), 2.0 - 0.1 - 0.3);
    // Without the engine's answer the pad has copper there.
    let m = measure(&board, &item(0x11), &item(3), Some(PcbLayerId(6)), &frame).unwrap();
    close(gap(&m), 2.0 - 0.1 - 0.6);
}
