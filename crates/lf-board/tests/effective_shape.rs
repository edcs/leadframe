// Ported from KiCad: none (Leadframe's check of `effective_shape` and the flashing rules against pcbnew/pad.cpp and pcbnew/pcb_track.cpp)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The copper of each item as shapes, and which layers a pad or via has copper on.

#![cfg(not(target_arch = "wasm32"))]
#![allow(clippy::field_reassign_with_default)]

use lf_board::pad_shape::{PadPolygon, round_rect_radius, transform_shape_to_polygon};
use lf_board::padstack::{DrillShape, PadShape, PostMachiningMode, UnconnectedLayerMode};
use lf_board::{
    Arc, Board, BoardItem, Flash, Flashing, Footprint, Header, ItemId, Kiid, LayerDef, LayerSet,
    Pad, PadAttrib, PadPrimitive, PcbLayerId, Shape as PcbShape, ShapeKind, Track, Via, ViaType,
    ZoneLayerOverride, effective_shape, pad_flashes, via_flashes,
};
use lf_geom::{Seg, Shape, ShapeLineChain, TransformTrs, Vector2I};

const MM: i32 = 1_000_000;
const MAX_ERROR: i32 = 5_000;
const F_CU: PcbLayerId = PcbLayerId::F_CU;
const B_CU: PcbLayerId = PcbLayerId::B_CU;
const IN1_CU: PcbLayerId = PcbLayerId::IN1_CU;

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

fn key(n: u8) -> ItemId {
    let mut b = [0x5A; 16];
    b[15] = n;
    Kiid::from_bytes(b)
}

fn board() -> Board {
    Board::new(Header {
        version: 20_240_108,
        generator: "test".to_string(),
        generator_version: None,
    })
}

fn via(width: i32, drill: i32) -> Via {
    let mut via = Via::default();
    via.set_width(F_CU, width);
    via.set_drill(drill);
    via
}

fn shape_of(item: BoardItem, layer: PcbLayerId, flash: Flash) -> Shape {
    effective_shape(&board(), &item, None, layer, flash).expect("the item has copper")
}

/// The parts of a pad's shape, which is always a compound.
fn parts(shape: Shape) -> Vec<Shape> {
    match shape {
        Shape::Compound(parts) => parts,
        other => panic!("not a compound: {other:?}"),
    }
}

fn smd_pad(shape: PadShape, size: Vector2I) -> Pad {
    let mut pad = Pad::default();
    pad.set_attribute(PadAttrib::Smd);
    pad.set_layer_set(LayerSet::from_layers(&[F_CU]));
    pad.padstack.set_shape(shape, F_CU);
    pad.padstack.set_size(size, F_CU);
    pad
}

#[test]
fn via_never_flashed_is_its_hole() {
    let item = BoardItem::Via(Box::new(via(600_000, 300_000)));
    match shape_of(item.clone(), F_CU, Flash::Always) {
        Shape::Circle(c) => assert_eq!(c.radius, 300_000),
        other => panic!("{other:?}"),
    }
    match shape_of(item, F_CU, Flash::Never) {
        Shape::Circle(c) => assert_eq!(c.radius, 150_000),
        other => panic!("{other:?}"),
    }
}

#[test]
fn rotated_pad_shape_follows_the_footprint() {
    let mut pad = smd_pad(PadShape::Rectangle, v(2 * MM, MM));
    pad.lib_pos = v(0, 0);
    let mut fp = Footprint::default();
    fp.transform = TransformTrs {
        translate: v(10 * MM, 10 * MM),
        rotate: lf_geom::EdaAngle::ANGLE_90,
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
    let centre = v(10 * MM, 10 * MM);
    // The long side now runs up and down.
    assert!(shape.collides_point(v(centre.x, centre.y - 900_000)));
    assert!(!shape.collides_point(v(centre.x + 900_000, centre.y)));
}

#[test]
fn a_rectangle_pad_is_a_rect_at_a_right_angle_and_a_polygon_otherwise() {
    let pad = smd_pad(PadShape::Rectangle, v(2 * MM, MM));
    let mut square = parts(shape_of(
        BoardItem::Pad(Box::new(pad.clone())),
        F_CU,
        Flash::Always,
    ));
    assert_eq!(square.len(), 1);
    assert!(matches!(square.remove(0), Shape::Rect(_)));

    let mut turned = pad;
    turned.lib_orientation = lf_geom::EdaAngle(45.0);
    let mut diagonal = parts(shape_of(
        BoardItem::Pad(Box::new(turned)),
        F_CU,
        Flash::Always,
    ));
    assert_eq!(diagonal.len(), 1);
    assert!(matches!(diagonal.remove(0), Shape::Simple(_)));
}

#[test]
fn a_custom_pad_with_a_circle_anchor_is_a_stadium_as_in_kicad() {
    // `IsRound` reads the pad's own shape, which is custom, so KiCad builds a zero-length
    // segment as wide as the anchor.
    let mut pad = smd_pad(PadShape::Custom, v(MM, MM));
    pad.padstack.set_anchor_shape(PadShape::Circle, F_CU);
    let mut all = parts(shape_of(BoardItem::Pad(Box::new(pad)), F_CU, Flash::Always));
    match all.remove(0) {
        Shape::Segment { seg, width } => {
            assert_eq!(seg.a, seg.b);
            assert_eq!(width, MM);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_round_rect_pad_is_a_rect_with_four_stroked_sides() {
    let mut pad = smd_pad(PadShape::RoundRect, v(2 * MM, MM));
    pad.padstack.set_round_rect_radius_ratio(0.25, F_CU);
    let all = parts(shape_of(BoardItem::Pad(Box::new(pad)), F_CU, Flash::Always));
    assert_eq!(all.len(), 5);
    assert!(matches!(all[0], Shape::Rect(_)));
    for side in &all[1..] {
        match side {
            // r = 0.25 * min side
            Shape::Segment { width, .. } => assert_eq!(*width, 500_000),
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_plated_pad_never_flashed_is_its_hole_and_a_surface_pad_keeps_its_shape() {
    let mut pth = Pad::default();
    pth.padstack.drill.size = v(MM, MM);
    let hole = parts(shape_of(BoardItem::Pad(Box::new(pth)), F_CU, Flash::Never));
    assert_eq!(hole.len(), 1);
    match &hole[0] {
        Shape::Segment { seg, width } => {
            assert_eq!(seg.a, seg.b);
            assert_eq!(*width, MM);
        }
        other => panic!("{other:?}"),
    }
    // `PAD::GetEffectiveShape` only swaps in the hole for a plated pad.
    let smd = smd_pad(PadShape::Circle, v(MM, MM));
    let shape = shape_of(BoardItem::Pad(Box::new(smd)), F_CU, Flash::Never);
    assert!(shape.collides_point(v(400_000, 0)));
}

#[test]
fn a_track_and_an_arc_are_a_segment_and_an_arc() {
    let track = Track {
        start: v(0, 0),
        end: v(MM, 0),
        width: 200_000,
        ..Track::default()
    };
    match shape_of(BoardItem::Track(track), F_CU, Flash::Always) {
        Shape::Segment { seg, width } => {
            assert_eq!(seg, Seg::new(v(0, 0), v(MM, 0)));
            assert_eq!(width, 200_000);
        }
        other => panic!("{other:?}"),
    }

    let mut arc = Arc::default();
    arc.track.start = v(MM, 0);
    arc.mid = v(0, MM);
    arc.track.end = v(-MM, 0);
    arc.track.width = 100_000;
    assert!(matches!(
        shape_of(BoardItem::Arc(arc.clone()), F_CU, Flash::Always),
        Shape::Arc { width: 100_000, .. }
    ));
    // Three points on a line are a segment.
    arc.mid = v(0, 0);
    assert!(matches!(
        shape_of(BoardItem::Arc(arc), F_CU, Flash::Always),
        Shape::Segment { .. }
    ));
}

#[test]
fn only_copper_items_have_a_shape() {
    let track = BoardItem::Track(Track::default());
    let none = PcbLayerId::UNDEFINED;
    assert!(effective_shape(&board(), &track, None, none, Flash::Always).is_none());
    assert!(effective_shape(&board(), &track, None, F_CU, Flash::Always).is_some());
    let zone = BoardItem::Zone(Box::default());
    assert!(effective_shape(&board(), &zone, None, F_CU, Flash::Always).is_none());
    let mut shape = PcbShape::default();
    shape.layer = PcbLayerId::F_SILKS;
    let silk = BoardItem::Shape(Box::new(shape.clone()));
    assert!(effective_shape(&board(), &silk, None, F_CU, Flash::Always).is_none());
    shape.layer = F_CU;
    let copper = BoardItem::Shape(Box::new(shape));
    assert!(effective_shape(&board(), &copper, None, F_CU, Flash::Always).is_some());
}

#[test]
fn a_copper_shape_is_filled_and_stroked_as_makeeffectiveshapes_says() {
    let mut rect = PcbShape::default();
    rect.kind = ShapeKind::Rectangle;
    rect.start = v(0, 0);
    rect.end = v(2 * MM, MM);
    rect.stroke.width = 100_000;
    rect.layer = F_CU;
    let unfilled = parts(shape_of(
        BoardItem::Shape(Box::new(rect.clone())),
        F_CU,
        Flash::Always,
    ));
    // Four sides.
    assert_eq!(unfilled.len(), 4);
    let outline = Shape::Compound(unfilled);
    assert!(!outline.collides_point(v(MM, MM / 2)));
    assert!(outline.collides_point(v(MM, 0)));

    rect.fill = lf_board::FillMode::FilledShape;
    let filled = parts(shape_of(
        BoardItem::Shape(Box::new(rect.clone())),
        F_CU,
        Flash::Always,
    ));
    // The fill and the four sides, since the stroke has a width.
    assert_eq!(filled.len(), 5);
    assert!(Shape::Compound(filled).collides_point(v(MM, MM / 2)));

    // A rounded corner is an arc of the outline.
    rect.corner_radius = 300_000;
    let round = Shape::Compound(parts(shape_of(
        BoardItem::Shape(Box::new(rect)),
        F_CU,
        Flash::Always,
    )));
    assert!(round.collides_point(v(MM, MM / 2)));
    assert!(!round.collides_point(v(-10_000, -10_000)));
    // The sharp corner is gone, but the rounded one's middle is still on the stroke.
    assert!(!round.collides_point(v(-50_000, -50_000)));
    assert!(round.collides_point(v(88_000, 88_000)));
}

#[test]
fn a_polygon_shape_is_filled_and_stroked() {
    let mut s = PcbShape::default();
    s.kind = ShapeKind::Poly;
    s.layer = F_CU;
    s.stroke.width = 0;
    s.fill = lf_board::FillMode::FilledShape;
    s.poly.add_outline(ShapeLineChain::from_points(
        vec![v(0, 0), v(2 * MM, 0), v(2 * MM, MM)],
        true,
    ));
    let shape = shape_of(BoardItem::Shape(Box::new(s)), F_CU, Flash::Always);
    assert!(shape.collides_point(v(MM, 200_000)));
    assert!(!shape.collides_point(v(200_000, 800_000)));
}

fn round_rect(size: Vector2I, ratio: f64, turn: f64) -> Pad {
    let mut pad = smd_pad(PadShape::RoundRect, size);
    pad.padstack.set_round_rect_radius_ratio(ratio, F_CU);
    pad.lib_orientation = lf_geom::EdaAngle(turn);
    pad
}

#[test]
fn a_round_rect_as_round_as_it_can_be_reaches_the_middle_of_its_ends() {
    for (size, end) in [
        (v(3 * MM, MM), v(1_499_000, 0)),
        (v(MM, 3 * MM), v(0, 1_499_000)),
    ] {
        for turn in [0.0, 45.0, 90.0] {
            let pad = BoardItem::Pad(Box::new(round_rect(size, 0.5, turn)));
            let shape = shape_of(pad, F_CU, Flash::Always);
            let end = end.rotate(lf_geom::EdaAngle(turn));
            assert!(shape.collides_point(end), "{size:?} turned {turn}");
            assert!(shape.collides_point(-end), "{size:?} turned {turn}");
        }
    }
}

#[test]
fn a_round_rect_agrees_with_its_polygon_up_to_the_largest_radius() {
    let none = |_: Vector2I| false;
    for size in [
        v(3 * MM, MM),
        v(MM, 3 * MM),
        v(3 * MM, 2 * MM),
        v(2 * MM, 2 * MM),
    ] {
        for ratio in [0.1, 0.49, 0.499_999_9, 0.5] {
            for turn in [0.0, 45.0, 90.0] {
                let name = format!("{size:?}, {ratio}, turned {turn}");
                check_agrees(&name, &round_rect(size, ratio, turn), &none);
            }
        }
    }
}

#[test]
fn a_round_rect_whose_corners_meet_keeps_four_strokes() {
    let shape = |size, ratio| {
        let pad = BoardItem::Pad(Box::new(round_rect(size, ratio, 0.0)));
        let mut all = parts(shape_of(pad, F_CU, Flash::Always));
        (all.remove(0), all)
    };
    let ends = |strokes: Vec<Shape>, r: i32| -> Vec<(Vector2I, Vector2I)> {
        let mut ends = Vec::new();
        for stroke in strokes {
            match stroke {
                Shape::Segment { seg, width } => {
                    assert_eq!(width, 2 * r);
                    ends.push((seg.a, seg.b));
                }
                other => panic!("{other:?}"),
            }
        }
        ends
    };
    // Three points are left of a wide pad's corners, and two of a tall one's. KiCad's `CPoint`
    // starts again after the last.
    let (a, b) = (v(-MM, 0), v(MM, 0));
    let (body, strokes) = shape(v(3 * MM, MM), 0.5);
    assert!(matches!(body, Shape::Simple(_)));
    assert_eq!(ends(strokes, MM / 2), [(a, b), (b, a), (a, a), (a, a)]);
    let (a, b) = (v(0, MM), v(0, -MM));
    let (body, strokes) = shape(v(MM, 3 * MM), 0.5);
    assert!(matches!(body, Shape::Simple(_)));
    assert_eq!(ends(strokes, MM / 2), [(a, b), (b, a), (a, b), (b, a)]);

    // The radius of an odd side rounds up, past the middle.
    let (body, strokes) = shape(v(3 * MM, MM + 1), 0.5);
    assert!(matches!(body, Shape::Rect(_)));
    let (x, r) = (999_999, 500_001);
    let corners = [v(-x, -1), v(x, -1), v(x, 1), v(-x, 1)];
    let sides: Vec<_> = (0..4).map(|i| (corners[i], corners[(i + 1) % 4])).collect();
    assert_eq!(ends(strokes, r), sides);

    // Near enough a circle is one.
    for size in [v(MM, MM), v(MM + 198, MM)] {
        let (body, strokes) = shape(size, 0.5);
        assert!(matches!(body, Shape::Circle(c) if c.radius == MM / 2));
        assert!(strokes.is_empty());
    }
    assert!(matches!(shape(v(MM + 200, MM), 0.5).0, Shape::Simple(_)));
}

#[test]
fn a_pad_of_no_size_has_a_shape() {
    use PadShape::{ChamferedRect, Circle, Oval, Rectangle, RoundRect, Trapezoid};
    for kind in [Circle, Oval, Rectangle, Trapezoid, RoundRect, ChamferedRect] {
        for size in [v(0, 0), v(MM, 0), v(0, MM), v(1, 1)] {
            for ratio in [0.0, 0.25, 0.5] {
                let mut pad = round_rect(size, ratio, 30.0);
                pad.padstack.set_shape(kind, F_CU);
                let shape = shape_of(BoardItem::Pad(Box::new(pad)), F_CU, Flash::Always);
                assert!(
                    !shape.collides_point(v(MM, MM)),
                    "{kind:?}, {size:?}, {ratio}"
                );
            }
        }
    }
}

/// The distance from `p` to the nearest edge of a closed polygon, squared.
fn edge_distance_sq(poly: &[Vector2I], p: Vector2I) -> i64 {
    (0..poly.len())
        .map(|i| Seg::new(poly[i], poly[(i + 1) % poly.len()]).squared_distance(p))
        .min()
        .unwrap()
}

/// Every point of a 20 by 20 grid that isn't within the error of the polygon's edge is on the
/// shape exactly when it is inside the polygon.
fn check_agrees(name: &str, pad: &Pad, extra: &dyn Fn(Vector2I) -> bool) {
    let layer = F_CU;
    let shape = shape_of(BoardItem::Pad(Box::new(pad.clone())), layer, Flash::Always);
    let size = pad.size(layer, None);
    let radius = round_rect_radius(pad, layer, size);
    let polygon = transform_shape_to_polygon(pad, layer, None, size, radius, 0, MAX_ERROR);
    let outline = match polygon {
        PadPolygon::Convex(points) => points,
        PadPolygon::Custom { anchor, .. } => anchor,
    };
    let chain = ShapeLineChain::from_points(outline.clone(), true);
    let reach = 2 * MM;
    let mut checked = 0;
    for i in 0..20 {
        for j in 0..20 {
            let p = v(-reach + (2 * reach) * i / 19, -reach + (2 * reach) * j / 19);
            if edge_distance_sq(&outline, p) <= i64::from(MAX_ERROR) * i64::from(MAX_ERROR) {
                continue;
            }
            // A primitive's own area is checked against its own test.
            let expected = chain.point_inside(p) || extra(p);
            assert_eq!(
                shape.collides_point(p),
                expected,
                "{name}: ({}, {})",
                p.x,
                p.y
            );
            checked += 1;
        }
    }
    assert!(checked > 100, "{name}: only {checked} points checked");
}

#[test]
fn each_pad_shape_agrees_with_its_polygon() {
    let none = |_: Vector2I| false;
    check_agrees(
        "circle",
        &smd_pad(PadShape::Circle, v(2 * MM, 2 * MM)),
        &none,
    );
    check_agrees("oval", &smd_pad(PadShape::Oval, v(3 * MM, MM)), &none);
    check_agrees("rect", &smd_pad(PadShape::Rectangle, v(3 * MM, MM)), &none);

    let mut trapezoid = smd_pad(PadShape::Trapezoid, v(3 * MM, MM));
    *trapezoid.padstack.trapezoid_delta_size_mut(F_CU) = v(0, 600_000);
    check_agrees("trapezoid", &trapezoid, &none);

    let mut turned = smd_pad(PadShape::Rectangle, v(3 * MM, MM));
    turned.lib_orientation = lf_geom::EdaAngle(30.0);
    check_agrees("turned rect", &turned, &none);

    let mut round = smd_pad(PadShape::RoundRect, v(3 * MM, 2 * MM));
    round.padstack.set_round_rect_radius_ratio(0.25, F_CU);
    check_agrees("round rect", &round, &none);

    let mut chamfered = smd_pad(PadShape::ChamferedRect, v(3 * MM, 2 * MM));
    chamfered.padstack.set_chamfer_ratio(0.25, F_CU);
    chamfered
        .padstack
        .set_chamfer_positions(lf_geom::shape_polygon::RECT_CHAMFER_TOP_LEFT, F_CU);
    chamfered.padstack.set_round_rect_radius_ratio(0.0, F_CU);
    check_agrees("chamfered", &chamfered, &none);
    // With the other corners as round as they can be.
    for size in [v(3 * MM, 2 * MM), v(2 * MM, 3 * MM)] {
        for turn in [0.0, 45.0] {
            let mut rounded = chamfered.clone();
            rounded.padstack.set_size(size, F_CU);
            rounded.padstack.set_round_rect_radius_ratio(0.5, F_CU);
            rounded.lib_orientation = lf_geom::EdaAngle(turn);
            check_agrees("rounded and chamfered", &rounded, &none);
        }
    }

    // A rectangular anchor and a filled rectangle beside it.
    let mut custom = smd_pad(PadShape::Custom, v(MM, MM));
    custom.padstack.set_anchor_shape(PadShape::Rectangle, F_CU);
    let mut prim = PcbShape::default();
    prim.kind = ShapeKind::Rectangle;
    prim.start = v(500_000, -300_000);
    prim.end = v(1_500_000, 300_000);
    prim.stroke.width = 0;
    prim.fill = lf_board::FillMode::FilledShape;
    custom.padstack.add_primitive(
        PadPrimitive {
            shape: prim,
            is_proxy_item: false,
        },
        F_CU,
    );
    let inside_primitive =
        |p: Vector2I| (500_000..=1_500_000).contains(&p.x) && (-300_000..=300_000).contains(&p.y);
    check_agrees("custom", &custom, &inside_primitive);
}

/// Rows: the mode, the layer, whether it is connected, and the answer.
fn flash_table() -> Vec<(UnconnectedLayerMode, PcbLayerId, bool, bool)> {
    use UnconnectedLayerMode::*;
    let mut rows = Vec::new();
    for connected in [true, false] {
        rows.extend([
            (KeepAll, F_CU, connected, true),
            (KeepAll, IN1_CU, connected, true),
            (KeepAll, B_CU, connected, true),
            // `RemoveAll` flashes the outer layers only when connected.
            (RemoveAll, F_CU, connected, connected),
            (RemoveAll, IN1_CU, connected, connected),
            (RemoveAll, B_CU, connected, connected),
            (RemoveExceptStartAndEnd, F_CU, connected, true),
            (RemoveExceptStartAndEnd, IN1_CU, connected, connected),
            (RemoveExceptStartAndEnd, B_CU, connected, true),
            // `StartEndOnly` ignores the connection.
            (StartEndOnly, F_CU, connected, true),
            (StartEndOnly, IN1_CU, connected, false),
            (StartEndOnly, B_CU, connected, true),
        ]);
    }
    rows
}

#[test]
fn flash_rules() {
    for (mode, layer, connected, expected) in flash_table() {
        let mut pad = Pad::default();
        pad.padstack.unconnected_layer_mode = mode;
        assert_eq!(
            pad_flashes(&pad, None, layer, || connected),
            expected,
            "pad {mode:?} {layer:?} connected {connected}"
        );

        let mut via = Via::default();
        via.padstack.unconnected_layer_mode = mode;
        assert_eq!(
            via_flashes(&via, layer, || connected),
            expected,
            "via {mode:?} {layer:?} connected {connected}"
        );
    }
}

#[test]
fn flash_rules_for_the_layers_an_item_is_not_on() {
    // A blind via from F.Cu to In1.Cu has no copper below.
    let mut via = Via::default();
    via.via_type = ViaType::Blind;
    via.padstack.drill.start = F_CU;
    via.padstack.drill.end = IN1_CU;
    via.padstack.unconnected_layer_mode = UnconnectedLayerMode::KeepAll;
    assert!(via_flashes(&via, IN1_CU, || true));
    assert!(!via_flashes(&via, B_CU, || true));
    assert!(!via_flashes(&via, PcbLayerId(6), || true));

    // A surface pad has copper on its own layer only.
    let pad = smd_pad(PadShape::Circle, v(MM, MM));
    assert!(pad_flashes(&pad, None, F_CU, || false));
    assert!(!pad_flashes(&pad, None, B_CU, || true));
    // A plated pad always opens the mask.
    assert!(pad_flashes(
        &Pad::default(),
        None,
        PcbLayerId::F_MASK,
        || false
    ));
}

#[test]
fn the_connection_is_only_asked_when_it_matters() {
    let asked = std::cell::Cell::new(0);
    let ask = || {
        asked.set(asked.get() + 1);
        true
    };
    let mut pad = Pad::default();
    assert!(pad_flashes(&pad, None, IN1_CU, ask));
    assert_eq!(asked.get(), 0);
    pad.padstack.unconnected_layer_mode = UnconnectedLayerMode::RemoveAll;
    assert!(pad_flashes(&pad, None, IN1_CU, ask));
    assert_eq!(asked.get(), 1);
}

#[test]
fn force_flashed_override_wins() {
    let mut pad = Pad::default();
    pad.padstack.unconnected_layer_mode = UnconnectedLayerMode::RemoveAll;
    assert!(!pad_flashes(&pad, None, IN1_CU, || false));
    pad.set_zone_layer_override(IN1_CU, ZoneLayerOverride::ForceFlashed);
    assert!(pad_flashes(&pad, None, IN1_CU, || false));
    // Forcing no connection doesn't flash it.
    pad.set_zone_layer_override(IN1_CU, ZoneLayerOverride::ForceNoZoneConnection);
    assert!(!pad_flashes(&pad, None, IN1_CU, || false));

    let mut via = Via::default();
    via.padstack.unconnected_layer_mode = UnconnectedLayerMode::RemoveAll;
    assert!(!via_flashes(&via, IN1_CU, || false));
    via.set_zone_layer_override(IN1_CU, ZoneLayerOverride::ForceFlashed);
    assert!(via_flashes(&via, IN1_CU, || false));
}

#[test]
fn npth_pad_as_big_as_its_hole_has_no_copper() {
    let mut pad = Pad::default();
    pad.set_attribute(PadAttrib::Npth);
    pad.set_layer_set(LayerSet::from_layers(&[F_CU, B_CU]));
    pad.padstack.set_shape(PadShape::Circle, F_CU);
    pad.padstack.set_size(v(MM, MM), F_CU);
    pad.padstack.drill.shape = DrillShape::Circle;
    pad.padstack.drill.size = v(MM, MM);
    assert!(!pad_flashes(&pad, None, F_CU, || true));

    // A pad larger than its hole has a ring.
    pad.padstack.set_size(v(MM + 200_000, MM + 200_000), F_CU);
    assert!(pad_flashes(&pad, None, F_CU, || true));

    // So does one whose hole is off its centre.
    pad.padstack.set_size(v(MM, MM), F_CU);
    *pad.padstack.offset_mut(F_CU) = v(100_000, 0);
    assert!(pad_flashes(&pad, None, F_CU, || true));
    *pad.padstack.offset_mut(F_CU) = v(0, 0);

    // An oval pad and an oblong hole need both axes.
    pad.padstack.set_shape(PadShape::Oval, F_CU);
    pad.padstack.set_size(v(2 * MM, MM), F_CU);
    pad.padstack.drill.shape = DrillShape::Oblong;
    pad.padstack.drill.size = v(2 * MM, MM);
    assert!(!pad_flashes(&pad, None, F_CU, || true));
    pad.padstack.drill.size = v(2 * MM, MM - 100_000);
    assert!(pad_flashes(&pad, None, F_CU, || true));

    // The mask layers aren't copper.
    pad.set_layer_set(LayerSet::from_layers(&[F_CU, PcbLayerId::F_MASK]));
    pad.padstack.drill.size = v(2 * MM, MM);
    assert!(pad_flashes(&pad, None, PcbLayerId::F_MASK, || true));
}

#[test]
fn conditionally_flashed_follows_the_unconnected_layer_mode() {
    use UnconnectedLayerMode::*;
    for (mode, layer, expected) in [
        (KeepAll, F_CU, false),
        (RemoveAll, F_CU, true),
        (RemoveAll, IN1_CU, true),
        (RemoveExceptStartAndEnd, F_CU, false),
        (RemoveExceptStartAndEnd, IN1_CU, true),
        (StartEndOnly, B_CU, false),
        (StartEndOnly, IN1_CU, true),
    ] {
        let mut pad = Pad::default();
        pad.padstack.unconnected_layer_mode = mode;
        assert_eq!(
            pad.conditionally_flashed(layer),
            expected,
            "pad {mode:?} {layer:?}"
        );
        let mut via = Via::default();
        via.padstack.unconnected_layer_mode = mode;
        assert_eq!(
            via.conditionally_flashed(layer),
            expected,
            "via {mode:?} {layer:?}"
        );
    }
}

#[test]
fn a_backdrill_removes_copper_on_the_layers_it_spans() {
    let mut board = board();
    // Four copper layers, so In1.Cu is a layer of the board.
    board
        .layers
        .set_layer(IN1_CU, LayerDef::default_for(IN1_CU));
    board
        .layers
        .set_layer(PcbLayerId(6), LayerDef::default_for(PcbLayerId(6)));
    let mut via = Via::default();
    assert!(!via.is_backdrilled_or_post_machined(&board, IN1_CU));
    // A backdrill from B.Cu up to In1.Cu.
    via.padstack.secondary_drill.size = v(500_000, 500_000);
    via.padstack.secondary_drill.start = B_CU;
    via.padstack.secondary_drill.end = IN1_CU;
    assert!(via.is_backdrilled_or_post_machined(&board, IN1_CU));
    assert!(via.is_backdrilled_or_post_machined(&board, PcbLayerId(6)));
    assert!(via.is_backdrilled_or_post_machined(&board, B_CU));
    assert!(!via.is_backdrilled_or_post_machined(&board, F_CU));
    // Not a copper layer.
    assert!(!via.is_backdrilled_or_post_machined(&board, PcbLayerId::F_MASK));

    // The same for a pad, and a drill that ends off the stack is ignored.
    let mut pad = Pad::default();
    pad.padstack.secondary_drill = via.padstack.secondary_drill;
    assert!(pad.is_backdrilled_or_post_machined(&board, B_CU));
    pad.padstack.secondary_drill.end = PcbLayerId(10);
    assert!(!pad.is_backdrilled_or_post_machined(&board, B_CU));

    // A counterbore from the front, 1 mm across and 0.5 mm deep, reaches the front layer.
    let mut bored = Via::default();
    bored.padstack.front_post_machining.mode = Some(PostMachiningMode::Counterbore);
    bored.padstack.front_post_machining.size = MM;
    bored.padstack.front_post_machining.depth = 500_000;
    assert!(bored.is_backdrilled_or_post_machined(&board, F_CU));
}

#[test]
fn missing_from_the_map_means_permitted() {
    let mut board = board();
    let mut pad = Pad::default();
    pad.padstack.unconnected_layer_mode = UnconnectedLayerMode::RemoveAll;
    let pad_id = key(1);
    board
        .add_owned_item(pad_id, BoardItem::Pad(Box::new(pad)))
        .unwrap();
    let mut fp = Footprint::default();
    fp.pads.push(pad_id);
    board
        .add_item(key(2), BoardItem::Footprint(Box::new(fp)))
        .unwrap();
    let via_id = key(3);
    let mut via = Via::default();
    via.padstack.unconnected_layer_mode = UnconnectedLayerMode::RemoveAll;
    board
        .add_item(via_id, BoardItem::Via(Box::new(via)))
        .unwrap();

    let mut flashing = Flashing::default();
    let both = LayerSet::from_layers(&[F_CU, B_CU]);
    assert_eq!(flashing.copper_layers(&board, &pad_id), both);
    assert_eq!(flashing.copper_layers(&board, &via_id), both);

    flashing.set(pad_id, LayerSet::from_layers(&[F_CU]));
    assert_eq!(
        flashing.copper_layers(&board, &pad_id),
        LayerSet::from_layers(&[F_CU])
    );
    flashing.set(via_id, LayerSet::new());
    assert_eq!(flashing.copper_layers(&board, &via_id), LayerSet::new());

    flashing.remove(&pad_id);
    assert_eq!(flashing.copper_layers(&board, &pad_id), both);
    // An item that isn't there has no copper.
    assert_eq!(flashing.copper_layers(&board, &key(9)), LayerSet::new());
}

#[test]
fn a_track_has_copper_on_its_layer_only() {
    let mut board = board();
    let mut track = Track::default();
    track.layer = B_CU;
    board.add_item(key(1), BoardItem::Track(track)).unwrap();
    assert_eq!(
        Flashing::default().copper_layers(&board, &key(1)),
        LayerSet::from_layers(&[B_CU])
    );
}

#[test]
fn net_reads_and_writes_the_connected_items() {
    let mut items = vec![
        BoardItem::Pad(Box::default()),
        BoardItem::Track(Track::default()),
        BoardItem::Arc(Arc::default()),
        BoardItem::Via(Box::default()),
        BoardItem::Shape(Box::default()),
        BoardItem::Zone(Box::default()),
    ];
    for item in &mut items {
        assert_eq!(item.net(), None);
        item.set_net(Some("GND".to_string()));
        assert_eq!(item.net(), Some("GND"), "{:?}", item.type_());
        item.set_net(None);
        assert_eq!(item.net(), None);
    }
    // Other items have no net, and setting one does nothing.
    let mut text = BoardItem::Text(Box::default());
    text.set_net(Some("GND".to_string()));
    assert_eq!(text.net(), None);
}

#[test]
fn shapes_at_the_edge_of_the_range_do_not_overflow() {
    let far = 2_147_000_000;
    let mut pad = smd_pad(PadShape::RoundRect, v(400_000, 200_000));
    pad.lib_pos = v(far, far);
    pad.lib_orientation = lf_geom::EdaAngle(30.0);
    // The pad's centre is on it; a surface pad has no hole to give instead.
    for flash in [Flash::Always, Flash::Never] {
        let shape = shape_of(BoardItem::Pad(Box::new(pad.clone())), F_CU, flash);
        assert!(shape.collides_point(v(far, far)));
    }
    let mut oval = smd_pad(PadShape::Oval, v(400_000, 200_000));
    oval.lib_pos = v(-far, far);
    let shape = shape_of(BoardItem::Pad(Box::new(oval)), F_CU, Flash::Always);
    assert!(shape.collides_point(v(-far, far)));
    assert!(!shape.collides_point(v(-far + 300_000, far)));

    let mut round = via(600_000, 300_000);
    round.position = v(far, -far);
    match shape_of(BoardItem::Via(Box::new(round)), F_CU, Flash::Always) {
        Shape::Circle(c) => {
            assert_eq!(c.center, v(far, -far));
            assert_eq!(c.radius, 300_000);
        }
        other => panic!("{other:?}"),
    }

    let track = Track {
        start: v(-far, -far),
        end: v(far, far),
        width: MM,
        ..Track::default()
    };
    let shape = shape_of(BoardItem::Track(track), F_CU, Flash::Always);
    assert!(shape.collides_point(v(0, 0)));
    assert!(!shape.collides_point(v(0, MM)));

    let mut arc = Arc::default();
    arc.track.start = v(far, 0);
    arc.mid = v(0, far);
    arc.track.end = v(-far, 0);
    let shape = shape_of(BoardItem::Arc(arc), F_CU, Flash::Always);
    assert!(shape.collides_point(v(far, 0)));
    assert!(!shape.collides_point(v(0, 0)));

    let mut rect = PcbShape::default();
    rect.kind = ShapeKind::Rectangle;
    rect.start = v(far - 3 * MM, far - 3 * MM);
    rect.end = v(far, far);
    rect.corner_radius = MM;
    rect.layer = F_CU;
    let shape = shape_of(BoardItem::Shape(Box::new(rect)), F_CU, Flash::Always);
    // An unfilled rectangle is its outline.
    assert!(shape.collides_point(v(far - 3 * MM / 2, far)));
    assert!(!shape.collides_point(v(far - 3 * MM / 2, far - 3 * MM / 2)));
}

/// `ROUNDRECT::TransformToPolygon` gives a rounded rectangle of no width its four corners, so
/// it is drawn as its stroke rather than as nothing.
#[test]
fn a_rounded_rectangle_of_no_width_keeps_its_outline() {
    let mut rect = PcbShape::default();
    rect.kind = ShapeKind::Rectangle;
    rect.start = v(0, 0);
    rect.end = v(0, 2 * MM);
    rect.corner_radius = MM;
    rect.stroke.width = 200_000;
    rect.layer = F_CU;
    let shape = shape_of(BoardItem::Shape(Box::new(rect)), F_CU, Flash::Always);
    assert!(shape.collides_point(v(0, MM)));
    assert!(!shape.collides_point(v(MM, MM)));
}

/// A board with the solder mask expansion `expansion`.
fn mask_board(expansion: i32) -> Board {
    let mut board = board();
    board.design_settings.solder_mask_expansion = expansion;
    board
}

fn mask_shape(expansion: i32, item: &BoardItem, flash: Flash) -> Shape {
    effective_shape(
        &mask_board(expansion),
        item,
        None,
        PcbLayerId::F_MASK,
        flash,
    )
    .expect("the item has an opening")
}

/// How far the shape reaches along +X from the origin, to 100 nm.
fn reach(shape: &Shape) -> i32 {
    let (mut lo, mut hi) = (0, 10 * MM);
    while hi - lo > 100 {
        let mid = lo + (hi - lo) / 2;
        if shape.collides_point(v(mid, 0)) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    lo
}

#[test]
fn tracks_arcs_and_vias_widen_on_the_mask() {
    let mut track = Track::default();
    track.end = v(MM, 0);
    track.width = 200_000;
    let width = |expansion, track: &Track| match mask_shape(
        expansion,
        &BoardItem::Track(track.clone()),
        Flash::Never,
    ) {
        Shape::Segment { width, .. } => width,
        other => panic!("{other:?}"),
    };
    assert_eq!(width(50_000, &track), 300_000);
    // Never less than nothing.
    assert_eq!(width(-500_000, &track), 0);
    track.solder_mask_margin = Some(10_000);
    assert_eq!(width(50_000, &track), 220_000);

    let mut arc = Arc::default();
    arc.track = track;
    arc.mid = v(MM / 2, MM / 2);
    let shape = mask_shape(50_000, &BoardItem::Arc(arc), Flash::Never);
    assert!(
        matches!(shape, Shape::Arc { width: 220_000, .. }),
        "{shape:?}"
    );

    let via = BoardItem::Via(Box::new(via(600_000, 300_000)));
    let radius = |expansion, flash| match mask_shape(expansion, &via, flash) {
        Shape::Circle(c) => c.radius,
        other => panic!("{other:?}"),
    };
    assert_eq!(radius(50_000, Flash::Always), 350_000);
    assert_eq!(radius(-MM, Flash::Always), 0);
    // The hole has no expansion.
    assert_eq!(radius(50_000, Flash::Never), 150_000);
}

#[test]
fn a_vias_mask_takes_the_width_of_its_side() {
    let mut via = via(600_000, 300_000);
    via.padstack
        .set_mode(lf_board::PadstackMode::FrontInnerBack);
    via.set_width(F_CU, 600_000);
    via.set_width(IN1_CU, 400_000);
    via.set_width(B_CU, 800_000);
    let item = BoardItem::Via(Box::new(via));
    let radius = |layer| match shape_of(item.clone(), layer, Flash::Always) {
        Shape::Circle(c) => c.radius,
        other => panic!("{other:?}"),
    };
    assert_eq!(radius(PcbLayerId::F_MASK), 300_000);
    assert_eq!(radius(PcbLayerId::B_MASK), 400_000);
    assert_eq!(radius(PcbLayerId::USER_1), 200_000);
}

#[test]
fn a_shapes_body_keeps_its_width_on_the_mask_and_its_endings_grow() {
    let mut line = PcbShape::default();
    line.layer = F_CU;
    line.end = v(MM, 0);
    line.stroke.width = 200_000;
    line.has_solder_mask = true;
    let bottom = |line: &PcbShape| {
        let item = BoardItem::Shape(Box::new(line.clone()));
        mask_shape(50_000, &item, Flash::Never)
            .bbox()
            .expect("a box")
            .bottom()
    };
    assert_eq!(bottom(&line), 100_000);
    line.end_ending.style = lf_board::LineEndingStyle::ArrowOpen;
    line.end_ending.length = 300_000;
    line.end_ending.width = 300_000;
    let with_mask = bottom(&line);
    line.has_solder_mask = false;
    assert_eq!(with_mask - bottom(&line), 50_000);

    // A closed arrow cuts the body back, and the body still keeps its own width.
    line.has_solder_mask = true;
    line.end_ending.style = lf_board::LineEndingStyle::Arrow;
    let body = parts(mask_shape(
        50_000,
        &BoardItem::Shape(Box::new(line)),
        Flash::Never,
    ));
    match &body[0] {
        Shape::Segment { seg, width } => {
            assert!(seg.b.x < MM, "{seg:?}");
            assert_eq!(*width, 200_000);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_pads_mask_opening_is_its_shape_grown() {
    for shape in [
        PadShape::Circle,
        PadShape::Oval,
        PadShape::Rectangle,
        PadShape::Trapezoid,
        PadShape::RoundRect,
        PadShape::ChamferedRect,
        PadShape::Custom,
    ] {
        let size = if shape == PadShape::Circle {
            v(MM, MM)
        } else {
            v(MM, 600_000)
        };
        let item = BoardItem::Pad(Box::new(smd_pad(shape, size)));
        let copper = reach(&shape_of(item.clone(), F_CU, Flash::Always));
        assert!((copper - 500_000).abs() <= 100, "{shape:?}: {copper}");
        // No expansion gives the copper's own shape.
        assert_eq!(reach(&mask_shape(0, &item, Flash::Always)), copper);
        // Round parts are cut on the outside, so they may pass by the maximum error.
        let grown = reach(&mask_shape(100_000, &item, Flash::Always)) - copper;
        assert!(
            (99_900..=100_100 + MAX_ERROR).contains(&grown),
            "{shape:?} grew {grown}"
        );
        if shape != PadShape::Custom {
            let shrunk = copper - reach(&mask_shape(-100_000, &item, Flash::Always));
            assert!(
                (99_900 - MAX_ERROR..=100_100).contains(&shrunk),
                "{shape:?} shrank {shrunk}"
            );
        }
    }
}

#[test]
fn a_custom_pads_primitives_grow_on_the_mask() {
    let mut pad = smd_pad(PadShape::Custom, v(200_000, 200_000));
    let mut line = PcbShape::default();
    line.end = v(2 * MM, 0);
    line.stroke.width = 100_000;
    pad.padstack.add_primitive(
        PadPrimitive {
            shape: line,
            is_proxy_item: false,
        },
        F_CU,
    );
    let item = BoardItem::Pad(Box::new(pad));
    assert!((reach(&shape_of(item.clone(), F_CU, Flash::Always)) - 2_050_000).abs() <= 100);
    let grown = reach(&mask_shape(100_000, &item, Flash::Always));
    assert!((grown - 2_155_000).abs() <= 100, "{grown}");
}

#[test]
fn on_edge_cuts_a_pad_is_its_hole() {
    let mut pth = Pad::default();
    pth.padstack.set_size(v(2 * MM, 2 * MM), F_CU);
    pth.padstack.drill.size = v(MM, MM);
    let edge = |pad: &Pad| {
        let item = BoardItem::Pad(Box::new(pad.clone()));
        parts(shape_of(item, PcbLayerId::EDGE_CUTS, Flash::Always))
    };
    assert!(matches!(edge(&pth)[..], [Shape::Segment { width: MM, .. }]));
    assert!(edge(&smd_pad(PadShape::Circle, v(MM, MM))).is_empty());
}
