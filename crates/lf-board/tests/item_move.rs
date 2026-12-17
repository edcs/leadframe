// Ported from KiCad: none (Leadframe's check of `Board::move_items` against each type's `Move`)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Moving board items by an offset, as each type's KiCad `Move` does.

#![cfg(not(target_arch = "wasm32"))]

use std::collections::BTreeSet;
use std::path::Path;

use lf_board::{
    Board, BoardChild, BoardError, BoardItem, Generator, GeneratorKind, GeneratorValue, Group,
    ItemId, Kiid, PcbLayerId, Point, Shape, ShapeKind, Target, Track,
};
use lf_geom::{ShapeLineChain, ShapePolySet, Vector2I};
use lf_pcb_io::read_board;

/// (1 mm, -2 mm).
const OFFSET: Vector2I = Vector2I {
    x: 1_000_000,
    y: -2_000_000,
};

fn kitchen_sink() -> Board {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    read_board(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn key(n: u8) -> ItemId {
    let mut b = [0xA5; 16];
    b[15] = n;
    Kiid::from_bytes(b)
}

fn top_level(board: &Board) -> Vec<ItemId> {
    board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) => Some(*id),
            BoardChild::Raw(_) => None,
        })
        .collect()
}

fn shift(p: &mut Vector2I) {
    p.x += OFFSET.x;
    p.y += OFFSET.y;
}

fn shift_chain(c: &mut ShapeLineChain) {
    c.points.iter_mut().for_each(shift);
    for arc in &mut c.arcs {
        shift(&mut arc.start);
        shift(&mut arc.mid);
        shift(&mut arc.end);
    }
}

fn shift_poly(p: &mut ShapePolySet) {
    p.polys.iter_mut().flatten().for_each(shift_chain);
}

/// `EDA_SHAPE::move`: what each kind of shape shifts.
fn shift_shape(s: &mut Shape) {
    match s.kind {
        ShapeKind::Arc => {
            shift(&mut s.arc_mid);
            shift(&mut s.start);
            shift(&mut s.end);
        }
        ShapeKind::Segment | ShapeKind::Rectangle | ShapeKind::Circle => {
            shift(&mut s.start);
            shift(&mut s.end);
        }
        ShapeKind::Poly => shift_poly(&mut s.poly),
        ShapeKind::Bezier => {
            shift(&mut s.start);
            shift(&mut s.end);
            shift(&mut s.bezier_c1);
            shift(&mut s.bezier_c2);
        }
        ShapeKind::Ellipse | ShapeKind::EllipseArc => {
            shift(&mut s.ellipse.center);
            shift(&mut s.start);
            shift(&mut s.end);
        }
    }
}

/// `EDA_TEXT::Offset`: the position and any cached glyph outlines.
fn shift_text(t: &mut lf_board::EdaText) {
    shift(&mut t.pos);
    if let Some(cache) = &mut t.render_cache {
        cache.glyphs.iter_mut().for_each(shift_poly);
    }
}

fn shift_text_box(t: &mut lf_board::TextBox) {
    shift_shape(&mut t.shape);
    shift_text(&mut t.text);
}

fn shift_point_prop(g: &mut Generator, name: &str) {
    if let Some(GeneratorValue::Point(p)) = g.properties.get_mut(name) {
        shift(p);
    }
}

fn shift_chain_prop(g: &mut Generator, name: &str) {
    if let Some(GeneratorValue::Chain(c)) = g.properties.get_mut(name) {
        shift_chain(c);
    }
}

/// The item as each type's `Move` leaves it, for every type but a footprint (whose children
/// are other arena items) and a group (which has nothing of its own).
fn expected(before: &BoardItem) -> BoardItem {
    let mut item = before.clone();
    match &mut item {
        BoardItem::Track(t) => {
            shift(&mut t.start);
            shift(&mut t.end);
        }
        BoardItem::Arc(a) => {
            shift(&mut a.track.start);
            shift(&mut a.mid);
            shift(&mut a.track.end);
        }
        BoardItem::Via(v) => shift(&mut v.position),
        BoardItem::Shape(s) => shift_shape(s),
        BoardItem::Text(t) => shift_text(&mut t.text),
        BoardItem::TextBox(t) => shift_text_box(t),
        BoardItem::Zone(z) => {
            shift_poly(&mut z.outline);
            z.filled.values_mut().for_each(shift_poly);
        }
        BoardItem::Point(p) => shift(&mut p.lib_pos),
        BoardItem::Target(t) => shift(&mut t.pos),
        BoardItem::Table(t) => t
            .cells
            .iter_mut()
            .for_each(|c| shift_text_box(&mut c.text_box)),
        BoardItem::DrillChart(c) => c
            .table
            .cells
            .iter_mut()
            .for_each(|c| shift_text_box(&mut c.text_box)),
        BoardItem::DrillMap(m) => shift(&mut m.offset),
        BoardItem::Barcode(b) => shift(&mut b.lib_pos),
        BoardItem::ReferenceImage(i) => shift(&mut i.pos),
        BoardItem::Dimension(d) => {
            shift_text(&mut d.text.text);
            shift(&mut d.start);
            shift(&mut d.end);
        }
        BoardItem::Generator(g) => match g.kind {
            GeneratorKind::TuningPattern => {
                shift_point_prop(g, "origin");
                shift_point_prop(g, "end");
                shift_chain_prop(g, "base_line");
                shift_chain_prop(g, "base_line_coupled");
            }
            GeneratorKind::ViaStack => {
                shift_point_prop(g, "origin");
                shift_chain_prop(g, "hops");
            }
            GeneratorKind::ViaStitch => {
                shift_point_prop(g, "origin");
                shift_chain_prop(g, "outline");
            }
        },
        BoardItem::Group(_) | BoardItem::Constraint(_) => {}
        BoardItem::Footprint(_) | BoardItem::Pad(_) | BoardItem::Field(_) => {
            unreachable!("checked on their own")
        }
    }
    item
}

/// A tuning pattern with an origin, an end and a base line, for the kinds the kitchen sink
/// lacks.
fn tuning_pattern(members: Vec<ItemId>) -> Generator {
    let mut props = std::collections::BTreeMap::new();
    props.insert(
        "origin".to_string(),
        GeneratorValue::Point(Vector2I::new(1_000, 2_000)),
    );
    props.insert(
        "end".to_string(),
        GeneratorValue::Point(Vector2I::new(9_000, 2_000)),
    );
    props.insert(
        "base_line".to_string(),
        GeneratorValue::Chain(ShapeLineChain::from_points(
            vec![Vector2I::new(1_000, 2_000), Vector2I::new(9_000, 2_000)],
            false,
        )),
    );
    let mut g = Generator::from_file(GeneratorKind::TuningPattern, PcbLayerId::F_CU, &props, None);
    g.members = members;
    g
}

fn track(x: i32) -> Track {
    Track {
        start: Vector2I::new(x, 0),
        end: Vector2I::new(x + 1_000, 0),
        ..Track::default()
    }
}

#[test]
fn every_item_kind_moves_by_offset() {
    let mut board = kitchen_sink();
    // The kinds the kitchen sink has no top-level item of.
    board
        .add_item(
            key(1),
            BoardItem::Target(Box::new(Target {
                pos: Vector2I::new(5_000, 6_000),
                ..Target::default()
            })),
        )
        .unwrap();
    board
        .add_item(
            key(2),
            BoardItem::Point(Box::new(Point {
                lib_pos: Vector2I::new(-5_000, 7_000),
                ..Point::default()
            })),
        )
        .unwrap();
    board.add_item(key(3), BoardItem::Track(track(0))).unwrap();
    board
        .add_item(
            key(4),
            BoardItem::Generator(Box::new(tuning_pattern(vec![key(3)]))),
        )
        .unwrap();
    board
        .add_item(key(5), BoardItem::Track(track(50_000)))
        .unwrap();
    board
        .add_item(
            key(6),
            BoardItem::Group(Box::new(Group {
                members: vec![key(5)],
                ..Group::default()
            })),
        )
        .unwrap();

    let before = board.clone();
    let ids = top_level(&board);
    board.move_items(&ids, OFFSET).unwrap();

    let mut kinds = BTreeSet::new();
    for id in &ids {
        let (old, new) = (before.item(id).unwrap(), board.item(id).unwrap());
        kinds.insert(format!("{:?}", old.type_()));
        match (old, new) {
            (BoardItem::Footprint(a), BoardItem::Footprint(b)) => {
                assert_eq!(b.transform.translate, a.transform.translate + OFFSET);
                assert_eq!(b.transform.rotate, a.transform.rotate);
                // Each pad keeps its library position, so it lands offset on the board.
                for pad in &a.pads {
                    let (Some(BoardItem::Pad(p0)), Some(BoardItem::Pad(p1))) =
                        (before.item(pad), board.item(pad))
                    else {
                        panic!("pad {pad} missing")
                    };
                    assert_eq!(p1.lib_pos, p0.lib_pos);
                    assert_eq!(
                        b.transform.apply(p1.lib_pos),
                        a.transform.apply(p0.lib_pos) + OFFSET
                    );
                }
            }
            _ => assert_eq!(new, &expected(old), "{:?} {id}", old.type_()),
        }
    }
    for kind in [
        "PcbFootprintT",
        "PcbTraceT",
        "PcbArcT",
        "PcbViaT",
        "PcbShapeT",
        "PcbTextT",
        "PcbTextboxT",
        "PcbZoneT",
        "PcbTableT",
        "PcbTargetT",
        "PcbPointT",
        "PcbGroupT",
        "PcbGeneratorT",
        "PcbBarcodeT",
        "PcbReferenceImageT",
        "PcbDrillChartT",
        "PcbDrillMapT",
    ] {
        assert!(kinds.contains(kind), "no {kind} on the board: {kinds:?}");
    }
    assert!(
        kinds.iter().any(|k| k.starts_with("PcbDim")),
        "no dimension: {kinds:?}"
    );
}

#[test]
fn zone_fills_move_with_zone() {
    let mut board = kitchen_sink();
    let (id, before) = board
        .items()
        .find_map(|(id, item)| match item {
            BoardItem::Zone(z) if z.filled.values().any(|f| !f.is_empty()) => {
                Some((*id, (**z).clone()))
            }
            _ => None,
        })
        .expect("a filled zone");
    assert!(
        top_level(&board).contains(&id),
        "the filled zone is a footprint's"
    );
    board.move_items(&[id], OFFSET).unwrap();
    let Some(BoardItem::Zone(after)) = board.item(&id) else {
        panic!()
    };
    assert_eq!(after.is_filled, before.is_filled);
    assert_eq!(after.filled.len(), before.filled.len());
    for (layer, fill) in &before.filled {
        let mut want = fill.clone();
        shift_poly(&mut want);
        assert_eq!(after.filled[layer], want, "fill on {layer:?}");
    }
}

#[test]
fn group_moves_members_once() {
    let mut board = kitchen_sink();
    board.add_item(key(10), BoardItem::Track(track(0))).unwrap();
    board
        .add_item(key(11), BoardItem::Track(track(10_000)))
        .unwrap();
    board
        .add_item(key(12), BoardItem::Track(track(20_000)))
        .unwrap();
    // The inner group holds 11 and 12; the outer holds 10, 11 and the inner group.
    let inner = Group {
        members: vec![key(11), key(12)],
        ..Group::default()
    };
    board
        .add_item(key(13), BoardItem::Group(Box::new(inner)))
        .unwrap();
    let outer = Group {
        members: vec![key(10), key(11), key(13)],
        ..Group::default()
    };
    board
        .add_item(key(14), BoardItem::Group(Box::new(outer)))
        .unwrap();
    // A footprint in the group moves with it as well.
    let fp = top_level(&board)
        .into_iter()
        .find(|id| matches!(board.item(id), Some(BoardItem::Footprint(_))))
        .unwrap();
    if let Some(BoardItem::Group(g)) = board.item_mut(&key(13)) {
        g.members.push(fp);
    }
    let before = board.clone();

    // The outer group, a member listed again directly, and the inner group again.
    board
        .move_items(&[key(14), key(12), key(13), key(14)], OFFSET)
        .unwrap();

    for n in [10, 11, 12] {
        assert_eq!(
            board.item(&key(n)),
            Some(&expected(before.item(&key(n)).unwrap())),
            "track {n}"
        );
    }
    let (Some(BoardItem::Footprint(a)), Some(BoardItem::Footprint(b))) =
        (before.item(&fp), board.item(&fp))
    else {
        panic!()
    };
    assert_eq!(b.transform.translate, a.transform.translate + OFFSET);
    // Nothing outside the groups moved.
    for id in top_level(&board) {
        if [key(10), key(11), key(12), key(13), key(14), fp].contains(&id) {
            continue;
        }
        assert_eq!(board.item(&id), before.item(&id), "{id} moved");
    }
}

#[test]
fn move_out_of_range_refused() {
    let mut board = kitchen_sink();
    // A track a hair inside the right-hand edge of the range: the move would carry it past.
    let edge = Track {
        start: Vector2I::new(i32::MAX - 10, 0),
        end: Vector2I::new(i32::MAX - 20, 0),
        ..Track::default()
    };
    board.add_item(key(20), BoardItem::Track(edge)).unwrap();
    let ids = top_level(&board);
    let before = board.clone();
    let err = board.move_items(&ids, OFFSET).unwrap_err();
    assert!(
        matches!(err, BoardError::MoveOutOfRange(id) if id == key(20)),
        "{err:?}"
    );
    assert_eq!(board, before);

    // A footprint carried off the bottom edge is refused the same way, with nothing moved.
    let fp = ids
        .iter()
        .copied()
        .find(|id| matches!(board.item(id), Some(BoardItem::Footprint(_))))
        .unwrap();
    board.remove_item(&key(20));
    let before = board.clone();
    let far = Vector2I::new(0, i32::MAX - 1);
    assert!(board.move_items(&ids[..ids.len() - 1], far).is_err());
    assert_eq!(board, before);
    assert!(board.move_items(&[fp], far).is_err());
    assert_eq!(board, before);
}

#[test]
fn footprint_child_moves_only_with_its_footprint() {
    let mut board = kitchen_sink();
    let (fp, pad) = board
        .items()
        .find_map(|(id, item)| match item {
            BoardItem::Footprint(f) if !f.pads.is_empty() => Some((*id, f.pads[0])),
            _ => None,
        })
        .unwrap();
    let before = board.clone();
    assert_eq!(
        board.move_items(&[pad], OFFSET),
        Err(BoardError::InFootprint {
            item: pad,
            footprint: fp
        })
    );
    assert_eq!(board, before);
}
