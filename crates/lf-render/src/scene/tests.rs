// Ported from KiCad: none (tests for Leadframe's renderer scene)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Scene tests: the renderer's own segment-count rule, drill marks, reference images, barcode
//! stand-ins and outline-font text.

use lf_board::{Arc, Board, BoardItem, Header, Kiid, PcbLayerId, Track, Zone};
use lf_geom::{ShapeArc, ShapeLineChain, ShapePolySet, Vector2I, ki_round, mm_to_iu};

use super::Scene;
use crate::Camera;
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
        // A zone fill layer keeps no stroke offsets: it binds the shared zero offsets.
        assert!(mesh.offsets().is_empty());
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
    let built = scene.generation();
    let right = |scene: &Scene| {
        scene
            .mesh(RenderLayer::Board(PcbLayerId::DWGS_USER))
            .and_then(|m| m.bounds())
            .map(|b| b[2] / 1e6)
    };
    // The 0.2 mm outline round a 20 mm board moved 100 mm right.
    assert!((right(&scene).unwrap() - 120.1).abs() < 1e-4);
    board.replace_item(&id(1), edge_rect(30.0)).unwrap();
    scene.update_items(&board, &lf_board::Flashing::default(), &[id(1)]);
    assert!((right(&scene).unwrap() - 130.1).abs() < 1e-4);
    // A renderer reads the change from the scene's generation.
    assert_ne!(scene.generation(), built);
    // With no closed outline the map draws nothing.
    board.remove_item(&id(1));
    scene.update_items(&board, &lf_board::Flashing::default(), &[id(1)]);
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
    scene.update_items(&board, &lf_board::Flashing::default(), &[id(2)]);
    assert_eq!(centre(&scene), Some((60.0, 0.0)));
    // Moving the map moves every mark; moving the hole moves its own.
    board.replace_item(&id(2), map(20.0)).unwrap();
    scene.update_items(&board, &lf_board::Flashing::default(), &[id(2)]);
    assert_eq!(centre(&scene), Some((30.0, 0.0)));
    board.replace_item(&id(1), via(5.0)).unwrap();
    scene.update_items(&board, &lf_board::Flashing::default(), &[id(1)]);
    assert_eq!(centre(&scene), Some((25.0, 0.0)));
    board.remove_item(&id(2));
    scene.update_items(&board, &lf_board::Flashing::default(), &[id(2)]);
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

/// A board from KiCad's test data, or `None` when the submodule isn't checked out.
fn qa_board(path: &str) -> Option<Board> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data")
        .join(path);
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("skipping: no board at {}", path.display());
        return None;
    };
    Some(lf_pcb_io::read_board(&text).expect("the board reads"))
}

/// The item ids of a board's reference images, in board order.
fn image_ids(board: &Board) -> Vec<Kiid> {
    board
        .items()
        .filter(|(_, item)| matches!(item, BoardItem::ReferenceImage(_)))
        .map(|(id, _)| *id)
        .collect()
}

/// An image encoded in `format`, `w` by `h` pixels of one colour.
fn encoded(format: image::ImageFormat, w: u32, h: u32, rgb: [u8; 3]) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb(rgb));
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, format)
        .expect("the test image encodes");
    out.into_inner()
}

fn close_to(a: (f64, f64), b: (f64, f64)) -> bool {
    (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0
}

/// `PCB_PAINTER::draw( const PCB_REFERENCE_IMAGE* )`: the image is centred on its position,
/// its pixels `MilsToIU( 1000 ) / ppi` across times its scale, turned anticlockwise on screen
/// by its orientation. The corpus image at (100, 90) on B.Cu has a scale of 2.
#[test]
fn png_reference_image_quad() {
    let Some(mut board) = qa_board("pcbnew/reference_images_load_save.kicad_pcb") else {
        return;
    };
    let ids = image_ids(&board);
    let id = *ids
        .iter()
        .find(|id| matches!(board.item(id), Some(BoardItem::ReferenceImage(i)) if i.scale == 2.0))
        .expect("the scaled image");
    let Some(BoardItem::ReferenceImage(image)) = board.item(&id) else {
        unreachable!()
    };
    let mut image = (**image).clone();
    image.set_orientation(lf_geom::EdaAngle(30.0));
    board
        .replace_item(&id, BoardItem::ReferenceImage(Box::new(image.clone())))
        .unwrap();
    let header = lf_inspect::image_header::image_header(&image.data).expect("a PNG header");
    let scene = Scene::build(&board);
    let drawn = scene
        .images()
        .iter()
        .find(|i| i.owner == id)
        .expect("the image is drawn");
    assert_eq!(drawn.layer, PcbLayerId::B_CU);
    assert_eq!(drawn.size, (header.width, header.height));
    assert_eq!(
        drawn.rgba.len(),
        (4 * header.width * header.height) as usize
    );
    let pixel = 25.4e6 / f64::from(header.ppi) * 2.0;
    let (hx, hy) = (
        f64::from(header.width) * pixel / 2.0,
        f64::from(header.height) * pixel / 2.0,
    );
    let (s, c) = 30f64.to_radians().sin_cos();
    let want = [(-hx, -hy), (hx, -hy), (hx, hy), (-hx, hy)]
        .map(|(x, y)| (100e6 + x * c + y * s, 90e6 - x * s + y * c));
    for (got, want) in drawn.quad.iter().zip(want) {
        assert!(close_to(*got, want), "{:?} vs {want:?}", drawn.quad);
    }
    assert_eq!(drawn.opacity, 1.0);
    // The query core's geometry is the same quad.
    let page = lf_inspect::Frame::default().resolve(&board);
    let Some(lf_inspect::Geometry::Image { corners }) =
        lf_inspect::item_geometry(&board, &id, &page, &Default::default())
    else {
        panic!("an image's geometry");
    };
    for (got, want) in corners.iter().zip(want) {
        assert!((got.x - want.0 / 1e6).abs() < 1e-5 && (got.y - want.1 / 1e6).abs() < 1e-5);
    }
    assert!(!lf_inspect::is_approximate(&board, &id));
}

/// An image keeps its stamp until it is drawn again, and goes when its item does.
#[test]
fn an_image_is_redrawn_only_when_it_changes() {
    let mut board = board(mm_to_iu(0.005));
    let image = lf_board::ReferenceImage {
        data: encoded(image::ImageFormat::Png, 4, 2, [0, 128, 255]),
        layer: PcbLayerId::DWGS_USER,
        opacity: 0.5,
        ..lf_board::ReferenceImage::default()
    };
    board
        .add_item(id(1), BoardItem::ReferenceImage(Box::new(image.clone())))
        .unwrap();
    board
        .add_item(id(2), BoardItem::Track(Track::default()))
        .unwrap();
    let mut scene = Scene::build(&board);
    let stamp = scene.images()[0].stamp;
    assert_eq!(scene.images()[0].opacity, 0.5);
    assert_eq!(&scene.images()[0].rgba[..4], &[0, 128, 255, 255]);
    scene.update_items(&board, &lf_board::Flashing::default(), &[id(2)]);
    assert_eq!(scene.images()[0].stamp, stamp);
    scene.update_items(&board, &lf_board::Flashing::default(), &[id(1)]);
    assert_ne!(scene.images()[0].stamp, stamp);
    board.remove_item(&id(1));
    scene.update_items(&board, &lf_board::Flashing::default(), &[id(1)]);
    assert!(scene.images().is_empty());
}

#[test]
fn jpeg_decodes() {
    let mut board = board(mm_to_iu(0.005));
    let image = lf_board::ReferenceImage {
        data: encoded(image::ImageFormat::Jpeg, 16, 8, [200, 30, 30]),
        ..lf_board::ReferenceImage::default()
    };
    board
        .add_item(id(1), BoardItem::ReferenceImage(Box::new(image)))
        .unwrap();
    let scene = Scene::build(&board);
    let [drawn] = scene.images() else {
        panic!("one image, got {}", scene.images().len());
    };
    assert_eq!(drawn.size, (16, 8));
    let px = &drawn.rgba[4 * 20..4 * 21];
    assert!(
        (i32::from(px[0]) - 200).abs() < 12 && px[1] < 50 && px[3] == 255,
        "{px:?}"
    );
    // No stand-in outline.
    assert!(scene.mesh(RenderLayer::Bitmap(PcbLayerId::F_CU)).is_none());
    assert!(!lf_inspect::is_approximate(&board, &id(1)));
}

/// A file that won't decode, or a format other than PNG and JPEG, draws as a labelled outline
/// of the box the query core gives it, on the image's bitmap layer, and is approximate, even
/// when its header reads.
#[test]
fn corrupt_image_draws_outline() {
    for data in [
        b"not an image at all".to_vec(),
        b"GIF89a\x10\x00\x10\x00\x00\x00\x00".to_vec(),
        // A PNG header with no pixel data after it.
        encoded(image::ImageFormat::Png, 8, 8, [1, 2, 3])[..40].to_vec(),
    ] {
        let mut board = board(mm_to_iu(0.005));
        let image = lf_board::ReferenceImage {
            pos: pt(50.0, 20.0),
            layer: PcbLayerId::USER_1,
            scale: 0.5,
            data,
            ..lf_board::ReferenceImage::default()
        };
        board
            .add_item(id(1), BoardItem::ReferenceImage(Box::new(image.clone())))
            .unwrap();
        let scene = Scene::build(&board);
        assert!(scene.images().is_empty());
        let mesh = scene
            .mesh(RenderLayer::Bitmap(PcbLayerId::USER_1))
            .expect("an outline");
        let b = mesh.bounds().unwrap();
        let quad = lf_inspect::reference_image_quad(&image);
        let (x0, x1) = (quad[0].0, quad[2].0);
        let (y0, y1) = (quad[0].1, quad[2].1);
        // The outline's stroke straddles the box.
        let pen = (b[2] - b[0]) - (x1 - x0);
        assert!(pen > 10.0 && pen < 0.1 * (x1 - x0), "{b:?} vs {quad:?}");
        // Vertices are `f32`: a few nanometres out at 50 mm.
        let near = |a: f64, b: f64| (a - b).abs() < 10.0;
        assert!(near((b[0] + b[2]) / 2.0, 50e6) && near((b[1] + b[3]) / 2.0, 20e6));
        assert!(near(b[3] - b[1], y1 - y0 + pen), "{b:?} vs {quad:?}");
        // The label is stroked inside the box: some triangles sit well clear of its edges.
        let inner = mesh.vertices().iter().any(|v| {
            let (x, y) = (f64::from(v[0]), f64::from(v[1]));
            x > x0 + 2.0 * pen && x < x1 - 2.0 * pen && y > y0 + 2.0 * pen && y < y1 - 2.0 * pen
        });
        assert!(inner, "no label");
        // The query core decodes by the same check, so a good header over bad data counts too.
        assert!(lf_inspect::is_approximate(&board, &id(1)));
    }
}

/// A barcode is a stand-in: the outline of its box on its layer and a `<kind>: <text>` label
/// inside it, and the query core calls it approximate.
#[test]
fn barcode_outline_and_label() {
    let Some(mut board) =
        qa_board("downgrade/regressions/project_barcode/project_barcode.kicad_pcb")
    else {
        return;
    };
    let id = *board
        .items()
        .find(|(_, item)| matches!(item, BoardItem::Barcode(_)))
        .expect("a barcode")
        .0;
    let Some(BoardItem::Barcode(barcode)) = board.item(&id) else {
        unreachable!()
    };
    let mut barcode = (**barcode).clone();
    assert_eq!(barcode.layer, PcbLayerId::F_SILKS);
    // 20 by 10 mm, turned a quarter turn: 10 across and 20 high on the board.
    barcode.width = mm_to_iu(20.0);
    barcode.height = mm_to_iu(10.0);
    barcode.set_orientation(None, 90.0);
    board
        .replace_item(&id, BoardItem::Barcode(Box::new(barcode)))
        .unwrap();
    let mut only = board.clone();
    let others: Vec<Kiid> = only.items().map(|(i, _)| *i).filter(|i| *i != id).collect();
    only.remove_items(&others);
    let scene = Scene::build(&only);
    let mesh = scene
        .mesh(RenderLayer::Board(PcbLayerId::F_SILKS))
        .expect("the stand-in");
    let b = mesh.bounds().unwrap().map(|v| v / 1e6);
    let (w, h) = (b[2] - b[0], b[3] - b[1]);
    assert!(w > 10.0 && w < 10.5 && h > 20.0 && h < 20.5, "{b:?}");
    assert!(((b[0] + b[2]) / 2.0 - 35.0).abs() < 1e-3 && ((b[1] + b[3]) / 2.0 - 38.0).abs() < 1e-3);
    // The label runs along the barcode, so up the board, inside the box.
    let inside: Vec<(f64, f64)> = mesh
        .vertices()
        .iter()
        .map(|v| (f64::from(v[0]) / 1e6, f64::from(v[1]) / 1e6))
        .filter(|(x, y)| (x - 35.0).abs() < 4.0 && (y - 38.0).abs() < 9.0)
        .collect();
    assert!(!inside.is_empty(), "no label");
    let ys = inside.iter().map(|p| p.1);
    let xs = inside.iter().map(|p| p.0);
    let span = |v: &mut dyn Iterator<Item = f64>| {
        let (lo, hi) = v.fold((f64::MAX, f64::MIN), |(lo, hi), x| (lo.min(x), hi.max(x)));
        hi - lo
    };
    let (sx, sy) = (span(&mut xs.clone()), span(&mut ys.clone()));
    assert!(
        sy > sx,
        "the label isn't turned with the barcode: {sx} by {sy}"
    );
    assert!(lf_inspect::is_approximate(&only, &id));
    // The label reads the barcode's kind and text.
    assert_eq!(
        super::barcode::label(&lf_board::Barcode {
            text: "ABC".into(),
            ..lf_board::Barcode::default()
        }),
        "QR_CODE: ABC"
    );
}

/// Text in an outline font the file doesn't cache draws in the stroke font, exactly as the
/// same text in the default font, and is approximate; with a cache that matches, the cached
/// glyphs draw and it isn't.
#[test]
fn uncached_outline_font_is_approximate() {
    let text = |font: &str, cache: Option<lf_board::RenderCache>| {
        let mut t = lf_board::Text {
            layer: PcbLayerId::F_SILKS,
            ..lf_board::Text::default()
        };
        t.text.text = "Hello".into();
        t.text.pos = pt(10.0, 10.0);
        t.text.attributes.font_name = font.into();
        t.text.render_cache = cache;
        BoardItem::Text(Box::new(t))
    };
    let drawn = |item: BoardItem| {
        let mut board = board(mm_to_iu(0.005));
        board.add_item(id(1), item).unwrap();
        let scene = Scene::build(&board);
        let mesh = scene.mesh(RenderLayer::Board(PcbLayerId::F_SILKS)).cloned();
        (mesh, lf_inspect::is_approximate(&board, &id(1)))
    };
    let (stroke, approx) = drawn(text("", None));
    assert!(!approx);
    let (outline, approx) = drawn(text("Arial", None));
    assert!(approx);
    let (stroke, outline) = (stroke.unwrap(), outline.unwrap());
    assert_eq!(stroke.vertices(), outline.vertices());
    assert_eq!(stroke.indices(), outline.indices());

    let mut square = ShapeLineChain::new();
    for (x, y) in [(10.0, 10.0), (11.0, 10.0), (11.0, 9.0), (10.0, 9.0)] {
        square.append(pt(x, y));
    }
    square.set_closed(true);
    let mut glyph = ShapePolySet::default();
    glyph.add_outline(square);
    let cache = lf_board::RenderCache {
        text: "Hello".into(),
        angle: lf_geom::EdaAngle(0.0),
        glyphs: vec![glyph],
    };
    let (cached, approx) = drawn(text("Arial", Some(cache)));
    assert!(!approx);
    let b = cached.unwrap().bounds().unwrap().map(|v| v / 1e6);
    assert!((b[2] - b[0] - 1.0).abs() < 1e-6, "{b:?}");
}

/// An image past the decoder's limits draws as an `image: too large` stand-in the size its
/// header gives, and is approximate.
#[test]
fn too_large_image_draws_outline() {
    let mut data = encoded(image::ImageFormat::Png, 1, 1, [0, 0, 0]);
    // The header now claims 20000 by 300 pixels: over the 16384 a side.
    data[16..20].copy_from_slice(&20000u32.to_be_bytes());
    data[20..24].copy_from_slice(&300u32.to_be_bytes());
    assert_eq!(
        lf_inspect::image_decode::decode_image(&data),
        Err("image: too large".to_string())
    );
    let mut board = board(mm_to_iu(0.005));
    let image = lf_board::ReferenceImage {
        data,
        ..lf_board::ReferenceImage::default()
    };
    board
        .add_item(id(1), BoardItem::ReferenceImage(Box::new(image)))
        .unwrap();
    let scene = Scene::build(&board);
    assert!(scene.images().is_empty());
    let b = scene
        .mesh(RenderLayer::Bitmap(PcbLayerId::F_CU))
        .and_then(|m| m.bounds())
        .expect("an outline")
        .map(|v| v / 1e6);
    // 20000 pixels at 300 PPI is 1693.33 mm.
    assert!((b[2] - b[0] - 1693.33).abs() < 20.0, "{b:?}");
    assert!(lf_inspect::is_approximate(&board, &id(1)));
}

/// The scene decodes an image's bytes once: drawing it again reuses the pixels, and the
/// decode goes when no image on the board has those bytes.
#[test]
fn a_decode_is_kept_while_an_image_uses_it() {
    let mut board = board(mm_to_iu(0.005));
    let image = lf_board::ReferenceImage {
        data: encoded(image::ImageFormat::Png, 3, 3, [5, 6, 7]),
        ..lf_board::ReferenceImage::default()
    };
    board
        .add_item(id(1), BoardItem::ReferenceImage(Box::new(image.clone())))
        .unwrap();
    let mut scene = Scene::build(&board);
    let first = scene.images()[0].rgba.clone();
    scene.update_items(&board, &lf_board::Flashing::default(), &[id(1)]);
    assert!(std::sync::Arc::ptr_eq(&first, &scene.images()[0].rgba));
    // Rebuilt for new variables, the scene keeps its decodes.
    let vars = std::collections::BTreeMap::from([("A".to_string(), "1".to_string())]);
    scene.set_text_variables(&board, &vars);
    assert!(std::sync::Arc::ptr_eq(&first, &scene.images()[0].rgba));
    assert_eq!(scene.decoded.len(), 1);
    board.remove_item(&id(1));
    scene.update_items(&board, &lf_board::Flashing::default(), &[id(1)]);
    assert!(scene.decoded.is_empty());
}

/// A small board with a footprint of three pads, a long track, an arc and a via, for the net
/// names.
fn netname_board() -> Board {
    let text = r#"(kicad_pcb (version 20261031) (generator "pcbnew") (generator_version "10.99")
(layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user))
(footprint "R" (layer "F.Cu") (uuid "00000000-0000-0000-0000-0000000000f1") (at 10 10 0)
 (pad "1" smd rect (at -2 0) (size 2 1) (layers "F.Cu" "F.Mask") (net "/a/SIG") (uuid "00000000-0000-0000-0000-0000000000a1"))
 (pad "2" thru_hole circle (at 2 0) (size 1.6 1.6) (drill 0.8) (layers "*.Cu" "*.Mask") (net "GND") (uuid "00000000-0000-0000-0000-0000000000a2"))
 (pad "123" smd rect (at 0 4) (size 0.5 2) (layers "B.Cu") (uuid "00000000-0000-0000-0000-0000000000a3"))
 (pad "" smd rect (at 0 8) (size 1 1) (layers "F.Cu") (uuid "00000000-0000-0000-0000-0000000000a4")))
(segment (start 0 30) (end 100 30) (width 0.25) (layer "F.Cu") (net "GND") (uuid "00000000-0000-0000-0000-0000000000b1"))
(segment (start 0 40) (end 0.5 40) (width 0.25) (layer "F.Cu") (net "GND") (uuid "00000000-0000-0000-0000-0000000000b2"))
(arc (start 0 60) (mid 10 50) (end 20 60) (width 0.2) (layer "B.Cu") (net "/a/SIG") (uuid "00000000-0000-0000-0000-0000000000b3"))
(via (at 50 50) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu") (net "GND") (uuid "00000000-0000-0000-0000-0000000000c1")))"#;
    lf_pcb_io::read_board(text).expect("the board reads")
}

/// A board box in board units from millimetres.
fn mm_box(x0: f64, y0: f64, x1: f64, y1: f64) -> [f64; 4] {
    [x0 * 1e6, y0 * 1e6, x1 * 1e6, y1 * 1e6]
}

fn bounds_mm(scene: &Scene, layer: RenderLayer) -> Option<[f64; 4]> {
    scene
        .mesh(layer)
        .and_then(|m| m.bounds())
        .map(|b| b.map(|v| v / 1e6))
}

/// `draw( const PAD* )` on the net-name layers: an SMD pad's number and net name over it on
/// the front pad layer, a plated pad's on the plated pads' layer, a tall pad's number turned
/// upright on the back, and nothing for a pad with neither. Each pad's names carry its
/// `ViewGetLOD` scale: half a millimetre over its smaller side.
#[test]
fn pad_number_and_net_text() {
    let board = netname_board();
    let mut scene = Scene::build(&board);
    // No names until a view asks for them.
    assert!(scene.mesh(RenderLayer::PadFrNetnames).is_none());
    assert!(scene.lay_out_now(&board, mm_box(0.0, 0.0, 120.0, 120.0), 100.0));
    // Pad 1, 2 mm by 1 mm at (8, 10): its number and name sit inside it.
    let front = bounds_mm(&scene, RenderLayer::PadFrNetnames).expect("front pad names");
    assert!(front[0] > 7.0 && front[2] < 9.0, "{front:?}");
    assert!(front[1] > 9.5 && front[3] < 10.5, "{front:?}");
    // Two lines of text: taller than one glyph of the number alone would be.
    assert!(front[3] - front[1] > 0.4, "{front:?}");
    // Pad 2, plated, at (12, 10).
    let plated = bounds_mm(&scene, RenderLayer::PadNetnames).expect("plated pad names");
    assert!((plated[0] + plated[2]) / 2.0 - 12.0 < 0.3, "{plated:?}");
    assert!(plated[0] > 11.2 && plated[2] < 12.8, "{plated:?}");
    // Pad 123, 0.5 mm by 2 mm on B.Cu with no net: its number turned to run up the pad.
    let back = bounds_mm(&scene, RenderLayer::PadBkNetnames).expect("back pad number");
    assert!(back[3] - back[1] > back[2] - back[0], "{back:?}");
    assert!(back[0] > 9.7 && back[2] < 10.3, "{back:?}");
    // Pad 4 has neither number nor net: nothing at (10, 18).
    assert!(front[3] < 17.0);

    // Levels of detail: 0.5 mm over the smaller side of each pad's box.
    let runs = scene
        .mesh(RenderLayer::PadFrNetnames)
        .and_then(|m| m.lod_runs())
        .expect("pad names have levels")
        .runs;
    assert_eq!(runs.len(), 1);
    assert!((runs[0].0 - 0.5).abs() < 1e-3, "{runs:?}");
    let runs = scene
        .mesh(RenderLayer::PadBkNetnames)
        .and_then(|m| m.lod_runs())
        .unwrap()
        .runs;
    assert!((runs[0].0 - 1.0).abs() < 1e-3, "{runs:?}");
    // The pads' copper itself always shows.
    assert!(
        scene
            .mesh(RenderLayer::PadCopper(PcbLayerId::F_CU))
            .unwrap()
            .lod_runs()
            .is_none()
    );

    // The via's name is centred on it and about as wide (three glyphs of three quarters of
    // half its width), at 10 mm over its width.
    let via = bounds_mm(&scene, RenderLayer::ViaNetnames).expect("via name");
    assert!(((via[0] + via[2]) / 2.0 - 50.0).abs() < 0.01, "{via:?}");
    assert!(((via[1] + via[3]) / 2.0 - 50.0).abs() < 0.05, "{via:?}");
    assert!(via[2] - via[0] < 0.7, "{via:?}");
    let runs = scene
        .mesh(RenderLayer::ViaNetnames)
        .and_then(|m| m.lod_runs())
        .unwrap()
        .runs;
    assert!((runs[0].0 - 10.0 / 0.6).abs() < 1e-6, "{runs:?}");
}

/// `renderNetNameForSegment`: a long track repeats its name, one per viewport length, evenly
/// spaced, keeping those inside the view; a track shorter than its name has none; an arc has
/// one, at its middle.
#[test]
fn track_netname_repeats_along_length() {
    use super::netname::{TrackView, segment_name_positions};
    let width = mm_to_iu(0.25);
    let everywhere = [-1e9, -1e9, 1e9, 1e9];
    let view = TrackView {
        size: (30e6, 20e6),
        clip: everywhere,
    };
    let (start, end) = (pt(0.0, 30.0), pt(100.0, 30.0));
    let placed = segment_name_positions(start, end, width, "GND", &view);
    // round( 100 / 30 ) names, a quarter of the way apart.
    assert_eq!(placed.len(), 3);
    for (k, (at, angle)) in placed.iter().enumerate() {
        assert!((f64::from(at.x) / 1e6 - 25.0 * (k + 1) as f64).abs() < 1e-5);
        assert_eq!(at.y, mm_to_iu(30.0));
        assert_eq!(angle.0, 0.0);
    }
    // Only those inside the view are drawn.
    let clipped = TrackView {
        clip: mm_box(40.0, 0.0, 60.0, 100.0),
        ..view
    };
    let inside = segment_name_positions(start, end, width, "GND", &clipped);
    assert_eq!(inside.len(), 1);
    assert_eq!(inside[0].0.x, mm_to_iu(50.0));
    // A vertical track uses the view's height, and its names read upwards.
    let up = segment_name_positions(pt(0.0, 0.0), pt(0.0, 100.0), width, "GND", &view);
    assert_eq!(up.len(), 5);
    assert_eq!(up[0].1.0, 90.0);
    // A diagonal going down to the right reads down to the right.
    let diag = segment_name_positions(pt(0.0, 0.0), pt(10.0, 10.0), width, "GND", &view);
    assert_eq!(diag.len(), 1);
    assert_eq!(diag[0].1.0, -45.0);
    // Half a millimetre is shorter than "GND" at 0.25 mm a character.
    assert!(segment_name_positions(pt(0.0, 0.0), pt(0.5, 0.0), width, "GND", &view).is_empty());

    let board = netname_board();
    let mut scene = Scene::build(&board);
    scene.lay_out_now(&board, mm_box(0.0, 0.0, 120.0, 120.0), 100.0);
    let names = bounds_mm(&scene, RenderLayer::TrackNetnames(PcbLayerId::F_CU)).unwrap();
    // The long track's one name, at its middle, and none from the half-millimetre one at
    // y = 40.
    assert!(names[3] < 31.0 && names[1] > 29.0, "{names:?}");
    assert!(names[0] > 49.0 && names[2] < 51.0, "{names:?}");
    let runs = scene
        .mesh(RenderLayer::TrackNetnames(PcbLayerId::F_CU))
        .and_then(|m| m.lod_runs())
        .unwrap()
        .runs;
    assert_eq!(runs.len(), 1);
    assert!((runs[0].0 - 16.0).abs() < 1e-9);
    // The arc's name, once, at its middle (10, 50) along its tangent.
    let arc = bounds_mm(&scene, RenderLayer::TrackNetnames(PcbLayerId::B_CU)).unwrap();
    assert!((arc[0] + arc[2]) / 2.0 - 10.0 < 0.05, "{arc:?}");
    assert!(((arc[1] + arc[3]) / 2.0 - 50.0).abs() < 0.1, "{arc:?}");
    assert!(arc[2] - arc[0] > arc[3] - arc[1], "{arc:?}");
}

/// The x of the middle of each name along a horizontal track: the name meshes' vertices,
/// split where they are more than a millimetre apart.
fn name_centres_mm(scene: &Scene, layer: RenderLayer) -> Vec<f64> {
    let mut xs: Vec<f64> = scene
        .mesh(layer)
        .map(|m| m.vertices().iter().map(|v| f64::from(v[0]) / 1e6).collect())
        .unwrap_or_default();
    xs.sort_by(f64::total_cmp);
    let mut centres = Vec::new();
    let mut group: Vec<f64> = Vec::new();
    for x in xs {
        if group.last().is_some_and(|last| x - last > 1.0) {
            centres.push((group[0] + group[group.len() - 1]) / 2.0);
            group.clear();
        }
        group.push(x);
    }
    if let Some(last) = group.last() {
        centres.push((group[0] + last) / 2.0);
    }
    centres
}

/// `PCB_EDIT_FRAME::redrawNetnames`: a long track's names are laid out for the view, about one
/// a screen apart whatever the zoom. At 4 mm over the track's width (scale 16) and at four
/// times that, a 1920 by 1080 pixel view of the track's middle shows names a viewport's width
/// apart, give or take the rounding to a whole number per track.
#[test]
fn track_names_follow_the_viewport() {
    let board = netname_board();
    let mut scene = Scene::build(&board);
    let layer = RenderLayer::TrackNetnames(PcbLayerId::F_CU);
    for zoom in [1.05, 4.0] {
        let scale = 16.0 * zoom;
        let camera = Camera {
            center_iu: (50e6, 30e6),
            iu_per_px: Camera::iu_per_px_at_scale(scale),
            mirrored: false,
        };
        let viewport = camera.viewport((1920.0, 1080.0));
        let screen_mm = (viewport[2] - viewport[0]) / 1e6;
        assert!(scene.lay_out_now(&board, viewport, scale));
        let centres = name_centres_mm(&scene, layer);
        assert!(centres.len() >= 2, "zoom {zoom}: {centres:?}");
        // Some name is on screen.
        assert!(
            centres
                .iter()
                .any(|x| *x > viewport[0] / 1e6 && *x < viewport[2] / 1e6),
            "zoom {zoom}: {centres:?}"
        );
        for pair in centres.windows(2) {
            let apart = (pair[1] - pair[0]) / screen_mm;
            assert!(
                (0.5..=1.5).contains(&apart),
                "zoom {zoom}: names {apart} screens apart: {centres:?}"
            );
        }
    }

    // A pan inside the region laid out costs nothing; one past it lays out again, keeping
    // only what the new region holds.
    let camera = Camera {
        center_iu: (50e6, 30e6),
        iu_per_px: Camera::iu_per_px_at_scale(64.0),
        mirrored: false,
    };
    let viewport = camera.viewport((1920.0, 1080.0));
    let shift = |dx: f64| [viewport[0] + dx, viewport[1], viewport[2] + dx, viewport[3]];
    let w = viewport[2] - viewport[0];
    assert!(!scene.lay_out_now(&board, shift(w / 4.0), 64.0));
    assert!(scene.lay_out_now(&board, shift(w), 64.0));
    let centres = name_centres_mm(&scene, layer);
    assert!(centres.iter().all(|x| *x > (viewport[0] + w / 2.0) / 1e6));
    // A view of nothing drops every name.
    assert!(scene.lay_out_now(&board, mm_box(500.0, 500.0, 510.0, 510.0), 64.0));
    assert!(scene.mesh(layer).is_none());
    assert!(scene.mesh(RenderLayer::PadFrNetnames).is_none());
}

/// KiCad switches pad numbers (`m_DisplayPadNumbers`) and net names (`m_NetNames`) apart: with
/// one off, the other stays and takes the room of both; with both off the pads have no names.
#[test]
fn pad_numbers_and_net_names_switch_apart() {
    let board = netname_board();
    let mut scene = Scene::build(&board);
    scene.lay_out_now(&board, mm_box(0.0, 0.0, 120.0, 120.0), 100.0);
    let both = bounds_mm(&scene, RenderLayer::PadFrNetnames).expect("pad 1's names");
    // Numbers only: one line, in the room of both.
    assert!(scene.set_pad_text(&board, true, false));
    let number = bounds_mm(&scene, RenderLayer::PadFrNetnames).expect("pad 1's number");
    assert_ne!(number, both);
    // Net names only.
    assert!(scene.set_pad_text(&board, false, true));
    let name = bounds_mm(&scene, RenderLayer::PadFrNetnames).expect("pad 1's net name");
    assert_ne!(name, both);
    assert_ne!(name, number);
    // Neither: no names on the front pads at all.
    assert!(scene.set_pad_text(&board, false, false));
    assert!(scene.mesh(RenderLayer::PadFrNetnames).is_none());
    assert!(!scene.set_pad_text(&board, false, false));
    // Both again: as at first.
    assert!(scene.set_pad_text(&board, true, true));
    assert_eq!(bounds_mm(&scene, RenderLayer::PadFrNetnames), Some(both));
}

/// `draw( const PCB_VIA* )` reads `m_NetNames` for the net name only: with net names off, a
/// blind via still shows the copper layers it spans, alone and centred, and a through via
/// shows nothing.
#[test]
fn hidden_via_net_names_keep_a_blind_vias_layer_pair() {
    let text = r#"(kicad_pcb (version 20261031) (generator "pcbnew") (generator_version "10.99")
(layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal))
(net 1 "SIG")
(via blind (at 10 10) (size 1) (drill 0.4) (layers "F.Cu" "In1.Cu") (net 1) (uuid "00000000-0000-0000-0000-0000000000b1"))
(via (at 20 10) (size 1) (drill 0.4) (layers "F.Cu" "B.Cu") (net 1) (uuid "00000000-0000-0000-0000-0000000000b2")))"#;
    let board = lf_pcb_io::read_board(text).expect("the board reads");
    let mut scene = Scene::build(&board);
    scene.lay_out_now(&board, mm_box(0.0, 0.0, 30.0, 20.0), 100.0);
    let both = bounds_mm(&scene, RenderLayer::ViaNetnames).expect("the vias' names");
    // Both vias carry names: the through via's reaches past x 19.
    assert!(both[2] > 19.0, "{both:?}");
    assert!(scene.set_via_net_names(&board, false));
    let pair = bounds_mm(&scene, RenderLayer::ViaNetnames).expect("the blind via's layers");
    assert!(pair[2] < 11.0, "only the blind via: {pair:?}");
    // Its one line is centred on the via.
    assert!(((pair[1] + pair[3]) / 2.0 - 10.0).abs() < 0.05, "{pair:?}");
    assert!(!scene.set_via_net_names(&board, false));
    assert!(scene.set_via_net_names(&board, true));
    assert_eq!(bounds_mm(&scene, RenderLayer::ViaNetnames), Some(both));
}

/// KiCad marks a no-connect pad "x" and a free pad "*" whatever `m_NetNames` says, so hiding
/// the pads' net names (and their numbers) keeps the markers.
#[test]
fn no_connect_and_free_markers_survive_hidden_net_names() {
    let text = r#"(kicad_pcb (version 20261031) (generator "pcbnew") (generator_version "10.99")
(layers (0 "F.Cu" signal) (2 "B.Cu" signal))
(footprint "U" (layer "F.Cu") (uuid "00000000-0000-0000-0000-0000000000f1") (at 10 10 0)
 (pad "1" smd rect (at -2 0) (size 2 1) (layers "F.Cu") (net "unconnected-(U-Pad1)") (pintype "no_connect") (uuid "00000000-0000-0000-0000-0000000000a1"))
 (pad "2" smd rect (at 2 0) (size 2 1) (layers "F.Cu") (net "unconnected-(U-Pad2)") (pintype "free") (uuid "00000000-0000-0000-0000-0000000000a2"))
 (pad "3" smd rect (at 0 4) (size 2 1) (layers "F.Cu") (net "SIG") (uuid "00000000-0000-0000-0000-0000000000a3"))))"#;
    let board = lf_pcb_io::read_board(text).expect("the board reads");
    let mut scene = Scene::build(&board);
    scene.lay_out_now(&board, mm_box(0.0, 0.0, 20.0, 20.0), 4.0);
    assert!(scene.set_pad_text(&board, false, false));
    let marks = bounds_mm(&scene, RenderLayer::PadFrNetnames).expect("the markers stay");
    // Pads 1 and 2 sit at x 8 and 12 on y 10; pad 3's name, at y 14, is gone.
    assert!(marks[0] > 7.0 && marks[2] < 13.0, "{marks:?}");
    assert!(marks[2] > 11.0, "both markers: {marks:?}");
    assert!(marks[3] < 11.0, "pad 3's net name is hidden: {marks:?}");
}

/// An edit to a pad drops its names and lays them out again for the view; a zoom out past an
/// item's level drops its names.
#[test]
fn names_follow_edits_and_zoom() {
    let mut board = netname_board();
    let mut scene = Scene::build(&board);
    scene.lay_out_now(&board, mm_box(0.0, 0.0, 20.0, 20.0), 4.0);
    let before = bounds_mm(&scene, RenderLayer::PadFrNetnames).expect("pad 1's names");
    // Move the footprint 5 mm to the right.
    let fp_id = lf_board::Kiid::parse("00000000-0000-0000-0000-0000000000f1").unwrap();
    board
        .set_footprint_position(&fp_id, pt(15.0, 10.0))
        .expect("the footprint moves");
    scene.update_items(&board, &lf_board::Flashing::default(), &[fp_id]);
    let after = bounds_mm(&scene, RenderLayer::PadFrNetnames).expect("pad 1's names");
    assert!(
        (after[0] - before[0] - 5.0).abs() < 1e-3,
        "{before:?} {after:?}"
    );
    // Below a pad's level (0.5 mm over 1 mm is 0.5) the band leaves its names out.
    scene.lay_out_now(&board, mm_box(0.0, 0.0, 20.0, 20.0), 0.25);
    assert!(scene.mesh(RenderLayer::PadFrNetnames).is_none());
}

/// A footprint child is drawn under its own id as well as the footprint's: selecting one pad
/// emphasises that pad alone, selecting the footprint every child, and a net highlight the
/// pads on that net. Selection reads the scene as it is; nothing is rebuilt.
#[test]
fn a_selected_pad_emphasises_itself_and_a_footprint_its_children() {
    use crate::emphasis::{Class, Emphasis, Resolved};
    use std::collections::BTreeSet;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("skipping: no board at {}", path.display());
        return;
    };
    let board = lf_pcb_io::read_board(&text).expect("the board reads");
    // A footprint with two or more pads that flash on F.Cu, one of them on a net.
    let (fp_id, pads) = board
        .items()
        .find_map(|(id, item)| match item {
            BoardItem::Footprint(fp) => {
                let pads: Vec<Kiid> = fp
                    .pads
                    .iter()
                    .copied()
                    .filter(|p| matches!(board.item(p), Some(BoardItem::Pad(pad)) if pad.layer_set().contains(PcbLayerId::F_CU)))
                    .collect();
                (pads.len() >= 2).then_some((*id, pads))
            }
            _ => None,
        })
        .expect("a footprint with pads on F.Cu");
    let scene = Scene::build(&board);
    let layer = RenderLayer::PadCopper(PcbLayerId::F_CU);
    let picked = |emphasis: &Emphasis| -> usize {
        let resolved = Resolved::new(&scene, emphasis);
        scene
            .emphasised(layer, &|o, i| resolved.class(o, i), false)
            .iter()
            .map(|(_, m, _)| m.indices.len())
            .sum()
    };
    let select = |ids: &[Kiid]| Emphasis {
        selected: ids.iter().copied().collect::<BTreeSet<_>>(),
        ..Emphasis::default()
    };
    let one = picked(&select(&pads[..1]));
    let two = picked(&select(&pads[..2]));
    let all = picked(&select(&[fp_id]));
    assert!(one > 0 && one < two && two <= all, "{one} {two} {all}");
    assert_eq!(picked(&Emphasis::default()), 0);
    // The classes: a brightened item wins over a selected one.
    let both = Emphasis {
        selected: BTreeSet::from([fp_id]),
        highlighted: BTreeSet::from([pads[0]]),
        ..Emphasis::default()
    };
    let resolved = Resolved::new(&scene, &both);
    assert_eq!(resolved.class(&fp_id, &pads[0]), Some(Class::Brightened));
    assert_eq!(resolved.class(&fp_id, &pads[1]), Some(Class::Selected));
    // A net highlight picks the pads on the net.
    if let Some(net) = pads.iter().find_map(|p| scene.net(p).map(str::to_string)) {
        let on_net = Emphasis {
            highlight_net: Some(net),
            ..Emphasis::default()
        };
        assert!(picked(&on_net) > 0);
    }
}

/// Text on a layer of neither side reflects, on a flipped view, onto the place it covers:
/// `draw( const PCB_TEXT* )` draws it mirrored at its anchor moved by its width, so a
/// left-justified text and a right-justified one both stay over their own span. Text on a
/// side's layer stays on the board layer, with no reflection.
#[test]
fn sideless_text_reflects_onto_its_own_place() {
    use lf_board::{HorizAlign, Text};
    for h_align in [HorizAlign::Left, HorizAlign::Center, HorizAlign::Right] {
        for angle in [0.0, 90.0, 30.0] {
            let mut b = board(1000);
            let mut text = Text::default();
            text.text.text = "Leadframe".into();
            text.text.pos = pt(10.0, 5.0);
            text.text.attributes.size = Vector2I::new(mm_to_iu(1.5), mm_to_iu(1.5));
            text.text.attributes.stroke_width = mm_to_iu(0.2);
            text.text.attributes.h_align = h_align;
            text.text.attributes.angle = lf_geom::EdaAngle(angle);
            text.layer = PcbLayerId::CMTS_USER;
            b.add_item(id(1), BoardItem::Text(Box::new(text))).unwrap();
            let scene = Scene::build(&b);
            let layer = RenderLayer::SidelessText(PcbLayerId::CMTS_USER);
            // The extents along the text and across it.
            let (c, sn) = (angle.to_radians().cos(), angle.to_radians().sin());
            let extents = |v: &[[f32; 2]]| {
                let mut e = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
                for p in v {
                    let (x, y) = (f64::from(p[0]), f64::from(p[1]));
                    // Board Y points down: a text at `angle` runs along (cos, -sin).
                    let (u, w) = (x * c - y * sn, x * sn + y * c);
                    e = [e[0].min(u), e[1].min(w), e[2].max(u), e[3].max(w)];
                }
                e
            };
            let plain = extents(scene.mesh(layer).expect("the text").vertices());
            let flipped = extents(&scene.flipped(layer).unwrap().vertices);
            // The stroke font's half-pen fudge and the box's width leave a pen or so.
            let slack = f64::from(mm_to_iu(0.3));
            for k in 0..4 {
                assert!(
                    (plain[k] - flipped[k]).abs() < slack,
                    "{h_align:?} at {angle}°: {plain:?} against {flipped:?}"
                );
            }
            // And it is reflected, not the same strokes.
            let m = scene.mesh(layer).unwrap();
            let f = scene.flipped(layer).unwrap();
            assert_ne!(m.vertices(), &f.vertices[..]);
            assert!(
                scene
                    .mesh(RenderLayer::Board(PcbLayerId::CMTS_USER))
                    .is_none()
            );
        }
    }
    let mut b = board(1000);
    let mut text = Text::default();
    text.text.text = "F".into();
    text.layer = PcbLayerId::F_SILKS;
    b.add_item(id(1), BoardItem::Text(Box::new(text))).unwrap();
    let scene = Scene::build(&b);
    assert!(
        scene
            .mesh(RenderLayer::Board(PcbLayerId::F_SILKS))
            .is_some()
    );
    assert!(
        scene
            .mesh(RenderLayer::SidelessText(PcbLayerId::F_SILKS))
            .is_none()
    );
}

/// A layer keeps no stroke offsets while it holds fills alone; the first stroke on it gives
/// every earlier vertex a zero offset, so offsets and vertices stay in step.
#[test]
fn a_layer_keeps_offsets_from_its_first_stroke() {
    use super::{LayerMesh, Sink};
    use crate::tessellate::NO_OFFSET;
    use std::collections::{BTreeMap, HashMap};
    let mut layers: BTreeMap<RenderLayer, LayerMesh> = BTreeMap::new();
    let mut images = Vec::new();
    let mut decoded = HashMap::new();
    let layer = RenderLayer::Board(PcbLayerId::F_SILKS);
    let mut sink = Sink::new(&mut layers, &mut images, &mut decoded, id(1));
    sink.draw(layer, |m| m.add_circle((0.0, 0.0), 1_000.0, 10));
    sink.draw(layer, |m| m.add_circle((5_000.0, 0.0), 1_000.0, 10));
    let fills = layers[&layer].vertices().len();
    assert!(layers[&layer].offsets().is_empty(), "fills keep no offsets");
    let mut sink = Sink::new(&mut layers, &mut images, &mut decoded, id(2));
    sink.draw(layer, |m| m.add_segment((0.0, 0.0), (1e4, 0.0), 0.0, 10));
    sink.draw(layer, |m| m.add_circle((0.0, 9_000.0), 1_000.0, 10));
    let mesh = &layers[&layer];
    assert_eq!(mesh.offsets().len(), mesh.vertices().len());
    assert!(mesh.offsets()[..fills].iter().all(|o| *o == NO_OFFSET));
    assert!(mesh.offsets()[fills..].iter().any(|o| *o != NO_OFFSET));
}

/// The name meshes, layer by layer: vertices, offsets, indices and levels of detail.
type NameMeshes = Vec<(
    RenderLayer,
    Vec<[f32; 2]>,
    Vec<crate::tessellate::Offset>,
    Vec<u32>,
    Option<crate::LodRuns>,
)>;

fn name_meshes(scene: &Scene) -> NameMeshes {
    let mut layers: Vec<RenderLayer> = scene.mesh_layers().filter(|l| l.is_netname()).collect();
    layers.sort();
    layers
        .into_iter()
        .filter_map(|l| {
            let m = scene.mesh(l)?;
            Some((
                l,
                m.vertices().to_vec(),
                m.offsets().to_vec(),
                m.indices().to_vec(),
                m.lod_runs(),
            ))
        })
        .collect()
}

/// VCU118, the largest board in KiCad's test data, and its scene, built once for the tests
/// that share it; `None` when the submodule isn't checked out.
fn vcu118() -> Option<&'static (Board, Scene)> {
    static SHARED: std::sync::OnceLock<Option<(Board, Scene)>> = std::sync::OnceLock::new();
    SHARED
        .get_or_init(|| {
            let board = qa_board(
                "pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb",
            )?;
            let scene = Scene::build(&board);
            Some((board, scene))
        })
        .as_ref()
}

/// A 1600 by 1000 pixel view of VCU118 at `scale`, centred `(dx, dy)` of the board's size
/// from its middle.
fn vcu118_view(scene: &Scene, scale: f64, (dx, dy): (f64, f64), mirrored: bool) -> ([f64; 4], f64) {
    let [x0, y0, x1, y1] = scene
        .mesh(RenderLayer::Board(PcbLayerId::EDGE_CUTS))
        .and_then(|m| m.bounds())
        .expect("the board has an outline");
    let camera = Camera {
        center_iu: (
            (x0 + x1) / 2.0 + dx * (x1 - x0),
            (y0 + y1) / 2.0 + dy * (y1 - y0),
        ),
        iu_per_px: Camera::iu_per_px_at_scale(scale),
        mirrored,
    };
    (camera.viewport((1600.0, 1000.0)), camera.view_scale())
}

/// Steps the scene's pending layout with `budget` until it is idle, giving how many steps
/// worked without finishing and how many swapped.
fn step_to_idle(scene: &mut Scene, board: &Board, budget: std::time::Duration) -> (usize, usize) {
    use super::StepResult;
    let (mut working, mut swapped) = (0, 0);
    loop {
        match scene.step(board, budget) {
            StepResult::Idle => return (working, swapped),
            StepResult::Working => working += 1,
            StepResult::Swapped => swapped += 1,
        }
        assert!(working < 1_000_000, "the layout never finishes");
    }
}

/// A zoom into a band, laid out a slice at a time, gives the names a one-shot layout of the
/// same view does, from the view before or from nothing.
fn stepped_matches_one_shot(mirrored: bool) {
    let Some((board, base)) = vcu118() else {
        return;
    };
    let offset = if mirrored { (0.2, -0.15) } else { (0.0, 0.0) };
    let (before, before_scale) = vcu118_view(base, 24.0, offset, mirrored);
    let (viewport, scale) = vcu118_view(base, 48.0, offset, mirrored);
    let mut stepped = base.clone();
    stepped.lay_out_now(board, before, before_scale);
    assert!(stepped.set_view(board, viewport, scale), "a job is pending");
    let (working, swapped) =
        step_to_idle(&mut stepped, board, std::time::Duration::from_micros(50));
    assert!(
        working > 1,
        "a 50 µs budget takes more than one step: {working}"
    );
    assert_eq!(swapped, 1);
    let mut one_shot = base.clone();
    one_shot.lay_out_now(board, viewport, scale);
    let (a, b) = (name_meshes(&stepped), name_meshes(&one_shot));
    assert!(
        a.iter()
            .any(|(l, _, _, i, _)| matches!(l, RenderLayer::TrackNetnames(_)) && !i.is_empty()),
        "the view has track names"
    );
    assert!(a == b, "the stepped names differ from the one-shot layout");
    if mirrored {
        // The back view draws sideless text reflected: the same reflection of the same names.
        for (layer, ..) in &a {
            assert!(
                stepped.flipped(*layer) == one_shot.flipped(*layer),
                "{layer:?} reflects differently"
            );
        }
    }
}

#[test]
fn stepped_layout_matches_one_shot() {
    stepped_matches_one_shot(false);
}

/// The same from the back, as the viewer's flipped camera sees the board.
#[test]
fn back_view_job_matches_one_shot() {
    stepped_matches_one_shot(true);
}

/// While a layout is pending, the names drawn and the generation stay as they were; the step
/// that finishes it changes both at once.
#[test]
fn visible_names_hold_until_swap() {
    let board = netname_board();
    let mut scene = Scene::build(&board);
    scene.lay_out_now(&board, mm_box(0.0, 0.0, 120.0, 120.0), 100.0);
    let (names, generation) = (name_meshes(&scene), scene.generation());
    assert!(scene.set_view(&board, mm_box(0.0, 0.0, 60.0, 60.0), 20.0));
    assert_eq!(name_meshes(&scene), names, "set_view only records the view");
    assert_eq!(scene.generation(), generation);
    let mut working = 0;
    loop {
        match scene.step(&board, std::time::Duration::ZERO) {
            super::StepResult::Working => {
                working += 1;
                assert_eq!(
                    name_meshes(&scene),
                    names,
                    "step {working} changed the names"
                );
                assert_eq!(scene.generation(), generation);
            }
            super::StepResult::Swapped => break,
            super::StepResult::Idle => panic!("idle before the swap"),
        }
    }
    assert!(working >= 2, "{working} steps");
    assert_ne!(name_meshes(&scene), names);
    assert_ne!(scene.generation(), generation);
    assert!(matches!(
        scene.step(&board, std::time::Duration::ZERO),
        super::StepResult::Idle
    ));
}

/// A view change while a layout is pending replaces it: nothing of the first view's names is
/// left over.
#[test]
fn superseded_job_leaves_no_stale_names() {
    let Some((board, base)) = vcu118() else {
        return;
    };
    let mut scene = base.clone();
    let (start, start_scale) = vcu118_view(base, 12.0, (0.0, 0.0), false);
    scene.lay_out_now(board, start, start_scale);
    let (a, a_scale) = vcu118_view(base, 34.0, (-0.1, 0.1), false);
    let (b, b_scale) = vcu118_view(base, 48.0, (0.05, -0.05), false);
    assert!(scene.set_view(board, a, a_scale));
    assert!(matches!(
        scene.step(board, std::time::Duration::from_micros(50)),
        super::StepResult::Working
    ));
    assert!(scene.set_view(board, b, b_scale));
    step_to_idle(&mut scene, board, std::time::Duration::from_micros(50));
    let mut one_shot = base.clone();
    one_shot.lay_out_now(board, b, b_scale);
    assert!(name_meshes(&scene) == name_meshes(&one_shot));
}

/// An edit while a layout is pending reaches the names it swaps in.
#[test]
fn edit_during_job_names_current() {
    let mut board = netname_board();
    let mut scene = Scene::build(&board);
    scene.lay_out_now(&board, mm_box(0.0, 0.0, 120.0, 120.0), 100.0);
    let (viewport, scale) = (mm_box(0.0, 0.0, 60.0, 60.0), 20.0);
    assert!(scene.set_view(&board, viewport, scale));
    assert!(matches!(
        scene.step(&board, std::time::Duration::ZERO),
        super::StepResult::Working
    ));
    // Move the long GND track down by 5 mm.
    let track = Kiid::parse("00000000-0000-0000-0000-0000000000b1").unwrap();
    let Some(BoardItem::Track(t)) = board.item_mut(&track) else {
        panic!("the track");
    };
    t.start = pt(0.0, 35.0);
    t.end = pt(100.0, 35.0);
    scene.update_items(&board, &lf_board::Flashing::default(), &[track]);
    step_to_idle(&mut scene, &board, std::time::Duration::ZERO);
    let mut fresh = Scene::build(&board);
    fresh.lay_out_now(&board, viewport, scale);
    assert_eq!(live_names(&scene), live_names(&fresh));
    let track_names = bounds_mm(&scene, RenderLayer::TrackNetnames(PcbLayerId::F_CU)).unwrap();
    assert!(track_names[1] > 34.0, "{track_names:?}");
}

/// Zooming across a band's edge and back reuses the names laid out for the first band.
#[test]
fn zooming_back_reuses_the_previous_band() {
    let board = netname_board();
    let mut scene = Scene::build(&board);
    let near = (mm_box(0.0, 0.0, 120.0, 120.0), 100.0);
    let far = (mm_box(-20.0, -20.0, 140.0, 140.0), 60.0);
    scene.lay_out_now(&board, near.0, near.1);
    let first = name_meshes(&scene);
    assert!(scene.set_view(&board, far.0, far.1));
    step_to_idle(&mut scene, &board, std::time::Duration::ZERO);
    let built = scene.names_built();
    assert!(scene.set_view(&board, near.0, near.1));
    // The first band's names come back whole, in one step with no time to spare.
    assert_eq!(
        scene.step(&board, std::time::Duration::ZERO),
        super::StepResult::Swapped
    );
    let (_, swapped) = step_to_idle(&mut scene, &board, std::time::Duration::ZERO);
    assert_eq!(swapped, 0);
    assert_eq!(scene.names_built(), built, "zooming back builds no names");
    assert!(name_meshes(&scene) == first);
}

/// Each item's names, layer by layer: its level of detail and its triangles' corners with
/// their offsets, in the order drawn. Unlike [`name_meshes`], where in a mesh they are and
/// what was blanked around them doesn't count.
type LiveNames = std::collections::BTreeMap<
    (RenderLayer, Kiid),
    Vec<(f64, Vec<([f32; 2], crate::tessellate::Offset)>)>,
>;

fn live_names(scene: &Scene) -> LiveNames {
    let mut out = LiveNames::new();
    for layer in scene.mesh_layers().filter(|l| l.is_netname()) {
        let mesh = scene.mesh(layer).unwrap();
        for span in mesh.spans.iter().filter(|s| !s.dead) {
            let corners = mesh.mesh.indices[span.indices.0 as usize..span.indices.1 as usize]
                .iter()
                .map(|&i| {
                    let offset = mesh.mesh.offsets.get(i as usize).copied();
                    (mesh.mesh.vertices[i as usize], offset.unwrap_or_default())
                })
                .collect();
            out.entry((layer, span.item))
                .or_default()
                .push((span.lod, corners));
        }
    }
    // A run of an item's spans may be split or merged: one list of corners per level.
    for spans in out.values_mut() {
        let mut merged: Vec<(f64, Vec<_>)> = Vec::new();
        for (lod, corners) in spans.drain(..) {
            match merged.last_mut() {
                Some((l, c)) if *l == lod => c.extend(corners),
                _ => merged.push((lod, corners)),
            }
        }
        *spans = merged;
    }
    out
}

/// A track edited before every step of a pending layout, as a drag does, doesn't keep the
/// layout from finishing, and what it swaps in is the final board's names. Each step gets
/// fewer pieces of work than the scan of the band's items takes, so a layout an edit sends
/// back to the start of its scan never finishes, on any machine.
#[test]
fn repeated_edits_during_job_still_finish() {
    let Some((board, base)) = vcu118() else {
        return;
    };
    let mut board = board.clone();
    let mut scene = base.clone();
    let (before, before_scale) = vcu118_view(base, 24.0, (0.0, 0.0), false);
    let (viewport, scale) = vcu118_view(base, 48.0, (0.0, 0.0), false);
    scene.lay_out_now(&board, before, before_scale);
    // A named track in the middle of the view.
    let (track, start, end) = board
        .items()
        .find_map(|(id, item)| match item {
            BoardItem::Track(t)
                if t.net.as_deref().is_some_and(|n| !n.is_empty())
                    && t.layer.is_copper()
                    && f64::from(t.start.x) > viewport[0]
                    && f64::from(t.start.x) < viewport[2]
                    && f64::from(t.start.y) > viewport[1]
                    && f64::from(t.start.y) < viewport[3] =>
            {
                Some((*id, t.start, t.end))
            }
            _ => None,
        })
        .expect("a track in view");
    let (below, chunk) = scene.name_items_below(scale);
    let chunks = below.div_ceil(chunk);
    assert!(chunks >= 2, "the scan fits one piece: {below} items");
    // One piece short of the whole scan.
    let pieces = chunks - 1;
    // The scan takes two steps; each later step places at least `pieces` of the at most
    // `below` items the view wants, the edited track among them again.
    let limit = 4 + below / pieces;
    assert!(scene.set_view(&board, viewport, scale));
    let mut steps = None;
    for i in 0..limit {
        let dy = if i % 2 == 0 { mm_to_iu(0.5) } else { 0 };
        let Some(BoardItem::Track(t)) = board.item_mut(&track) else {
            panic!("the track");
        };
        t.start = Vector2I::new(start.x, start.y + dy);
        t.end = Vector2I::new(end.x, end.y + dy);
        scene.update_items(&board, &lf_board::Flashing::default(), &[track]);
        if scene.step_pieces(&board, pieces) == super::StepResult::Swapped {
            steps = Some(i + 1);
            break;
        }
    }
    let steps = steps.unwrap_or_else(|| panic!("the layout never finished in {limit} steps"));
    println!("swapped after {steps} edited steps of {pieces} pieces");
    let mut fresh = base.clone();
    fresh.update_items(&board, &lf_board::Flashing::default(), &[track]);
    fresh.lay_out_now(&board, viewport, scale);
    assert!(live_names(&scene) == live_names(&fresh));
}

/// Two F.Cu tracks, the first two in a group.
fn grouped_tracks() -> Board {
    let mut board = board(1000);
    for (n, y) in [(1u8, 0.0), (2, 2.0), (3, 4.0)] {
        let track = Track {
            start: pt(-5.0, y),
            end: pt(5.0, y),
            width: mm_to_iu(0.5),
            layer: PcbLayerId::F_CU,
            ..Track::default()
        };
        board.add_item(id(n), BoardItem::Track(track)).unwrap();
    }
    let group = lf_board::Group {
        members: vec![id(1), id(2)],
        ..lf_board::Group::default()
    };
    board
        .add_item(id(9), BoardItem::Group(Box::new(group)))
        .unwrap();
    board
}

/// The triangles `owner` drew on `layer`, as vertex positions in index order.
fn triangles_of(mesh: &super::LayerMesh, owner: Kiid) -> Vec<[f32; 2]> {
    mesh.spans
        .iter()
        .filter(|s| !s.dead && s.owner == owner)
        .flat_map(|s| &mesh.mesh.indices[s.indices.0 as usize..s.indices.1 as usize])
        .map(|i| mesh.mesh.vertices[*i as usize])
        .collect()
}

#[test]
fn a_preview_hides_what_the_items_drew_and_draws_them_moved() {
    let board = grouped_tracks();
    let mut scene = Scene::build(&board);
    let generation = scene.generation();
    let layer = RenderLayer::Board(PcbLayerId::F_CU);
    let before = scene.mesh(layer).unwrap().clone();
    let offset = pt(1.0, 0.5);
    scene.set_preview(&board, &[id(9)], offset);
    assert_ne!(scene.generation(), generation);
    // The scene's mesh is untouched.
    assert_eq!(scene.mesh(layer), Some(&before));
    let preview = scene.preview().expect("a preview");
    assert!(preview.moves(&id(1)) && preview.moves(&id(2)) && !preview.moves(&id(3)));
    // The group's members' triangles are hidden, in one run as they adjoin; the third's aren't.
    let runs: Vec<_> = preview.hidden().to_vec();
    let spans: Vec<(u32, u32)> = [1u8, 2]
        .iter()
        .flat_map(|n| before.spans.iter().filter(move |s| s.owner == id(*n)))
        .map(|s| s.indices)
        .collect();
    assert_eq!(runs, vec![(layer, spans[0].0..spans[spans.len() - 1].1)]);
    // The copies are the members' triangles as a scene of the moved board draws them.
    let mut committed = board.clone();
    committed.move_items(&[id(9)], offset).unwrap();
    let committed = Scene::build(&committed);
    let moved = preview.mesh(layer).unwrap();
    for n in [1u8, 2] {
        let want = triangles_of(committed.mesh(layer).unwrap(), id(n));
        assert!(!want.is_empty());
        assert_eq!(triangles_of(moved, id(n)), want);
    }
    // The same items again keep their runs; a zero offset clears the preview.
    let hidden = preview.hidden_stamp();
    scene.set_preview(&board, &[id(9)], pt(2.0, 0.0));
    assert_eq!(scene.preview().unwrap().hidden_stamp(), hidden);
    // A move the board refuses leaves the preview be.
    scene.set_preview(&board, &[id(42)], offset);
    assert_eq!(scene.preview().unwrap().offset(), pt(2.0, 0.0));
    scene.set_preview(&board, &[id(9)], Vector2I::default());
    assert!(scene.preview().is_none());
}

/// A run's place in an index buffer laid out by level of detail or with the dead spans left
/// out holds the run's indices, each moved by its shift.
#[test]
fn placed_runs_follow_the_upload_order() {
    use super::{IndexOrder, LayerMesh, Span};
    let span = |owner: u8, lod: f64, dead: bool, v: (u32, u32), i: (u32, u32)| Span {
        owner: id(owner),
        item: id(owner),
        dead,
        lod,
        flip: None,
        vertices: v,
        indices: i,
    };
    let mut mesh = LayerMesh::default();
    mesh.mesh.vertices = vec![[0.0, 0.0]; 12];
    mesh.mesh.indices = vec![0, 1, 2, 3, 3, 3, 4, 5, 6, 7, 8, 9, 10, 11, 10];
    mesh.spans = vec![
        span(1, 4.0, false, (0, 3), (0, 3)),
        span(2, 0.0, true, (3, 4), (3, 6)),
        span(3, 2.0, false, (4, 7), (6, 9)),
        span(4, 4.0, false, (7, 10), (9, 12)),
        span(5, 1.0, false, (10, 12), (12, 15)),
    ];
    mesh.dead_indices = 3;
    let runs = [0..3, 6..12];
    let lod = mesh.lod_runs().expect("levels");
    let placed = mesh.placed(&runs, IndexOrder::Lod);
    let covered: u32 = placed.iter().map(|p| p.from.end - p.from.start).sum();
    assert_eq!(covered, 9);
    for p in &placed {
        let len = (p.from.end - p.from.start) as usize;
        assert_eq!(p.shift, 0);
        assert_eq!(
            lod.indices[p.at as usize..p.at as usize + len],
            mesh.mesh.indices[p.from.start as usize..p.from.end as usize]
        );
    }
    let live = mesh.flipped();
    for p in mesh.placed(&runs, IndexOrder::Live) {
        let len = (p.from.end - p.from.start) as usize;
        let want: Vec<u32> = mesh.mesh.indices[p.from.start as usize..p.from.end as usize]
            .iter()
            .map(|i| (i64::from(*i) + p.shift) as u32)
            .collect();
        assert_eq!(live.indices[p.at as usize..p.at as usize + len], want[..]);
    }
}

/// The marks a scene holds after updates are the marks a rebuild resolves.
fn assert_marks_match_rebuild(scene: &Scene, board: &Board) {
    let fresh = super::marker::DrillMarks::of(board);
    assert_eq!(*scene.drill, fresh);
    assert!(
        scene.drill.same_state(&fresh),
        "the updated marks' bookkeeping differs from a rebuild's"
    );
}

#[test]
fn moving_a_footprint_keeps_marks_equal_to_rebuild() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let Ok(text) = std::fs::read_to_string(&path) else {
        println!("skipping: no board at {}", path.display());
        return;
    };
    let mut board = lf_pcb_io::read_board(&text).expect("the board reads");
    let mut scene = Scene::build(&board);
    assert!(!scene.drill.is_empty(), "the board has drill maps");
    assert!(scene.drill.pad_hole_count() > 0, "pads carry marks");
    assert_marks_match_rebuild(&scene, &board);
    let footprints: Vec<(Kiid, Vector2I)> = board
        .items()
        .filter_map(|(id, item)| match item {
            BoardItem::Footprint(fp) => Some((*id, fp.position())),
            _ => None,
        })
        .collect();
    assert!(!footprints.is_empty());
    for (fp, at) in footprints {
        board
            .set_footprint_position(&fp, Vector2I::new(at.x + mm_to_iu(1.5), at.y))
            .expect("the move fits");
        scene.update_items(&board, &lf_board::Flashing::default(), &[fp]);
        assert_marks_match_rebuild(&scene, &board);
    }
}

#[test]
fn resizing_a_hole_reassigns_symbols() {
    let mut board = board(mm_to_iu(0.005));
    board
        .add_item(
            id(9),
            BoardItem::DrillMap(Box::new(lf_board::DrillMap {
                layer: PcbLayerId::DWGS_USER,
                ..lf_board::DrillMap::default()
            })),
        )
        .unwrap();
    let via = |x: f64, drill: f64| {
        let mut v = lf_board::Via::default();
        v.position = pt(x, 0.0);
        v.set_drill(mm_to_iu(drill));
        BoardItem::Via(Box::new(v))
    };
    board.add_item(id(1), via(0.0, 0.2)).unwrap();
    board.add_item(id(2), via(5.0, 0.3)).unwrap();
    board.add_item(id(3), via(10.0, 0.4)).unwrap();
    board.add_item(id(4), via(15.0, 0.3)).unwrap();
    let mut scene = Scene::build(&board);
    assert_marks_match_rebuild(&scene, &board);
    let shape_of = |scene: &Scene, n: u8| scene.drill.entries(&id(n))[0].symbol.shape_index;
    assert_eq!(
        [1, 2, 3].map(|n| shape_of(&scene, n)),
        [0, 1, 2],
        "marks go out smallest first"
    );

    // The largest becomes the smallest: every group's mark moves up one.
    board.replace_item(&id(3), via(10.0, 0.1)).unwrap();
    scene.update_items(&board, &lf_board::Flashing::default(), &[id(3)]);
    assert_marks_match_rebuild(&scene, &board);
    assert_eq!([1, 2, 3].map(|n| shape_of(&scene, n)), [1, 2, 0]);
    // The other 0.3 mm via shares its group, so its mark moved with it.
    assert_eq!(shape_of(&scene, 4), 2);

    // A hole added in the middle, a hole removed, and one that joins an existing group.
    board.add_item(id(5), via(20.0, 0.25)).unwrap();
    scene.update_items(&board, &lf_board::Flashing::default(), &[id(5)]);
    assert_marks_match_rebuild(&scene, &board);
    board.remove_item(&id(1));
    scene.update_items(&board, &lf_board::Flashing::default(), &[id(1)]);
    assert_marks_match_rebuild(&scene, &board);
    board.replace_item(&id(5), via(20.0, 0.3)).unwrap();
    scene.update_items(&board, &lf_board::Flashing::default(), &[id(5)]);
    assert_marks_match_rebuild(&scene, &board);
    assert_eq!(
        scene.drill.entries(&id(5))[0].symbol,
        scene.drill.entries(&id(2))[0].symbol
    );
}

/// A board with a drill map, two vias, and a footprint with two plated pads and one surface
/// pad.
struct HoleBoard {
    board: Board,
    scene: Scene,
}

const FP: u8 = 20;
const PAD_A: u8 = 21;
const PAD_B: u8 = 22;
const PAD_SMD: u8 = 23;
const VIA_A: u8 = 31;
const VIA_B: u8 = 32;

fn plated_pad(x: f64, drill: f64) -> lf_board::Pad {
    let mut pad = lf_board::Pad::default();
    pad.lib_pos = pt(x, 0.0);
    pad.padstack.drill.size = pt(drill, drill);
    pad
}

fn smd_pad(x: f64) -> lf_board::Pad {
    let mut pad = lf_board::Pad::default();
    pad.set_attribute(lf_board::PadAttrib::Smd);
    pad.lib_pos = pt(x, 0.0);
    pad
}

fn through_via(x: f64, drill: f64) -> lf_board::Via {
    let mut v = lf_board::Via::default();
    v.position = pt(x, 10.0);
    v.set_drill(mm_to_iu(drill));
    v
}

/// Adds a footprint at `at` with `pads`, under the ids `fp` and `pad_ids`.
fn add_footprint(board: &mut Board, fp: u8, pads: Vec<(u8, lf_board::Pad)>, at: Vector2I) {
    let mut footprint = lf_board::Footprint::default();
    footprint.transform.translate = at;
    for (n, pad) in pads {
        footprint.pads.push(id(n));
        board
            .add_owned_item(id(n), BoardItem::Pad(Box::new(pad)))
            .unwrap();
    }
    board
        .add_item(id(fp), BoardItem::Footprint(Box::new(footprint)))
        .unwrap();
}

fn hole_board() -> HoleBoard {
    let mut board = board(mm_to_iu(0.005));
    board
        .add_item(
            id(9),
            BoardItem::DrillMap(Box::new(lf_board::DrillMap {
                layer: PcbLayerId::DWGS_USER,
                ..lf_board::DrillMap::default()
            })),
        )
        .unwrap();
    board
        .add_item(id(VIA_A), BoardItem::Via(Box::new(through_via(0.0, 0.3))))
        .unwrap();
    board
        .add_item(id(VIA_B), BoardItem::Via(Box::new(through_via(5.0, 0.4))))
        .unwrap();
    add_footprint(
        &mut board,
        FP,
        vec![
            (PAD_A, plated_pad(0.0, 0.8)),
            (PAD_B, plated_pad(3.0, 0.8)),
            (PAD_SMD, smd_pad(6.0)),
        ],
        pt(20.0, 20.0),
    );
    let scene = Scene::build(&board);
    assert_marks_match_rebuild(&scene, &board);
    assert!(scene.drill.pad_hole_count() == 2);
    HoleBoard { board, scene }
}

impl HoleBoard {
    /// Reports a change to `ids` and checks the marks against a rebuild.
    fn changed(&mut self, ids: &[u8]) {
        let ids: Vec<Kiid> = ids.iter().map(|n| id(*n)).collect();
        self.scene
            .update_items(&self.board, &lf_board::Flashing::default(), &ids);
        assert_marks_match_rebuild(&self.scene, &self.board);
    }

    fn pad(&mut self, n: u8) -> &mut lf_board::Pad {
        match self.board.item_mut(&id(n)) {
            Some(BoardItem::Pad(pad)) => pad,
            _ => panic!("no pad {n}"),
        }
    }

    fn via(&mut self, n: u8) -> &mut lf_board::Via {
        match self.board.item_mut(&id(n)) {
            Some(BoardItem::Via(via)) => via,
            _ => panic!("no via {n}"),
        }
    }
}

#[test]
fn a_pad_becoming_unplated_matches_rebuild() {
    let mut b = hole_board();
    b.pad(PAD_A).set_attribute(lf_board::PadAttrib::Npth);
    b.changed(&[PAD_A]);
    b.pad(PAD_A).set_attribute(lf_board::PadAttrib::Pth);
    b.changed(&[FP]);
}

#[test]
fn a_via_changing_span_matches_rebuild() {
    use lf_board::ViaType;
    let mut b = hole_board();
    b.via(VIA_A).via_type = ViaType::Blind;
    b.via(VIA_A).set_layer_pair(PcbLayerId::F_CU, PcbLayerId(6));
    b.changed(&[VIA_A]);
    assert_eq!(
        b.scene.drill.entries(&id(VIA_A))[0].span.pair(),
        (PcbLayerId::F_CU, PcbLayerId(6))
    );
    b.via(VIA_B).via_type = ViaType::Buried;
    b.via(VIA_B)
        .set_layer_pair(PcbLayerId::IN1_CU, PcbLayerId(6));
    b.changed(&[VIA_B]);
    b.via(VIA_A).via_type = ViaType::Through;
    b.via(VIA_A)
        .set_layer_pair(PcbLayerId::F_CU, PcbLayerId::B_CU);
    b.changed(&[VIA_A]);
}

#[test]
fn adding_a_backdrill_matches_rebuild() {
    use lf_board::padstack::{DrillProps, DrillShape};
    let mut b = hole_board();
    // A backdrill only counts when the board has both of its layers.
    let in2 = PcbLayerId(6);
    b.board
        .layers
        .set_layer(in2, lf_board::LayerDef::default_for(in2));
    let drill = DrillProps {
        size: pt(0.6, 0.6),
        shape: DrillShape::Circle,
        start: PcbLayerId::B_CU,
        end: PcbLayerId(6),
        is_filled: None,
        is_capped: None,
    };
    b.via(VIA_A).padstack.secondary_drill = drill;
    b.changed(&[VIA_A]);
    assert_eq!(b.scene.drill.entries(&id(VIA_A)).len(), 2);
    let mut other = drill;
    other.size = pt(0.5, 0.5);
    b.via(VIA_B).padstack.tertiary_drill = other;
    b.changed(&[VIA_B]);
    b.via(VIA_A).padstack.secondary_drill = DrillProps::undefined();
    b.changed(&[VIA_A]);
}

/// A preview of a footprint and a via draws their holes' drill-map marks where the committed
/// move puts them, at the offset the copies were drawn at and again once a shifted drag
/// settles.
#[test]
fn a_preview_draws_its_holes_marks_moved() {
    let HoleBoard { board, mut scene } = hole_board();
    let layer = RenderLayer::DrillSymbol(PcbLayerId::DWGS_USER);
    let ids = [id(FP), id(VIA_A)];
    let committed = |offset: Vector2I| {
        let mut moved = board.clone();
        moved.move_items(&ids, offset).unwrap();
        Scene::build(&moved)
    };
    let check = |scene: &Scene, offset: Vector2I| {
        let committed = committed(offset);
        let preview = scene.preview().expect("a preview");
        let moved = preview.mesh(layer).expect("the holes draw marks");
        for owner in ids {
            let want = triangles_of(committed.mesh(layer).unwrap(), owner);
            assert!(!want.is_empty());
            assert_eq!(triangles_of(moved, owner), want, "{owner:?}");
        }
    };
    let offset = pt(1.0, 0.5);
    scene.set_preview(&board, &ids, offset);
    check(&scene, offset);
    scene.set_preview(&board, &ids, pt(2.0, -1.0));
    assert!(scene.settle_preview(&board));
    check(&scene, pt(2.0, -1.0));
}

#[test]
fn resizing_a_pad_hole_matches_rebuild() {
    let mut b = hole_board();
    // Through the pad's id, into a group of its own, then back into its old one.
    b.pad(PAD_A).padstack.drill.size = pt(0.5, 0.5);
    b.changed(&[PAD_A]);
    b.pad(PAD_A).padstack.drill.size = pt(0.8, 0.8);
    b.changed(&[PAD_A]);
    // Through the footprint's id, which reaches the pads.
    b.pad(PAD_B).padstack.drill.size = pt(0.2, 0.2);
    b.changed(&[FP]);
    b.pad(PAD_B).padstack.drill.size = pt(0.35, 0.35);
    b.changed(&[FP]);
}

#[test]
fn adding_and_removing_a_footprint_matches_rebuild() {
    let mut b = hole_board();
    add_footprint(
        &mut b.board,
        40,
        vec![(41, plated_pad(0.0, 0.25)), (42, smd_pad(2.0))],
        pt(50.0, 0.0),
    );
    b.changed(&[40]);
    assert_eq!(b.scene.drill.pad_hole_count(), 3);
    // The footprint with the first pads goes, naming only itself.
    for n in [PAD_A, PAD_B, PAD_SMD] {
        b.board.remove_owned_item(&id(n));
    }
    b.board.remove_item(&id(FP));
    b.changed(&[FP]);
    assert_eq!(b.scene.drill.pad_hole_count(), 1);
    b.board.remove_owned_item(&id(41));
    b.board.remove_owned_item(&id(42));
    b.board.remove_item(&id(40));
    b.changed(&[40]);
    assert_eq!(b.scene.drill.pad_hole_count(), 0);
}

#[test]
fn a_pad_gaining_a_hole_matches_rebuild() {
    let mut b = hole_board();
    // The surface pad has no marks, so its owner is found by looking.
    {
        let pad = b.pad(PAD_SMD);
        pad.set_attribute(lf_board::PadAttrib::Pth);
        pad.padstack.drill.size = pt(0.6, 0.6);
    }
    b.changed(&[PAD_SMD]);
    assert_eq!(b.scene.drill.pad_hole_count(), 3);
    b.pad(PAD_SMD).set_attribute(lf_board::PadAttrib::Smd);
    b.changed(&[PAD_SMD]);
    assert_eq!(b.scene.drill.pad_hole_count(), 2);
}

/// An outline-font text "Leadframe" with a cached glyph (a 1 mm square), on `layer`.
fn outline_text(
    layer: PcbLayerId,
    h_align: lf_board::HorizAlign,
    angle: f64,
    mirrored: bool,
) -> lf_board::Text {
    let mut square = ShapeLineChain::new();
    for (x, y) in [(10.0, 5.0), (11.0, 5.0), (11.0, 4.0), (10.0, 4.0)] {
        square.append(pt(x, y));
    }
    square.set_closed(true);
    let mut glyph = ShapePolySet::default();
    glyph.add_outline(square);
    let mut t = lf_board::Text {
        layer,
        ..lf_board::Text::default()
    };
    t.text.text = "Leadframe".into();
    t.text.pos = pt(10.0, 5.0);
    let attrs = &mut t.text.attributes;
    attrs.size = Vector2I::new(mm_to_iu(1.5), mm_to_iu(1.5));
    attrs.stroke_width = mm_to_iu(0.2);
    attrs.h_align = h_align;
    attrs.angle = lf_geom::EdaAngle(angle);
    attrs.mirrored = mirrored;
    attrs.font_name = "Arial".into();
    t.text.render_cache = Some(lf_board::RenderCache {
        text: "Leadframe".into(),
        angle: lf_geom::EdaAngle(angle),
        glyphs: vec![glyph],
    });
    t
}

/// A knockout text on a layer of neither side is its polygon on its board layer, as
/// `draw( const PCB_TEXT* )` draws it before it looks at the view: the back view's mirror
/// reflects the front one, so it reads mirrored.
#[test]
fn back_view_knockout_text_mirrored() {
    let layer = PcbLayerId::CMTS_USER;
    let knockout = |layer: PcbLayerId| {
        let mut t = lf_board::Text {
            layer,
            knockout: true,
            ..lf_board::Text::default()
        };
        t.text.text = "F".into();
        t.text.pos = pt(10.0, 5.0);
        t.text.attributes.size = Vector2I::new(mm_to_iu(1.5), mm_to_iu(1.5));
        t.text.attributes.stroke_width = mm_to_iu(0.2);
        let mut b = board(mm_to_iu(0.005));
        b.add_item(id(1), BoardItem::Text(Box::new(t))).unwrap();
        Scene::build(&b)
    };
    let scene = knockout(layer);
    assert!(scene.mesh(RenderLayer::SidelessText(layer)).is_none());
    // The polygon a text on a layer of one side draws, which the back view mirrors.
    let polygon = scene.mesh(RenderLayer::Board(layer)).expect("the polygon");
    let silk = knockout(PcbLayerId::F_SILKS);
    let silk = silk.mesh(RenderLayer::Board(PcbLayerId::F_SILKS)).unwrap();
    assert_eq!(polygon.vertices(), silk.vertices());
    assert_eq!(polygon.indices(), silk.indices());
}

/// Dimension text drawn from its cached glyphs isn't mirrored on a flipped view:
/// `draw( const PCB_DIMENSION_BASE* )` draws the glyphs as they are, so it stays on its board
/// layer and reads mirrored from the back.
#[test]
fn back_view_dimension_glyphs_stay() {
    use lf_board::{Dimension, DimensionKind};
    let layer = PcbLayerId::DWGS_USER;
    let cached = outline_text(layer, lf_board::HorizAlign::Center, 0.0, false);
    let mut dim = Dimension::new(DimensionKind::Aligned);
    dim.text.layer = layer;
    dim.text.text = cached.text.clone();
    let mut b = board(mm_to_iu(0.005));
    b.add_item(id(1), BoardItem::Dimension(Box::new(dim)))
        .unwrap();
    let scene = Scene::build(&b);
    let glyphs = scene
        .mesh(RenderLayer::Board(layer))
        .expect("the glyphs, on the board layer");
    // The glyph, a square from (10, 4) to (11, 5) mm, beyond the dimension's own lines.
    let gb = glyphs.bounds().unwrap().map(|v| v / 1e6);
    assert!(
        (gb[2] - 11.0).abs() < 0.01 && (gb[3] - 5.0).abs() < 0.01,
        "{gb:?}"
    );
    assert!(scene.mesh(RenderLayer::SidelessText(layer)).is_none());
}

/// `RotatePoint`'s turn of the text direction: a text at `angle` runs along (cos, −sin) in
/// board units (Y down), and its "down" is (sin, cos).
fn text_frame(angle: f64) -> ((f64, f64), (f64, f64)) {
    let (s, c) = angle.to_radians().sin_cos();
    ((c, -s), (s, c))
}

/// An asymmetric pair of glyphs off the anchor, as an outline font lays out a text at `pos`:
/// a square from 0 to 0.5 mm along the text and a triangle reaching 2 mm, both above the
/// baseline. They are moved for the justification, mirrored about the anchor when `mirrored`
/// (`pt.x = aOrigin.x - ( pt.x - aOrigin.x )`, outline_font.cpp 581-582) and turned about it
/// (584-585). The text is 2 mm wide.
fn asymmetric_glyphs(
    pos: Vector2I,
    h_align: lf_board::HorizAlign,
    angle: f64,
    mirrored: bool,
) -> Vec<ShapePolySet> {
    use lf_board::HorizAlign;
    let shift = match h_align {
        HorizAlign::Left => 0.0,
        HorizAlign::Center => -1.0,
        HorizAlign::Right => -2.0,
    };
    let s = if mirrored { -1.0 } else { 1.0 };
    let (dir, down) = text_frame(angle);
    let place = |(u, v): (f64, f64)| {
        let u = s * (u + shift) * 1e6;
        let v = v * 1e6;
        Vector2I::new(
            ki_round(f64::from(pos.x) + u * dir.0 + v * down.0),
            ki_round(f64::from(pos.y) + u * dir.1 + v * down.1),
        )
    };
    let glyph = |pts: &[(f64, f64)]| {
        let mut chain = ShapeLineChain::new();
        for p in pts {
            chain.append(place(*p));
        }
        chain.set_closed(true);
        let mut set = ShapePolySet::default();
        set.add_outline(chain);
        set
    };
    vec![
        glyph(&[(0.0, 0.0), (0.5, 0.0), (0.5, -1.0), (0.0, -1.0)]),
        glyph(&[(1.0, 0.0), (2.0, 0.0), (1.0, -0.8)]),
    ]
}

/// Where KiCad's restroke puts a point `p` of a cached glyph drawn at `pos`, on a flipped view.
/// `draw` moves the anchor to `restroke_at` (pcb_painter.cpp 3441-3456 for a text,
/// `GetDrawPos( true )` for a text box), toggles `m_Mirrored` (3458), and `strokeText` moves
/// it by its fudge, 0.16 of the pen along the text, by the justification and the toggled
/// mirroring (3304-3318). The font lays the glyphs out from the new anchor mirrored the other
/// way (outline_font.cpp 581-585): along the text, `u′ = anchor′ − u`; across it, the same.
fn restroked(
    p: (f64, f64),
    pos: Vector2I,
    restroke_at: Vector2I,
    h_align: lf_board::HorizAlign,
    angle: f64,
    mirrored: bool,
    pen: i32,
) -> (f64, f64) {
    use lf_board::HorizAlign;
    let (dir, down) = text_frame(angle);
    let toggled = !mirrored;
    let fudge = f64::from(ki_round(0.16 * f64::from(pen)));
    let fudge = match (h_align, toggled) {
        (HorizAlign::Left, false) | (HorizAlign::Right, true) => -fudge,
        (HorizAlign::Right, false) | (HorizAlign::Left, true) => fudge,
        _ => 0.0,
    };
    let rel = |q: (f64, f64)| {
        let (dx, dy) = (q.0 - f64::from(pos.x), q.1 - f64::from(pos.y));
        (dx * dir.0 + dy * dir.1, dx * down.0 + dy * down.1)
    };
    let (anchor, _) = rel((f64::from(restroke_at.x), f64::from(restroke_at.y)));
    let anchor = anchor + fudge;
    let (u, v) = rel(p);
    let u = anchor - u;
    (
        f64::from(pos.x) + u * dir.0 + v * down.0,
        f64::from(pos.y) + u * dir.1 + v * down.1,
    )
}

/// Seen from the back, an outline-font text on a layer of neither side draws its cached
/// glyphs where KiCad's restroke puts the font's: reflected across the line through the
/// midpoint of the anchor and the restroke's anchor, fudge included. The anchor moves by the
/// text's width, here the cache's 2 mm along the text.
#[test]
fn back_view_outline_text_reflects_its_glyphs() {
    use lf_board::HorizAlign;
    let layer = PcbLayerId::CMTS_USER;
    let pos = pt(10.0, 5.0);
    for h_align in [HorizAlign::Left, HorizAlign::Center, HorizAlign::Right] {
        for angle in [0.0, 30.0] {
            for mirrored in [false, true] {
                let case = format!("{h_align:?} at {angle}°, mirrored {mirrored}");
                let mut t = lf_board::Text {
                    layer,
                    ..lf_board::Text::default()
                };
                t.text.text = "Lead".into();
                t.text.pos = pos;
                let attrs = &mut t.text.attributes;
                attrs.size = Vector2I::new(mm_to_iu(1.5), mm_to_iu(1.5));
                attrs.stroke_width = mm_to_iu(0.2);
                attrs.h_align = h_align;
                attrs.angle = lf_geom::EdaAngle(angle);
                attrs.mirrored = mirrored;
                attrs.font_name = "Arial".into();
                t.text.render_cache = Some(lf_board::RenderCache {
                    text: "Lead".into(),
                    angle: lf_geom::EdaAngle(angle),
                    glyphs: asymmetric_glyphs(pos, h_align, angle, mirrored),
                });
                let pen = t
                    .text
                    .effective_pen_width(t.text.attributes.size, mm_to_iu(0.2));
                assert_eq!(pen, mm_to_iu(0.2));
                let mut b = board(mm_to_iu(0.005));
                b.add_item(id(1), BoardItem::Text(Box::new(t))).unwrap();
                let scene = Scene::build(&b);
                let sideless = RenderLayer::SidelessText(layer);
                let front = scene.mesh(sideless).expect("the glyphs");
                let flipped = scene.flipped(sideless).expect("their reflection");
                // `textWidth`: the width, by the justification, turned, and taken off a
                // mirrored text's anchor.
                let w = match h_align {
                    HorizAlign::Left => 2.0,
                    HorizAlign::Center => 0.0,
                    HorizAlign::Right => -2.0,
                };
                let s = if mirrored { -1.0 } else { 1.0 };
                let (dir, _) = text_frame(angle);
                let restroke_at = Vector2I::new(
                    pos.x + ki_round(s * w * 1e6 * dir.0),
                    pos.y + ki_round(s * w * 1e6 * dir.1),
                );
                assert_eq!(front.vertices().len(), flipped.vertices.len(), "{case}");
                assert!(!front.vertices().is_empty(), "{case}");
                for (f, g) in front.vertices().iter().zip(&flipped.vertices) {
                    let want = restroked(
                        (f64::from(f[0]), f64::from(f[1])),
                        pos,
                        restroke_at,
                        h_align,
                        angle,
                        mirrored,
                        pen,
                    );
                    let (dx, dy) = (f64::from(g[0]) - want.0, f64::from(g[1]) - want.1);
                    assert!(
                        dx.hypot(dy) < 4.0,
                        "{case}: {f:?} went to {g:?}, not {want:?}"
                    );
                }
                // Drawn once: nothing else for the view to show.
                assert!(scene.mesh(RenderLayer::Board(layer)).is_none(), "{case}");
            }
        }
    }
}

/// The reflection worked by hand for a left-aligned text at 0°, 2 mm wide, its anchor at
/// x = 10 mm, with a 0.2 mm pen: the restroke's anchor is 12 mm plus the fudge of 0.032 mm
/// (mirrored now, so it moves forward), and x goes to 10 + 12.032 − x.
#[test]
fn back_view_outline_text_by_hand() {
    let layer = PcbLayerId::CMTS_USER;
    let pos = pt(10.0, 5.0);
    let mut t = lf_board::Text {
        layer,
        ..lf_board::Text::default()
    };
    t.text.text = "Lead".into();
    t.text.pos = pos;
    t.text.attributes.size = Vector2I::new(mm_to_iu(1.5), mm_to_iu(1.5));
    t.text.attributes.stroke_width = mm_to_iu(0.2);
    t.text.attributes.font_name = "Arial".into();
    t.text.attributes.h_align = lf_board::HorizAlign::Left;
    t.text.render_cache = Some(lf_board::RenderCache {
        text: "Lead".into(),
        angle: lf_geom::EdaAngle(0.0),
        glyphs: asymmetric_glyphs(pos, lf_board::HorizAlign::Left, 0.0, false),
    });
    let mut b = board(mm_to_iu(0.005));
    b.add_item(id(1), BoardItem::Text(Box::new(t))).unwrap();
    let scene = Scene::build(&b);
    let flipped = scene
        .flipped(RenderLayer::SidelessText(layer))
        .expect("the reflection");
    let mut xs: Vec<i64> = flipped
        .vertices
        .iter()
        .map(|v| f64::from(v[0]).round() as i64)
        .collect();
    xs.sort_unstable();
    xs.dedup();
    // The square's 10 and 10.5 mm, the triangle's 11 and 12 mm, reflected.
    assert_eq!(xs, vec![10_032_000, 11_032_000, 11_532_000, 12_032_000]);
    let mut ys: Vec<i64> = flipped
        .vertices
        .iter()
        .map(|v| f64::from(v[1]).round() as i64)
        .collect();
    ys.sort_unstable();
    ys.dedup();
    assert_eq!(ys, vec![4_000_000, 4_200_000, 5_000_000]);
}

/// A text box's outline-font text reflects about the midpoint of `GetDrawPos()` and the
/// restroke's anchor, `GetDrawPos( true )` with its fudge (pcb_painter.cpp 3607-3611).
#[test]
fn back_view_outline_text_box_reflects_its_glyphs() {
    use lf_board::HorizAlign;
    let layer = PcbLayerId::CMTS_USER;
    for (h_align, mirrored) in [
        (HorizAlign::Left, false),
        (HorizAlign::Right, false),
        (HorizAlign::Center, true),
    ] {
        let case = format!("{h_align:?}, mirrored {mirrored}");
        let mut tb = lf_board::TextBox::default();
        tb.shape.start = pt(2.0, 1.0);
        tb.shape.end = pt(22.0, 7.0);
        tb.shape.layer = layer;
        tb.margins = [mm_to_iu(0.5); 4];
        tb.text.text = "Hi".into();
        let attrs = &mut tb.text.attributes;
        attrs.size = Vector2I::new(mm_to_iu(1.5), mm_to_iu(1.5));
        attrs.stroke_width = mm_to_iu(0.2);
        attrs.h_align = h_align;
        attrs.mirrored = mirrored;
        attrs.font_name = "Arial".into();
        let angle = tb.text_angle(None);
        let corners = tb.corners_in_sequence(None, angle);
        let at = tb.draw_pos_in(&corners, angle, false);
        let restroke_at = tb.draw_pos_in(&corners, angle, true);
        if h_align != HorizAlign::Center {
            // `GetDrawPos( true )` takes the other side of the box.
            assert_ne!(at, restroke_at, "{case}");
        }
        tb.text.render_cache = Some(lf_board::RenderCache {
            text: "Hi".into(),
            angle,
            glyphs: asymmetric_glyphs(at, h_align, angle.0, mirrored),
        });
        let mut b = board(mm_to_iu(0.005));
        b.add_item(id(1), BoardItem::TextBox(Box::new(tb))).unwrap();
        let scene = Scene::build(&b);
        let sideless = RenderLayer::SidelessText(layer);
        let front = scene.mesh(sideless).expect("the glyphs");
        let flipped = scene.flipped(sideless).expect("their reflection");
        assert!(!front.vertices().is_empty(), "{case}");
        for (f, g) in front.vertices().iter().zip(&flipped.vertices) {
            let want = restroked(
                (f64::from(f[0]), f64::from(f[1])),
                at,
                restroke_at,
                h_align,
                angle.0,
                mirrored,
                mm_to_iu(0.2),
            );
            let (dx, dy) = (f64::from(g[0]) - want.0, f64::from(g[1]) - want.1);
            assert!(
                dx.hypot(dy) < 4.0,
                "{case}: {f:?} went to {g:?}, not {want:?}"
            );
        }
    }
}

/// A four-layer board with a through via at the origin that removes its unused inner layers,
/// a track of its net on In1.Cu ending at `track_y` mm below it (0 ends on the via), and a
/// track of another net on In2.Cu a millimetre to its right.
fn unused_layers_board(track_y: f64) -> Board {
    let text = format!(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\") (generator_version \"10.0\")
         (general (thickness 1.6)) (paper \"A4\")
         (layers (0 \"F.Cu\" signal) (4 \"In1.Cu\" signal) (6 \"In2.Cu\" signal)
                 (2 \"B.Cu\" signal) (25 \"Edge.Cuts\" user))
         (via (at 0 0) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"B.Cu\")
              (remove_unused_layers yes) (keep_end_layers yes) (net \"A\")
              (uuid \"00000000-0000-4000-8000-000000000001\"))
         (segment (start 0 {track_y}) (end 5 {track_y}) (width 0.2) (layer \"In1.Cu\") (net \"A\")
              (uuid \"00000000-0000-4000-8000-000000000002\"))
         (segment (start 1 0) (end 5 0) (width 0.2) (layer \"In2.Cu\") (net \"B\")
              (uuid \"00000000-0000-4000-8000-000000000003\")))"
    );
    lf_pcb_io::read_board(&text).expect("the board reads")
}

fn unused_layers_id(n: u32) -> Kiid {
    Kiid::parse(&format!("00000000-0000-4000-8000-{n:012}")).unwrap()
}

/// Whether the via draws a ring on `layer`.
fn has_ring(scene: &Scene, layer: PcbLayerId) -> bool {
    scene
        .mesh(RenderLayer::ViaCopper(layer))
        .is_some_and(|m| !triangles_of(m, unused_layers_id(1)).is_empty())
}

fn flashing_scene(board: &Board, c: &lf_connectivity::Connectivity) -> Scene {
    Scene::build_with_options(
        board,
        &std::collections::BTreeMap::new(),
        super::SceneOptions {
            flashing: c.flashing().clone(),
            ..super::SceneOptions::default()
        },
    )
}

const IN2_CU: PcbLayerId = PcbLayerId(6);

#[test]
fn an_unused_ring_is_not_drawn() {
    let board = unused_layers_board(0.0);
    let c = lf_connectivity::Connectivity::build(&board);
    let scene = flashing_scene(&board, &c);
    for layer in [PcbLayerId::F_CU, PcbLayerId::IN1_CU, PcbLayerId::B_CU] {
        assert!(has_ring(&scene, layer), "{layer:?}");
    }
    assert!(!has_ring(&scene, IN2_CU));
}

#[test]
fn the_ring_comes_back_when_a_track_arrives() {
    let mut board = unused_layers_board(10.0);
    let mut c = lf_connectivity::Connectivity::build(&board);
    let mut scene = flashing_scene(&board, &c);
    assert!(!has_ring(&scene, PcbLayerId::IN1_CU));

    let track = unused_layers_id(2);
    board.move_items(&[track], pt(0.0, -10.0)).unwrap();
    c.update(&board, &[track]);
    let mut ids = vec![track];
    ids.extend(c.take_flash_changes());
    assert_eq!(ids, [track, unused_layers_id(1)]);
    scene.update_items(&board, c.flashing(), &ids);
    assert!(has_ring(&scene, PcbLayerId::IN1_CU));
    assert!(!has_ring(&scene, IN2_CU));
}

#[test]
fn a_dragged_via_keeps_its_rings_until_the_drop() {
    let mut board = unused_layers_board(0.0);
    let mut c = lf_connectivity::Connectivity::build(&board);
    let mut scene = flashing_scene(&board, &c);
    let via = unused_layers_id(1);
    // Dragged off its track, the copy keeps the ring on In1.Cu.
    scene.set_preview(&board, &[via], pt(0.0, -10.0));
    let in1 = RenderLayer::ViaCopper(PcbLayerId::IN1_CU);
    let copy = |scene: &Scene| {
        let p = scene.preview().unwrap();
        p.mesh(in1)
            .is_some_and(|m| !triangles_of(m, via).is_empty())
    };
    assert!(copy(&scene));
    // The drop: the ring goes once the change arrives.
    scene.clear_preview();
    board.move_items(&[via], pt(0.0, -10.0)).unwrap();
    c.update(&board, &[via]);
    let mut ids = vec![via];
    ids.extend(c.take_flash_changes());
    scene.update_items(&board, c.flashing(), &ids);
    assert!(!has_ring(&scene, PcbLayerId::IN1_CU));
    assert!(has_ring(&scene, PcbLayerId::F_CU));
}
