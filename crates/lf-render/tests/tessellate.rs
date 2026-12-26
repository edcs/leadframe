// Ported from KiCad: none (tests for Leadframe's renderer scene)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Scene-level tests: what the scene builder draws, its colours, its layer order and picking.

use lf_board::padstack::{PadPrimitive, PadShape, PadstackMode, RECT_CHAMFER_TOP_LEFT};
use lf_board::{
    Arc, Board, BoardItem, Field, FieldId, FillMode, Footprint, Header, ItemId, Kiid, Pad,
    PadAttrib, PcbLayerId, Shape, ShapeKind, Text, Track, Via, ViaType, Zone,
};
use lf_geom::{EdaAngle, ShapeLineChain, ShapePolySet, Vector2I, mm_to_iu};
use lf_render::{Camera, Color, ColorTheme, LayerMask, RenderLayer, Scene, SceneOptions};

/// The footprint the scene's hit test finds under `at` with F.Cu active and no tolerance:
/// those on F.Cu before the rest, and among them the one drawn last.
fn pick_footprint(scene: &Scene, board: &Board, at: Vector2I, mask: &LayerMask) -> Option<ItemId> {
    let opts = lf_inspect::HitOptions {
        visible: mask.layers.seq().into_iter().collect(),
        active_layer: PcbLayerId::F_CU,
        tolerance_iu: 0,
    };
    scene
        .inspector(board)
        .hits_of_kinds(board, at, &opts, Some(&["footprint"]))
        .into_iter()
        .reduce(|top, hit| {
            if top.on_active_layer && !hit.on_active_layer {
                top
            } else {
                hit
            }
        })
        .map(|hit| hit.id)
}

fn header() -> Header {
    Header {
        version: 20261031,
        generator: "pcbnew".into(),
        generator_version: Some("10.99".into()),
    }
}

fn id(n: u16) -> ItemId {
    let mut b = [0; 16];
    b[14] = (n >> 8) as u8;
    b[15] = n as u8;
    Kiid::from_bytes(b)
}

fn mm(v: f64) -> i32 {
    mm_to_iu(v)
}

fn pt(x: f64, y: f64) -> Vector2I {
    Vector2I::new(mm(x), mm(y))
}

fn track(start: Vector2I, end: Vector2I, width: i32, layer: PcbLayerId) -> BoardItem {
    BoardItem::Track(Track {
        start,
        end,
        width,
        layer,
        ..Track::default()
    })
}

/// Bounds in millimetres, rounded to the nanometre the mesh holds.
fn bounds_mm(scene: &Scene, layer: RenderLayer) -> [f64; 4] {
    let b = scene
        .mesh(layer)
        .and_then(|m| m.bounds())
        .expect("the layer has triangles");
    b.map(|v| (v / 1_000.0).round() / 1_000.0)
}

/// An SMD pad of `w` by `h` millimetres at `at` in its footprint.
fn smd_pad(at: Vector2I, w: f64, h: f64, side: PcbLayerId) -> Pad {
    let mut pad = Pad::default();
    pad.set_attribute(PadAttrib::Smd);
    pad.lib_pos = at;
    pad.padstack
        .set_shape(PadShape::Rectangle, PcbLayerId::F_CU);
    pad.padstack
        .set_size(Vector2I::new(mm(w), mm(h)), PcbLayerId::F_CU);
    let mask = if side == PcbLayerId::B_CU {
        PcbLayerId::B_MASK
    } else {
        PcbLayerId::F_MASK
    };
    pad.set_layer_set(lf_board::LayerSet::from_layers(&[side, mask]));
    pad
}

/// Adds a footprint at `pos` with one pad of `size` millimetres, on the front or the back.
fn add_footprint(
    board: &mut Board,
    fp_id: ItemId,
    pad_id: ItemId,
    pos: Vector2I,
    size: f64,
    back: bool,
) {
    let side = if back {
        PcbLayerId::B_CU
    } else {
        PcbLayerId::F_CU
    };
    let mut fp = Footprint {
        layer: side,
        pads: vec![pad_id],
        ..Footprint::default()
    };
    fp.transform.translate = pos;
    board
        .add_item(fp_id, BoardItem::Footprint(Box::new(fp)))
        .unwrap();
    board
        .add_owned_item(
            pad_id,
            BoardItem::Pad(Box::new(smd_pad(Vector2I::default(), size, size, side))),
        )
        .unwrap();
}

#[test]
fn track_quad_has_round_caps() {
    let mut board = Board::new(header());
    board
        .add_item(
            id(1),
            track(pt(0.0, 0.0), pt(10.0, 0.0), mm(0.25), PcbLayerId::F_CU),
        )
        .unwrap();
    let scene = Scene::build(&board);
    assert_eq!(
        bounds_mm(&scene, RenderLayer::Board(PcbLayerId::F_CU)),
        [-0.125, -0.125, 10.125, 0.125]
    );
}

#[test]
fn default_theme_fcu() {
    let theme = ColorTheme::kicad_default();
    // `{ F_Cu, CSS_COLOR( 200, 52, 52, 1 ) }` in builtin_color_themes.h.
    assert_eq!(
        theme.layer(PcbLayerId::F_CU),
        Color::from_css_rgba(200, 52, 52, 1.0)
    );
    assert_eq!(
        theme.background,
        Color::from_css_rgba(0, 16, 35, 1.0),
        "LAYER_PCB_BACKGROUND"
    );
    // `LoadColors` draws plated holes in the background colour.
    assert_eq!(
        theme.render_color(RenderLayer::PadPlatedHoles),
        theme.background
    );
}

#[test]
fn pick_topmost() {
    let mut board = Board::new(header());
    // The back footprint comes later in the file, so it is drawn later; the front one still
    // wins while F.Cu is the active layer.
    add_footprint(&mut board, id(1), id(2), pt(10.0, 10.0), 2.0, false);
    add_footprint(&mut board, id(3), id(4), pt(10.5, 10.0), 2.0, true);
    let scene = Scene::build(&board);
    assert_eq!(
        pick_footprint(&scene, &board, pt(10.2, 10.0), &LayerMask::all()),
        Some(id(1))
    );
    // Only the back footprint is under this point.
    assert_eq!(
        pick_footprint(&scene, &board, pt(11.3, 10.0), &LayerMask::all()),
        Some(id(3))
    );
    assert_eq!(
        pick_footprint(&scene, &board, pt(30.0, 30.0), &LayerMask::all()),
        None
    );
}

#[test]
fn a_footprint_on_hidden_layers_is_not_picked() {
    let mut board = Board::new(header());
    add_footprint(&mut board, id(1), id(2), pt(10.0, 10.0), 2.0, false);
    let scene = Scene::build(&board);
    let nothing = LayerMask {
        layers: lf_board::LayerSet::new(),
        pads: false,
        vias: false,
        zones: false,
        pad_netnames: false,
        via_netnames: false,
        track_netnames: false,
        plotted_only: false,
    };
    assert_eq!(
        pick_footprint(&scene, &board, pt(10.2, 10.0), &nothing),
        None
    );
    assert_eq!(
        pick_footprint(&scene, &board, pt(10.2, 10.0), &LayerMask::all()),
        Some(id(1))
    );
}

#[test]
fn later_drawn_wins_among_footprints_on_one_side() {
    let mut board = Board::new(header());
    add_footprint(&mut board, id(1), id(2), pt(0.0, 0.0), 2.0, false);
    add_footprint(&mut board, id(3), id(4), pt(0.5, 0.0), 2.0, false);
    let scene = Scene::build(&board);
    assert_eq!(
        pick_footprint(&scene, &board, pt(0.2, 0.0), &LayerMask::all()),
        Some(id(3))
    );
}

#[test]
fn picking_uses_the_courtyard_when_there_is_one() {
    let mut board = Board::new(header());
    add_footprint(&mut board, id(1), id(2), pt(0.0, 0.0), 1.0, false);
    // A 6 mm courtyard square around the 1 mm pad.
    let courtyard = Shape {
        kind: ShapeKind::Rectangle,
        start: pt(-3.0, -3.0),
        end: pt(3.0, 3.0),
        layer: PcbLayerId::F_CRTYD,
        ..Shape::default()
    };
    board
        .add_owned_item(id(5), BoardItem::Shape(Box::new(courtyard)))
        .unwrap();
    if let Some(BoardItem::Footprint(fp)) = board.item_mut(&id(1)) {
        fp.drawings.push(id(5));
    }
    let scene = Scene::build(&board);
    assert_eq!(
        pick_footprint(&scene, &board, pt(2.5, 2.5), &LayerMask::all()),
        Some(id(1))
    );
    assert_eq!(
        pick_footprint(&scene, &board, pt(3.5, 0.0), &LayerMask::all()),
        None
    );
}

#[test]
fn footprint_children_follow_the_footprint_transform() {
    let mut board = Board::new(header());
    add_footprint(&mut board, id(1), id(2), pt(20.0, 10.0), 1.0, false);
    if let Some(BoardItem::Pad(pad)) = board.item_mut(&id(2)) {
        pad.lib_pos = pt(2.0, 0.0);
    }
    if let Some(BoardItem::Footprint(fp)) = board.item_mut(&id(1)) {
        fp.transform.rotate = EdaAngle(90.0);
    }
    let scene = Scene::build(&board);
    // (2, 0) turned a quarter turn counter-clockwise is (0, -2) on a Y-down board.
    assert_eq!(
        bounds_mm(&scene, RenderLayer::PadCopper(PcbLayerId::F_CU)),
        [19.5, 7.5, 20.5, 8.5]
    );
}

#[test]
fn update_items_rebuilds_only_what_changed() {
    let mut board = Board::new(header());
    board
        .add_item(
            id(1),
            track(pt(0.0, 0.0), pt(1.0, 0.0), mm(0.2), PcbLayerId::F_CU),
        )
        .unwrap();
    board
        .add_item(
            id(2),
            track(pt(0.0, 5.0), pt(1.0, 5.0), mm(0.2), PcbLayerId::B_CU),
        )
        .unwrap();
    add_footprint(&mut board, id(3), id(4), pt(5.0, 5.0), 1.0, false);
    let mut scene = Scene::build(&board);
    let back = scene
        .mesh(RenderLayer::Board(PcbLayerId::B_CU))
        .unwrap()
        .stamp();
    let front = scene
        .mesh(RenderLayer::Board(PcbLayerId::F_CU))
        .unwrap()
        .stamp();

    // Move the front track and the footprint.
    if let Some(BoardItem::Track(t)) = board.item_mut(&id(1)) {
        t.end = pt(3.0, 0.0);
    }
    board.set_footprint_position(&id(3), pt(8.0, 5.0)).unwrap();
    scene.update_items(&board, &lf_board::Flashing::default(), &[id(1), id(3)]);

    assert_eq!(
        scene
            .mesh(RenderLayer::Board(PcbLayerId::B_CU))
            .unwrap()
            .stamp(),
        back,
        "the back layer is untouched"
    );
    assert_ne!(
        scene
            .mesh(RenderLayer::Board(PcbLayerId::F_CU))
            .unwrap()
            .stamp(),
        front
    );
    assert_eq!(
        bounds_mm(&scene, RenderLayer::Board(PcbLayerId::F_CU)),
        [-0.1, -0.1, 3.1, 0.1]
    );
    assert_eq!(
        bounds_mm(&scene, RenderLayer::PadCopper(PcbLayerId::F_CU)),
        [7.5, 4.5, 8.5, 5.5]
    );

    // A removed item leaves the scene.
    board.remove_item(&id(1));
    scene.update_items(&board, &lf_board::Flashing::default(), &[id(1)]);
    assert!(
        scene
            .mesh(RenderLayer::Board(PcbLayerId::F_CU))
            .is_none_or(|m| m.bounds().is_none())
    );
}

#[test]
fn odd_geometry_does_not_panic() {
    let mut board = Board::new(header());
    // A zero-length track draws as a dot.
    board
        .add_item(
            id(1),
            track(pt(1.0, 1.0), pt(1.0, 1.0), mm(0.2), PcbLayerId::F_CU),
        )
        .unwrap();
    // A degenerate arc: all three points the same, and a straight one.
    for (n, (s, m, e)) in [
        (pt(2.0, 2.0), pt(2.0, 2.0), pt(2.0, 2.0)),
        (pt(0.0, 3.0), pt(1.0, 3.0), pt(2.0, 3.0)),
    ]
    .into_iter()
    .enumerate()
    {
        let arc = Arc {
            track: Track {
                start: s,
                end: e,
                width: mm(0.2),
                ..Track::default()
            },
            mid: m,
        };
        board
            .add_item(id(2 + n as u16), BoardItem::Arc(arc))
            .unwrap();
    }
    // A zone with an empty fill and one with an empty outline in its fill.
    let mut zone = Zone::default();
    zone.set_filled_polys_list(PcbLayerId::F_CU, ShapePolySet::default());
    board
        .add_item(id(4), BoardItem::Zone(Box::new(zone)))
        .unwrap();
    let mut zone = Zone::default();
    let mut fill = ShapePolySet::default();
    fill.add_outline(ShapeLineChain::from_points(vec![pt(0.0, 0.0)], true));
    zone.set_filled_polys_list(PcbLayerId::F_CU, fill);
    board
        .add_item(id(5), BoardItem::Zone(Box::new(zone)))
        .unwrap();
    // Shapes with no extent.
    for (n, kind) in [
        ShapeKind::Circle,
        ShapeKind::Rectangle,
        ShapeKind::Poly,
        ShapeKind::Arc,
        ShapeKind::Bezier,
        ShapeKind::Ellipse,
        ShapeKind::EllipseArc,
    ]
    .into_iter()
    .enumerate()
    {
        let shape = Shape {
            kind,
            fill: FillMode::FilledShape,
            layer: PcbLayerId::F_SILKS,
            ..Shape::default()
        };
        board
            .add_item(id(10 + n as u16), BoardItem::Shape(Box::new(shape)))
            .unwrap();
    }
    // A via with no drill and a pad of no size.
    board
        .add_item(id(20), BoardItem::Via(Box::default()))
        .unwrap();
    let mut fp = Footprint {
        pads: vec![id(22)],
        ..Footprint::default()
    };
    fp.transform.translate = pt(5.0, 5.0);
    board
        .add_item(id(21), BoardItem::Footprint(Box::new(fp)))
        .unwrap();
    let mut pad = smd_pad(Vector2I::default(), 0.0, 0.0, PcbLayerId::F_CU);
    pad.padstack
        .set_shape(PadShape::ChamferedRect, PcbLayerId::F_CU);
    pad.padstack
        .set_chamfer_positions(RECT_CHAMFER_TOP_LEFT, PcbLayerId::F_CU);
    board
        .add_owned_item(id(22), BoardItem::Pad(Box::new(pad)))
        .unwrap();

    let scene = Scene::build(&board);
    assert!(scene.mesh(RenderLayer::Board(PcbLayerId::F_CU)).is_some());
    assert_eq!(
        pick_footprint(&scene, &board, pt(5.0, 5.0), &LayerMask::all()),
        Some(id(21))
    );
}

#[test]
fn zone_fills_keep_their_holes() {
    let mut board = Board::new(header());
    let square = |x0: f64, y0: f64, s: f64| {
        ShapeLineChain::from_points(
            vec![
                pt(x0, y0),
                pt(x0 + s, y0),
                pt(x0 + s, y0 + s),
                pt(x0, y0 + s),
            ],
            true,
        )
    };
    let mut fill = ShapePolySet::default();
    let outline = fill.add_outline(square(0.0, 0.0, 10.0));
    fill.add_hole(square(4.0, 4.0, 2.0), outline);
    let mut zone = Zone::default();
    zone.set_filled_polys_list(PcbLayerId::F_CU, fill);
    board
        .add_item(id(1), BoardItem::Zone(Box::new(zone)))
        .unwrap();
    let scene = Scene::build(&board);
    let mesh = scene.mesh(RenderLayer::Zone(PcbLayerId::F_CU)).unwrap();
    // 100 mm² less the 4 mm² hole.
    let area = mesh.area() / 1e12;
    assert!((area - 96.0).abs() < 1e-6, "area {area}");
}

#[test]
fn pad_shapes_follow_kicad_polygons() {
    let mut board = Board::new(header());
    let mut fp = Footprint::default();
    let shapes = [
        PadShape::Circle,
        PadShape::Oval,
        PadShape::Rectangle,
        PadShape::Trapezoid,
        PadShape::RoundRect,
        PadShape::ChamferedRect,
    ];
    for (n, shape) in shapes.into_iter().enumerate() {
        let pad_id = id(10 + n as u16);
        let mut pad = smd_pad(pt(5.0 * n as f64, 0.0), 2.0, 1.0, PcbLayerId::F_CU);
        pad.padstack.set_shape(shape, PcbLayerId::F_CU);
        if shape == PadShape::Circle {
            pad.padstack.set_size(pt(2.0, 2.0), PcbLayerId::F_CU);
        }
        pad.padstack
            .set_round_rect_radius_ratio(0.25, PcbLayerId::F_CU);
        pad.padstack
            .set_chamfer_positions(RECT_CHAMFER_TOP_LEFT, PcbLayerId::F_CU);
        *pad.padstack.trapezoid_delta_size_mut(PcbLayerId::F_CU) = pt(0.0, 0.4);
        board
            .add_owned_item(pad_id, BoardItem::Pad(Box::new(pad)))
            .unwrap();
        fp.pads.push(pad_id);
    }
    board
        .add_item(id(1), BoardItem::Footprint(Box::new(fp)))
        .unwrap();
    let scene = Scene::build(&board);
    let mesh = scene
        .mesh(RenderLayer::PadCopper(PcbLayerId::F_CU))
        .unwrap();
    // Every polygon stays inside its pad, and the shapes together cover close to their areas:
    // a 2 mm disc, a 2x1 stadium, a 2x1 rectangle, a trapezoid of the same area, a rounded
    // rectangle and a rectangle with one corner cut (KiCad rounds its other three corners).
    let disc = std::f64::consts::PI;
    let stadium = 1.0 + std::f64::consts::PI * 0.25;
    let rounded = 2.0 - (4.0 - std::f64::consts::PI) * 0.25 * 0.25;
    let chamfered = 2.0 - 0.5 * 0.2 * 0.2 - 3.0 * (1.0 - std::f64::consts::FRAC_PI_4) * 0.25 * 0.25;
    let expected = disc + stadium + 2.0 + 2.0 + rounded + chamfered;
    let area = mesh.area() / 1e12;
    assert!(area <= expected + 1e-9, "area {area} over {expected}");
    assert!(area > expected * 0.995, "area {area} well under {expected}");
}

#[test]
fn copper_layers_draw_back_to_front_with_holes_on_top() {
    let order = Scene::build(&Board::new(header())).draw_order().to_vec();
    let at = |l: RenderLayer| order.iter().position(|o| *o == l).unwrap();
    assert!(at(RenderLayer::Board(PcbLayerId::B_CU)) < at(RenderLayer::Board(PcbLayerId::F_CU)));
    assert!(at(RenderLayer::Zone(PcbLayerId::F_CU)) < at(RenderLayer::Board(PcbLayerId::F_CU)));
    assert!(
        at(RenderLayer::Board(PcbLayerId::F_CU)) < at(RenderLayer::PadCopper(PcbLayerId::F_CU))
    );
    assert!(at(RenderLayer::Board(PcbLayerId::F_SILKS)) < at(RenderLayer::ViaHoles));
    assert!(at(RenderLayer::ViaHoleWalls) < at(RenderLayer::ViaHoles));
    assert!(at(RenderLayer::PadHoleWalls) < at(RenderLayer::PadPlatedHoles));
    // The front technical layers sit above the inner copper.
    assert!(
        at(RenderLayer::Board(PcbLayerId::IN1_CU)) < at(RenderLayer::Board(PcbLayerId::F_MASK))
    );
}

#[test]
fn vias_draw_copper_on_each_layer_and_a_hole() {
    let mut board = Board::new(header());
    let mut via = Via::default();
    via.position = pt(1.0, 1.0);
    via.set_width(PcbLayerId::F_CU, mm(0.6));
    via.set_drill(mm(0.3));
    board
        .add_item(id(1), BoardItem::Via(Box::new(via)))
        .unwrap();
    let scene = Scene::build(&board);
    for layer in [PcbLayerId::F_CU, PcbLayerId::B_CU] {
        assert_eq!(
            bounds_mm(&scene, RenderLayer::ViaCopper(layer)),
            [0.7, 0.7, 1.3, 1.3]
        );
    }
    assert_eq!(
        bounds_mm(&scene, RenderLayer::ViaHoles),
        [0.85, 0.85, 1.15, 1.15]
    );
}

/// `draw( const PCB_VIA* )` on a mask layer: an untented side opens the mask, a circle out to
/// the via's edge and the board's mask expansion; a tented side draws nothing there.
#[test]
fn an_untented_via_opens_the_mask() {
    let mut board = Board::new(header());
    board.design_settings.solder_mask_expansion = mm(0.05);
    let mut via = Via::default();
    via.position = pt(1.0, 1.0);
    via.set_width(PcbLayerId::F_CU, mm(0.6));
    via.set_drill(mm(0.3));
    via.padstack.front_outer.has_solder_mask = Some(false);
    board
        .add_item(id(1), BoardItem::Via(Box::new(via)))
        .unwrap();
    let scene = Scene::build(&board);
    assert_eq!(
        bounds_mm(&scene, RenderLayer::Board(PcbLayerId::F_MASK)),
        [0.65, 0.65, 1.35, 1.35]
    );
    // The back follows the board's setting, which tents vias.
    assert!(
        scene
            .mesh(RenderLayer::Board(PcbLayerId::B_MASK))
            .and_then(|m| m.bounds())
            .is_none()
    );
}

/// `PCB_TRACK::GetSolderMaskExpansion` goes no lower than minus half the track's width, so a
/// margin below that leaves a hairline along the track, where a negative width would draw
/// nothing.
#[test]
fn a_tracks_mask_opening_never_shrinks_past_its_line() {
    let mask = |margin: f64| {
        let mut board = Board::new(header());
        let line = track(pt(0.0, 0.0), pt(10.0, 0.0), mm(0.2), PcbLayerId::F_CU);
        let BoardItem::Track(mut line) = line else {
            panic!("a track");
        };
        line.has_solder_mask = true;
        line.solder_mask_margin = Some(mm(margin));
        board.add_item(id(1), BoardItem::Track(line)).unwrap();
        let scene = Scene::build(&board);
        let mesh = scene.mesh(RenderLayer::Board(PcbLayerId::F_MASK));
        mesh.and_then(|m| m.bounds())
            .map(|_| bounds_mm(&scene, RenderLayer::Board(PcbLayerId::F_MASK)))
    };
    assert_eq!(mask(-0.05), Some([-0.05, -0.05, 10.05, 0.05]));
    let hairline = mask(-0.1);
    assert!(hairline.is_some());
    assert_eq!(mask(-0.5), hairline);
}

#[test]
fn camera_maps_pixels_to_board_units() {
    let camera = Camera {
        center_iu: (1_000_000.0, 2_000_000.0),
        iu_per_px: 1_000.0,
        mirrored: false,
    };
    // Pixels count from the viewport centre, and Y points down on both.
    assert_eq!(camera.screen_to_board((0.0, 0.0)), pt(1.0, 2.0));
    assert_eq!(camera.screen_to_board((100.0, 100.0)), pt(1.1, 2.1));
    let back = camera.board_to_screen(pt(1.1, 2.1));
    assert!((back.0 - 100.0).abs() < 1e-9 && (back.1 - 100.0).abs() < 1e-9);
    // From the top-left corner of an 800 by 600 viewport.
    assert_eq!(
        camera.viewport_to_board((500.0, 400.0), (800.0, 600.0)),
        pt(1.1, 2.1)
    );
}

#[test]
fn repeated_updates_of_one_item_stay_exact_and_bounded() {
    let mut board = Board::new(header());
    for n in 0..8u16 {
        board
            .add_item(
                id(10 + n),
                track(
                    pt(f64::from(n), 0.0),
                    pt(f64::from(n), 5.0),
                    mm(0.2),
                    PcbLayerId::F_CU,
                ),
            )
            .unwrap();
    }
    add_footprint(&mut board, id(1), id(2), pt(20.0, 10.0), 1.0, false);
    let fresh = Scene::build(&board);
    let layer = RenderLayer::Board(PcbLayerId::F_CU);
    let area = fresh.mesh(layer).unwrap().area();
    let size = fresh.mesh(layer).unwrap().indices().len();
    let mut scene = fresh.clone();
    for step in 0..60 {
        let at = f64::from(step % 3);
        if let Some(BoardItem::Track(t)) = board.item_mut(&id(12)) {
            t.end = pt(2.0, 5.0 + at);
        }
        let before = scene.mesh(layer).unwrap().stamp();
        scene.update_items(&board, &lf_board::Flashing::default(), &[id(12)]);
        assert_ne!(scene.mesh(layer).unwrap().stamp(), before);
        // The scene always equals a fresh build in what it draws.
        let want = Scene::build(&board);
        let (a, b) = (scene.mesh(layer).unwrap(), want.mesh(layer).unwrap());
        assert!((a.area() - b.area()).abs() < 1.0, "step {step}");
        assert_eq!(a.bounds(), b.bounds());
        // Blank triangles never pile up past what compaction allows.
        assert!(a.indices().len() <= 2 * b.indices().len() + 64);
        assert!(
            a.indices()
                .iter()
                .all(|i| (*i as usize) < a.vertices().len())
        );
    }
    assert!(scene.mesh(layer).unwrap().area() > 0.0 && area > 0.0 && size > 0);
}

#[test]
fn a_blind_via_wall_is_clamped_to_the_width_at_its_top_layer() {
    let mut board = Board::new(header());
    let mut via = Via::default();
    via.position = pt(1.0, 1.0);
    let in2 = PcbLayerId(PcbLayerId::IN1_CU.0 + 2);
    via.via_type = ViaType::Blind;
    via.padstack.drill.start = PcbLayerId::IN1_CU;
    via.padstack.drill.end = in2;
    via.padstack.set_mode(PadstackMode::Custom);
    // Each layer has its own width: the top layer's is the narrower, so it limits the wall.
    via.set_width(PcbLayerId::IN1_CU, mm(0.32));
    via.set_width(in2, mm(0.8));
    via.set_width(PcbLayerId::F_CU, mm(0.9));
    via.set_drill(mm(0.3));
    board
        .add_item(id(1), BoardItem::Via(Box::new(via)))
        .unwrap();
    let scene = Scene::build(&board);
    // The wall would reach 0.18 mm from the centre but stops at the top layer's 0.16 mm.
    assert_eq!(
        bounds_mm(&scene, RenderLayer::ViaHoleWalls),
        [0.84, 0.84, 1.16, 1.16]
    );
}

#[test]
fn hiding_pads_hides_their_mask_and_paste_shapes() {
    let mut board = Board::new(header());
    add_footprint(&mut board, id(1), id(2), pt(0.0, 0.0), 1.0, false);
    let scene = Scene::build(&board);
    let mask = scene.mesh(RenderLayer::PadTech(PcbLayerId::F_MASK));
    assert!(mask.is_some_and(|m| !m.indices().is_empty()));
    assert!(scene.mesh(RenderLayer::Board(PcbLayerId::F_MASK)).is_none());
    let mut pads_off = LayerMask::all();
    pads_off.pads = false;
    assert!(!pads_off.shows(RenderLayer::PadTech(PcbLayerId::F_MASK)));
    assert!(!pads_off.shows(RenderLayer::PadTech(PcbLayerId::F_PASTE)));
    assert!(LayerMask::all().shows(RenderLayer::PadTech(PcbLayerId::F_MASK)));
    // The layer itself stays visible: tracks on it still draw.
    assert!(pads_off.shows(RenderLayer::Board(PcbLayerId::F_MASK)));
    // And a hidden mask layer hides its pad shapes too.
    let mut no_mask = LayerMask::all();
    no_mask.layers = lf_board::LayerSet::from_layers(&[PcbLayerId::F_CU]);
    assert!(!no_mask.shows(RenderLayer::PadTech(PcbLayerId::F_MASK)));
}

/// A footprint with a reference of `U1` and a value, as fields.
fn add_u1(board: &mut Board, value: &str) {
    let field = |id: FieldId, text: &str| {
        let mut f = Field {
            text: Text::default(),
            id,
            name: String::new(),
            ordinal: 0,
        };
        f.text.text.text = text.into();
        f.text.layer = PcbLayerId::F_FAB;
        f
    };
    let fp = Footprint {
        fields: vec![id(11), id(12)],
        ..Footprint::default()
    };
    board
        .add_item(id(10), BoardItem::Footprint(Box::new(fp)))
        .unwrap();
    for (n, f) in [
        (11, field(FieldId::Reference, "U1")),
        (12, field(FieldId::Value, value)),
    ] {
        board
            .add_owned_item(id(n), BoardItem::Field(Box::new(f)))
            .unwrap();
    }
}

/// A text on Dwgs.User with `source` as its text.
fn add_note(board: &mut Board, item: u16, source: &str, layer: PcbLayerId) {
    let mut note = Text::default();
    note.text.text = source.into();
    note.layer = layer;
    board
        .add_item(id(item), BoardItem::Text(Box::new(note)))
        .unwrap();
}

#[test]
fn text_that_reads_a_footprint_field_follows_it() {
    let mut board = Board::new(header());
    add_u1(&mut board, "1");
    add_note(&mut board, 20, "${U1:VALUE}", PcbLayerId::DWGS_USER);
    add_note(&mut board, 21, "plain", PcbLayerId::DWGS_USER);
    let mut scene = Scene::build(&board);
    let layer = RenderLayer::SidelessText(PcbLayerId::DWGS_USER);
    let before = scene.mesh(layer).unwrap().bounds().unwrap();

    if let Some(BoardItem::Field(f)) = board.item_mut(&id(12)) {
        f.text.text.text = "1000000".into();
    }
    scene.update_items(&board, &lf_board::Flashing::default(), &[id(12)]);
    let fresh = Scene::build(&board);
    let after = scene.mesh(layer).unwrap().bounds().unwrap();
    assert_eq!(Some(after), fresh.mesh(layer).unwrap().bounds());
    assert!(after[2] > before[2], "the note grew with its value");
}

#[test]
fn text_that_reads_the_title_block_follows_it() {
    let mut board = Board::new(header());
    add_note(&mut board, 20, "${TITLE}", PcbLayerId::DWGS_USER);
    let mut scene = Scene::build(&board);
    let layer = RenderLayer::SidelessText(PcbLayerId::DWGS_USER);
    assert!(scene.mesh(layer).is_none_or(|m| m.indices().is_empty()));

    board.title_block.title = "Power board".into();
    scene.update_items(&board, &lf_board::Flashing::default(), &[]);
    let fresh = Scene::build(&board);
    assert!(fresh.mesh(layer).is_some_and(|m| !m.indices().is_empty()));
    assert_eq!(
        scene.mesh(layer).unwrap().bounds(),
        fresh.mesh(layer).unwrap().bounds()
    );
}

#[test]
fn a_custom_pad_draws_its_primitives() {
    custom_pad_primitives_scaled_by(1.0, 1.0);
}

/// `PAD::rebakePrimitiveToFootprint`: on a scaled footprint a custom pad's primitives take the
/// footprint's scale in the pad's frame (`GetPrimitiveLibScale`), but keep their line width,
/// which `PCB_SHAPE::GetWidth` doesn't scale for a pad's primitive.
#[test]
fn a_custom_pad_on_a_scaled_footprint_scales_its_primitives() {
    custom_pad_primitives_scaled_by(2.0, 2.0);
    custom_pad_primitives_scaled_by(2.0, 1.0);
}

fn custom_pad_primitives_scaled_by(sx: f64, sy: f64) {
    let mut board = Board::new(header());
    let mut pad = smd_pad(Vector2I::default(), 1.0, 1.0, PcbLayerId::F_CU);
    pad.padstack.set_shape(PadShape::Custom, PcbLayerId::F_CU);
    let segment = Shape {
        kind: ShapeKind::Segment,
        start: pt(0.0, 0.0),
        end: pt(3.0, 0.0),
        layer: PcbLayerId::F_CU,
        stroke: lf_board::Stroke {
            width: mm(0.4),
            ..lf_board::Stroke::default()
        },
        ..Shape::default()
    };
    pad.padstack.add_primitive(
        PadPrimitive {
            shape: segment,
            is_proxy_item: false,
        },
        PcbLayerId::F_CU,
    );
    board
        .add_owned_item(id(2), BoardItem::Pad(Box::new(pad)))
        .unwrap();
    let mut fp = Footprint {
        pads: vec![id(2)],
        ..Footprint::default()
    };
    fp.transform.scale_x = sx;
    fp.transform.scale_y = sy;
    board
        .add_item(id(1), BoardItem::Footprint(Box::new(fp)))
        .unwrap();
    let scene = Scene::build(&board);
    // The anchor, and the segment's 3 mm and its round cap beyond it: the segment's length
    // scaled and the cap not.
    let [x0, y0, x1, y1] = bounds_mm(&scene, RenderLayer::PadCopper(PcbLayerId::F_CU));
    assert!(
        (x1 - (3.0 * sx + 0.2)).abs() < 1e-3,
        "right edge {x1} at {sx} by {sy}"
    );
    assert!(x0 <= -0.2 && y0 <= -0.2 && y1 >= 0.2, "{x0} {y0} {y1}");
}

#[test]
fn text_in_a_footprint_on_the_back_stays_on_its_own_layer_and_place() {
    let mut board = Board::new(header());
    let mut label = Text::default();
    label.text.text = "REF".into();
    label.layer = PcbLayerId::B_SILKS;
    label.text.attributes.mirrored = true;
    board
        .add_owned_item(id(2), BoardItem::Text(Box::new(label)))
        .unwrap();
    let mut fp = Footprint {
        layer: PcbLayerId::B_CU,
        drawings: vec![id(2)],
        ..Footprint::default()
    };
    fp.transform.translate = pt(10.0, 5.0);
    board
        .add_item(id(1), BoardItem::Footprint(Box::new(fp)))
        .unwrap();
    let scene = Scene::build(&board);
    assert!(
        scene
            .mesh(RenderLayer::Board(PcbLayerId::F_SILKS))
            .is_none()
    );
    let [x0, y0, x1, y1] = bounds_mm(&scene, RenderLayer::Board(PcbLayerId::B_SILKS));
    // Centred on the footprint, whichever way the glyphs face.
    assert!(((x0 + x1) / 2.0 - 10.0).abs() < 0.2, "x {x0}..{x1}");
    assert!(((y0 + y1) / 2.0 - 5.0).abs() < 0.2, "y {y0}..{y1}");
}

#[test]
fn a_self_intersecting_fill_draws_and_drops_nothing() {
    let mut board = Board::new(header());
    let bowtie = ShapeLineChain::from_points(
        vec![pt(0.0, 0.0), pt(4.0, 4.0), pt(4.0, 0.0), pt(0.0, 4.0)],
        true,
    );
    let mut fill = ShapePolySet::default();
    fill.add_outline(bowtie);
    let mut zone = Zone::default();
    zone.set_filled_polys_list(PcbLayerId::F_CU, fill);
    board
        .add_item(id(1), BoardItem::Zone(Box::new(zone)))
        .unwrap();
    let scene = Scene::build(&board);
    assert!(
        scene
            .mesh(RenderLayer::Zone(PcbLayerId::F_CU))
            .unwrap()
            .area()
            > 0.0
    );
    assert_eq!(scene.dropped_polygons(), 0);
}

#[test]
fn a_value_change_redraws_only_the_text_that_reads_it() {
    let mut board = Board::new(header());
    add_u1(&mut board, "1");
    // Many footprints whose value shows their own reference, on a layer of their own.
    for n in 0..30u16 {
        let (fp_id, ref_id, val_id) = (id(100 + 3 * n), id(101 + 3 * n), id(102 + 3 * n));
        let field = |kind: FieldId, text: &str| {
            let mut f = Field {
                text: Text::default(),
                id: kind,
                name: String::new(),
                ordinal: 0,
            };
            f.text.text.text = text.into();
            f.text.layer = PcbLayerId::ECO1_USER;
            BoardItem::Field(Box::new(f))
        };
        let fp = Footprint {
            fields: vec![ref_id, val_id],
            ..Footprint::default()
        };
        board
            .add_item(fp_id, BoardItem::Footprint(Box::new(fp)))
            .unwrap();
        board
            .add_owned_item(ref_id, field(FieldId::Reference, &format!("R{n}")))
            .unwrap();
        board
            .add_owned_item(val_id, field(FieldId::Value, "${REFERENCE}"))
            .unwrap();
    }
    add_note(&mut board, 20, "${U1:VALUE}", PcbLayerId::DWGS_USER);
    add_note(&mut board, 21, "${U2:VALUE}", PcbLayerId::CMTS_USER);
    add_note(&mut board, 22, "${TITLE}", PcbLayerId::USER_1);
    board.title_block.title = "Old".into();
    let mut scene = Scene::build(&board);
    let stamp =
        |scene: &Scene, l: PcbLayerId| scene.mesh(RenderLayer::SidelessText(l)).unwrap().stamp();
    let own = stamp(&scene, PcbLayerId::ECO1_USER);
    let u2 = stamp(&scene, PcbLayerId::CMTS_USER);
    let title = stamp(&scene, PcbLayerId::USER_1);
    let u1 = stamp(&scene, PcbLayerId::DWGS_USER);

    if let Some(BoardItem::Field(f)) = board.item_mut(&id(12)) {
        f.text.text.text = "2".into();
    }
    scene.update_items(&board, &lf_board::Flashing::default(), &[id(12)]);
    assert_ne!(stamp(&scene, PcbLayerId::DWGS_USER), u1, "U1's reader");
    assert_eq!(stamp(&scene, PcbLayerId::ECO1_USER), own, "self readers");
    assert_eq!(stamp(&scene, PcbLayerId::CMTS_USER), u2, "U2's reader");
    assert_eq!(stamp(&scene, PcbLayerId::USER_1), title, "title reader");

    board.title_block.title = "Board".into();
    scene.update_items(&board, &lf_board::Flashing::default(), &[]);
    assert_ne!(stamp(&scene, PcbLayerId::USER_1), title);
    assert_eq!(stamp(&scene, PcbLayerId::ECO1_USER), own, "self readers");
}

/// `draw( const PCB_TEXT* )` for a knockout text fills `GetKnockoutCache`: the box round the
/// text's shape, grown by `GetKnockoutTextMargin`, with the text cut out of it.
#[test]
fn a_knockout_text_draws_its_box_with_the_text_cut_out() {
    let scene_of = |knockout: bool| {
        let mut board = Board::new(header());
        let mut text = Text::default();
        text.text.text = "HI".into();
        text.text.pos = pt(10.0, 10.0);
        text.text.attributes.size = pt(1.8, 1.8);
        text.text.attributes.stroke_width = mm(0.3);
        text.layer = PcbLayerId::F_SILKS;
        text.knockout = knockout;
        board
            .add_item(id(1), BoardItem::Text(Box::new(text)))
            .unwrap();
        Scene::build(&board)
    };
    let layer = RenderLayer::Board(PcbLayerId::F_SILKS);
    let plain = scene_of(false);
    let knockout = scene_of(true);
    let [x0, y0, x1, y1] = bounds_mm(&plain, layer);
    let [kx0, ky0, kx1, ky1] = bounds_mm(&knockout, layer);
    // `max( thickness / 2, size.y / 9 )`: 0.2 mm round the text's shape.
    for (got, want) in [
        (kx0, x0 - 0.2),
        (ky0, y0 - 0.2),
        (kx1, x1 + 0.2),
        (ky1, y1 + 0.2),
    ] {
        assert!(
            (got - want).abs() < 0.01,
            "knockout box {got} against {want}"
        );
    }
    // The box with the text cut out: its area less the text's. The plain strokes overlap at
    // their joins, which a mesh's area counts twice, so the cut is a little less.
    let area = |s: &Scene| s.mesh(layer).unwrap().area() / 1e12;
    let boxed = (kx1 - kx0) * (ky1 - ky0);
    let cut = boxed - area(&knockout);
    assert!(
        cut > 0.8 * area(&plain) && cut <= 1.01 * area(&plain),
        "cut out {cut} mm², the text {} mm²",
        area(&plain)
    );
}

/// `PCB_PAINTER::strokeText` shifts a left-aligned text left by 0.16 pen widths; the plotter
/// (`PLOTTER::Text`) and a knockout's shape (`TransformTextToPolySet`) call `FONT::Draw`
/// without the shift.
#[test]
fn only_the_view_shifts_a_left_aligned_text() {
    let scene_of = |knockout: bool, options: SceneOptions| {
        let mut board = Board::new(header());
        let mut text = Text::default();
        text.text.text = "HI".into();
        text.text.pos = pt(10.0, 10.0);
        text.text.attributes.size = pt(2.0, 2.0);
        text.text.attributes.stroke_width = mm(0.5);
        text.text.attributes.h_align = lf_board::HorizAlign::Left;
        text.layer = PcbLayerId::F_SILKS;
        text.knockout = knockout;
        board
            .add_item(id(1), BoardItem::Text(Box::new(text)))
            .unwrap();
        Scene::build_with_options(&board, &Default::default(), options)
    };
    let layer = RenderLayer::Board(PcbLayerId::F_SILKS);
    let plotted = SceneOptions {
        as_plotted: true,
        ..SceneOptions::default()
    };
    let view = bounds_mm(&scene_of(false, SceneOptions::default()), layer)[0];
    let plot = bounds_mm(&scene_of(false, plotted.clone()), layer)[0];
    // 0.16 of a 0.5 mm pen.
    assert!(
        (plot - view - 0.08).abs() < 0.002,
        "view {view}, plot {plot}"
    );
    // A knockout's box is 0.25 mm round the unshifted text, in the view and the plot alike.
    for options in [SceneOptions::default(), plotted] {
        let knockout = bounds_mm(&scene_of(true, options), layer)[0];
        assert!(
            (knockout - (plot - 0.25)).abs() < 0.002,
            "knockout {knockout}, plot {plot}"
        );
    }
}

/// `draw( const PCB_SHAPE* )` with line endings: the body stops short of an arrow by its
/// length, five line widths, and the arrow's tip sits on the end, five line widths across.
#[test]
fn a_segment_draws_its_arrow_ending() {
    let mut board = Board::new(header());
    let segment = Shape {
        kind: ShapeKind::Segment,
        start: pt(0.0, 0.0),
        end: pt(10.0, 0.0),
        layer: PcbLayerId::F_SILKS,
        stroke: lf_board::Stroke {
            width: mm(0.2),
            ..lf_board::Stroke::default()
        },
        end_ending: lf_board::stroke_params::LineEnding {
            style: lf_board::stroke_params::LineEndingStyle::Arrow,
            ..Default::default()
        },
        ..Shape::default()
    };
    board
        .add_item(id(1), BoardItem::Shape(Box::new(segment)))
        .unwrap();
    let scene = Scene::build(&board);
    assert_eq!(
        bounds_mm(&scene, RenderLayer::Board(PcbLayerId::F_SILKS)),
        [-0.1, -0.5, 10.0, 0.5]
    );
}

/// A knockout's text is laid out by `FONT::Draw` with the text's own thickness
/// (`TransformTextToPolySet` passes `GetAttributes()`), which moves the anchor by a part of
/// it, and stroked at the effective pen width; a plain text is laid out at the pen width.
#[test]
fn a_knockout_is_laid_out_by_its_own_thickness() {
    let scene_of = |knockout: bool| {
        let mut board = Board::new(header());
        let mut text = Text::default();
        text.text.text = "HI".into();
        text.text.pos = pt(10.0, 10.0);
        text.text.attributes.size = pt(4.0, 4.0);
        text.text.attributes.stroke_width = mm(0.5);
        text.text.attributes.bold = true;
        text.text.attributes.h_align = lf_board::HorizAlign::Left;
        text.layer = PcbLayerId::F_SILKS;
        text.knockout = knockout;
        board
            .add_item(id(1), BoardItem::Text(Box::new(text)))
            .unwrap();
        Scene::build_with_options(
            &board,
            &Default::default(),
            SceneOptions {
                as_plotted: true,
                ..SceneOptions::default()
            },
        )
    };
    let layer = RenderLayer::Board(PcbLayerId::F_SILKS);
    let plain = bounds_mm(&scene_of(false), layer)[0];
    let knockout = bounds_mm(&scene_of(true), layer)[0];
    // Bold makes the pen 0.8 mm: the knockout's anchor is (0.8 - 0.5) / 1.52 to the left, and
    // its box 4 / 9 mm round the text.
    let want = plain - 0.3 / 1.52 - 4.0 / 9.0;
    assert!(
        (knockout - want).abs() < 0.003,
        "knockout {knockout}, want {want}"
    );
}

/// `draw( const PCB_SHAPE* )` with a dashed line: `STROKE_PARAMS::Stroke` cuts it into dashes
/// of 11 widths and gaps of 4 (ISO 128-2 with KiCad's correction); on the mask a shape's
/// opening stays solid.
#[test]
fn a_dashed_segment_draws_dashes_and_its_mask_solid() {
    let scene_of = |style: lf_board::stroke_params::LineStyle| {
        let mut board = Board::new(header());
        let segment = Shape {
            kind: ShapeKind::Segment,
            start: pt(0.0, 0.0),
            end: pt(10.0, 0.0),
            layer: PcbLayerId::F_CU,
            has_solder_mask: true,
            stroke: lf_board::Stroke {
                width: mm(0.2),
                style,
                ..lf_board::Stroke::default()
            },
            ..Shape::default()
        };
        board
            .add_item(id(1), BoardItem::Shape(Box::new(segment)))
            .unwrap();
        Scene::build(&board)
    };
    use lf_board::stroke_params::LineStyle;
    let area = |s: &Scene, l: PcbLayerId| s.mesh(RenderLayer::Board(l)).unwrap().area() / 1e12;
    let solid = scene_of(LineStyle::Solid);
    let dashed = scene_of(LineStyle::Dash);
    // Dashes over 0..2.2, 3..5.2, 6..8.2, 9..10: 7.6 mm of 10, each with round ends.
    let caps = std::f64::consts::PI * 0.1 * 0.1;
    let want = 7.6 * 0.2 + 4.0 * caps;
    let got = area(&dashed, PcbLayerId::F_CU);
    assert!((got - want).abs() < 0.01, "dashed {got} mm², want {want}");
    assert!(area(&solid, PcbLayerId::F_CU) > got + 0.3);
    assert!(
        (area(&dashed, PcbLayerId::F_MASK) - area(&solid, PcbLayerId::F_MASK)).abs() < 1e-6,
        "the mask opening is solid"
    );
}

/// `PCB_VIA_STITCH::ViewDraw`: a via-stitching area strokes its outline on
/// `LAYER_VIA_STITCHING`, vias or no vias.
#[test]
fn a_via_stitching_area_draws_its_outline() {
    use lf_board::pcb_generator::{Generator, GeneratorKind, GeneratorValue};
    let mut board = Board::new(header());
    let mut outline = ShapeLineChain::new();
    for p in [pt(0.0, 0.0), pt(10.0, 0.0), pt(10.0, 6.0), pt(0.0, 6.0)] {
        outline.append(p);
    }
    outline.set_closed(true);
    let g = Generator {
        uuid: None,
        kind: GeneratorKind::ViaStitch,
        layer: PcbLayerId::F_CU,
        locked: false,
        members: Vec::new(),
        properties: [("outline".to_string(), GeneratorValue::Chain(outline))].into(),
        templates: Vec::new(),
        custom_properties: Default::default(),
    };
    board
        .add_item(id(1), BoardItem::Generator(Box::new(g)))
        .unwrap();
    let scene = Scene::build(&board);
    // The outline, 0.1 mm wide.
    assert_eq!(
        bounds_mm(&scene, RenderLayer::ViaStitching),
        [-0.05, -0.05, 10.05, 6.05]
    );
    assert!(scene.drawn_items().contains(&id(1)));
}

/// `BOARD::ResolveTextVar`: `${<uuid>:TOKEN}` finds the footprint by its id before trying it as
/// a reference designator.
#[test]
fn text_reads_a_footprint_field_by_its_id() {
    let layer = RenderLayer::SidelessText(PcbLayerId::DWGS_USER);
    let bounds = |source: &str| {
        let mut board = Board::new(header());
        add_u1(&mut board, "1");
        add_note(&mut board, 20, source, PcbLayerId::DWGS_USER);
        Scene::build(&board).mesh(layer).unwrap().bounds()
    };
    let by_id = format!("${{{}:VALUE}}", id(10));
    assert_eq!(bounds(&by_id), bounds("${U1:VALUE}"));
}

/// `draw( const PCB_VIA* )` strokes a via's ring as a circle `annular_width` wide, so it gets
/// the view's least line width: a ring thinner than a pixel still shows.
#[test]
fn a_via_ring_is_a_stroke() {
    let mut board = Board::new(header());
    let mut via = Via::default();
    via.position = pt(1.0, 1.0);
    via.set_width(PcbLayerId::F_CU, mm(0.2));
    via.set_drill(mm(0.1));
    board
        .add_item(id(1), BoardItem::Via(Box::new(via)))
        .unwrap();
    let scene = Scene::build(&board);
    let mesh = scene
        .mesh(RenderLayer::ViaCopper(PcbLayerId::F_CU))
        .unwrap();
    assert!(
        !mesh.offsets().is_empty() && mesh.offsets().iter().all(|o| *o != [0, 0]),
        "every vertex is a stroke's"
    );
    assert_eq!(
        bounds_mm(&scene, RenderLayer::ViaCopper(PcbLayerId::F_CU)),
        [0.9, 0.9, 1.1, 1.1]
    );
}

/// `PCB_ARC::GetAngle` adds the two halves of the arc each normalised to half a turn, so a
/// middle point past the end (as some files hold) still draws the short arc from start to
/// end, not the circle round through the middle point.
#[test]
fn a_track_arc_whose_middle_is_past_its_end_draws_the_short_arc() {
    let mut board = Board::new(header());
    // On a circle of radius 10 about the origin: start at 90°, middle at 80°, end at 84°.
    let on = |deg: f64| {
        let r = deg.to_radians();
        pt(10.0 * r.cos(), 10.0 * r.sin())
    };
    let arc = Arc {
        track: Track {
            start: on(90.0),
            end: on(84.0),
            width: mm(0.2),
            layer: PcbLayerId::F_CU,
            ..Track::default()
        },
        mid: on(80.0),
    };
    board.add_item(id(1), BoardItem::Arc(arc)).unwrap();
    let scene = Scene::build(&board);
    let [x0, y0, x1, y1] = bounds_mm(&scene, RenderLayer::Board(PcbLayerId::F_CU));
    assert!(x1 - x0 < 2.0 && y1 - y0 < 1.0, "{:?}", [x0, y0, x1, y1]);
}

/// The view draws a pad's mask opening at the pad's size; drawn as plotted, it opens by the
/// pad's mask margin (`GetSolderMaskExpansion`), here the board's.
#[test]
fn a_pad_opens_the_mask_by_its_margin_only_when_drawn_as_plotted() {
    let mut board = Board::new(header());
    board.design_settings.solder_mask_expansion = mm(0.1);
    add_footprint(&mut board, id(1), id(2), pt(5.0, 5.0), 1.0, false);
    let mask = RenderLayer::PadTech(PcbLayerId::F_MASK);
    let view = Scene::build(&board);
    assert_eq!(bounds_mm(&view, mask), [4.5, 4.5, 5.5, 5.5]);
    let plotted = Scene::build_with_options(
        &board,
        &Default::default(),
        SceneOptions {
            as_plotted: true,
            ..SceneOptions::default()
        },
    );
    assert_eq!(bounds_mm(&plotted, mask), [4.4, 4.4, 5.6, 5.6]);
}

/// `draw( const PCB_VIA* )` on `LAYER_VIA_NETNAMES`: a blind via with no net still shows the
/// copper layers it spans; a through via with no net shows nothing.
#[test]
fn a_blind_via_shows_its_layer_pair_without_a_net() {
    let names = |via_type: ViaType| {
        let mut board = Board::new(header());
        let mut via = Via::default();
        via.position = pt(1.0, 1.0);
        via.via_type = via_type;
        if via_type != ViaType::Through {
            via.padstack.drill.start = PcbLayerId::F_CU;
            via.padstack.drill.end = PcbLayerId::IN1_CU;
        }
        via.set_width(PcbLayerId::F_CU, mm(1.0));
        via.set_drill(mm(0.4));
        board
            .add_item(id(1), BoardItem::Via(Box::new(via)))
            .unwrap();
        let mut scene = Scene::build(&board);
        let view = [
            f64::from(mm(0.0)),
            f64::from(mm(0.0)),
            f64::from(mm(2.0)),
            f64::from(mm(2.0)),
        ];
        scene.lay_out_now(&board, view, 1000.0);
        scene
            .mesh(RenderLayer::ViaNetnames)
            .map_or(0, |m| m.indices().len())
    };
    assert_eq!(names(ViaType::Through), 0);
    assert!(names(ViaType::Blind) > 0);
}

/// `draw( const PCB_VIA* )` with `GetDrillValue`: a via without its own drill draws the hole of
/// its net's class, not the default class's.
#[test]
fn a_via_without_a_drill_draws_its_net_class_s_hole() {
    let mut board = Board::new(header());
    let nets = &mut board.design_settings.net_settings;
    nets.default_netclass.name = "Default".into();
    nets.default_netclass.via_drill = Some(mm(0.3));
    nets.netclasses.push(lf_board::NetClass {
        name: "Big".into(),
        via_drill: Some(mm(0.5)),
        ..Default::default()
    });
    nets.netclass_patterns.push(("N".into(), "Big".into()));
    let mut via = Via::default();
    via.position = pt(1.0, 1.0);
    via.set_width(PcbLayerId::F_CU, mm(0.8));
    via.net = Some("N".into());
    board
        .add_item(id(1), BoardItem::Via(Box::new(via)))
        .unwrap();
    let scene = Scene::build(&board);
    assert_eq!(
        bounds_mm(&scene, RenderLayer::ViaHoles),
        [0.75, 0.75, 1.25, 1.25]
    );
}
