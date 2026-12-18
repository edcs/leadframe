// Ported from KiCad: none (tests for Leadframe's item geometry)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Item geometry: tracks, pads, and every item of every tier 1 demo board.

use lf_board::{Board, BoardChild, BoardItem, Header, Kiid, PcbLayerId, Track};
use lf_geom::{Vector2I, mm_to_iu};
use lf_inspect::frame::{Frame, PointMm};
use lf_inspect::geometry::{
    Geometry, GeometryOptions, footprint_owners, item_geometry, item_geometry_with_owner,
};

fn empty_board() -> Board {
    Board::new(Header {
        version: 20241229,
        generator: "pcbnew".into(),
        generator_version: None,
    })
}

fn opts() -> GeometryOptions {
    GeometryOptions {
        include_fill: false,
    }
}

#[test]
fn geometry_track() {
    let mut board = empty_board();
    let id = Kiid::from_bytes([1; 16]);
    let track = Track {
        start: Vector2I::new(0, 0),
        end: Vector2I::new(mm_to_iu(10.0), 0),
        width: mm_to_iu(0.25),
        layer: PcbLayerId::F_CU,
        ..Track::default()
    };
    board.add_item(id, BoardItem::Track(track)).unwrap();
    let frame = Frame::default().resolve(&board);
    assert_eq!(
        item_geometry(&board, &id, &frame, &opts()),
        Some(Geometry::Segment {
            start: PointMm { x: 0.0, y: 0.0 },
            end: PointMm { x: 10.0, y: 0.0 },
            width_mm: 0.25,
            length_mm: Some(10.0),
        })
    );
    let json = serde_json::to_value(item_geometry(&board, &id, &frame, &opts())).unwrap();
    assert_eq!(json["type"], "segment");
    assert_eq!(json["width_mm"], 0.25);
    assert_eq!(json["length_mm"], 10.0);
}

/// `PCB_TARGET::GetEffectiveShape`: a solid circle of half the target's size, whatever its
/// line width and shape.
#[test]
fn geometry_target_is_a_disc_of_half_its_size() {
    let mut board = empty_board();
    let id = Kiid::from_bytes([1; 16]);
    let target = lf_board::Target {
        pos: Vector2I::new(mm_to_iu(10.0), mm_to_iu(5.0)),
        size: mm_to_iu(5.0),
        width: mm_to_iu(0.15),
        layer: PcbLayerId::EDGE_CUTS,
        ..lf_board::Target::default()
    };
    board
        .add_item(id, BoardItem::Target(Box::new(target)))
        .unwrap();
    let frame = Frame::default().resolve(&board);
    assert_eq!(
        item_geometry(&board, &id, &frame, &opts()),
        Some(Geometry::Circle {
            center: PointMm { x: 10.0, y: 5.0 },
            radius_mm: 2.5,
            width_mm: 0.0,
            filled: true,
        })
    );
}

#[test]
fn arc_track_length_is_its_radius_times_its_angle() {
    let board = lf_pcb_io::read_board(
        r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal))
  (arc (start 1 0) (mid 0 -1) (end -1 0) (width 0.2) (layer "F.Cu") (net 0) (uuid "00000000-0000-0000-0000-000000000001")))
"#,
    )
    .unwrap();
    let id = Kiid::parse("00000000-0000-0000-0000-000000000001").unwrap();
    let frame = Frame::default().resolve(&board);
    let Some(Geometry::Arc { length_mm, .. }) = item_geometry(&board, &id, &frame, &opts()) else {
        panic!("an arc");
    };
    assert!(
        (length_mm.unwrap() - std::f64::consts::PI).abs() < 1e-6,
        "{length_mm:?}"
    );
}

const ROUNDRECT_BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (13 "F.Paste" user))
  (footprint "Test:R" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000001") (at 20 30 90)
    (pad "1" smd roundrect (at 1 0) (size 1 2) (layers "F.Cu" "F.Paste" "F.Mask")
      (roundrect_rratio 0.25) (uuid "00000000-0000-0000-0000-000000000002"))))
"#;

#[test]
fn geometry_pad_polygon() {
    let board = lf_pcb_io::read_board(ROUNDRECT_BOARD).expect("the test board reads");
    let fp = board
        .children
        .iter()
        .find_map(|c| match c {
            BoardChild::Item(id) => match board.item(id) {
                Some(BoardItem::Footprint(fp)) => Some(fp),
                _ => None,
            },
            _ => None,
        })
        .unwrap();
    let pad = fp.pads[0];
    let frame = Frame::default().resolve(&board);
    let Some(Geometry::Pad {
        position,
        shapes,
        drill,
    }) = item_geometry(&board, &pad, &frame, &opts())
    else {
        panic!("a pad gives pad geometry");
    };
    assert_eq!(drill.shape, "none");
    assert_eq!(drill.size_mm, PointMm { x: 0.0, y: 0.0 });
    // The footprint turns 90°, so the pad sits at (20, 29). A pad's angle in a board file is
    // its board angle, here 0, so it stays 1 mm wide and 2 mm high.
    assert_eq!(position, PointMm { x: 20.0, y: 29.0 });
    assert_eq!(shapes.len(), 1);
    assert_eq!(shapes[0].layers, vec!["F.Cu".to_string()]);
    let pts: Vec<&PointMm> = shapes[0].polygons.iter().flatten().collect();
    let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for p in pts {
        x0 = x0.min(p.x);
        y0 = y0.min(p.y);
        x1 = x1.max(p.x);
        y1 = y1.max(p.y);
    }
    let close = |a: f64, b: f64| (a - b).abs() < 1e-6;
    assert!(
        close(x1 - x0, 1.0) && close(y1 - y0, 2.0),
        "{x0} {y0} {x1} {y1}"
    );
    assert!(close((x0 + x1) / 2.0, 20.0) && close((y0 + y1) / 2.0, 29.0));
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
fn geometry_every_kind() {
    let boards = demo_boards();
    assert!(boards.len() >= 10, "found {} demo boards", boards.len());
    let mut kinds = std::collections::BTreeSet::new();
    for path in boards {
        let text = std::fs::read_to_string(&path).unwrap();
        let board = lf_pcb_io::read_board(&text).unwrap_or_else(|e| panic!("{path}: {e}"));
        let page = Frame::default().resolve(&board);
        let up = Frame {
            origin: lf_inspect::frame::Origin::Aux,
            y_up: true,
        }
        .resolve(&board);
        let with_fill = GeometryOptions { include_fill: true };
        let owners = footprint_owners(&board);
        let mut checked_alone = std::collections::BTreeSet::new();
        for (id, item) in board.items() {
            let kind = format!("{:?}", item.type_());
            for frame in [&page, &up] {
                let geometry =
                    item_geometry_with_owner(&board, id, owners.get(id), frame, &with_fill);
                assert!(geometry.is_some(), "{path}: {kind} {id:?}");
                serde_json::to_string(&geometry).unwrap();
                // `item_geometry` finds the owner itself and agrees: checked once per kind
                // and board, as it walks the board for each item.
                if checked_alone.insert((kind.clone(), frame.frame().y_up)) {
                    assert_eq!(item_geometry(&board, id, frame, &with_fill), geometry);
                }
            }
            kinds.insert(kind);
        }
    }
    // The demos hold most of the kinds; make sure the walk saw them.
    for kind in [
        "PcbFootprintT",
        "PcbPadT",
        "PcbTraceT",
        "PcbViaT",
        "PcbZoneT",
        "PcbShapeT",
    ] {
        assert!(kinds.contains(kind), "no {kind} in {kinds:?}");
    }
}

/// A footprint's reference is boxed around its anchor, about as tall as the text, and turned
/// with it.
#[test]
fn geometry_reference_text_box() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb"
    );
    let board = lf_pcb_io::read_board(&std::fs::read_to_string(path).unwrap()).unwrap();
    let frame = Frame::default().resolve(&board);
    let mut checked = 0;
    for (id, item) in board.items() {
        let BoardItem::Field(field) = item else {
            continue;
        };
        let attrs = &field.text.text.attributes;
        if field.name() != "Reference" || attrs.h_align != lf_board::HorizAlign::Center {
            continue;
        }
        let Some(Geometry::Text {
            anchor,
            angle_deg,
            polygon,
        }) = item_geometry(&board, id, &frame, &opts())
        else {
            panic!("a field gives text geometry");
        };
        assert_eq!(polygon.len(), 4);
        // The box's sides: the first along the text, the second across it.
        let side = |a: &PointMm, b: &PointMm| (b.x - a.x).hypot(b.y - a.y);
        let (along, across) = (
            side(&polygon[0], &polygon[1]),
            side(&polygon[1], &polygon[2]),
        );
        let height = f64::from(attrs.size.y) / 1e6;
        assert!(
            across > height && across < 2.0 * height,
            "{across} for {height}"
        );
        assert!(along > 0.0);
        // Centred text: the anchor is midway along the box.
        let mid = PointMm {
            x: (polygon[0].x + polygon[2].x) / 2.0,
            y: (polygon[0].y + polygon[2].y) / 2.0,
        };
        let a = angle_deg.to_radians();
        let along_offset = (mid.x - anchor.x) * a.cos() - (mid.y - anchor.y) * a.sin();
        assert!(
            along_offset.abs() < 0.05 * along,
            "{along_offset} of {along}"
        );
        checked += 1;
    }
    assert!(checked > 10);
}

/// A dimension's geometry carries the shapes `Update` draws, at its line thickness.
#[test]
fn geometry_dimension_shapes() {
    let mut board = empty_board();
    let id = Kiid::from_bytes([3; 16]);
    let mut dim = lf_board::Dimension::new(lf_board::DimensionKind::Center);
    dim.start = Vector2I::new(mm_to_iu(10.0), mm_to_iu(10.0));
    dim.end = Vector2I::new(mm_to_iu(10.0), mm_to_iu(12.0));
    dim.line_thickness = mm_to_iu(0.1);
    dim.measured_value = 0;
    board
        .add_item(id, BoardItem::Dimension(Box::new(dim)))
        .unwrap();
    let frame = Frame::default().resolve(&board);
    let Some(Geometry::Dimension { shapes, .. }) = item_geometry(&board, &id, &frame, &opts())
    else {
        panic!("a dimension");
    };
    let p = |x: f64, y: f64| PointMm { x, y };
    assert_eq!(
        shapes,
        vec![
            Geometry::Segment {
                start: p(10.0, 8.0),
                end: p(10.0, 12.0),
                width_mm: 0.1,
                length_mm: None,
            },
            Geometry::Segment {
                start: p(12.0, 10.0),
                end: p(8.0, 10.0),
                width_mm: 0.1,
                length_mm: None,
            },
        ]
    );
}

/// A reference image the renderer can't draw (another format, or a file whose header can't
/// be read) is the 10 mm square, times its scale, that the renderer outlines, and is
/// approximate; a PNG that decodes is neither, and one whose data is cut short is approximate.
#[test]
fn unreadable_reference_image_is_an_approximate_square() {
    use lf_board::ReferenceImage;
    use lf_geom::EdaAngle;
    use lf_inspect::geometry::is_approximate;
    let mut board = empty_board();
    let gif = Kiid::from_bytes([7; 16]);
    board
        .add_item(
            gif,
            BoardItem::ReferenceImage(Box::new(ReferenceImage {
                pos: Vector2I::new(mm_to_iu(20.0), mm_to_iu(30.0)),
                orientation: EdaAngle(90.0),
                scale: 2.0,
                data: b"GIF89a\x01\x00\x01\x00".to_vec(),
                ..ReferenceImage::default()
            })),
        )
        .unwrap();
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::from_pixel(300, 600, image::Rgb([9, 9, 9]))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    let png = png.into_inner();
    let good = Kiid::from_bytes([8; 16]);
    board
        .add_item(
            good,
            BoardItem::ReferenceImage(Box::new(ReferenceImage {
                data: png,
                ..ReferenceImage::default()
            })),
        )
        .unwrap();
    assert!(is_approximate(&board, &gif));
    assert!(!is_approximate(&board, &good));
    let cut = Kiid::from_bytes([9; 16]);
    let Some(BoardItem::ReferenceImage(whole)) = board.item(&good) else {
        unreachable!()
    };
    let truncated = ReferenceImage {
        data: whole.data[..60].to_vec(),
        ..ReferenceImage::default()
    };
    board
        .add_item(cut, BoardItem::ReferenceImage(Box::new(truncated)))
        .unwrap();
    assert!(is_approximate(&board, &cut));
    let page = Frame::default().resolve(&board);
    let Some(Geometry::Image { corners }) = item_geometry(&board, &gif, &page, &opts()) else {
        panic!("an image's geometry");
    };
    let xs: Vec<f64> = corners.iter().map(|p| p.x).collect();
    let ys: Vec<f64> = corners.iter().map(|p| p.y).collect();
    let span = |v: &[f64]| {
        v.iter().copied().fold(f64::MIN, f64::max) - v.iter().copied().fold(f64::MAX, f64::min)
    };
    assert!((span(&xs) - 20.0).abs() < 1e-6 && (span(&ys) - 20.0).abs() < 1e-6);
    // A 300 by 600 pixel PNG at 300 PPI is one inch by two.
    let Some(Geometry::Image { corners }) = item_geometry(&board, &good, &page, &opts()) else {
        panic!("an image's geometry");
    };
    assert!((corners[1].x - corners[0].x - 25.4).abs() < 1e-6);
    assert!((corners[3].y - corners[0].y - 50.8).abs() < 1e-6);
}

/// A four-layer board with a footprint holding a plated pad that removes its unused inner
/// layers and nothing connects to, and an unplated hole as big as its pad.
const HOLES: &str = r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.0")
  (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal)
    (1 "F.Mask" user) (3 "B.Mask" user))
  (footprint "Test:H" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000010") (at 0 0)
    (pad "1" thru_hole circle (at 0 0) (size 1.2 1.2) (drill 0.6) (layers "*.Cu" "*.Mask")
      (remove_unused_layers yes) (keep_end_layers yes)
      (uuid "00000000-0000-0000-0000-000000000011"))
    (pad "" np_thru_hole circle (at 5 0) (size 3 3) (drill 3) (layers "*.Cu" "*.Mask")
      (uuid "00000000-0000-0000-0000-000000000012"))))
"#;

fn pad_layers(geometry: Option<Geometry>) -> Vec<String> {
    let Some(Geometry::Pad { shapes, .. }) = geometry else {
        panic!("a pad gives pad geometry");
    };
    shapes.into_iter().flat_map(|s| s.layers).collect()
}

#[test]
fn an_unplated_hole_as_big_as_its_pad_keeps_its_shapes() {
    let board = lf_pcb_io::read_board(HOLES).expect("the test board reads");
    let frame = Frame::default().resolve(&board);
    let c = lf_connectivity::Connectivity::build(&board);
    let inspector = lf_inspect::Inspector::with_text_variables(
        &board,
        c.flashing(),
        Default::default(),
        Default::default(),
    );
    let hole = Kiid::parse("00000000-0000-0000-0000-000000000012").unwrap();
    // `GetEffectiveShape` asks `FlashLayer` of a plated pad alone: the hole keeps its shapes
    // on all its copper layers (`*.Cu`), with the engine's answer or without.
    let with_engine = pad_layers(inspector.geometry(&board, &hole, &frame, &opts()));
    for layer in ["F.Cu", "B.Cu", "In1.Cu", "In2.Cu"] {
        assert!(with_engine.iter().any(|l| l == layer), "{with_engine:?}");
    }
    assert_eq!(
        pad_layers(item_geometry(&board, &hole, &frame, &opts())),
        with_engine
    );
    // The plated pad has copper on its outer layers only.
    let pad = Kiid::parse("00000000-0000-0000-0000-000000000011").unwrap();
    assert_eq!(
        pad_layers(inspector.geometry(&board, &pad, &frame, &opts())),
        ["F.Cu", "B.Cu"]
    );
}
