// Ported from KiCad: none (tests for Leadframe's coordinate frames)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Coordinate frames: origins, Y up, round trips, and a back-side footprint seen in a Y-up
//! frame.

use lf_board::{Board, BoardChild, BoardItem};
use lf_geom::{Box2I, EdaAngle, Vector2I, mm_to_iu};
use lf_inspect::frame::{BoxMm, Frame, Origin, PointMm};
use lf_inspect::properties::item_properties;

fn pic_programmer() -> Board {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb"
    );
    let text = std::fs::read_to_string(path).expect("pic_programmer is in vendor/kicad");
    lf_pcb_io::read_board(&text).expect("pic_programmer reads")
}

fn mm(x: f64, y: f64) -> Vector2I {
    Vector2I::new(mm_to_iu(x), mm_to_iu(y))
}

#[test]
fn frame_page_is_identity() {
    let board = pic_programmer();
    let frame = Frame::default().resolve(&board);
    assert_eq!(
        frame.to_frame(mm(12.5, -3.25)),
        PointMm { x: 12.5, y: -3.25 }
    );
    assert_eq!(frame.frame(), &Frame::default());
    assert_eq!(frame.angle_to_frame(EdaAngle(30.0)), 30.0);
    let b = Box2I {
        origin: mm(1.0, 2.0),
        size: mm(3.0, 4.0),
    };
    assert_eq!(
        frame.box_to_frame(b),
        BoxMm {
            x_min: 1.0,
            y_min: 2.0,
            x_max: 4.0,
            y_max: 6.0
        }
    );
}

#[test]
fn frame_aux_y_up() {
    let mut board = pic_programmer();
    board.design_settings.aux_origin = (mm_to_iu(100.0), mm_to_iu(100.0));
    let frame = Frame {
        origin: Origin::Aux,
        y_up: true,
    }
    .resolve(&board);
    assert_eq!(
        frame.to_frame(mm(110.0, 90.0)),
        PointMm { x: 10.0, y: 10.0 }
    );
    assert_eq!(
        frame.from_frame(PointMm { x: 10.0, y: 10.0 }),
        Ok(mm(110.0, 90.0))
    );
    // A box keeps its corners the right way round when Y flips.
    let b = Box2I {
        origin: mm(110.0, 90.0),
        size: mm(5.0, 5.0),
    };
    assert_eq!(
        frame.box_to_frame(b),
        BoxMm {
            x_min: 10.0,
            y_min: 5.0,
            x_max: 15.0,
            y_max: 10.0
        }
    );
}

#[test]
fn frame_round_trip() {
    let mut board = pic_programmer();
    board.design_settings.aux_origin = (mm_to_iu(31.75), mm_to_iu(-12.7));
    board.design_settings.grid_origin = (mm_to_iu(-5.08), mm_to_iu(100.33));
    let points = [
        mm(0.0, 0.0),
        mm(123.456789, -98.765432),
        Vector2I::new(1, -1),
        Vector2I::new(1_999_999_999, -1_999_999_999),
        Vector2I::new(-7, 314_159_265),
    ];
    for origin in [
        Origin::Page,
        Origin::Aux,
        Origin::Grid,
        Origin::Point(17.3, -42.000001),
    ] {
        for y_up in [false, true] {
            let frame = Frame { origin, y_up }.resolve(&board);
            for p in points {
                assert_eq!(
                    frame.from_frame(frame.to_frame(p)),
                    Ok(p),
                    "{origin:?} y_up {y_up}"
                );
            }
        }
    }
}

#[test]
fn from_frame_refuses_what_has_no_board_point() {
    let board = pic_programmer();
    let frame = Frame::default().resolve(&board);
    assert!(
        frame
            .from_frame(PointMm {
                x: f64::NAN,
                y: 0.0
            })
            .is_err()
    );
    assert!(
        frame
            .from_frame(PointMm {
                x: 0.0,
                y: f64::INFINITY
            })
            .is_err()
    );
    assert!(frame.from_frame(PointMm { x: 1e9, y: 0.0 }).is_err());
}

#[test]
fn origin_serialises_as_the_interface_says() {
    let json = |o: Origin| serde_json::to_string(&o).unwrap();
    assert_eq!(json(Origin::Page), "\"page\"");
    assert_eq!(json(Origin::Aux), "\"aux\"");
    assert_eq!(json(Origin::Grid), "\"grid\"");
    assert_eq!(json(Origin::Point(1.5, -2.0)), "[1.5,-2.0]");
    let frame: Frame = serde_json::from_str(r#"{"origin": [3, 4], "y_up": true}"#).unwrap();
    assert_eq!(
        frame,
        Frame {
            origin: Origin::Point(3.0, 4.0),
            y_up: true
        }
    );
    let frame: Frame = serde_json::from_str("{}").unwrap();
    assert_eq!(frame, Frame::default());
    assert!(serde_json::from_str::<Origin>("\"board\"").is_err());
}

/// A back-side footprint turned 30°: in a Y-up frame its Y is negated about the origin and
/// its angle is the one the page frame shows.
#[test]
fn back_footprint_in_y_up_frame() {
    let mut board = pic_programmer();
    let id = board
        .children
        .iter()
        .find_map(|c| match c {
            BoardChild::Item(id) => match board.item(id) {
                Some(BoardItem::Footprint(fp)) if fp.is_flipped() => Some(*id),
                _ => None,
            },
            _ => None,
        })
        .expect("pic_programmer has a footprint on the back");
    board
        .set_footprint_orientation(&id, EdaAngle(30.0))
        .unwrap();
    let Some(BoardItem::Footprint(fp)) = board.item(&id) else {
        unreachable!()
    };
    let pos = fp.position();
    let angle = fp.orientation();

    let page = Frame::default().resolve(&board);
    let up = Frame {
        origin: Origin::Page,
        y_up: true,
    }
    .resolve(&board);
    assert_eq!(up.angle_to_frame(angle), page.angle_to_frame(angle));
    assert_eq!(page.angle_to_frame(angle), 30.0);
    let (p, u) = (page.to_frame(pos), up.to_frame(pos));
    assert_eq!(u.x, p.x);
    assert_eq!(u.y, -p.y);

    // The properties panel agrees.
    let value = |props: &[lf_inspect::properties::Property], name: &str| {
        props
            .iter()
            .find(|p| p.name == name)
            .unwrap_or_else(|| panic!("no {name}"))
            .value
            .clone()
    };
    let in_page = item_properties(&board, &id, &page);
    let in_up = item_properties(&board, &id, &up);
    assert_eq!(value(&in_page, "Orientation"), value(&in_up, "Orientation"));
    assert_eq!(value(&in_page, "Orientation"), "30");
    assert_eq!(value(&in_page, "Position X"), value(&in_up, "Position X"));
    let y_page: f64 = value(&in_page, "Position Y").parse().unwrap();
    let y_up: f64 = value(&in_up, "Position Y").parse().unwrap();
    assert_eq!(y_up, -y_page);
}
