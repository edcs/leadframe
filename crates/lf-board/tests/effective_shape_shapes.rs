// Ported from KiCad: none (Leadframe's check of the shapes `effective_shape` builds against common/eda_shape.cpp, common/line_ending.cpp and pcbnew/pad.cpp)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Copper shapes, line endings and odd-sized pads, as KiCad builds them.

#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::field_reassign_with_default)]

use std::path::Path;

use lf_geom::maths;

use lf_board::padstack::{DrillShape, PadShape};
use lf_board::stroke_params::{LineEnding, LineEndingStyle, Stroke};
use lf_board::{
    Board, BoardItem, FillMode, Flash, Footprint, Header, LayerSet, Pad, PadAttrib, PadPrimitive,
    PcbLayerId, Shape as PcbShape, ShapeKind, Via, ViaType, effective_shape,
};
use lf_geom::{
    BezierPoly, EdaAngle, Seg, Shape, ShapeEllipse, ShapeLineChain, TransformTrs, Vector2I,
    arc_from_center, polyline_of,
};

const MM: i32 = 1_000_000;
const F_CU: PcbLayerId = PcbLayerId::F_CU;
/// The board's `m_MaxError`, which `Board::new` starts at.
const MAX_ERROR: i32 = 5_000;

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

fn mm(x: f64, y: f64) -> Vector2I {
    v((x * 1e6).round() as i32, (y * 1e6).round() as i32)
}

fn board() -> Board {
    Board::new(Header {
        version: 20_240_108,
        generator: "test".to_string(),
        generator_version: None,
    })
}

fn parts_of(item: BoardItem) -> Vec<Shape> {
    match effective_shape(&board(), &item, None, F_CU, Flash::Always).expect("copper") {
        Shape::Compound(parts) => parts,
        other => panic!("not a compound: {other:?}"),
    }
}

fn copper_shape(kind: ShapeKind) -> PcbShape {
    let mut s = PcbShape::default();
    s.kind = kind;
    s.layer = F_CU;
    s
}

fn shape_parts(s: PcbShape) -> Vec<Shape> {
    parts_of(BoardItem::Shape(Box::new(s)))
}

fn segment(a: Vector2I, b: Vector2I, width: i32) -> Shape {
    Shape::Segment {
        seg: Seg::new(a, b),
        width,
    }
}

fn closed(points: &[Vector2I]) -> Shape {
    Shape::simple(ShapeLineChain::from_points(points.to_vec(), true))
}

fn read_board(relative: &str) -> Board {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew")
        .join(relative);
    lf_pcb_io::read_board(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// The copper shape on `net` in a board.
fn shape_on_net(board: &Board, net: &str) -> PcbShape {
    board
        .items()
        .find_map(|(_, item)| match item {
            BoardItem::Shape(s) if s.net.as_deref() == Some(net) => Some((**s).clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no shape on {net}"))
}

fn effective(board: &Board, s: &PcbShape) -> Vec<Shape> {
    match effective_shape(
        board,
        &BoardItem::Shape(Box::new(s.clone())),
        None,
        F_CU,
        Flash::Always,
    )
    .expect("copper")
    {
        Shape::Compound(parts) => parts,
        other => panic!("not a compound: {other:?}"),
    }
}

// Line endings.

#[test]
fn a_closed_arrow_cuts_the_body_back_and_adds_a_triangle() {
    let board = read_board("line_ending_drc/line_ending_drc_pass.kicad_pcb");
    let s = shape_on_net(&board, "SHOULD_PASS_LINE_START_ARROW_ROUTE_LINE_A");
    assert_eq!((s.start, s.end), (mm(31.0, 66.0), mm(31.0, 84.0)));
    assert_eq!(s.start_ending.style, LineEndingStyle::Arrow);
    let parts = effective(&board, &s);
    assert_eq!(parts.len(), 3);
    // The arrow is 3 mm long, so each end of the 0.6 mm body stops 3 mm short.
    assert_eq!(parts[0], segment(mm(31.0, 69.0), mm(31.0, 81.0), 600_000));
    // Its tip is on the end of the line and it opens towards the body.
    assert_eq!(
        parts[1],
        closed(&[mm(31.0, 66.0), mm(32.5, 69.0), mm(29.5, 69.0)])
    );
    assert_eq!(
        parts[2],
        closed(&[mm(31.0, 84.0), mm(29.5, 81.0), mm(32.5, 81.0)])
    );
    let whole = Shape::Compound(parts);
    // Beside the tip the body no longer reaches, where the whole line would have.
    assert!(!whole.collides_point(mm(31.2, 66.1)));
    assert!(whole.collides_point(mm(31.0, 66.5)));
    assert!(whole.collides_point(mm(31.0, 75.0)));
    assert!(!whole.collides_point(mm(31.0, 65.8)));
}

#[test]
fn an_open_arrow_leaves_the_body_and_adds_two_strokes() {
    let board = read_board("line_ending_zone_flood/line_ending_zone_flood.kicad_pcb");
    let s = shape_on_net(&board, "SHOULD_PASS_LINE_ARROW_OPEN_A");
    assert_eq!((s.start, s.end), (mm(28.0, 74.0), mm(28.0, 88.0)));
    let parts = effective(&board, &s);
    // An open arrow takes nothing off the body; each end is two strokes of the ending's own
    // stroke width.
    assert_eq!(
        parts,
        vec![
            segment(mm(28.0, 74.0), mm(28.0, 88.0), 600_000),
            segment(mm(26.5, 77.0), mm(28.0, 74.0), 600_000),
            segment(mm(28.0, 74.0), mm(29.5, 77.0), 600_000),
            segment(mm(29.5, 85.0), mm(28.0, 88.0), 600_000),
            segment(mm(28.0, 88.0), mm(26.5, 85.0), 600_000),
        ]
    );
}

#[test]
fn a_square_ending_is_closed_and_cuts_back_half_its_length() {
    let board = read_board("line_ending_zone_flood/line_ending_zone_flood.kicad_pcb");
    let s = shape_on_net(&board, "SHOULD_PASS_LINE_SQUARE_A");
    let parts = effective(&board, &s);
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[0], segment(mm(28.0, 105.5), mm(28.0, 116.5), 600_000));
    assert_eq!(
        parts[1],
        closed(&[
            mm(29.5, 102.5),
            mm(26.5, 102.5),
            mm(26.5, 105.5),
            mm(29.5, 105.5)
        ])
    );
    assert_eq!(
        parts[2],
        closed(&[
            mm(26.5, 119.5),
            mm(29.5, 119.5),
            mm(29.5, 116.5),
            mm(26.5, 116.5)
        ])
    );
}

#[test]
fn a_circle_ending_is_a_closed_ring_of_points() {
    let board = read_board("line_ending_drc/line_ending_drc_pass.kicad_pcb");
    let s = shape_on_net(&board, "SHOULD_PASS_LINE_START_CIRCLE_ROUTE_LINE_A");
    let parts = effective(&board, &s);
    assert_eq!(parts.len(), 3);
    let (a, b) = (s.start, s.end);
    // The body is cut back by half the circle's 3 mm length at each end.
    let len = maths::hypot(f64::from(b.x - a.x), f64::from(b.y - a.y)).round();
    let dir = (f64::from(b.x - a.x) / len, f64::from(b.y - a.y) / len);
    let cut = |k: f64| v((dir.0 * k).round() as i32, (dir.1 * k).round() as i32);
    assert_eq!(
        parts[0],
        segment(a + cut(1_500_000.0), b - cut(1_500_000.0), s.stroke.width)
    );
    assert!(parts[1].collides_point(a));
    assert!(parts[2].collides_point(b));
    assert!(!parts[1].collides_point(v(a.x + 1_600_000, a.y)));
}

#[test]
fn an_arc_with_arrows_is_cut_back_along_its_length() {
    let board = read_board("line_ending_zone_flood/line_ending_zone_flood.kicad_pcb");
    let s = shape_on_net(&board, "SHOULD_PASS_ARC_ARROW_A");
    let parts = effective(&board, &s);
    assert_eq!(parts.len(), 3);
    match &parts[0] {
        Shape::Arc { arc, width } => {
            assert_eq!(*width, 600_000);
            // Three millimetres along the arc, which is a little less as a chord.
            let chord = |p: Vector2I, q: Vector2I| {
                maths::hypot(f64::from(p.x - q.x), f64::from(p.y - q.y)) / 1e6
            };
            for d in [chord(arc.start, s.start), chord(arc.end, s.end)] {
                assert!((2.9..3.0).contains(&d), "cut back by {d} mm");
            }
        }
        other => panic!("{other:?}"),
    }
    // The tip of each arrow is on the end of the arc.
    assert!(parts[1].collides_point(s.start));
    assert!(parts[2].collides_point(s.end));
}

#[test]
fn a_shape_with_no_ending_is_just_its_body() {
    let board = read_board("line_ending_drc/line_ending_drc_pass.kicad_pcb");
    let s = shape_on_net(&board, "SHOULD_PASS_LINE_START_ARROW_GRAPHIC_ARC_B");
    assert_eq!(s.start_ending.style, LineEndingStyle::None);
    let parts = effective(&board, &s);
    assert_eq!(parts.len(), 1);
    assert!(matches!(parts[0], Shape::Arc { .. }));
}

#[test]
fn a_body_no_longer_than_its_endings_is_gone() {
    let mut s = copper_shape(ShapeKind::Segment);
    s.start = v(0, 0);
    s.end = v(2 * MM, 0);
    s.stroke.width = 100_000;
    s.start_ending = LineEnding {
        style: LineEndingStyle::Arrow,
        length: MM,
        width: MM,
        stroke: Stroke::default(),
    };
    s.end_ending = s.start_ending;
    // Two 1 mm arrowheads exactly use the 2 mm line.
    let parts = shape_parts(s);
    assert_eq!(parts.len(), 2);
    assert!(parts.iter().all(|p| matches!(p, Shape::Simple(_))));
}

// The shapes a copper graphic is made of.

#[test]
fn an_arc_shape_is_rebuilt_from_its_centre() {
    let mut s = copper_shape(ShapeKind::Arc);
    // A quarter circle of 10 mm radius; the middle point is a nanometre off.
    s.set_arc_geometry(v(10 * MM, 0), v(7_071_067, 7_071_068), v(0, 10 * MM));
    let parts = shape_parts(s.clone());
    assert_eq!(parts.len(), 1);
    match &parts[0] {
        Shape::Arc { arc, width } => {
            assert_eq!(*width, 100_000);
            assert_eq!(
                *arc,
                arc_from_center(v(0, 0), s.start, EdaAngle(90.0), 100_000)
            );
            assert_eq!(arc.start, s.start);
            assert_eq!(arc.end, s.end);
            // The middle comes from the rounded rotation, not from the file.
            assert_eq!(arc.mid, v(7_071_068, 7_071_068));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_circle_shape_is_a_ring_and_a_disc() {
    let mut s = copper_shape(ShapeKind::Circle);
    s.start = mm(5.0, 5.0);
    s.end = mm(8.0, 5.0);
    s.stroke.width = 200_000;
    let ring = shape_parts(s.clone());
    assert_eq!(ring.len(), 1);
    match &ring[0] {
        Shape::Arc { arc, width } => {
            assert_eq!(*width, 200_000);
            assert_eq!(arc.start, s.end);
            assert_eq!(arc.end, s.end);
            assert_eq!(arc.mid, mm(2.0, 5.0));
        }
        other => panic!("{other:?}"),
    }
    s.fill = FillMode::FilledShape;
    let filled = shape_parts(s);
    assert_eq!(filled.len(), 2);
    match &filled[0] {
        Shape::Circle(c) => assert_eq!((c.center, c.radius), (mm(5.0, 5.0), 3 * MM)),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_circle_radius_is_at_least_one_and_at_most_half_the_range() {
    let mut s = copper_shape(ShapeKind::Circle);
    s.fill = FillMode::FilledShape;
    s.stroke.width = 0;
    s.start = v(5, 5);
    s.end = v(5, 5);
    match &shape_parts(s.clone())[0] {
        Shape::Circle(c) => assert_eq!(c.radius, 1),
        other => panic!("{other:?}"),
    }
    s.start = v(-1_500_000_000, 0);
    s.end = v(1_500_000_000, 0);
    match &shape_parts(s)[0] {
        // `INT_MAX / 2.0` is 1073741823.5, which `KiROUND` takes up.
        Shape::Circle(c) => assert_eq!(c.radius, 1_073_741_824),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_bezier_shape_is_the_segments_of_its_flattened_curve() {
    let mut s = copper_shape(ShapeKind::Bezier);
    s.start = v(0, 0);
    s.bezier_c1 = mm(0.0, 10.0);
    s.bezier_c2 = mm(10.0, 10.0);
    s.end = mm(10.0, 0.0);
    s.stroke.width = 150_000;
    let poly = BezierPoly::cubic(s.start, s.bezier_c1, s.bezier_c2, s.end).get_poly(MAX_ERROR);
    assert!(poly.len() > 4);
    let expected: Vec<Shape> = poly
        .windows(2)
        .map(|w| segment(w[0], w[1], 150_000))
        .collect();
    assert_eq!(shape_parts(s), expected);
}

#[test]
fn an_ellipse_shape_is_a_polygon_and_its_sides() {
    let mut s = copper_shape(ShapeKind::Ellipse);
    s.ellipse.center = mm(5.0, 5.0);
    s.ellipse.major_radius = 4 * MM;
    s.ellipse.minor_radius = 2 * MM;
    s.ellipse.rotation = EdaAngle(30.0);
    s.stroke.width = 100_000;
    let chain = ShapeEllipse::new(s.ellipse.center, 4 * MM, 2 * MM, EdaAngle(30.0))
        .convert_to_polyline(MAX_ERROR);
    let outline = shape_parts(s.clone());
    // Unfilled: one side for each of the closed polyline's segments.
    assert_eq!(outline.len(), chain.segment_count());
    assert_eq!(
        outline[0],
        segment(chain.points[0], chain.points[1], 100_000)
    );
    s.fill = FillMode::FilledShape;
    let filled = shape_parts(s);
    assert_eq!(filled.len(), chain.segment_count() + 1);
    assert!(matches!(filled[0], Shape::Simple(_)));
    assert!(filled[0].collides_point(mm(5.0, 5.0)));
}

#[test]
fn an_elliptical_arc_has_sides_and_no_fill() {
    let mut s = copper_shape(ShapeKind::EllipseArc);
    s.ellipse.center = v(0, 0);
    s.ellipse.major_radius = 4 * MM;
    s.ellipse.minor_radius = 2 * MM;
    s.ellipse.start_angle = EdaAngle(0.0);
    s.ellipse.end_angle = EdaAngle(90.0);
    s.stroke.width = 100_000;
    s.fill = FillMode::FilledShape;
    let chain = ShapeEllipse::new_arc(
        v(0, 0),
        4 * MM,
        2 * MM,
        EdaAngle(0.0),
        EdaAngle(0.0),
        EdaAngle(90.0),
    )
    .convert_to_polyline(MAX_ERROR);
    let parts = shape_parts(s);
    assert_eq!(parts.len(), chain.segment_count());
    assert_eq!(parts[0], segment(chain.points[0], chain.points[1], 100_000));
    assert!(parts.iter().all(|p| matches!(p, Shape::Segment { .. })));
}

#[test]
fn a_hatched_fill_is_solid_for_contact() {
    let mut s = copper_shape(ShapeKind::Rectangle);
    s.start = v(0, 0);
    s.end = mm(4.0, 2.0);
    s.fill = FillMode::Hatch;
    s.stroke.width = 0;
    // No stroke to draw, so only the fill.
    let only_fill = shape_parts(s.clone());
    assert_eq!(only_fill.len(), 1);
    assert!(only_fill[0].collides_point(mm(2.0, 1.0)));
    s.stroke.width = 100_000;
    // A stroked, hatched rectangle: the fill and the four sides.
    assert_eq!(shape_parts(s).len(), 5);
}

#[test]
fn a_polygon_with_arcs_fills_and_strokes_the_same_points() {
    let arc = arc_from_center(v(5 * MM, 0), v(10 * MM, 0), EdaAngle(180.0), 0);
    let mut chain = ShapeLineChain::new();
    chain.append(v(0, 0));
    chain.append_arc(arc);
    chain.set_closed(true);
    let polyline = polyline_of(&chain);
    assert!(polyline.points.len() > 10);

    let mut s = copper_shape(ShapeKind::Poly);
    s.stroke.width = 100_000;
    s.poly.add_outline(chain);
    let outline = shape_parts(s.clone());
    // One side for each segment of the polyline the arc is cut to, and no more.
    assert_eq!(outline.len(), polyline.segment_count());
    for (i, part) in outline.iter().enumerate() {
        assert_eq!(
            *part,
            segment(polyline.segment(i).a, polyline.segment(i).b, 100_000)
        );
    }
    s.fill = FillMode::FilledShape;
    let filled = shape_parts(s);
    assert_eq!(filled.len(), polyline.segment_count() + 1);
    // Inside the half disc the arc bulges into.
    assert!(filled[0].collides_point(mm(5.0, 2.0)));
    assert!(!filled[0].collides_point(mm(5.0, -2.0)));
}

// A custom pad's primitives follow its footprint.

#[test]
fn a_custom_pad_primitive_turns_and_moves_with_its_footprint() {
    let mut pad = Pad::default();
    pad.set_attribute(PadAttrib::Smd);
    pad.set_layer_set(LayerSet::from_layers(&[F_CU]));
    pad.padstack.set_shape(PadShape::Custom, F_CU);
    pad.padstack.set_anchor_shape(PadShape::Rectangle, F_CU);
    pad.padstack.set_size(v(MM / 2, MM / 2), F_CU);
    pad.lib_pos = mm(1.0, 0.0);
    let mut primitive = copper_shape(ShapeKind::Segment);
    primitive.start = v(0, 0);
    primitive.end = mm(2.0, 0.0);
    primitive.stroke.width = 100_000;
    pad.padstack.add_primitive(
        PadPrimitive {
            shape: primitive,
            is_proxy_item: false,
        },
        F_CU,
    );
    let mut fp = Footprint::default();
    fp.transform = TransformTrs {
        translate: mm(10.0, 10.0),
        rotate: EdaAngle::ANGLE_90,
        scale_x: 1.0,
        scale_y: 1.0,
    };
    let shape = effective_shape(
        &board(),
        &BoardItem::Pad(Box::new(pad)),
        Some(&fp),
        F_CU,
        Flash::Always,
    )
    .unwrap();
    // The pad is at (1, 0) in its footprint, which a quarter turn puts at (0, -1) from the
    // footprint's origin; its 2 mm primitive, drawn along x, now runs up the board from there.
    assert!(shape.collides_point(mm(10.0, 9.0)));
    assert!(shape.collides_point(mm(10.0, 8.0)));
    assert!(shape.collides_point(mm(10.0, 7.0)));
    assert!(!shape.collides_point(mm(10.0, 6.5)));
    assert!(!shape.collides_point(mm(11.5, 9.0)));
    assert!(!shape.collides_point(mm(10.0, 11.0)));
}

// Halving an odd size rounds.

fn smd_pad(shape: PadShape, size: Vector2I) -> Pad {
    let mut pad = Pad::default();
    pad.set_attribute(PadAttrib::Smd);
    pad.set_layer_set(LayerSet::from_layers(&[F_CU]));
    pad.padstack.set_shape(shape, F_CU);
    pad.padstack.set_size(size, F_CU);
    pad
}

#[test]
fn an_oval_pad_of_odd_size_rounds_its_half_sizes() {
    let pad = smd_pad(PadShape::Oval, v(1_000_001, 400_001));
    let parts = parts_of(BoardItem::Pad(Box::new(pad)));
    // `size / 2` is (500001, 200001), not the (500000, 200000) a truncating halving gives.
    assert_eq!(parts, vec![segment(v(-300_000, 0), v(300_000, 0), 400_002)]);
}

#[test]
fn a_trapezoid_delta_of_one_rounds_up_to_one() {
    let mut pad = smd_pad(PadShape::Trapezoid, v(2 * MM, MM));
    *pad.padstack.trapezoid_delta_size_mut(F_CU) = v(1, 1);
    let parts = parts_of(BoardItem::Pad(Box::new(pad.clone())));
    // `delta / 2` is (1, 1), which skews the corners by a nanometre; truncated to (0, 0) the
    // body would be the plain rectangle.
    assert_eq!(parts.len(), 1);
    assert!(matches!(parts[0], Shape::Simple(_)));
    assert!(!parts[0].collides_point(v(-MM - 2, MM / 2 + 3)));
    assert!(parts[0].collides_point(v(0, 0)));
    // With no delta it is the rectangle.
    *pad.padstack.trapezoid_delta_size_mut(F_CU) = v(0, 0);
    let plain = parts_of(BoardItem::Pad(Box::new(pad)));
    assert!(matches!(plain[0], Shape::Rect(_)));
}

#[test]
fn an_oblong_hole_of_odd_size_rounds_its_half_sizes() {
    let mut pad = Pad::default();
    pad.padstack.drill.shape = DrillShape::Oblong;
    pad.padstack.drill.size = v(1_000_001, 400_001);
    let hole = match effective_shape(
        &board(),
        &BoardItem::Pad(Box::new(pad)),
        None,
        F_CU,
        Flash::Never,
    )
    .unwrap()
    {
        Shape::Compound(parts) => parts,
        other => panic!("{other:?}"),
    };
    assert_eq!(hole, vec![segment(v(-300_000, 0), v(300_000, 0), 400_002)]);
}

// A via with no drill of its own.

#[test]
fn a_via_without_a_drill_takes_the_default_class_drill() {
    let mut board = board();
    board
        .design_settings
        .net_settings
        .default_netclass
        .via_drill = Some(400_000);
    board
        .design_settings
        .net_settings
        .default_netclass
        .microvia_drill = Some(150_000);
    let mut via = Via::default();
    via.set_width(F_CU, 800_000);
    via.set_drill(0);
    let hole = |via: &Via| match effective_shape(
        &board,
        &BoardItem::Via(Box::new(via.clone())),
        None,
        F_CU,
        Flash::Never,
    )
    .unwrap()
    {
        Shape::Circle(c) => c.radius,
        other => panic!("{other:?}"),
    };
    assert_eq!(hole(&via), 200_000);
    via.via_type = ViaType::Microvia;
    assert_eq!(hole(&via), 75_000);
    // A drill of its own wins.
    via.set_drill(300_000);
    assert_eq!(hole(&via), 150_000);
}

// A filled polygon with arcs is filled as the plain outline is.

/// A closed outline of the centre and one arc of `sweep` degrees from (10 mm, 0).
fn sector_chain(sweep: f64) -> ShapeLineChain {
    let mut chain = ShapeLineChain::new();
    chain.append(v(0, 0));
    chain.append_arc(arc_from_center(v(0, 0), v(10 * MM, 0), EdaAngle(sweep), 0));
    chain.set_closed(true);
    chain
}

/// Whether a probe is clearly inside the sector, clearly outside, or too near an edge to say.
fn sector_answer(sweep: f64, p: Vector2I) -> Option<bool> {
    let (x, y) = (f64::from(p.x) / 1e6, f64::from(p.y) / 1e6);
    let r = maths::hypot(x, y);
    if (r - 10.0).abs() < 0.1 || r < 0.2 || x.abs() < 0.1 || y.abs() < 0.1 {
        return None;
    }
    let mut angle = maths::atan2(y, x).to_degrees();
    if angle < 0.0 {
        angle += 360.0;
    }
    Some(r < 10.0 && angle < sweep)
}

fn check_fill(name: &str, sweep: f64, fill: &Shape, plain: &Shape) {
    for i in -12..=12 {
        for j in -12..=12 {
            let p = mm(f64::from(i) + 0.37, f64::from(j) + 0.21);
            assert_eq!(
                fill.collides_point(p),
                plain.collides_point(p),
                "{name}: {p:?} differs from the plain outline"
            );
            if let Some(inside) = sector_answer(sweep, p) {
                assert_eq!(fill.collides_point(p), inside, "{name}: {p:?}");
            }
        }
    }
    // The points a corrupt outline got wrong.
    if sweep == 90.0 {
        for p in [mm(6.0, 6.0), mm(8.0, 3.0), mm(5.0, 6.0)] {
            assert!(fill.collides_point(p), "{name}: {p:?}");
        }
    }
}

#[test]
fn a_filled_polygon_with_arcs_is_the_outline_it_was_given() {
    for (name, sweep) in [
        ("quarter", 90.0),
        ("half", 180.0),
        ("three quarters", 270.0),
    ] {
        let chain = sector_chain(sweep);
        let plain = Shape::simple(chain.clone());
        let mut s = copper_shape(ShapeKind::Poly);
        s.stroke.width = 0;
        s.fill = FillMode::FilledShape;
        s.poly.add_outline(chain.clone());
        let parts = shape_parts(s);
        assert_eq!(parts.len(), 1, "{name}");
        check_fill(&format!("{name} shape"), sweep, &parts[0], &plain);

        // The same outline as a primitive of a custom pad.
        let mut pad = Pad::default();
        pad.set_attribute(PadAttrib::Smd);
        pad.set_layer_set(LayerSet::from_layers(&[F_CU]));
        pad.padstack.set_shape(PadShape::Custom, F_CU);
        pad.padstack.set_anchor_shape(PadShape::Rectangle, F_CU);
        pad.padstack.set_size(v(1, 1), F_CU);
        let mut primitive = copper_shape(ShapeKind::Poly);
        primitive.stroke.width = 0;
        primitive.fill = FillMode::FilledShape;
        primitive.poly.add_outline(chain);
        pad.padstack.add_primitive(
            PadPrimitive {
                shape: primitive,
                is_proxy_item: false,
            },
            F_CU,
        );
        let shape = effective_shape(
            &board(),
            &BoardItem::Pad(Box::new(pad)),
            None,
            F_CU,
            Flash::Always,
        )
        .unwrap();
        check_fill(&format!("{name} pad"), sweep, &shape, &plain);
    }
}

// An old board carries its net classes, and a via with no drill takes its net's.

const OLD_BOARD: &str = r#"(kicad_pcb (version 20171130) (host pcbnew 5.1.0)
  (general (thickness 1.6))
  (page A4)
  (layers (0 F.Cu signal) (31 B.Cu signal))
  (net 0 "")
  (net 1 "WIDE")
  (net 2 "TINY")
  (net 3 "PLAIN")
  (net_class Default "This is the default net class."
    (clearance 0.2) (trace_width 0.25) (via_dia 0.8) (via_drill 0.5)
    (uvia_dia 0.3) (uvia_drill 0.1) (diff_pair_width 0.2) (diff_pair_gap 0.25))
  (net_class Big ""
    (clearance 0.2) (trace_width 0.25) (via_dia 1.2) (via_drill 0.9)
    (uvia_dia 0.3) (uvia_drill 0.1) (diff_pair_width 0.2) (diff_pair_gap 0.25)
    (add_net WIDE))
  (net_class Small ""
    (clearance 0.2) (trace_width 0.25) (via_dia 0.6) (via_drill 0.3)
    (uvia_dia 0.3) (uvia_drill 0.1) (diff_pair_width 0.2) (diff_pair_gap 0.25)
    (add_net TINY))
  (via (at 1 1) (size 1.2) (layers F.Cu B.Cu) (net 1))
  (via (at 2 2) (size 0.6) (layers F.Cu B.Cu) (net 2))
  (via (at 3 3) (size 0.8) (layers F.Cu B.Cu) (net 3))
  (via (at 4 4) (size 0.8) (drill 0.35) (layers F.Cu B.Cu) (net 1))
)"#;

#[test]
fn a_drillless_via_takes_the_drill_of_its_own_net_class() {
    let board = lf_pcb_io::read_board(OLD_BOARD).unwrap();
    let hole = |at: Vector2I| {
        let item = board
            .items()
            .map(|(_, item)| item)
            .find(|item| matches!(item, BoardItem::Via(v) if v.position == at))
            .expect("via");
        match effective_shape(&board, item, None, F_CU, Flash::Never).unwrap() {
            Shape::Circle(c) => 2 * c.radius,
            other => panic!("{other:?}"),
        }
    };
    assert_eq!(hole(mm(1.0, 1.0)), 900_000);
    assert_eq!(hole(mm(2.0, 2.0)), 300_000);
    // A net in no class has the default class's.
    assert_eq!(hole(mm(3.0, 3.0)), 500_000);
    // A drill of its own wins.
    assert_eq!(hole(mm(4.0, 4.0)), 350_000);
}
