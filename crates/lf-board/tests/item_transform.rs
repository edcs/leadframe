// Ported from KiCad: qa/tests/pcbnew/test_board_item.cpp (Move, Rotate, FlipLeftRight, FlipUpDown, TableFlipSwapsTheChosenAxis, TableFlipTiltsTheWayEverythingElseDoes, TextBoxBoundingBoxFollowsItsRotation, Issue23234_CustomPadstackFlip), qa/tests/pcbnew/test_group_mirror.cpp (GroupWithFootprintIsLeftIntact, GroupWithoutFootprintStillMirrors, GroupWithDimensionStillMirrors) @ 717864d
// Deliberate differences: the items go through `Board::move_items`, `rotate_items` and `flip_items`, which take keys, rather than each item's own method. KiCad's identity checks compare positions and bounding boxes; these compare the whole item, less a text box's own text position, which nothing draws or writes. A reference image's pixels are compared, not its bytes: a flip writes them again as KiCad's save does. The corpus checks compare the saved text of whole boards after one settling round of the transform.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Turning, flipping and mirroring board items, as each type's KiCad `Rotate`, `Flip` and
//! `Mirror` do.

#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;

use lf_board::bitmap_mirror::Bitmap;
use lf_board::{
    Barcode, Board, BoardChild, BoardError, BoardItem, Dimension, DimensionKind, DrillChart,
    Footprint, Generator, GeneratorKind, GeneratorValue, Group, HorizAlign, ItemId, ItemTransform,
    Kiid, LayerSet, Pad, PadShape, Padstack, PadstackMode, PcbLayerId, Point, ReferenceImage,
    Shape, ShapeKind, Table, TableCell, Target, Text, TextBox, Track, Via, ViaType, Zone,
};
use lf_geom::{EdaAngle, FlipDirection, ShapeLineChain, ShapePolySet, Vector2I};
use lf_pcb_io::{read_board, write_board};

const MM: i32 = 1_000_000;

fn v(x: i32, y: i32) -> Vector2I {
    Vector2I::new(x, y)
}

fn key(n: u8) -> ItemId {
    let mut b = [0x5A; 16];
    b[15] = n;
    Kiid::from_bytes(b)
}

fn board() -> Board {
    let text = "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")
  (layers (0 \"F.Cu\" signal) (4 \"In1.Cu\" signal) (6 \"In2.Cu\" signal) (2 \"B.Cu\" signal) (5 \"F.SilkS\" user) (7 \"B.SilkS\" user)
    (9 \"F.Adhes\" user) (11 \"B.Adhes\" user) (13 \"F.Paste\" user) (15 \"B.Paste\" user)
    (1 \"F.Mask\" user) (3 \"B.Mask\" user) (17 \"Dwgs.User\" user) (19 \"Cmts.User\" user)
    (25 \"Edge.Cuts\" user) (27 \"Margin\" user) (31 \"F.CrtYd\" user) (29 \"B.CrtYd\" user)
    (35 \"F.Fab\" user) (33 \"B.Fab\" user)))";
    read_board(text).unwrap()
}

fn path(rel: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad")
        .join(rel)
}

fn read(rel: &str) -> Board {
    read_board(&std::fs::read_to_string(path(rel)).unwrap()).unwrap()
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

/// A 2 by 2 table of the given column widths and row heights at the origin, each cell holding
/// its grid name (`A1` is the top left): `makeTable` and the fixture's `PCB_TABLE_T`.
fn table_cells(table: &mut Table, cols: [i32; 2], rows: [i32; 2]) {
    table.col_count = 2;
    for ii in 0..2 {
        table.col_widths.insert(ii, cols[ii as usize]);
        table.row_heights.insert(ii, rows[ii as usize]);
    }
    let mut y = 0;
    for (row, height) in rows.iter().enumerate() {
        let mut x = 0;
        for (col, width) in cols.iter().enumerate() {
            let mut cell = TableCell::new(false);
            cell.text_box.shape.start = v(x, y);
            cell.text_box.shape.end = v(x + width, y + height);
            cell.text_box.text.text = format!("{}{}", char::from(b'A' + col as u8), row + 1);
            table.add_cell(cell);
            x += width;
        }
        y += height;
    }
}

fn table(cols: [i32; 2], rows: [i32; 2]) -> Table {
    let mut t = Table {
        layer: PcbLayerId::F_SILKS,
        ..Table::default()
    };
    table_cells(&mut t, cols, rows);
    t
}

fn square_zone() -> Zone {
    let mut zone = Zone::default();
    zone.set_layer_set(LayerSet::from_layers(&[PcbLayerId::F_CU]));
    let mut outline = ShapePolySet::new();
    outline.add_outline(ShapeLineChain::from_points(
        vec![
            v(-100 * MM, -50 * MM),
            v(-100 * MM, 50 * MM),
            v(100 * MM, 50 * MM),
            v(100 * MM, -50 * MM),
        ],
        true,
    ));
    zone.outline = outline;
    zone
}

/// One item of every kind `TEST_BOARD_ITEM_FIXTURE::Instantiate` makes that can be on the
/// board itself (not a pad or a field), keyed from 1; a group holds a text keyed 100.
fn every_kind() -> Vec<(&'static str, BoardItem)> {
    let barcode = Barcode {
        text: "XXXX".into(),
        ..Barcode::default()
    };
    let mut chart = DrillChart::default();
    table_cells(&mut chart.table, [20 * MM, 30 * MM], [5 * MM, 7 * MM]);
    let mut dims = Vec::new();
    for (name, kind) in [
        ("aligned dimension", DimensionKind::Aligned),
        ("leader", DimensionKind::Leader),
        ("centre mark", DimensionKind::Center),
        ("radial dimension", DimensionKind::Radial),
        ("orthogonal dimension", DimensionKind::Orthogonal),
    ] {
        let mut d = Dimension::new(kind);
        d.update(None);
        dims.push((name, BoardItem::Dimension(Box::new(d))));
    }
    let mut out = vec![
        ("shape", BoardItem::Shape(Box::default())),
        ("barcode", BoardItem::Barcode(Box::new(barcode))),
        ("text", BoardItem::Text(Box::default())),
        ("text box", BoardItem::TextBox(Box::default())),
        (
            "table",
            BoardItem::Table(Box::new(table([20 * MM, 30 * MM], [5 * MM, 7 * MM]))),
        ),
        (
            "reference image",
            BoardItem::ReferenceImage(Box::new(ReferenceImage {
                data: small_png(),
                ..ReferenceImage::default()
            })),
        ),
        ("track", BoardItem::Track(Track::default())),
        ("via", BoardItem::Via(Box::default())),
        ("arc", BoardItem::Arc(lf_board::Arc::default())),
        ("target", BoardItem::Target(Box::default())),
        ("point", BoardItem::Point(Box::default())),
        ("drill chart", BoardItem::DrillChart(Box::new(chart))),
        ("zone", BoardItem::Zone(Box::new(square_zone()))),
        (
            "group",
            BoardItem::Group(Box::new(Group {
                members: vec![key(100)],
                ..Group::default()
            })),
        ),
    ];
    out.extend(dims);
    out
}

/// A 3 by 2 RGBA PNG, every pixel different, as an encoder other than KiCad's writes it.
fn small_png() -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, 3, 2);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let pixels: Vec<u8> = (0..6u8)
        .flat_map(|i| [i * 40, 255 - i * 40, i, 200 + i])
        .collect();
    encoder
        .write_header()
        .unwrap()
        .write_image_data(&pixels)
        .unwrap();
    out
}

/// `IterateOverPositionsAndReferences`: positions and references on a 100 mm by 50 mm grid.
fn grid() -> Vec<Vector2I> {
    let mut out = Vec::new();
    for x in [-100 * MM, 0, 100 * MM] {
        for y in [-50 * MM, 0, 50 * MM] {
            out.push(v(x, y));
        }
    }
    out
}

/// Runs `check` on a board holding one item of each kind, put at each grid position, with each
/// grid reference.
fn for_every_kind_position_and_reference(
    check: impl Fn(&str, &mut Board, ItemId, Vector2I) -> Option<()>,
) {
    for (n, (name, item)) in every_kind().into_iter().enumerate() {
        let id = key(n as u8 + 1);
        for pos in grid() {
            for reference in grid() {
                let mut b = board();
                b.add_item(key(100), BoardItem::Text(Box::default()))
                    .unwrap();
                b.add_item(id, item.clone()).unwrap();
                b.move_items(&[id], pos).unwrap();
                let before = b.clone();
                if check(name, &mut b, id, reference).is_some() {
                    assert_eq!(
                        comparable(b.item(&id)),
                        comparable(before.item(&id)),
                        "{name} at {pos:?} about {reference:?}"
                    );
                    assert_eq!(b.item(&key(100)), before.item(&key(100)), "{name}'s member");
                }
            }
        }
    }
}

/// The item as the identity checks compare it: a text box's own text position, which nothing
/// draws or writes (`GetDrawPos` works the text's place out from the box), is left out, as
/// KiCad's flip leaves it where it was while `Move` shifts it; a reference image's pixels,
/// written as KiCad writes them, stand for its bytes.
fn comparable(item: Option<&BoardItem>) -> Option<BoardItem> {
    let mut item = item?.clone();
    let cells = match &mut item {
        BoardItem::ReferenceImage(image) => {
            let pixels = Bitmap::read(&image.data).unwrap();
            image.data = pixels.write_png();
            image.pixels = None;
            return Some(item);
        }
        BoardItem::TextBox(t) => {
            t.text.pos = Vector2I::default();
            return Some(item);
        }
        BoardItem::Table(t) => &mut t.cells,
        BoardItem::DrillChart(c) => &mut c.table.cells,
        _ => return Some(item),
    };
    for cell in cells {
        cell.text_box.text.pos = Vector2I::default();
    }
    Some(item)
}

/// `Move`: moving to a point and back is an identity.
#[test]
fn a_move_and_its_opposite_are_an_identity() {
    for_every_kind_position_and_reference(|_, b, id, r| {
        b.move_items(&[id], r).unwrap();
        b.move_items(&[id], v(-r.x, -r.y)).unwrap();
        Some(())
    });
}

/// `Rotate`: four same 90 degree rotations are an identity.
#[test]
fn four_quarter_turns_are_an_identity_for_every_kind() {
    for_every_kind_position_and_reference(|name, b, id, r| {
        for _ in 0..4 {
            b.rotate_items(&[id], r, EdaAngle(90.0))
                .unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        Some(())
    });
}

fn two_flips(direction: FlipDirection) {
    for_every_kind_position_and_reference(|name, b, id, r| {
        for _ in 0..2 {
            b.flip_items(&[id], r, direction)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
        }
        Some(())
    });
}

/// `FlipLeftRight`: two equivalent flips are an identity.
#[test]
fn two_left_right_flips_are_an_identity_for_every_kind() {
    two_flips(FlipDirection::LeftRight);
}

/// `FlipUpDown`: two equivalent flips are an identity.
#[test]
fn two_top_bottom_flips_are_an_identity_for_every_kind() {
    two_flips(FlipDirection::TopBottom);
}

/// `makeTable`: the table normalised, on the board, then turned about its position.
fn make_table(b: &mut Board, id: ItemId, cols: [i32; 2], rows: [i32; 2], degrees: f64) {
    let mut t = table(cols, rows);
    t.normalize();
    let at = t.position();
    b.add_item(id, BoardItem::Table(Box::new(t))).unwrap();
    if degrees != 0.0 {
        b.rotate_items(&[id], at, EdaAngle(degrees)).unwrap();
    }
}

fn table_of(b: &Board, id: ItemId) -> &Table {
    match b.item(&id) {
        Some(BoardItem::Table(t)) => t,
        other => panic!("not a table: {other:?}"),
    }
}

/// `TableFlipSwapsTheChosenAxis`: a left-right flip swaps the columns, a top-bottom flip the
/// rows.
#[test]
fn a_table_flip_swaps_the_chosen_axis() {
    let cols = [10 * MM, 10 * MM];
    let rows = [4 * MM, 4 * MM];
    // The text of the cell in a corner, found by where it ended up.
    let text_at = |t: &Table, right: bool, bottom: bool| {
        let (mut lo, mut hi) = (v(i32::MAX, i32::MAX), v(i32::MIN, i32::MIN));
        for c in &t.cells {
            for p in [c.text_box.shape.start, c.text_box.shape.end] {
                lo = v(lo.x.min(p.x), lo.y.min(p.y));
                hi = v(hi.x.max(p.x), hi.y.max(p.y));
            }
        }
        let mid = v(lo.x + (hi.x - lo.x) / 2, lo.y + (hi.y - lo.y) / 2);
        t.cells
            .iter()
            .find(|c| {
                let s = c.text_box.shape.start;
                let e = c.text_box.shape.end;
                let centre = v((s.x + e.x) / 2, (s.y + e.y) / 2);
                (centre.x > mid.x) == right && (centre.y > mid.y) == bottom
            })
            .map(|c| c.text_box.text.text.clone())
            .unwrap_or_default()
    };

    let mut b = board();
    make_table(&mut b, key(1), cols, rows, 0.0);
    b.flip_items(&[key(1)], v(0, 0), FlipDirection::LeftRight)
        .unwrap();
    let t = table_of(&b, key(1));
    assert_eq!(text_at(t, false, false), "B1");
    assert_eq!(text_at(t, true, false), "A1");
    assert_eq!(text_at(t, false, true), "B2");
    assert_eq!(text_at(t, true, true), "A2");

    let mut b = board();
    make_table(&mut b, key(1), cols, rows, 0.0);
    b.flip_items(&[key(1)], v(0, 0), FlipDirection::TopBottom)
        .unwrap();
    let t = table_of(&b, key(1));
    assert_eq!(text_at(t, false, false), "A2");
    assert_eq!(text_at(t, true, false), "B2");
    assert_eq!(text_at(t, false, true), "A1");
    assert_eq!(text_at(t, true, true), "B1");
}

/// `TableFlipTiltsTheWayEverythingElseDoes`: a turned table comes out of a flip at the
/// reflected angle (or that plus half a turn), and a second flip puts every cell back.
#[test]
fn a_table_flip_tilts_the_way_everything_else_does() {
    let cols = [10 * MM, 30 * MM];
    let rows = [4 * MM, 12 * MM];
    let point = v(100 * MM, 50 * MM);
    let same_line = |a: EdaAngle, b: EdaAngle| {
        let apart = (a.0 - b.0).abs() % 180.0;
        !(0.01..=179.99).contains(&apart)
    };
    for degrees in [30.0, 45.0] {
        for dir in [FlipDirection::LeftRight, FlipDirection::TopBottom] {
            let mut b = board();
            make_table(&mut b, key(1), cols, rows, degrees);
            let tilt = EdaAngle(degrees);
            let reflected = match dir {
                FlipDirection::LeftRight => EdaAngle::ANGLE_180 - tilt,
                FlipDirection::TopBottom => -tilt,
            };
            let before: Vec<Vector2I> = table_of(&b, key(1))
                .cells
                .iter()
                .map(|c| c.text_box.shape.start)
                .collect();
            b.flip_items(&[key(1)], point, dir).unwrap();
            let angle = table_of(&b, key(1)).cells[0].text_box.text_angle(None);
            assert!(
                same_line(angle, reflected),
                "turned {degrees} {dir:?}: came back at {angle:?}, expected {reflected:?}"
            );
            b.flip_items(&[key(1)], point, dir).unwrap();
            for (ii, cell) in table_of(&b, key(1)).cells.iter().enumerate() {
                let d = cell.text_box.shape.start - before[ii];
                assert!(
                    d.euclidean_norm() <= 1_000,
                    "turned {degrees} {dir:?}: cell {ii} did not come back"
                );
            }
        }
    }
}

/// `TextBoxBoundingBoxFollowsItsRotation`: a turned text box's box covers its corners.
#[test]
fn a_text_box_bounding_box_follows_its_rotation() {
    for degrees in [0.0, 30.0, 45.0, 90.0] {
        let mut b = board();
        let mut tb = TextBox::default();
        tb.shape.layer = PcbLayerId::F_SILKS;
        tb.shape.start = v(0, 0);
        tb.shape.end = v(40 * MM, 8 * MM);
        b.add_item(key(1), BoardItem::TextBox(Box::new(tb)))
            .unwrap();
        b.rotate_items(&[key(1)], v(20 * MM, 4 * MM), EdaAngle(degrees))
            .unwrap();
        let Some(BoardItem::TextBox(tb)) = b.item(&key(1)) else {
            panic!()
        };
        assert_eq!(tb.text_angle(None), EdaAngle(degrees).normalized());
        let [x0, y0, x1, y1] = tb.bounding_box(None).unwrap();
        for c in tb.corners(None) {
            assert!(
                (x0..=x1).contains(&c.x) && (y0..=y1).contains(&c.y),
                "turned {degrees}: corner {c:?} is outside the box"
            );
        }
    }
}

/// `Issue23234_CustomPadstackFlip`: a custom padstack flipped to the back still answers for
/// all layers.
#[test]
fn a_custom_padstack_flip_keeps_its_shape() {
    let mut pad = Pad::default();
    pad.padstack = Padstack::new();
    pad.padstack.set_mode(PadstackMode::Normal);
    pad.padstack
        .set_shape(PadShape::Circle, Padstack::ALL_LAYERS);
    pad.padstack
        .set_size(v(500_000, 500_000), Padstack::ALL_LAYERS);
    pad.padstack.layer_set = LayerSet::from_layers(&[PcbLayerId::F_CU]);
    pad.padstack.set_mode(PadstackMode::Custom);
    let flip = |l: PcbLayerId| l.flipped(2);
    pad.flip(v(0, 0), FlipDirection::TopBottom, None, &flip);
    assert_eq!(pad.padstack.shape(Padstack::ALL_LAYERS), PadShape::Circle);
    assert_eq!(pad.padstack.size(Padstack::ALL_LAYERS), v(500_000, 500_000));
    let _ = pad.padstack.effective_layer_for(Padstack::ALL_LAYERS);
}

fn segment(start: Vector2I, end: Vector2I) -> BoardItem {
    BoardItem::Shape(Box::new(Shape {
        kind: ShapeKind::Segment,
        start,
        end,
        ..Shape::default()
    }))
}

fn shape_ends(b: &Board, id: ItemId) -> (Vector2I, Vector2I) {
    match b.item(&id) {
        Some(BoardItem::Shape(s)) => (s.start, s.end),
        other => panic!("not a shape: {other:?}"),
    }
}

/// `GroupWithFootprintIsLeftIntact`: a footprint can't be mirrored, so neither can a group
/// that holds one; the group is skipped whole.
#[test]
fn a_group_with_a_footprint_is_left_intact() {
    let mut b = board();
    b.add_item(key(1), segment(v(MM, 2 * MM), v(3 * MM, 4 * MM)))
        .unwrap();
    let mut fp = Footprint::default();
    fp.transform.translate = v(5 * MM, 6 * MM);
    b.add_item(key(2), BoardItem::Footprint(Box::new(fp)))
        .unwrap();
    b.add_item(
        key(3),
        BoardItem::Group(Box::new(Group {
            members: vec![key(1), key(2)],
            ..Group::default()
        })),
    )
    .unwrap();
    let before = b.clone();
    let skipped = b
        .mirror_items(&[key(3)], v(0, 0), FlipDirection::LeftRight)
        .unwrap();
    assert_eq!(skipped, vec![key(3)]);
    assert_eq!(b, before);
}

/// `GroupWithoutFootprintStillMirrors`.
#[test]
fn a_group_without_a_footprint_still_mirrors() {
    let mut b = board();
    b.add_item(key(1), segment(v(MM, 2 * MM), v(3 * MM, 4 * MM)))
        .unwrap();
    b.add_item(
        key(3),
        BoardItem::Group(Box::new(Group {
            members: vec![key(1)],
            ..Group::default()
        })),
    )
    .unwrap();
    let skipped = b
        .mirror_items(&[key(3)], v(0, 0), FlipDirection::LeftRight)
        .unwrap();
    assert!(skipped.is_empty());
    assert_eq!(shape_ends(&b, key(1)), (v(-MM, 2 * MM), v(-3 * MM, 4 * MM)));
}

/// `GroupWithDimensionStillMirrors`: a dimension has a `Mirror`, so a group holding one stays
/// mirrorable.
#[test]
fn a_group_with_a_dimension_still_mirrors() {
    let mut b = board();
    b.add_item(key(1), segment(v(MM, 2 * MM), v(3 * MM, 4 * MM)))
        .unwrap();
    let mut dim = Dimension::new(DimensionKind::Aligned);
    dim.start = v(MM, 0);
    dim.end = v(5 * MM, 0);
    dim.update(None);
    b.add_item(key(2), BoardItem::Dimension(Box::new(dim)))
        .unwrap();
    b.add_item(
        key(3),
        BoardItem::Group(Box::new(Group {
            members: vec![key(1), key(2)],
            ..Group::default()
        })),
    )
    .unwrap();
    b.mirror_items(&[key(3)], v(0, 0), FlipDirection::LeftRight)
        .unwrap();
    assert_eq!(shape_ends(&b, key(1)), (v(-MM, 2 * MM), v(-3 * MM, 4 * MM)));
    let Some(BoardItem::Dimension(dim)) = b.item(&key(2)) else {
        panic!()
    };
    assert_eq!((dim.start, dim.end), (v(-MM, 0), v(-5 * MM, 0)));
}

/// `EDIT_TOOL::Mirror` skips what has no mirror (footprints, targets, dimensions, barcodes)
/// and a pad, and mirrors the rest.
#[test]
fn mirror_skips_what_kicad_cannot_mirror() {
    let mut b = board();
    b.add_item(key(1), segment(v(MM, 0), v(2 * MM, 0))).unwrap();
    b.add_item(key(2), BoardItem::Footprint(Box::default()))
        .unwrap();
    b.add_item(key(3), BoardItem::Target(Box::default()))
        .unwrap();
    b.add_item(
        key(4),
        BoardItem::Dimension(Box::new(Dimension::new(DimensionKind::Aligned))),
    )
    .unwrap();
    b.add_item(key(5), BoardItem::Barcode(Box::default()))
        .unwrap();
    b.add_owned_item(key(6), BoardItem::Pad(Box::default()))
        .unwrap();
    if let Some(BoardItem::Footprint(fp)) = b.item_mut(&key(2)) {
        fp.pads.push(key(6));
    }
    let before = b.clone();
    let ids: Vec<ItemId> = (1..=6).map(key).collect();
    let skipped = b
        .mirror_items(&ids, v(0, 0), FlipDirection::LeftRight)
        .unwrap();
    assert_eq!(skipped, (2..=6).map(key).collect::<Vec<_>>());
    assert_eq!(shape_ends(&b, key(1)), (v(-MM, 0), v(-2 * MM, 0)));
    for n in 2..=6 {
        assert_eq!(b.item(&key(n)), before.item(&key(n)));
    }
}

/// `PCB_TRACK::Rotate` and `PCB_TRACK::Flip`, `PCB_VIA::Flip`: the points turn or mirror, the
/// layers go to the other side, a through via keeps its span.
#[test]
fn tracks_and_vias_turn_and_flip() {
    let mut b = board();
    b.add_item(
        key(1),
        BoardItem::Track(Track {
            start: v(MM, 0),
            end: v(2 * MM, 0),
            ..Track::default()
        }),
    )
    .unwrap();
    let mut blind = Via::default();
    blind.via_type = ViaType::Blind;
    blind.position = v(3 * MM, MM);
    blind.set_layer_pair(PcbLayerId::F_CU, PcbLayerId::IN1_CU);
    b.add_item(key(2), BoardItem::Via(Box::new(blind))).unwrap();
    b.rotate_items(&[key(1)], v(0, 0), EdaAngle(90.0)).unwrap();
    let Some(BoardItem::Track(t)) = b.item(&key(1)) else {
        panic!()
    };
    // Counter-clockwise on screen, with Y down.
    assert_eq!((t.start, t.end), (v(0, -MM), v(0, -2 * MM)));
    b.flip_items(&[key(1), key(2)], v(0, 0), FlipDirection::LeftRight)
        .unwrap();
    let Some(BoardItem::Track(t)) = b.item(&key(1)) else {
        panic!()
    };
    assert_eq!(t.layer, PcbLayerId::B_CU);
    let Some(BoardItem::Via(via)) = b.item(&key(2)) else {
        panic!()
    };
    assert_eq!(via.position, v(-3 * MM, MM));
    // On four copper layers In1.Cu's opposite is In2.Cu.
    assert_eq!(via.layer_pair(), (PcbLayerId(6), PcbLayerId::B_CU));
}

/// `PCB_TEXT::Mirror`: the position mirrors, the text itself doesn't; mirroring "left-right
/// -ish" swaps the justification and keeps the text readable.
#[test]
fn a_mirrored_text_keeps_reading_forwards() {
    let mut b = board();
    let mut text = Text::default();
    text.text.pos = v(5 * MM, MM);
    text.text.attributes.h_align = HorizAlign::Left;
    b.add_item(key(1), BoardItem::Text(Box::new(text))).unwrap();
    b.mirror_items(&[key(1)], v(0, 0), FlipDirection::LeftRight)
        .unwrap();
    let Some(BoardItem::Text(t)) = b.item(&key(1)) else {
        panic!()
    };
    assert_eq!(t.text.pos, v(-5 * MM, MM));
    assert_eq!(t.text.attributes.angle, EdaAngle(0.0));
    assert_eq!(t.text.attributes.h_align, HorizAlign::Right);
    assert_eq!(t.layer, PcbLayerId::F_CU);
    assert!(!t.text.attributes.mirrored);
}

/// `PCB_DIM_ORTHOGONAL::Rotate`: a quarter turn swaps a horizontal dimension to vertical.
#[test]
fn an_orthogonal_dimension_turns_its_orientation() {
    let mut b = board();
    let mut dim = Dimension::new(DimensionKind::Orthogonal);
    dim.start = v(0, 0);
    dim.end = v(10 * MM, 0);
    dim.height = 2 * MM;
    dim.update(None);
    b.add_item(key(1), BoardItem::Dimension(Box::new(dim)))
        .unwrap();
    b.rotate_items(&[key(1)], v(0, 0), EdaAngle(90.0)).unwrap();
    let Some(BoardItem::Dimension(d)) = b.item(&key(1)) else {
        panic!()
    };
    assert_eq!(d.orientation, lf_board::DimOrientation::Vertical);
    assert_eq!(d.height, 2 * MM);
    assert_eq!((d.start, d.end), (v(0, 0), v(0, -10 * MM)));
    assert_eq!(d.measured_value, 10 * MM);
}

/// `ZONE::Rotate` and `ZONE::Flip`: the fill turns and mirrors with the outline and moves to
/// the flipped layer; `SetLayerSet` marks the zone unfilled as it changes layers.
#[test]
fn a_zone_keeps_its_fill_through_a_turn_and_a_flip() {
    let mut b = board();
    let mut zone = square_zone();
    zone.is_filled = true;
    zone.set_filled_polys_list(PcbLayerId::F_CU, zone.outline.clone());
    b.add_item(key(1), BoardItem::Zone(Box::new(zone))).unwrap();
    b.rotate_items(&[key(1)], v(0, 0), EdaAngle(90.0)).unwrap();
    let Some(BoardItem::Zone(z)) = b.item(&key(1)) else {
        panic!()
    };
    assert!(z.is_filled);
    assert_eq!(z.filled[&PcbLayerId::F_CU], z.outline);
    assert_eq!(z.outline.outline(0).points[0], v(-50 * MM, 100 * MM));
    b.flip_items(&[key(1)], v(0, 0), FlipDirection::TopBottom)
        .unwrap();
    let Some(BoardItem::Zone(z)) = b.item(&key(1)) else {
        panic!()
    };
    assert!(!z.is_filled);
    assert_eq!(z.layer_set(), LayerSet::from_layers(&[PcbLayerId::B_CU]));
    assert_eq!(z.filled[&PcbLayerId::B_CU], z.outline);
    assert_eq!(z.outline.outline(0).points[0], v(-50 * MM, -100 * MM));
}

/// A group's members turn once however they are named, and a refusal leaves everything
/// where it was.
#[test]
fn members_turn_once_and_a_refusal_changes_nothing() {
    let mut b = board();
    b.add_item(key(1), segment(v(MM, 0), v(2 * MM, 0))).unwrap();
    b.add_item(
        key(2),
        BoardItem::Group(Box::new(Group {
            members: vec![key(1)],
            ..Group::default()
        })),
    )
    .unwrap();
    b.rotate_items(&[key(2), key(1), key(2)], v(0, 0), EdaAngle(90.0))
        .unwrap();
    assert_eq!(shape_ends(&b, key(1)), (v(0, -MM), v(0, -2 * MM)));

    b.add_item(key(3), segment(v(i32::MAX - 10, 0), v(i32::MAX, 0)))
        .unwrap();
    let before = b.clone();
    assert_eq!(
        b.rotate_items(&[key(1), key(3)], v(-1_000, 0), EdaAngle(180.0)),
        Err(BoardError::TransformOutOfRange(key(3)))
    );
    assert_eq!(
        b.flip_items(&[key(1), key(3)], v(-10, 0), FlipDirection::LeftRight),
        Err(BoardError::TransformOutOfRange(key(3)))
    );
    assert_eq!(b, before);
    // A footprint's child goes with its footprint only.
    b.add_owned_item(key(4), segment(v(0, 0), v(MM, 0)))
        .unwrap();
    b.add_item(
        key(5),
        BoardItem::Footprint(Box::new(Footprint {
            drawings: vec![key(4)],
            ..Footprint::default()
        })),
    )
    .unwrap();
    assert_eq!(
        b.rotate_items(&[key(4)], v(0, 0), EdaAngle(90.0)),
        Err(BoardError::InFootprint {
            item: key(4),
            footprint: key(5)
        })
    );
}

/// The copies a transform would leave are what it leaves, and working them out changes
/// nothing.
#[test]
fn transformed_copies_are_what_the_transform_leaves() {
    let mut b = read("qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let ids = top_level(&b);
    let centre = v(120 * MM, 90 * MM);
    for t in [
        ItemTransform::Rotate {
            centre,
            angle: EdaAngle(30.0),
        },
        ItemTransform::Flip {
            centre,
            direction: FlipDirection::LeftRight,
        },
        ItemTransform::Mirror {
            centre,
            direction: FlipDirection::TopBottom,
        },
    ] {
        let before = b.clone();
        let copies = b.transformed_copies(&ids, t).unwrap();
        assert_eq!(b, before);
        let mut done = b.clone();
        match t {
            ItemTransform::Rotate { centre, angle } => done.rotate_items(&ids, centre, angle),
            ItemTransform::Flip { centre, direction } => done.flip_items(&ids, centre, direction),
            ItemTransform::Mirror { centre, direction } => {
                done.mirror_items(&ids, centre, direction).map(|_| ())
            }
        }
        .unwrap();
        assert!(!copies.is_empty());
        for (id, item) in &copies {
            assert_eq!(done.item(id), Some(item), "{t:?}: {id}");
        }
        b = done;
    }
}

/// The boards the corpus checks turn and flip whole: every kind the kitchen sink holds, a
/// demo, and one with generators.
const CORPUS: &[&str] = &[
    "qa/data/pcbnew/api_kitchen_sink.kicad_pcb",
    "demos/pic_programmer/pic_programmer.kicad_pcb",
    "qa/data/pcbnew/issue22536.kicad_pcb",
];

/// What a transform leaves alone but the saved text shows: a text's glyph cache, which a
/// transform drops for KiCad's save to lay out again.
fn without_glyph_caches(b: &mut Board) {
    for id in b.items().map(|(id, _)| *id).collect::<Vec<_>>() {
        b.edit_item(&id, |item| match item {
            BoardItem::Text(t) => t.text.render_cache = None,
            BoardItem::TextBox(t) => t.text.render_cache = None,
            BoardItem::Field(f) => f.text.text.render_cache = None,
            BoardItem::Dimension(d) => d.text.text.render_cache = None,
            BoardItem::Table(t) => t.on_footprint_transformed(),
            BoardItem::DrillChart(c) => c.table.on_footprint_transformed(),
            _ => {}
        });
    }
}

/// `FOOTPRINT::Rotate` turns a keep-upright text that a turn leaves upside down back half a
/// turn, so a board read with one upside down isn't back where it started after the first
/// round. One round of the transform settles it before the round that is checked.
#[test]
fn four_quarter_turns_are_identity() {
    for rel in CORPUS {
        let mut b = read(rel);
        without_glyph_caches(&mut b);
        let ids = top_level(&b);
        let centre = v(101 * MM, 77 * MM);
        for _ in 0..4 {
            b.rotate_items(&ids, centre, EdaAngle(90.0)).unwrap();
        }
        without_glyph_caches(&mut b);
        let expected = write_board(&b).unwrap();
        for _ in 0..4 {
            b.rotate_items(&ids, centre, EdaAngle(90.0)).unwrap();
        }
        let got = write_board(&b).unwrap();
        assert!(
            got == expected,
            "{rel}: {}",
            first_difference(&expected, &got)
        );
    }
}

#[test]
fn two_flips_are_identity() {
    for rel in CORPUS {
        for direction in [FlipDirection::LeftRight, FlipDirection::TopBottom] {
            let mut b = read(rel);
            let ids = top_level(&b);
            let centre = v(101 * MM, 77 * MM);
            // The first round changes what a second doesn't change back: a left-right flip
            // of a footprint is a top to bottom one and half a turn, which turns a
            // keep-upright text upright; `ZONE::SetLayerSet` marks a zone unfilled when its
            // layers change; and a tuning pattern takes the side opposite its tracks' while
            // its `SetLayer` and its tracks' own flips leave them where they were. Settle the
            // board with one round, as the turns do.
            for _ in 0..2 {
                b.flip_items(&ids, centre, direction).unwrap();
            }
            without_glyph_caches(&mut b);
            let expected = write_board(&b).unwrap();
            for _ in 0..2 {
                b.flip_items(&ids, centre, direction).unwrap();
            }
            let got = write_board(&b).unwrap();
            assert!(
                got == expected,
                "{rel} {direction:?}: {}",
                first_difference(&expected, &got)
            );
        }
    }
}

fn first_difference(a: &str, b: &str) -> String {
    for (n, (x, y)) in a.lines().zip(b.lines()).enumerate() {
        if x != y {
            return format!("line {}: {x:?} became {y:?}", n + 1);
        }
    }
    format!("{} lines became {}", a.lines().count(), b.lines().count())
}

/// A point turns and mirrors about the centre, and a flip moves it to the other side.
#[test]
fn a_point_and_a_target_turn_and_flip() {
    let mut b = board();
    b.add_item(
        key(1),
        BoardItem::Point(Box::new(Point {
            lib_pos: v(MM, 0),
            ..Point::default()
        })),
    )
    .unwrap();
    b.add_item(
        key(2),
        BoardItem::Target(Box::new(Target {
            pos: v(MM, 0),
            layer: PcbLayerId::F_FAB,
            ..Target::default()
        })),
    )
    .unwrap();
    b.rotate_items(&[key(1), key(2)], v(0, 0), EdaAngle(180.0))
        .unwrap();
    b.flip_items(&[key(1), key(2)], v(0, 0), FlipDirection::TopBottom)
        .unwrap();
    let Some(BoardItem::Point(p)) = b.item(&key(1)) else {
        panic!()
    };
    assert_eq!((p.lib_pos, p.layer), (v(-MM, 0), PcbLayerId::B_CU));
    let Some(BoardItem::Target(t)) = b.item(&key(2)) else {
        panic!()
    };
    assert_eq!((t.pos, t.layer), (v(-MM, 0), PcbLayerId::B_FAB));
    let _ = ReferenceImage::default();
}

fn tuning_pattern(members: Vec<ItemId>) -> Generator {
    let mut props = std::collections::BTreeMap::new();
    props.insert("origin".to_string(), GeneratorValue::Point(v(1_000, 2_000)));
    props.insert("end".to_string(), GeneratorValue::Point(v(9_000, 2_000)));
    props.insert(
        "base_line".to_string(),
        GeneratorValue::Chain(ShapeLineChain::from_points(
            vec![v(1_000, 2_000), v(9_000, 2_000)],
            false,
        )),
    );
    let mut g = Generator::from_file(GeneratorKind::TuningPattern, PcbLayerId::F_CU, &props, None);
    g.members = members;
    g
}

fn point_prop(g: &Generator, name: &str) -> Option<Vector2I> {
    match g.properties.get(name) {
        Some(GeneratorValue::Point(p)) => Some(*p),
        _ => None,
    }
}

/// `PCB_TUNING_PATTERN::Rotate` turns the end and base line with the origin, and its tracks
/// turn as members; `Flip` mirrors the base line, takes the origin and end from it and starts
/// the meander on the other side. `PCB_GENERATOR::Flip` sets the pattern's layer to the one
/// opposite its first track's, and `SetLayer` puts the tracks there before each track's own
/// flip takes it back, so the tracks stay on their layer.
#[test]
fn a_tuning_pattern_turns_and_flips_its_base_line() {
    let mut b = board();
    b.add_item(
        key(1),
        BoardItem::Track(Track {
            start: v(1_000, 2_000),
            end: v(9_000, 2_000),
            ..Track::default()
        }),
    )
    .unwrap();
    b.add_item(
        key(2),
        BoardItem::Generator(Box::new(tuning_pattern(vec![key(1)]))),
    )
    .unwrap();
    b.rotate_items(&[key(2)], v(0, 0), EdaAngle(90.0)).unwrap();
    let Some(BoardItem::Generator(g)) = b.item(&key(2)) else {
        panic!()
    };
    assert_eq!(point_prop(g, "origin"), Some(v(2_000, -1_000)));
    assert_eq!(point_prop(g, "end"), Some(v(2_000, -9_000)));
    let Some(BoardItem::Track(t)) = b.item(&key(1)) else {
        panic!()
    };
    assert_eq!((t.start, t.end), (v(2_000, -1_000), v(2_000, -9_000)));

    b.flip_items(&[key(2)], v(0, 0), FlipDirection::LeftRight)
        .unwrap();
    let Some(BoardItem::Generator(g)) = b.item(&key(2)) else {
        panic!()
    };
    assert_eq!(point_prop(g, "origin"), Some(v(-2_000, -1_000)));
    assert_eq!(point_prop(g, "end"), Some(v(-2_000, -9_000)));
    assert_eq!(
        g.properties.get("initial_side"),
        Some(&GeneratorValue::Text("right".into()))
    );
    assert_eq!(g.layer, PcbLayerId::B_CU);
    let Some(BoardItem::Track(t)) = b.item(&key(1)) else {
        panic!()
    };
    assert_eq!((t.start, t.end), (v(-2_000, -1_000), v(-2_000, -9_000)));
    assert_eq!(t.layer, PcbLayerId::F_CU);
}

/// `PCB_GENERATED_TABLE::Flip`: the columns run the other way round, and so does the text of
/// a row that isn't a data row; a second flip puts both back.
#[test]
fn a_drill_chart_flip_reverses_its_columns() {
    let mut chart = DrillChart::default();
    table_cells(&mut chart.table, [20 * MM, 30 * MM], [5 * MM, 7 * MM]);
    chart.symbol_column = 0;
    let shown = chart.shown_columns().len() as i32;
    let headings: Vec<String> = chart.columns.iter().map(|c| c.heading.clone()).collect();
    let mut b = board();
    b.add_item(key(1), BoardItem::DrillChart(Box::new(chart)))
        .unwrap();
    b.flip_items(&[key(1)], v(0, 0), FlipDirection::LeftRight)
        .unwrap();
    let Some(BoardItem::DrillChart(c)) = b.item(&key(1)) else {
        panic!()
    };
    let mut reversed = headings.clone();
    reversed.reverse();
    assert_eq!(
        c.columns
            .iter()
            .map(|c| c.heading.clone())
            .collect::<Vec<_>>(),
        reversed
    );
    assert_eq!(c.symbol_column, shown - 1);
    // The cells of each row run the other way round, so the heading row reads B1, A1. Row 1
    // is the totals row of a chart without row keys, laid out by position: its text swaps
    // ends again, back where a rebuild puts it.
    assert_eq!(c.table.cell(0, 0).unwrap().text_box.text.text, "B1");
    assert_eq!(c.table.cell(1, 0).unwrap().text_box.text.text, "A2");
    b.flip_items(&[key(1)], v(0, 0), FlipDirection::LeftRight)
        .unwrap();
    let Some(BoardItem::DrillChart(c)) = b.item(&key(1)) else {
        panic!()
    };
    assert_eq!(
        c.columns
            .iter()
            .map(|c| c.heading.clone())
            .collect::<Vec<_>>(),
        headings
    );
    assert_eq!(c.symbol_column, 0);
}

/// `EDA_SHAPE::rotate`: a rectangle turned off the quarter turns becomes the polygon of its
/// corners, and `PCB_SHAPE::Normalize` makes a polygon square to the board a rectangle again.
#[test]
fn a_rectangle_turned_off_the_quarter_turns_becomes_a_polygon() {
    let mut b = board();
    let rect = Shape {
        kind: ShapeKind::Rectangle,
        start: v(0, 0),
        end: v(4 * MM, 2 * MM),
        ..Shape::default()
    };
    b.add_item(key(1), BoardItem::Shape(Box::new(rect)))
        .unwrap();
    b.rotate_items(&[key(1)], v(0, 0), EdaAngle(45.0)).unwrap();
    let Some(BoardItem::Shape(s)) = b.item(&key(1)) else {
        panic!()
    };
    assert_eq!(s.kind, ShapeKind::Poly);
    // The corners `ROUNDRECT::TransformToPolygon` gives (top left, top right, bottom right,
    // bottom left), each turned and rounded.
    assert_eq!(
        s.poly.outline(0).points,
        vec![
            v(0, 0),
            v(2_828_427, -2_828_427),
            v(4_242_641, -1_414_214),
            v(1_414_214, 1_414_214)
        ]
    );

    let mut square = ShapePolySet::new();
    square.add_outline(ShapeLineChain::from_points(
        vec![v(0, 0), v(4 * MM, 0), v(4 * MM, 2 * MM), v(0, 2 * MM)],
        true,
    ));
    let poly = Shape {
        kind: ShapeKind::Poly,
        poly: square,
        ..Shape::default()
    };
    b.add_item(key(2), BoardItem::Shape(Box::new(poly)))
        .unwrap();
    b.rotate_items(&[key(2)], v(0, 0), EdaAngle(90.0)).unwrap();
    let Some(BoardItem::Shape(s)) = b.item(&key(2)) else {
        panic!()
    };
    assert_eq!(s.kind, ShapeKind::Rectangle);
    assert_eq!((s.start, s.end), (v(0, -4 * MM), v(2 * MM, 0)));
}

fn via_stitch(origin: Vector2I, outline: Vec<Vector2I>) -> Generator {
    let mut props = std::collections::BTreeMap::new();
    props.insert("origin".to_string(), GeneratorValue::Point(origin));
    props.insert(
        "outline".to_string(),
        GeneratorValue::Chain(ShapeLineChain::from_points(outline, true)),
    );
    Generator::from_file(GeneratorKind::ViaStitch, PcbLayerId::F_CU, &props, None)
}

fn chain_prop(g: &Generator, name: &str) -> Option<Vec<Vector2I>> {
    match g.properties.get(name) {
        Some(GeneratorValue::Chain(c)) => Some(c.points.clone()),
        _ => None,
    }
}

/// `PCB_VIA_STITCH` is a `PCB_GENERATOR_POLY`, whose `Rotate`, `Flip` and `Mirror` turn or
/// mirror the outline before `PCB_GENERATOR`'s own part turns or mirrors the origin. An
/// outline point a turn would put out of range refuses the turn.
#[test]
fn a_via_stitch_outline_turns_flips_and_mirrors() {
    let square = vec![v(1_000, 0), v(3_000, 0), v(3_000, 2_000), v(1_000, 2_000)];
    let mut b = board();
    b.add_item(
        key(1),
        BoardItem::Generator(Box::new(via_stitch(v(1_000, 0), square))),
    )
    .unwrap();
    let stitch = |b: &Board| match b.item(&key(1)) {
        Some(BoardItem::Generator(g)) => (
            point_prop(g, "origin").unwrap(),
            chain_prop(g, "outline").unwrap(),
            g.layer,
        ),
        _ => panic!(),
    };

    b.rotate_items(&[key(1)], v(0, 0), EdaAngle(90.0)).unwrap();
    let (origin, outline, _) = stitch(&b);
    assert_eq!(origin, v(0, -1_000));
    assert_eq!(
        outline,
        vec![
            v(0, -1_000),
            v(0, -3_000),
            v(2_000, -3_000),
            v(2_000, -1_000)
        ]
    );

    b.flip_items(&[key(1)], v(0, 0), FlipDirection::LeftRight)
        .unwrap();
    let (origin, outline, layer) = stitch(&b);
    assert_eq!(origin, v(0, -1_000));
    assert_eq!(
        outline,
        vec![
            v(0, -1_000),
            v(0, -3_000),
            v(-2_000, -3_000),
            v(-2_000, -1_000)
        ]
    );
    assert_eq!(layer, PcbLayerId::B_CU);

    let skipped = b
        .mirror_items(&[key(1)], v(0, -500), FlipDirection::TopBottom)
        .unwrap();
    assert!(skipped.is_empty());
    let (origin, outline, layer) = stitch(&b);
    assert_eq!(origin, v(0, 0));
    assert_eq!(
        outline,
        vec![v(0, 0), v(0, 2_000), v(-2_000, 2_000), v(-2_000, 0)]
    );
    assert_eq!(layer, PcbLayerId::B_CU);

    let mut far = board();
    far.add_item(
        key(2),
        BoardItem::Generator(Box::new(via_stitch(
            v(0, 0),
            vec![v(0, 0), v(i32::MAX - 10, 0), v(i32::MAX - 10, 10)],
        ))),
    )
    .unwrap();
    let before = far.clone();
    assert_eq!(
        far.rotate_items(&[key(2)], v(-1_000, 0), EdaAngle(180.0)),
        Err(BoardError::TransformOutOfRange(key(2)))
    );
    assert_eq!(far.item(&key(2)), before.item(&key(2)));
}

/// A reference image whose data isn't a PNG refuses to flip or mirror, with what it's named
/// beside, and nothing changes.
#[test]
fn an_image_that_is_not_a_png_refuses_to_flip_or_mirror() {
    let mut b = board();
    b.add_item(key(1), BoardItem::Text(Box::default())).unwrap();
    b.add_item(
        key(2),
        BoardItem::ReferenceImage(Box::new(ReferenceImage {
            // A JPEG's first bytes.
            data: vec![0xff, 0xd8, 0xff, 0xe0],
            ..ReferenceImage::default()
        })),
    )
    .unwrap();
    let before = b.clone();
    let ids = [key(1), key(2)];
    assert_eq!(
        b.flip_items(&ids, v(0, 0), FlipDirection::TopBottom),
        Err(BoardError::ImageUnreadable(key(2)))
    );
    assert_eq!(
        b.mirror_items(&ids, v(0, 0), FlipDirection::LeftRight),
        Err(BoardError::ImageUnreadable(key(2)))
    );
    assert_eq!(b, before);
    // Turning doesn't touch the pixels.
    b.rotate_items(&ids, v(0, 0), EdaAngle(90.0)).unwrap();
}

/// The mirror tool mirrors a reference image's pixels top to bottom whichever way it mirrors,
/// and reflects its orientation about the axis.
#[test]
fn a_mirrored_image_mirrors_its_pixels_top_to_bottom() {
    let mut b = board();
    b.add_item(
        key(1),
        BoardItem::ReferenceImage(Box::new(ReferenceImage {
            data: small_png(),
            pos: v(MM, 2 * MM),
            ..ReferenceImage::default()
        })),
    )
    .unwrap();
    let skipped = b
        .mirror_items(&[key(1)], v(0, 0), FlipDirection::LeftRight)
        .unwrap();
    assert!(skipped.is_empty());
    let Some(BoardItem::ReferenceImage(image)) = b.item(&key(1)) else {
        panic!()
    };
    let mut expected = Bitmap::read(&small_png()).unwrap();
    expected.mirror(FlipDirection::TopBottom);
    assert_eq!(Bitmap::read(&image.data).unwrap(), expected);
    assert_eq!(
        (image.pos, image.orientation),
        (v(-MM, 2 * MM), EdaAngle(180.0))
    );
    assert_eq!((image.mirrored_x, image.mirrored_y), (false, true));
}
