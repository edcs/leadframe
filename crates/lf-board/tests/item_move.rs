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

fn generator(kind: GeneratorKind, points: &[(&str, Vector2I)], chains: &[&str]) -> Generator {
    let mut props = std::collections::BTreeMap::new();
    for (name, p) in points {
        props.insert(name.to_string(), GeneratorValue::Point(*p));
    }
    for name in chains {
        props.insert(
            name.to_string(),
            GeneratorValue::Chain(ShapeLineChain::from_points(
                vec![
                    Vector2I::new(0, 0),
                    Vector2I::new(4_000, 0),
                    Vector2I::new(4_000, 4_000),
                ],
                false,
            )),
        );
    }
    Generator::from_file(kind, PcbLayerId::F_CU, &props, None)
}

fn square(at: i32) -> ShapePolySet {
    let mut p = ShapePolySet::new();
    p.add_outline(ShapeLineChain::from_points(
        vec![
            Vector2I::new(at, at),
            Vector2I::new(at + 500, at),
            Vector2I::new(at + 500, at + 500),
        ],
        true,
    ));
    p
}

/// A footprint child as the committed move leaves it: library values stay, the glyphs cached
/// for the old placement go, a text's library angle is stored again as an orientation, a zone
/// loses its fill, and a reference image (which keeps a board position) moves.
fn expected_child(before: &BoardItem) -> BoardItem {
    use lf_board::eda_text::orientation;
    let mut item = before.clone();
    match &mut item {
        BoardItem::Field(f) => {
            f.text.text.attributes.angle = orientation(f.text.text.attributes.angle);
            f.text.text.render_cache = None;
        }
        BoardItem::Text(t) => {
            t.text.attributes.angle = orientation(t.text.attributes.angle);
            t.text.render_cache = None;
        }
        BoardItem::TextBox(t) => t.text.render_cache = None,
        BoardItem::Table(t) => t
            .cells
            .iter_mut()
            .for_each(|c| c.text_box.text.render_cache = None),
        BoardItem::Dimension(d) => {
            d.text.text.attributes.angle = orientation(d.text.text.attributes.angle);
            d.text.text.render_cache = None;
        }
        BoardItem::Zone(z) => {
            for fill in z.filled.values_mut() {
                *fill = ShapePolySet::new();
            }
            z.islands.clear();
            z.is_filled = false;
        }
        BoardItem::ReferenceImage(i) => shift(&mut i.pos),
        _ => {}
    }
    item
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

    // Shapes, a text in an outline font and generators the kitchen sink lacks.
    let bezier = Shape {
        kind: ShapeKind::Bezier,
        start: Vector2I::new(0, 0),
        bezier_c1: Vector2I::new(1_000, 3_000),
        bezier_c2: Vector2I::new(4_000, 3_000),
        end: Vector2I::new(5_000, 0),
        ..Shape::default()
    };
    let mut ellipse = Shape {
        kind: ShapeKind::EllipseArc,
        start: Vector2I::new(7, 8),
        end: Vector2I::new(9, 10),
        ..Shape::default()
    };
    ellipse.ellipse.center = Vector2I::new(20_000, 30_000);
    ellipse.ellipse.major_radius = 5_000;
    ellipse.ellipse.minor_radius = 2_000;
    let mut text = lf_board::Text::default();
    text.text.text = "Hi".into();
    text.text.pos = Vector2I::new(3_000, 4_000);
    text.text.render_cache = Some(lf_board::RenderCache {
        text: "Hi".into(),
        angle: lf_geom::EdaAngle::ANGLE_0,
        glyphs: vec![square(0), square(1_000)],
    });
    board
        .add_item(key(7), BoardItem::Shape(Box::new(bezier)))
        .unwrap();
    board
        .add_item(key(8), BoardItem::Shape(Box::new(ellipse)))
        .unwrap();
    board
        .add_item(key(9), BoardItem::Text(Box::new(text)))
        .unwrap();
    // A via stack takes its member along; a via stitching area leaves its vias to its next
    // update. Both members are arena items only, so only their generators name them.
    board
        .add_owned_item(key(30), BoardItem::Track(track(70_000)))
        .unwrap();
    board
        .add_owned_item(key(31), BoardItem::Track(track(80_000)))
        .unwrap();
    let mut stack = generator(
        GeneratorKind::ViaStack,
        &[("origin", Vector2I::new(1, 2))],
        &["hops"],
    );
    stack.members = vec![key(30)];
    let mut stitch = generator(
        GeneratorKind::ViaStitch,
        &[("origin", Vector2I::new(3, 4))],
        &["outline"],
    );
    stitch.members = vec![key(31)];
    board
        .add_item(key(32), BoardItem::Generator(Box::new(stack)))
        .unwrap();
    board
        .add_item(key(33), BoardItem::Generator(Box::new(stitch)))
        .unwrap();

    let before = board.clone();
    let ids = top_level(&board);
    board.move_items(&ids, OFFSET).unwrap();

    assert_eq!(
        board.item(&key(30)),
        Some(&expected(before.item(&key(30)).unwrap())),
        "the via stack's member"
    );
    assert_eq!(
        board.item(&key(31)),
        before.item(&key(31)),
        "the via stitching area's member"
    );
    for (n, what) in [(7, "bezier"), (8, "ellipse arc"), (9, "outline text")] {
        assert_eq!(
            board.item(&key(n)),
            Some(&expected(before.item(&key(n)).unwrap())),
            "{what}"
        );
    }

    let mut kinds = BTreeSet::new();
    for id in &ids {
        let (old, new) = (before.item(id).unwrap(), board.item(id).unwrap());
        kinds.insert(format!("{:?}", old.type_()));
        match (old, new) {
            (BoardItem::Footprint(a), BoardItem::Footprint(b)) => {
                assert_eq!(b.transform.translate, a.transform.translate + OFFSET);
                assert_eq!(b.transform.rotate, a.transform.rotate);
                let mut moved = a.clone();
                moved.transform.translate = moved.transform.translate + OFFSET;
                assert_eq!(b, &moved, "footprint {id}");
                // Every child, in full.
                for child in Board::referenced_ids(old) {
                    let was = before.item(&child).unwrap();
                    assert_eq!(
                        board.item(&child),
                        Some(&expected_child(was)),
                        "{:?} {child} of footprint {id}",
                        was.type_()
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

/// A footprint holding a raw dimension refuses to move, and a selection that holds it moves
/// nothing, not even the items named before it.
#[test]
fn a_refused_footprint_leaves_the_whole_selection_unmoved() {
    let mut board = kitchen_sink();
    board.add_item(key(40), BoardItem::Track(track(0))).unwrap();
    let fp = top_level(&board)
        .into_iter()
        .find(|id| matches!(board.item(id), Some(BoardItem::Footprint(_))))
        .unwrap();
    let Some(BoardItem::Footprint(f)) = board.item_mut(&fp) else {
        panic!()
    };
    f.raw
        .push((0, lf_sexpr::parse("(dimension (width 0.15))").unwrap()));
    let before = board.clone();
    assert_eq!(
        board.move_items(&[key(40), fp], OFFSET),
        Err(BoardError::UntypedFootprintChild {
            footprint: fp,
            kind: "dimension".into()
        })
    );
    assert_eq!(board, before);
}

/// The copies a drag draws are the items a committed move leaves: a footprint with all its
/// children (its zone unfilled) and the members of nested groups.
#[test]
fn moved_copies_are_what_the_move_leaves() {
    let mut board = kitchen_sink();
    // Give a footprint with pads and a text a filled zone too.
    let fp = top_level(&board)
        .into_iter()
        .find(|id| match board.item(id) {
            Some(BoardItem::Footprint(f)) => !f.pads.is_empty() && !f.fields.is_empty(),
            _ => false,
        })
        .unwrap();
    let mut zone = lf_board::Zone::default();
    zone.set_layer_set(lf_board::LayerSet::from_layers(&[PcbLayerId::F_CU]));
    zone.outline = square(0);
    zone.is_filled = true;
    zone.set_filled_polys_list(PcbLayerId::F_CU, square(100));
    board
        .add_owned_item(key(50), BoardItem::Zone(Box::new(zone)))
        .unwrap();
    if let Some(BoardItem::Footprint(f)) = board.item_mut(&fp) {
        f.zones.push(key(50));
    }
    board.add_item(key(51), BoardItem::Track(track(0))).unwrap();
    board
        .add_item(key(52), BoardItem::Track(track(9_000)))
        .unwrap();
    board
        .add_item(
            key(53),
            BoardItem::Group(Box::new(Group {
                members: vec![key(52), fp],
                ..Group::default()
            })),
        )
        .unwrap();
    board
        .add_item(
            key(54),
            BoardItem::Group(Box::new(Group {
                members: vec![key(51), key(53)],
                ..Group::default()
            })),
        )
        .unwrap();

    let before = board.clone();
    let copies = board.moved_copies(&[key(54)], OFFSET).unwrap();
    assert_eq!(board, before, "moved_copies changed the board");

    let mut moved = board.clone();
    moved.move_items(&[key(54)], OFFSET).unwrap();
    let copied: BTreeSet<ItemId> = copies.iter().map(|(id, _)| *id).collect();
    assert_eq!(copied.len(), copies.len(), "an item copied twice");
    for (id, item) in &copies {
        assert_eq!(moved.item(id), Some(item), "copy of {id}");
    }
    // Everything the move changed is copied, the footprint's children with it.
    for (id, item) in moved.items() {
        if before.item(id) != Some(item) {
            assert!(copied.contains(id), "{id} changed but wasn't copied");
        }
    }
    assert!(copied.contains(&key(50)) && copied.contains(&fp));
    for child in Board::referenced_ids(before.item(&fp).unwrap()) {
        assert!(copied.contains(&child), "child {child} missing");
    }
    let Some(BoardItem::Zone(z)) = moved.item(&key(50)) else {
        panic!()
    };
    assert!(!z.is_filled);
}
