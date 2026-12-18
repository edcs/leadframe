// Ported from KiCad: none (tests for Leadframe's hit testing)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Hit testing: KiCad's collector order, tolerance and hidden layers.

use std::collections::BTreeSet;

use lf_board::net_settings::NetSettings;
use lf_board::{Board, BoardChild, BoardItem, Header, ItemId, Kiid, PcbLayerId, Track};
use lf_geom::{Vector2I, mm_to_iu};
use lf_inspect::{HitOptions, Inspector};

fn empty_board() -> Board {
    Board::new(Header {
        version: 20241229,
        generator: "pcbnew".into(),
        generator_version: None,
    })
}

fn pt(x: f64, y: f64) -> Vector2I {
    Vector2I::new(mm_to_iu(x), mm_to_iu(y))
}

fn id(n: u8) -> ItemId {
    Kiid::from_bytes([n; 16])
}

fn track(board: &mut Board, n: u8, from: Vector2I, to: Vector2I, layer: PcbLayerId) -> ItemId {
    let track = Track {
        start: from,
        end: to,
        width: mm_to_iu(0.25),
        layer,
        ..Track::default()
    };
    board.add_item(id(n), BoardItem::Track(track)).unwrap();
    id(n)
}

fn every_layer() -> BTreeSet<PcbLayerId> {
    (0..PcbLayerId::COUNT).map(PcbLayerId).collect()
}

fn opts(visible: BTreeSet<PcbLayerId>, active: PcbLayerId, tolerance_mm: f64) -> HitOptions {
    HitOptions {
        visible,
        active_layer: active,
        tolerance_iu: mm_to_iu(tolerance_mm),
    }
}

const FOOTPRINT_BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (13 "F.Paste" user)
    (5 "F.SilkS" user))
  (footprint "Test:R" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000001") (at 20 30)
    (fp_line (start -1 0.8) (end 2 0.8) (stroke (width 0.1) (type solid)) (layer "F.SilkS")
      (uuid "00000000-0000-0000-0000-000000000003"))
    (pad "1" smd rect (at 1 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask")
      (uuid "00000000-0000-0000-0000-000000000002"))))
"#;

fn first_footprint(board: &Board) -> (ItemId, ItemId) {
    board
        .children
        .iter()
        .find_map(|c| match c {
            BoardChild::Item(fid) => match board.item(fid) {
                Some(BoardItem::Footprint(fp)) => Some((*fid, fp.pads[0])),
                _ => None,
            },
            _ => None,
        })
        .expect("the board has a footprint")
}

#[test]
fn hit_pad_before_footprint() {
    let board = lf_pcb_io::read_board(FOOTPRINT_BOARD).expect("the test board reads");
    let (fp, pad) = first_footprint(&board);
    let inspector = Inspector::new(&board, NetSettings::default());
    let hits = inspector.hit_test(
        &board,
        pt(21.0, 30.0),
        &opts(every_layer(), PcbLayerId::F_CU, 0.0),
    );
    // `FOOTPRINT::Visit` reaches a footprint's pads before the footprint itself.
    assert_eq!(hits, vec![pad, fp]);
    // Off the pad but inside the footprint's hull (the pad and the silkscreen line) only the
    // footprint answers; outside both, nothing does.
    let hits = inspector.hit_test(
        &board,
        pt(20.0, 30.3),
        &opts(every_layer(), PcbLayerId::F_CU, 0.0),
    );
    assert_eq!(hits, vec![fp]);
    let hits = inspector.hit_test(
        &board,
        pt(25.0, 30.0),
        &opts(every_layer(), PcbLayerId::F_CU, 0.0),
    );
    assert!(hits.is_empty(), "{hits:?}");
}

#[test]
fn hit_track_with_tolerance() {
    let mut board = empty_board();
    let t = track(&mut board, 1, pt(0.0, 0.0), pt(10.0, 0.0), PcbLayerId::F_CU);
    let inspector = Inspector::new(&board, NetSettings::default());
    // 0.2 mm from the centre line of a 0.25 mm track: 0.075 mm outside its copper.
    let at = pt(5.0, 0.2);
    assert!(
        inspector
            .hit_test(&board, at, &opts(every_layer(), PcbLayerId::F_CU, 0.0))
            .is_empty()
    );
    assert!(
        inspector
            .hit_test(&board, at, &opts(every_layer(), PcbLayerId::F_CU, 0.05))
            .is_empty()
    );
    assert_eq!(
        inspector.hit_test(&board, at, &opts(every_layer(), PcbLayerId::F_CU, 0.1)),
        vec![t]
    );
    // Past the end, the track's round cap reaches 0.125 mm.
    assert_eq!(
        inspector.hit_test(
            &board,
            pt(10.1, 0.0),
            &opts(every_layer(), PcbLayerId::F_CU, 0.0)
        ),
        vec![t]
    );
}

#[test]
fn hit_respects_hidden_layers() {
    let mut board = empty_board();
    let front = track(&mut board, 1, pt(0.0, 0.0), pt(10.0, 0.0), PcbLayerId::F_CU);
    let back = track(&mut board, 2, pt(5.0, -5.0), pt(5.0, 5.0), PcbLayerId::B_CU);
    let inspector = Inspector::new(&board, NetSettings::default());
    let at = pt(5.0, 0.0);

    // With F.Cu active, the item on it comes first, then the others in board order.
    assert_eq!(
        inspector.hit_test(&board, at, &opts(every_layer(), PcbLayerId::F_CU, 0.0)),
        vec![front, back]
    );
    assert_eq!(
        inspector.hit_test(&board, at, &opts(every_layer(), PcbLayerId::B_CU, 0.0)),
        vec![back, front]
    );

    let mut no_back = every_layer();
    no_back.remove(&PcbLayerId::B_CU);
    assert_eq!(
        inspector.hit_test(&board, at, &opts(no_back, PcbLayerId::F_CU, 0.0)),
        vec![front]
    );
    // A hidden active layer doesn't make its items hittable.
    let only_back: BTreeSet<_> = [PcbLayerId::B_CU].into_iter().collect();
    assert_eq!(
        inspector.hit_test(&board, at, &opts(only_back, PcbLayerId::F_CU, 0.0)),
        vec![back]
    );
    assert!(
        inspector
            .hit_test(&board, at, &opts(BTreeSet::new(), PcbLayerId::F_CU, 0.0))
            .is_empty()
    );
}

#[test]
fn hit_follows_updates() {
    let mut board = empty_board();
    let t = track(&mut board, 1, pt(0.0, 0.0), pt(10.0, 0.0), PcbLayerId::F_CU);
    let mut inspector = Inspector::new(&board, NetSettings::default());
    let o = opts(every_layer(), PcbLayerId::F_CU, 0.0);
    if let Some(BoardItem::Track(track)) = board.item_mut(&t) {
        track.start = pt(0.0, 20.0);
        track.end = pt(10.0, 20.0);
    }
    inspector.update(&board, &lf_board::Flashing::default(), &[t]);
    assert!(inspector.hit_test(&board, pt(5.0, 0.0), &o).is_empty());
    assert_eq!(inspector.hit_test(&board, pt(5.0, 20.0), &o), vec![t]);

    let added = track(
        &mut board,
        2,
        pt(5.0, 15.0),
        pt(5.0, 25.0),
        PcbLayerId::F_CU,
    );
    inspector.update(&board, &lf_board::Flashing::default(), &[added]);
    assert_eq!(
        inspector.hit_test(&board, pt(5.0, 20.0), &o),
        vec![t, added]
    );

    board.remove_item(&t);
    inspector.update(&board, &lf_board::Flashing::default(), &[t]);
    assert_eq!(inspector.hit_test(&board, pt(5.0, 20.0), &o), vec![added]);
}

const TEXT_BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (5 "F.SilkS" user))
  (gr_text "${LONG}" (at 10 10) (layer "F.SilkS") (uuid "00000000-0000-0000-0000-000000000009")
    (effects (font (size 1 1) (thickness 0.15)))))
"#;

#[test]
fn hit_uses_project_text_variables() {
    let board = lf_pcb_io::read_board(TEXT_BOARD).expect("the test board reads");
    let text = board
        .children
        .iter()
        .find_map(|c| match c {
            BoardChild::Item(i) => Some(*i),
            _ => None,
        })
        .expect("the board has its text");
    let mut inspector = Inspector::new(&board, NetSettings::default());
    let o = opts(every_layer(), PcbLayerId::F_CU, 0.0);
    // `${LONG}` unresolved is seven characters, a few millimetres either side of (10, 10).
    let far = pt(28.0, 10.0);
    assert_eq!(inspector.hit_test(&board, pt(10.0, 10.0), &o), vec![text]);
    assert!(inspector.hit_test(&board, far, &o).is_empty());
    let vars = [("LONG".to_string(), "X".repeat(40))].into_iter().collect();
    inspector.set_text_variables(&board, vars);
    assert_eq!(inspector.hit_test(&board, far, &o), vec![text]);
}

const ZONE_BOARD: &str = r#"(kicad_pcb (version 20241229) (generator "pcbnew") (generator_version "9.0")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal))
  (net 0 "")
  (zone (net 0) (net_name "") (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000007")
    (hatch edge 0.5) (connect_pads (clearance 0)) (min_thickness 0.25)
    (filled_areas_thickness no) (fill yes (thermal_gap 0.5) (thermal_bridge_width 0.5))
    (polygon (pts (xy 0 0) (xy 10 0) (xy 10 10) (xy 0 10)))
    (filled_polygon (layer "F.Cu") (pts (xy 1 1) (xy 9 1) (xy 9 9) (xy 1 9)))))
"#;

#[test]
fn hit_zone_edge_and_fill() {
    let board = lf_pcb_io::read_board(ZONE_BOARD).expect("the test board reads");
    let zone = board
        .children
        .iter()
        .find_map(|c| match c {
            BoardChild::Item(i) if matches!(board.item(i), Some(BoardItem::Zone(_))) => Some(*i),
            _ => None,
        })
        .expect("the board has its zone");
    let inspector = Inspector::new(&board, NetSettings::default());
    let o = opts(every_layer(), PcbLayerId::F_CU, 0.0);
    // Inside the fill.
    assert_eq!(inspector.hit_test(&board, pt(5.0, 5.0), &o), vec![zone]);
    // Inside the outline but outside the fill, 0.5 mm from the edge.
    assert!(inspector.hit_test(&board, pt(0.5, 5.0), &o).is_empty());
    let near = opts(every_layer(), PcbLayerId::F_CU, 0.6);
    assert_eq!(inspector.hit_test(&board, pt(0.5, 5.0), &near), vec![zone]);
    // A corner answers from twice the accuracy: 0.6 mm diagonally out, with 0.4 mm.
    let corner = opts(every_layer(), PcbLayerId::F_CU, 0.4);
    assert_eq!(
        inspector.hit_test(
            &board,
            pt(10.0 + 0.6 / 2f64.sqrt(), 10.0 + 0.6 / 2f64.sqrt()),
            &corner
        ),
        vec![zone]
    );
    // With its layer hidden, neither its fill nor its outline answers.
    let only_back: BTreeSet<_> = [PcbLayerId::B_CU].into_iter().collect();
    assert!(
        inspector
            .hit_test(
                &board,
                pt(5.0, 5.0),
                &opts(only_back.clone(), PcbLayerId::F_CU, 0.0)
            )
            .is_empty()
    );
    assert!(
        inspector
            .hit_test(
                &board,
                pt(0.5, 5.0),
                &opts(only_back, PcbLayerId::F_CU, 0.6)
            )
            .is_empty()
    );
}

#[test]
fn hit_follows_a_moved_footprint() {
    let mut board = lf_pcb_io::read_board(FOOTPRINT_BOARD).expect("the test board reads");
    let (fp, pad) = first_footprint(&board);
    let mut inspector = Inspector::new(&board, NetSettings::default());
    let o = opts(every_layer(), PcbLayerId::F_CU, 0.0);
    if let Some(BoardItem::Footprint(footprint)) = board.item_mut(&fp) {
        footprint.transform.translate = pt(50.0, 30.0);
    }
    // The footprint's ID covers its children.
    inspector.update(&board, &lf_board::Flashing::default(), &[fp]);
    assert!(inspector.hit_test(&board, pt(21.0, 30.0), &o).is_empty());
    assert_eq!(
        inspector.hit_test(&board, pt(51.0, 30.0), &o),
        vec![pad, fp]
    );
    // So does a child's ID: the pad moves within the footprint and the footprint's hull with it.
    if let Some(BoardItem::Pad(p)) = board.item_mut(&pad) {
        p.lib_pos = pt(-3.0, 0.0);
    }
    inspector.update(&board, &lf_board::Flashing::default(), &[pad]);
    assert_eq!(
        inspector.hit_test(&board, pt(47.0, 30.0), &o),
        vec![pad, fp]
    );
    assert!(inspector.hit_test(&board, pt(51.0, 30.0), &o).is_empty());
}

#[test]
fn hit_restricted_to_kinds() {
    let board = lf_pcb_io::read_board(FOOTPRINT_BOARD).expect("the test board reads");
    let (fp, pad) = first_footprint(&board);
    let inspector = Inspector::new(&board, NetSettings::default());
    let o = opts(every_layer(), PcbLayerId::F_CU, 0.0);
    let at = pt(21.0, 30.0);
    let ids = |kinds: &[&str]| {
        inspector
            .hits_of_kinds(&board, at, &o, Some(kinds))
            .into_iter()
            .map(|h| h.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(ids(&["footprint"]), vec![fp]);
    assert_eq!(ids(&["pad"]), vec![pad]);
    assert!(ids(&["track"]).is_empty());
}

/// `PCB_DIMENSION_BASE::HitTest`: a dimension answers on its lines as well as its text.
#[test]
fn hit_dimension_lines() {
    let mut board = empty_board();
    let mut dim = lf_board::Dimension::new(lf_board::DimensionKind::Center);
    dim.start = pt(10.0, 10.0);
    dim.end = pt(10.0, 12.0);
    dim.line_thickness = mm_to_iu(0.1);
    board
        .add_item(id(1), BoardItem::Dimension(Box::new(dim)))
        .unwrap();
    let inspector = Inspector::new(&board, NetSettings::default());
    let at = |x, y| {
        inspector.hit_test(
            &board,
            pt(x, y),
            &opts(every_layer(), PcbLayerId::DWGS_USER, 0.0),
        )
    };
    // On an arm of the centre mark, away from its centre where the empty text sits.
    assert_eq!(at(10.0, 11.5), vec![id(1)]);
    assert_eq!(at(10.04, 8.5), vec![id(1)]);
    assert!(at(10.5, 11.5).is_empty());
}

/// A drill map answers on the edges of the board outline it draws, moved by its offset, and
/// follows the outline when Edge.Cuts change.
#[test]
fn hit_drill_map_on_its_outline() {
    let mut board = empty_board();
    let edge = |x1: f64| {
        let mut shape = lf_board::Shape {
            kind: lf_board::ShapeKind::Rectangle,
            start: pt(0.0, 0.0),
            end: pt(x1, 10.0),
            layer: PcbLayerId::EDGE_CUTS,
            ..lf_board::Shape::default()
        };
        shape.stroke.width = mm_to_iu(0.1);
        BoardItem::Shape(Box::new(shape))
    };
    board.add_item(id(1), edge(20.0)).unwrap();
    let map = lf_board::DrillMap {
        layer: PcbLayerId::DWGS_USER,
        offset: pt(100.0, 0.0),
        ..lf_board::DrillMap::default()
    };
    board
        .add_item(id(2), BoardItem::DrillMap(Box::new(map)))
        .unwrap();
    let mut inspector = Inspector::new(&board, NetSettings::default());
    let at = |inspector: &Inspector, board: &Board, x: f64| {
        inspector.hit_test(
            board,
            pt(x, 5.0),
            &opts(every_layer(), PcbLayerId::F_CU, 0.01),
        )
    };
    // The outline's right edge, moved 100 mm, and its middle, which isn't hit.
    assert_eq!(at(&inspector, &board, 120.0), vec![id(2)]);
    assert!(at(&inspector, &board, 110.0).is_empty());
    board.replace_item(&id(1), edge(30.0)).unwrap();
    inspector.update(&board, &lf_board::Flashing::default(), &[id(1)]);
    assert!(at(&inspector, &board, 120.0).is_empty());
    assert_eq!(at(&inspector, &board, 130.0), vec![id(2)]);
}

/// A four-layer board with a through via at the origin that removes its unused inner layers,
/// and a track of its net on In1.Cu that ends on it.
const UNUSED_LAYERS: &str = r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.0")
  (layers (0 "F.Cu" signal) (4 "In1.Cu" signal) (6 "In2.Cu" signal) (2 "B.Cu" signal))
  (via (at 0 0) (size 0.6) (drill 0.3) (layers "F.Cu" "B.Cu")
    (remove_unused_layers yes) (keep_end_layers yes) (net "A")
    (uuid "00000000-0000-0000-0000-000000000001"))
  (segment (start 0 0) (end 5 0) (width 0.2) (layer "In1.Cu") (net "A")
    (uuid "00000000-0000-0000-0000-000000000002")))
"#;

#[test]
fn a_via_without_copper_is_not_hit_on_that_layer() {
    let board = lf_pcb_io::read_board(UNUSED_LAYERS).expect("the test board reads");
    let c = lf_connectivity::Connectivity::build(&board);
    let inspector = Inspector::with_text_variables(
        &board,
        c.flashing(),
        NetSettings::default(),
        Default::default(),
    );
    let via = Kiid::parse("00000000-0000-0000-0000-000000000001").unwrap();
    let in2 = PcbLayerId(6);
    // A point on the via's ring, left of the track.
    let at = pt(-0.25, 0.0);
    let only = |layer: PcbLayerId| opts(BTreeSet::from([layer]), layer, 0.0);
    assert!(inspector.hit_test(&board, at, &only(in2)).is_empty());
    assert_eq!(
        inspector.hit_test(&board, at, &only(PcbLayerId::IN1_CU)),
        [via]
    );
    // With every layer shown, In2.Cu active, the via is on another layer than the active one.
    let hits = inspector.hits(&board, at, &opts(every_layer(), in2, 0.0));
    assert_eq!(hits.len(), 1);
    assert!(!hits[0].on_active_layer);
}

#[test]
fn an_unplated_hole_as_big_as_its_pad_is_on_its_copper_layers() {
    let board = lf_pcb_io::read_board(
        r#"(kicad_pcb (version 20260206) (generator "pcbnew") (generator_version "10.0")
  (layers (0 "F.Cu" signal) (2 "B.Cu" signal) (1 "F.Mask" user) (3 "B.Mask" user))
  (footprint "Test:H" (layer "F.Cu") (uuid "00000000-0000-0000-0000-000000000010") (at 0 0)
    (pad "" np_thru_hole circle (at 0 0) (size 3 3) (drill 3) (layers "*.Cu" "*.Mask")
      (uuid "00000000-0000-0000-0000-000000000012"))))"#,
    )
    .expect("the test board reads");
    let c = lf_connectivity::Connectivity::build(&board);
    let inspector = Inspector::with_text_variables(
        &board,
        c.flashing(),
        NetSettings::default(),
        Default::default(),
    );
    let hole = Kiid::parse("00000000-0000-0000-0000-000000000012").unwrap();
    let only_f_cu = opts(BTreeSet::from([PcbLayerId::F_CU]), PcbLayerId::F_CU, 0.0);
    let hits = inspector.hits(&board, pt(1.0, 0.0), &only_f_cu);
    assert_eq!(hits[0].id, hole);
    assert!(hits[0].on_active_layer);
}

#[test]
fn a_via_is_hit_on_a_layer_once_a_track_brings_its_copper() {
    let mut board = lf_pcb_io::read_board(
        &UNUSED_LAYERS.replace("(start 0 0) (end 5 0)", "(start 0 10) (end 5 10)"),
    )
    .expect("the test board reads");
    let mut c = lf_connectivity::Connectivity::build(&board);
    let mut inspector = Inspector::with_text_variables(
        &board,
        c.flashing(),
        NetSettings::default(),
        Default::default(),
    );
    let via = Kiid::parse("00000000-0000-0000-0000-000000000001").unwrap();
    let track = Kiid::parse("00000000-0000-0000-0000-000000000002").unwrap();
    let in1 = opts(
        BTreeSet::from([PcbLayerId::IN1_CU]),
        PcbLayerId::IN1_CU,
        0.0,
    );
    let at = pt(-0.25, 0.0);
    assert!(inspector.hit_test(&board, at, &in1).is_empty());

    board.move_items(&[track], pt(0.0, -10.0)).unwrap();
    c.update(&board, &[track]);
    let mut ids = vec![track];
    ids.extend(c.take_flash_changes());
    inspector.update(&board, c.flashing(), &ids);
    assert_eq!(inspector.hit_test(&board, at, &in1), [via]);
}
