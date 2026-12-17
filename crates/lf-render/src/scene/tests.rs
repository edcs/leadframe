// Ported from KiCad: none (tests for Leadframe's renderer scene)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Scene tests that need the renderer's own segment-count rule.

use lf_board::{Arc, Board, BoardItem, Header, Kiid, PcbLayerId, Track, Zone};
use lf_geom::{ShapeArc, ShapeLineChain, ShapePolySet, Vector2I, ki_round, mm_to_iu};

use super::Scene;
use crate::layers::RenderLayer;
use lf_geom::shape_polygon::get_arc_to_segment_count;

fn board(max_error: i32) -> Board {
    let mut board = Board::new(Header {
        version: 20261031,
        generator: "pcbnew".into(),
        generator_version: None,
    });
    board.design_settings.legacy.max_error = max_error;
    board
}

fn id(n: u8) -> Kiid {
    Kiid::from_bytes([n; 16])
}

fn pt(x: f64, y: f64) -> Vector2I {
    Vector2I::new(mm_to_iu(x), mm_to_iu(y))
}

/// A D-shaped zone fill: a semicircle of 5 mm radius closed by its diameter.
fn d_shaped_zone() -> Zone {
    let mut chain = ShapeLineChain::new();
    chain.append_arc(ShapeArc {
        start: pt(5.0, 0.0),
        mid: pt(0.0, 5.0),
        end: pt(-5.0, 0.0),
        width: 0,
    });
    chain.set_closed(true);
    let mut fill = ShapePolySet::default();
    fill.add_outline(chain);
    let mut zone = Zone::default();
    zone.set_filled_polys_list(PcbLayerId::F_CU, fill);
    zone
}

#[test]
fn an_arc_in_a_zone_fill_follows_the_boards_maximum_error() {
    let mut counts = Vec::new();
    for max_error in [mm_to_iu(0.005), 100] {
        let mut board = board(max_error);
        board
            .add_item(id(1), BoardItem::Zone(Box::new(d_shaped_zone())))
            .unwrap();
        let scene = Scene::build(&board);
        let mesh = scene.mesh(RenderLayer::Zone(PcbLayerId::F_CU)).unwrap();
        // The flattened arc runs from its start to its end, and the fill is its outline.
        let segments = get_arc_to_segment_count(ki_round(5_000_000.0), max_error, 180.0);
        assert_eq!(mesh.vertices().len(), segments as usize + 1);
        counts.push(segments);
    }
    assert!(counts[1] > 4 * counts[0], "{counts:?}");
}

#[test]
fn a_track_arc_is_cut_with_the_kicad_segment_count() {
    let max_error = mm_to_iu(0.005);
    let mut board = board(max_error);
    let width = mm_to_iu(0.4);
    let arc = Arc {
        track: Track {
            start: pt(5.0, 0.0),
            end: pt(-5.0, 0.0),
            width,
            layer: PcbLayerId::F_CU,
            ..Track::default()
        },
        mid: pt(0.0, 5.0),
    };
    board.add_item(id(1), BoardItem::Arc(arc)).unwrap();
    let scene = Scene::build(&board);
    let mesh = scene.mesh(RenderLayer::Board(PcbLayerId::F_CU)).unwrap();
    let outer = 5_000_000.0 + f64::from(width) / 2.0;
    let segments = get_arc_to_segment_count(ki_round(outer), max_error, 180.0).max(2) as usize;
    // Two rows of points along the arc, and a half disc of round-cap points at each end.
    let cap = (get_arc_to_segment_count(ki_round(f64::from(width) / 2.0), max_error, 360.0).max(8)
        as usize)
        .div_ceil(4)
        * 2;
    assert_eq!(mesh.vertices().len(), 2 * (segments + 1) + 2 * (cap + 1));
}

#[test]
fn text_variables_keep_the_built_index_and_its_net_settings() {
    let mut board = board(5_000);
    let track = Track {
        start: pt(0.0, 0.0),
        end: pt(10.0, 0.0),
        ..Track::default()
    };
    board.add_item(id(1), BoardItem::Track(track)).unwrap();
    let mut scene = Scene::build(&board);
    let nets = lf_board::net_settings::NetSettings {
        patterns: vec![("Power".into(), "GND".into())],
        ..Default::default()
    };
    scene.inspector_mut(&board).set_net_settings(nets.clone());
    let vars = [("A".to_string(), "b".to_string())].into_iter().collect();
    scene.set_text_variables(&board, &vars);
    let inspector = scene.inspector(&board);
    assert_eq!(inspector.net_settings(), &nets);
    assert_eq!(inspector.text_variables(), &vars);
    assert_eq!(inspector.net_classes("GND"), ["Power", "Default"]);
}

/// A dimension draws its shapes as well as its text: a centre mark, which has no text, is a
/// cross of two lines of the dimension's thickness.
#[test]
fn a_dimension_draws_its_shapes() {
    let mut board = board(mm_to_iu(0.005));
    let mut dim = lf_board::Dimension::new(lf_board::DimensionKind::Center);
    dim.start = pt(10.0, 10.0);
    dim.end = pt(10.0, 12.0);
    dim.line_thickness = mm_to_iu(0.1);
    board
        .add_item(id(1), BoardItem::Dimension(Box::new(dim)))
        .unwrap();
    let scene = Scene::build(&board);
    let mesh = scene
        .mesh(RenderLayer::Board(PcbLayerId::DWGS_USER))
        .expect("the centre mark is drawn");
    let [x0, y0, x1, y1] = mesh.bounds().unwrap();
    // Two 4 mm arms with round ends 0.05 mm out.
    for (got, want) in [(x0, 7.95), (y0, 7.95), (x1, 12.05), (y1, 12.05)] {
        assert!((got / 1e6 - want).abs() < 0.01, "{got} {want}");
    }
    // Two 4.1 mm by 0.1 mm strokes that overlap at the centre.
    let area = mesh.area() / 1e12;
    assert!((area - 0.81).abs() < 0.01, "{area}");
}

/// An X target is turned 45 degrees, with arms of two thirds of its size and a circle of half
/// of it, which reaches furthest.
#[test]
fn an_x_target_turns_its_arms_and_grows_its_circle() {
    let mut board = board(mm_to_iu(0.005));
    let target = lf_board::Target {
        shape: 1,
        pos: pt(10.0, 20.0),
        size: mm_to_iu(5.0),
        width: mm_to_iu(0.15),
        ..lf_board::Target::default()
    };
    board
        .add_item(id(1), BoardItem::Target(Box::new(target)))
        .unwrap();
    let scene = Scene::build(&board);
    let b = scene
        .mesh(RenderLayer::Board(PcbLayerId::EDGE_CUTS))
        .and_then(|m| m.bounds())
        .unwrap();
    for (got, want) in b.iter().zip([7.425, 17.425, 12.575, 22.575]) {
        assert!((got / 1e6 - want).abs() < 1e-4, "{b:?}");
    }
}

fn edge_rect(x1: f64) -> BoardItem {
    let mut shape = lf_board::Shape {
        kind: lf_board::ShapeKind::Rectangle,
        start: pt(0.0, 0.0),
        end: pt(x1, 10.0),
        layer: PcbLayerId::EDGE_CUTS,
        ..lf_board::Shape::default()
    };
    shape.stroke.width = mm_to_iu(0.1);
    BoardItem::Shape(Box::new(shape))
}

/// A drill map outlines the board, so a change to Edge.Cuts draws it again.
#[test]
fn a_drill_map_follows_the_board_outline() {
    let mut board = board(mm_to_iu(0.005));
    board.design_settings.drill_symbol_profile.symbol_width = mm_to_iu(0.2);
    board.add_item(id(1), edge_rect(20.0)).unwrap();
    let map = lf_board::DrillMap {
        layer: PcbLayerId::DWGS_USER,
        offset: pt(100.0, 0.0),
        ..lf_board::DrillMap::default()
    };
    board
        .add_item(id(2), BoardItem::DrillMap(Box::new(map)))
        .unwrap();
    let mut scene = Scene::build(&board);
    let right = |scene: &Scene| {
        scene
            .mesh(RenderLayer::Board(PcbLayerId::DWGS_USER))
            .and_then(|m| m.bounds())
            .map(|b| b[2] / 1e6)
    };
    // The 0.2 mm outline round a 20 mm board moved 100 mm right.
    assert!((right(&scene).unwrap() - 120.1).abs() < 1e-4);
    board.replace_item(&id(1), edge_rect(30.0)).unwrap();
    scene.update_items(&board, &[id(1)]);
    assert!((right(&scene).unwrap() - 130.1).abs() < 1e-4);
    // With no closed outline the map draws nothing.
    board.remove_item(&id(1));
    scene.update_items(&board, &[id(1)]);
    assert_eq!(right(&scene), None);
}

/// A via drawing the marks of a map, as the map and the via change.
#[test]
fn holes_redraw_their_marks_when_the_map_or_the_hole_changes() {
    let mut board = board(mm_to_iu(0.005));
    let map = |x: f64| {
        BoardItem::DrillMap(Box::new(lf_board::DrillMap {
            layer: PcbLayerId::DWGS_USER,
            offset: pt(x, 0.0),
            symbol_size: mm_to_iu(2.0),
            ..lf_board::DrillMap::default()
        }))
    };
    let via = |x: f64| {
        let mut v = lf_board::Via::default();
        v.position = pt(x, 0.0);
        v.set_drill(mm_to_iu(0.3));
        BoardItem::Via(Box::new(v))
    };
    board.add_item(id(1), via(10.0)).unwrap();
    let mut scene = Scene::build(&board);
    let layer = RenderLayer::DrillSymbol(PcbLayerId::DWGS_USER);
    let centre = |scene: &Scene| {
        scene
            .mesh(layer)
            .and_then(|m| m.bounds())
            .map(|b| ((b[0] + b[2]) / 2e6, (b[1] + b[3]) / 2e6))
    };
    // No map, no marks.
    assert_eq!(centre(&scene), None);
    board.add_item(id(2), map(50.0)).unwrap();
    scene.update_items(&board, &[id(2)]);
    assert_eq!(centre(&scene), Some((60.0, 0.0)));
    // Moving the map moves every mark; moving the hole moves its own.
    board.replace_item(&id(2), map(20.0)).unwrap();
    scene.update_items(&board, &[id(2)]);
    assert_eq!(centre(&scene), Some((30.0, 0.0)));
    board.replace_item(&id(1), via(5.0)).unwrap();
    scene.update_items(&board, &[id(1)]);
    assert_eq!(centre(&scene), Some((25.0, 0.0)));
    board.remove_item(&id(2));
    scene.update_items(&board, &[id(2)]);
    assert_eq!(centre(&scene), None);
}

/// Under the letters policy a hole's mark is its group's letter, stroked at the map's symbol
/// size about the hole; under size text it is the drill in millimetres, wider than one letter.
#[test]
fn letter_and_size_marks_are_text_about_the_hole() {
    use lf_board::design_settings::DrillMarkPolicy;
    let mut board = board(mm_to_iu(0.005));
    board
        .add_item(
            id(2),
            BoardItem::DrillMap(Box::new(lf_board::DrillMap {
                layer: PcbLayerId::DWGS_USER,
                symbol_size: mm_to_iu(1.0),
                ..lf_board::DrillMap::default()
            })),
        )
        .unwrap();
    let mut v = lf_board::Via::default();
    v.position = pt(10.0, 10.0);
    v.set_drill(mm_to_iu(0.3));
    board.add_item(id(1), BoardItem::Via(Box::new(v))).unwrap();
    let mut width = |policy| {
        board.design_settings.drill_symbol_profile.mark_policy = policy;
        let b = Scene::build(&board)
            .mesh(RenderLayer::DrillSymbol(PcbLayerId::DWGS_USER))
            .and_then(|m| m.bounds())
            .expect("a mark")
            .map(|v| v / 1e6);
        // Centred on the hole, within a glyph's height.
        assert!(((b[1] + b[3]) / 2.0 - 10.0).abs() < 0.2, "{b:?}");
        assert!(((b[0] + b[2]) / 2.0 - 10.0).abs() < 0.2, "{b:?}");
        b[2] - b[0]
    };
    let letter = width(DrillMarkPolicy::Letters);
    let size = width(DrillMarkPolicy::SizeText);
    assert!(letter < 1.2, "{letter}");
    assert!(size > 2.0 * letter, "{size} vs {letter}");
}
