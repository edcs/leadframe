// Ported from KiCad: qa/tests/pcbnew/test_footprint_transform_sync.cpp (DefaultIsIdentity, SetPositionUpdatesTransform, SetOrientationUpdatesTransform, MoveUpdatesTransform, RotateUpdatesTransform, PadPrimitiveFlipStaysPadLocal), qa/tests/pcbnew/test_board_item.cpp (Issue23234_CustomPadstackFlip) @ 717864d
// Deliberate differences: the footprint's transform is the only place its position and orientation are kept, so "the transform matches the legacy fields" becomes "the transform holds what was set". The other tests here check a demo board's footprint against values worked out from FOOTPRINT::SetPosition, SetOrientation, Rotate and Flip. The flip tests start from file text rather than items built in code.
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_board::{
    Board, BoardChild, BoardItem, Footprint, HorizAlign, ItemId, Pad, PadShape, PadstackMode,
    PcbLayerId,
};
use lf_geom::{EdaAngle, FlipDirection, TransformTrs, Vector2I};
use lf_pcb_io::{read_board, write_board};

const MM: i32 = 1_000_000;

fn vendor(sub: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad")
        .join(sub)
}

fn pic_programmer() -> Board {
    let text =
        std::fs::read_to_string(vendor("demos/pic_programmer/pic_programmer.kicad_pcb")).unwrap();
    read_board(&text).unwrap()
}

fn footprint<'a>(board: &'a Board, id: &ItemId) -> &'a Footprint {
    match board.item(id) {
        Some(BoardItem::Footprint(fp)) => fp,
        other => panic!("{other:?}"),
    }
}

/// The key of the footprint whose reference is `reference`.
fn by_reference(board: &Board, reference: &str) -> ItemId {
    board
        .children
        .iter()
        .find_map(|c| {
            let BoardChild::Item(id) = c else {
                return None;
            };
            let Some(BoardItem::Footprint(fp)) = board.item(id) else {
                return None;
            };
            fp.fields
                .iter()
                .any(|f| {
                    matches!(board.item(f), Some(BoardItem::Field(field))
                        if field.name() == "Reference" && field.text.text.text == reference)
                })
                .then_some(*id)
        })
        .unwrap_or_else(|| panic!("no footprint {reference}"))
}

/// The lines of the written footprint whose UUID line is `uuid_line`.
fn written_block(text: &str, uuid: &str) -> Vec<String> {
    let lines: Vec<&str> = text.lines().collect();
    let uuid_line = format!("\t\t(uuid \"{uuid}\")");
    let at = lines.iter().position(|l| *l == uuid_line).unwrap();
    let start = (0..at)
        .rev()
        .find(|&i| lines[i].starts_with("\t(footprint "))
        .unwrap();
    let end = (at..lines.len()).find(|&i| lines[i] == "\t)").unwrap();
    lines[start..=end].iter().map(|l| l.to_string()).collect()
}

/// The `(at x y)` of each pad in a written footprint block, in nanometres.
fn pad_positions(block: &[String]) -> Vec<Vector2I> {
    let mut out = Vec::new();
    let mut in_pad = false;
    for line in block {
        if line.starts_with("\t\t(pad ") {
            in_pad = true;
        } else if in_pad && line.starts_with("\t\t\t(at ") {
            let parts: Vec<f64> = line
                .trim()
                .trim_start_matches("(at ")
                .trim_end_matches(')')
                .split(' ')
                .map(|v| v.parse().unwrap())
                .collect();
            out.push(Vector2I::new(
                (parts[0] * 1e6).round() as i32,
                (parts[1] * 1e6).round() as i32,
            ));
            in_pad = false;
        }
    }
    out
}

#[test]
fn default_is_identity() {
    assert!(Footprint::default().transform.is_identity());
}

#[test]
fn set_position_and_orientation_update_the_transform() {
    let mut board = pic_programmer();
    let id = by_reference(&board, "JP1");
    board
        .set_footprint_position(&id, Vector2I::new(1234, -5678))
        .unwrap();
    assert_eq!(
        footprint(&board, &id).transform.translate,
        Vector2I::new(1234, -5678)
    );
    board
        .set_footprint_orientation(&id, EdaAngle(45.0))
        .unwrap();
    assert_eq!(footprint(&board, &id).orientation(), EdaAngle(45.0));
    // Stored in (-180, 180].
    board
        .set_footprint_orientation(&id, EdaAngle(270.0))
        .unwrap();
    assert_eq!(footprint(&board, &id).orientation(), EdaAngle(-90.0));
    let t = footprint(&board, &id).transform;
    assert_eq!((t.scale_x, t.scale_y), (1.0, 1.0));
}

#[test]
fn move_updates_the_transform() {
    let mut board = pic_programmer();
    let id = by_reference(&board, "JP1");
    board
        .set_footprint_position(&id, Vector2I::new(100, 200))
        .unwrap();
    board.move_footprint(&id, Vector2I::new(50, -25)).unwrap();
    assert_eq!(
        footprint(&board, &id).transform.translate,
        Vector2I::new(150, 175)
    );
}

#[test]
fn rotate_updates_the_transform() {
    let mut board = pic_programmer();
    let id = by_reference(&board, "JP1");
    board
        .set_footprint_position(&id, Vector2I::new(100, 0))
        .unwrap();
    board
        .rotate_footprint(&id, Vector2I::new(0, 0), EdaAngle(90.0))
        .unwrap();
    let fp = footprint(&board, &id);
    // KiCad's y axis points down, so a quarter turn takes +x to -y.
    assert_eq!(fp.transform.translate, Vector2I::new(0, -100));
    assert_eq!(fp.orientation(), EdaAngle(90.0));
}

/// After moving a footprint 10 mm along x, every pad's absolute position has moved 10 mm, and
/// everything the file gives relative to the footprint is written as before.
#[test]
fn move_footprint_moves_children() {
    let mut board = pic_programmer();
    // U2 is turned 90 degrees, so its children's relative and absolute frames differ.
    let id = by_reference(&board, "U2");
    let uuid = footprint(&board, &id).uuid.unwrap().as_string();
    let before_t = footprint(&board, &id).transform;
    let before = written_block(&write_board(&board).unwrap(), &uuid);

    board
        .set_footprint_position(&id, before_t.translate + Vector2I::new(10 * MM, 0))
        .unwrap();
    let after_t = footprint(&board, &id).transform;
    let after = written_block(&write_board(&board).unwrap(), &uuid);

    // Only the translation changes.
    let changed: Vec<(&String, &String)> =
        before.iter().zip(&after).filter(|(a, b)| a != b).collect();
    assert_eq!(before.len(), after.len());
    assert_eq!(changed.len(), 1, "{changed:?}");
    assert!(changed[0].1.starts_with("\t\t\t(translate "));

    let pads_before = pad_positions(&before);
    let pads_after = pad_positions(&after);
    assert!(!pads_before.is_empty());
    for (b, a) in pads_before.iter().zip(&pads_after) {
        assert_eq!(
            after_t.apply(*a) - before_t.apply(*b),
            Vector2I::new(10 * MM, 0)
        );
    }
}

/// The same check on typed pads: their absolute positions move with the footprint.
#[test]
fn move_footprint_moves_typed_pads() {
    let mut board = pic_programmer();
    let id = by_reference(&board, "U2");
    let fp = footprint(&board, &id);
    let t = fp.transform;
    let pad_ids = fp.pads.clone();
    assert!(!pad_ids.is_empty(), "the footprint's pads aren't typed");
    let before: Vec<Vector2I> = pad_ids
        .iter()
        .map(|p| match board.item(p) {
            Some(BoardItem::Pad(pad)) => pad.fp_position(&t),
            other => panic!("{other:?}"),
        })
        .collect();
    board
        .set_footprint_position(&id, t.translate + Vector2I::new(10 * MM, 0))
        .unwrap();
    let t = footprint(&board, &id).transform;
    for (p, b) in pad_ids.iter().zip(before) {
        let Some(BoardItem::Pad(pad)) = board.item(p) else {
            panic!()
        };
        assert_eq!(pad.fp_position(&t) - b, Vector2I::new(10 * MM, 0));
    }
}

/// The board-frame text of a footprint's field.
fn field_text(board: &Board, id: &ItemId, name: &str) -> lf_board::Text {
    let fp = footprint(board, id);
    fp.fields
        .iter()
        .find_map(|f| match board.item(f) {
            Some(BoardItem::Field(field)) if field.name() == name => Some(field.text.clone()),
            _ => None,
        })
        .unwrap()
}

/// JP1 on pic_programmer sits on the back at (148.082, 97.79) with no rotation. Turning it to
/// 90 degrees with `SetOrientation` keeps its anchor, turns its children about it, and keeps
/// every text's library angle (`OnFootprintTransformed` stores back the board angle it reads).
#[test]
fn set_orientation_turns_a_back_footprint_as_kicad_does() {
    let mut board = pic_programmer();
    let id = by_reference(&board, "JP1");
    let fp = footprint(&board, &id);
    assert!(fp.is_flipped());
    assert_eq!(
        fp.transform.translate,
        Vector2I::new(148_082_000, 97_790_000)
    );
    assert_eq!(fp.orientation(), EdaAngle(0.0));
    let uuid = fp.uuid.unwrap().as_string();
    let reference = field_text(&board, &id, "Reference");
    // The file's (at 0 1.8 180) at no rotation: the library frame is the file's.
    assert_eq!(reference.text.pos, Vector2I::new(0, 1_800_000));
    assert_eq!(reference.text.attributes.angle, EdaAngle(180.0));

    board
        .set_footprint_orientation(&id, EdaAngle(90.0))
        .unwrap();
    let t: TransformTrs = footprint(&board, &id).transform;
    assert_eq!(t.translate, Vector2I::new(148_082_000, 97_790_000));
    assert_eq!(t.rotate, EdaAngle(90.0));

    let reference = field_text(&board, &id, "Reference");
    assert_eq!(reference.text.pos, Vector2I::new(0, 1_800_000));
    // RotatePoint turns (0, 1.8) a quarter turn to (1.8, 0).
    assert_eq!(
        reference.fp_text_pos(&t),
        Vector2I::new(148_082_000 + 1_800_000, 97_790_000)
    );
    assert_eq!(reference.fp_text_angle(&t), EdaAngle(270.0));

    // Written: the transform, the relative position as before, the board angle, and the pads'
    // board angles.
    let block = written_block(&write_board(&board).unwrap(), &uuid);
    assert!(block.contains(&"\t\t\t(rotate 90)".to_string()));
    assert!(block.contains(&"\t\t\t(at 0 1.8 270)".to_string()));
    assert!(block.contains(&"\t\t\t(at -0.725 0 90)".to_string()));
    assert!(block.contains(&"\t\t\t(at 0.725 0 90)".to_string()));
}

/// `FOOTPRINT::Rotate` about a point: the anchor turns about it, the orientation adds up, and
/// a keep-upright text that ends up at 180 degrees or more turns back half a turn with its
/// justification swapped.
#[test]
fn rotate_turns_a_back_footprint_and_keeps_its_text_upright() {
    let mut board = pic_programmer();
    let id = by_reference(&board, "JP1");
    let before = field_text(&board, &id, "Reference");
    assert!(before.text.attributes.keep_upright);
    let centre = Vector2I::new(148_082_000, 90_000_000);
    board.rotate_footprint(&id, centre, EdaAngle(90.0)).unwrap();
    let t = footprint(&board, &id).transform;
    // (0, 7.79) from the centre turns to (7.79, 0).
    assert_eq!(
        t.translate,
        Vector2I::new(148_082_000 + 7_790_000, 90_000_000)
    );
    assert_eq!(t.rotate, EdaAngle(90.0));
    let reference = field_text(&board, &id, "Reference");
    // 180 + 90 = 270, turned back to 90.
    assert_eq!(reference.fp_text_angle(&t), EdaAngle(90.0));
    let swapped = match before.text.attributes.h_align {
        HorizAlign::Left => HorizAlign::Right,
        HorizAlign::Right => HorizAlign::Left,
        other => other,
    };
    assert_eq!(reference.text.attributes.h_align, swapped);
}

/// A board in the current file layout with one footprint at (20, 0) holding `children`.
fn board_with_footprint(children: &str) -> String {
    format!(
        "(kicad_pcb\n\t(version 20261031)\n\t(generator \"pcbnew\")\n\t(generator_version \"10.99\")\n\t(general\n\t\t(thickness 1.6)\n\t)\n\t(paper \"A4\")\n\t(layers\n\t\t(0 \"F.Cu\" signal)\n\t\t(2 \"B.Cu\" signal)\n\t\t(5 \"F.SilkS\" user \"F.Silkscreen\")\n\t\t(35 \"F.Fab\" user)\n\t)\n\t(footprint \"Lib:Part\"\n\t\t(layer \"F.Cu\")\n\t\t(uuid \"00000000-0000-0000-0000-000000000001\")\n\t\t(transform\n\t\t\t(translate 20 0)\n\t\t\t(rotate 0)\n\t\t\t(scale 1 1)\n\t\t)\n{children}\t)\n)\n"
    )
}

fn only_footprint(board: &Board) -> ItemId {
    board
        .children
        .iter()
        .find_map(|c| match c {
            BoardChild::Item(id) if matches!(board.item(id), Some(BoardItem::Footprint(_))) => {
                Some(*id)
            }
            _ => None,
        })
        .unwrap()
}

/// A dimension in the file format before 6.0 is kept raw, and a raw dimension inside a
/// footprint is written in board coordinates that only its own family can work out again, so
/// the footprint refuses to move, turn or flip and the board is left as it was.
#[test]
fn footprint_with_a_raw_dimension_refuses_to_move() {
    let kind = "dimension";
    let child = "\t\t(dimension\n\t\t\t(width 0.15)\n\t\t\t(layer \"F.Fab\")\n\t\t\t(feature1\n\t\t\t\t(pts (xy 20 0) (xy 20 1))\n\t\t\t)\n\t\t\t(feature2\n\t\t\t\t(pts (xy 25 0) (xy 25 1))\n\t\t\t)\n\t\t)\n";
    let mut board = read_board(&board_with_footprint(child)).unwrap();
    let id = only_footprint(&board);
    let before = write_board(&board).unwrap();
    let refused = lf_board::BoardError::UntypedFootprintChild {
        footprint: id,
        kind: kind.into(),
    };
    assert_eq!(
        board.set_footprint_position(&id, Vector2I::new(30 * MM, 0)),
        Err(refused.clone())
    );
    assert_eq!(
        board.set_footprint_orientation(&id, EdaAngle(90.0)),
        Err(refused.clone())
    );
    assert_eq!(
        board.move_footprint(&id, Vector2I::new(MM, 0)),
        Err(refused.clone())
    );
    assert_eq!(
        board.rotate_footprint(&id, Vector2I::default(), EdaAngle(90.0)),
        Err(refused.clone())
    );
    assert_eq!(
        board.flip_footprint(&id, Vector2I::default(), FlipDirection::TopBottom),
        Err(refused)
    );
    assert_eq!(write_board(&board).unwrap(), before, "{kind}");
}

/// `OnFootprintTransformed` clears a text's render cache, so a moved footprint writes no
/// cached glyphs for its outline-font text.
#[test]
fn transforming_a_footprint_drops_its_render_caches() {
    let text = board_with_footprint(
        "\t\t(fp_text user \"X\"\n\t\t\t(at 0 0 0)\n\t\t\t(layer \"F.SilkS\")\n\t\t\t(uuid \"00000000-0000-0000-0000-000000000002\")\n\t\t\t(effects\n\t\t\t\t(font\n\t\t\t\t\t(face \"Liberation Mono\")\n\t\t\t\t\t(size 1 1)\n\t\t\t\t\t(thickness 0.15)\n\t\t\t\t)\n\t\t\t)\n\t\t\t(render_cache \"X\" 0\n\t\t\t\t(polygon\n\t\t\t\t\t(pts\n\t\t\t\t\t\t(xy 20 0) (xy 21 0) (xy 21 1)\n\t\t\t\t\t)\n\t\t\t\t)\n\t\t\t)\n\t\t)\n",
    );
    let mut board = read_board(&text).unwrap();
    assert!(write_board(&board).unwrap().contains("(render_cache"));
    let id = only_footprint(&board);
    board
        .rotate_footprint(&id, Vector2I::default(), EdaAngle(90.0))
        .unwrap();
    assert!(!write_board(&board).unwrap().contains("(render_cache"));

    // The same on a demo board's footprint text that carries a cache.
    let demo =
        std::fs::read_to_string(vendor("demos/tiny_tapeout/tinytapeout-demo.kicad_pcb")).unwrap();
    let mut board = read_board(&demo).unwrap();
    let cached = |board: &Board, id: &ItemId| {
        let fp = footprint(board, id);
        fp.fields
            .iter()
            .chain(&fp.drawings)
            .filter(|k| match board.item(k) {
                Some(BoardItem::Field(f)) => f.text.text.render_cache.is_some(),
                Some(BoardItem::Text(t)) => t.text.render_cache.is_some(),
                Some(BoardItem::TextBox(t)) => t.text.render_cache.is_some(),
                _ => false,
            })
            .count()
    };
    let id = board
        .children
        .iter()
        .find_map(|c| match c {
            BoardChild::Item(id)
                if matches!(board.item(id), Some(BoardItem::Footprint(_)))
                    && cached(&board, id) > 0 =>
            {
                Some(*id)
            }
            _ => None,
        })
        .expect("a footprint text with a render cache");
    board.move_footprint(&id, Vector2I::new(MM, 0)).unwrap();
    assert_eq!(cached(&board, &id), 0);
}

/// Each pad of a footprint, with its board position, angle and layers.
fn board_pads(board: &Board, id: &ItemId) -> Vec<(Vector2I, EdaAngle, lf_board::LayerSet)> {
    let fp = footprint(board, id);
    let t = fp.transform;
    fp.pads
        .iter()
        .map(|p| match board.item(p) {
            Some(BoardItem::Pad(pad)) => {
                (pad.fp_position(&t), pad.fp_orientation(&t), pad.layer_set())
            }
            other => panic!("{other:?}"),
        })
        .collect()
}

/// `FOOTPRINT::Flip` mirrors the whole footprint about the line through `centre`: every pad
/// lands on its mirror image, its angle reflects, and its copper moves to the other side.
#[test]
fn flip_footprint_mirrors_its_pads() {
    for (reference, direction) in [
        ("Q2", FlipDirection::TopBottom),
        ("RV1", FlipDirection::LeftRight),
        ("P3", FlipDirection::TopBottom),
    ] {
        let mut board = pic_programmer();
        let id = by_reference(&board, reference);
        let before_fp = footprint(&board, &id).transform;
        let before = board_pads(&board, &id);
        assert!(before.iter().any(|(p, _, _)| p.y != before_fp.translate.y));
        let centre = before_fp.translate + Vector2I::new(2 * MM, -3 * MM);
        board.flip_footprint(&id, centre, direction).unwrap();
        let fp = footprint(&board, &id);
        assert!(fp.is_flipped());
        assert_eq!(fp.layer, PcbLayerId::B_CU);
        let after = board_pads(&board, &id);
        assert_eq!(before.len(), after.len());
        for ((p0, a0, l0), (p1, a1, l1)) in before.iter().zip(&after) {
            let (mirrored, angle) = match direction {
                FlipDirection::TopBottom => (
                    Vector2I::new(p0.x, 2 * centre.y - p0.y),
                    EdaAngle(-a0.0).normalized(),
                ),
                FlipDirection::LeftRight => (
                    Vector2I::new(2 * centre.x - p0.x, p0.y),
                    EdaAngle(180.0 - a0.0).normalized(),
                ),
            };
            assert!(
                (p1.x - mirrored.x).abs() <= 1 && (p1.y - mirrored.y).abs() <= 1,
                "{reference}: {p0:?} went to {p1:?}, not {mirrored:?}"
            );
            assert!(
                (a1.normalized().0 - angle.0).abs() < 1e-9,
                "{reference}: {a0:?} {a1:?}"
            );
            assert_eq!(l0.contains(PcbLayerId::F_CU), l1.contains(PcbLayerId::B_CU));
            assert_eq!(l0.contains(PcbLayerId::B_CU), l1.contains(PcbLayerId::F_CU));
        }
    }
}

/// Flipping a footprint top to bottom twice about the same point gives back the board it
/// started from. A left-right flip ends with `Rotate`, which turns upside-down text upright,
/// so twice over it gives back the pads but not every text angle.
#[test]
fn flipping_a_footprint_twice_gives_it_back() {
    let mut board = pic_programmer();
    let before = write_board(&board).unwrap();
    let id = by_reference(&board, "RV1");
    let centre = footprint(&board, &id).transform.translate + Vector2I::new(MM, MM);
    board
        .flip_footprint(&id, centre, FlipDirection::TopBottom)
        .unwrap();
    assert_ne!(write_board(&board).unwrap(), before);
    board
        .flip_footprint(&id, centre, FlipDirection::TopBottom)
        .unwrap();
    assert_eq!(write_board(&board).unwrap(), before);

    let mut board = pic_programmer();
    let pads = board_pads(&board, &id);
    for _ in 0..2 {
        board
            .flip_footprint(&id, centre, FlipDirection::LeftRight)
            .unwrap();
    }
    let again = board_pads(&board, &id);
    for ((p0, a0, l0), (p1, a1, l1)) in pads.iter().zip(&again) {
        assert_eq!(p0, p1);
        assert!((a0.normalized().0 - a1.normalized().0).abs() < 1e-9);
        assert_eq!(l0, l1);
    }
}

/// PadPrimitiveFlipStaysPadLocal: a custom pad's primitive is in the pad's frame, so a flip
/// mirrors it about the pad's anchor wherever the footprint sits.
#[test]
fn pad_primitive_flip_stays_pad_local() {
    let text = board_with_footprint(
        "\t\t(pad \"1\" smd custom\n\t\t\t(at 0 0)\n\t\t\t(size 0.5 0.5)\n\t\t\t(layers \"F.Cu\")\n\t\t\t(options\n\t\t\t\t(clearance outline)\n\t\t\t\t(anchor circle)\n\t\t\t)\n\t\t\t(primitives\n\t\t\t\t(gr_line\n\t\t\t\t\t(start 0 0)\n\t\t\t\t\t(end 1 0.5)\n\t\t\t\t\t(width 0.1)\n\t\t\t\t)\n\t\t\t)\n\t\t)\n",
    );
    let mut board = read_board(&text).unwrap();
    let id = only_footprint(&board);
    let at = footprint(&board, &id).transform.translate;
    assert_eq!(at, Vector2I::new(20 * MM, 0));
    board
        .flip_footprint(&id, at, FlipDirection::TopBottom)
        .unwrap();
    let pad_id = footprint(&board, &id).pads[0];
    let Some(BoardItem::Pad(pad)) = board.item(&pad_id) else {
        panic!()
    };
    let prims = pad.padstack.primitives(PcbLayerId::B_CU);
    assert_eq!(prims.len(), 1);
    assert_eq!(prims[0].shape.start, Vector2I::new(0, 0));
    assert_eq!(prims[0].shape.end, Vector2I::new(MM, -MM / 2));
}

/// Issue23234_CustomPadstackFlip: once a custom padstack's F.Cu entry has moved to B.Cu, the
/// pad still reads a shape and size for the layer that stands for all layers.
#[test]
fn custom_padstack_flip_keeps_all_layers_readable() {
    let mut pad = Pad::default();
    pad.set_attribute(lf_board::PadAttrib::Smd);
    pad.padstack.set_shape(PadShape::Circle, PcbLayerId::F_CU);
    pad.padstack
        .set_size(Vector2I::new(500_000, 500_000), PcbLayerId::F_CU);
    pad.set_layer_set(lf_board::LayerSet::from_layers(&[PcbLayerId::F_CU]));
    pad.padstack.set_mode(PadstackMode::Custom);
    pad.flip(
        Vector2I::default(),
        FlipDirection::TopBottom,
        None,
        &|l: PcbLayerId| l.flipped(2),
    );
    assert_eq!(pad.shape(PcbLayerId::F_CU), PadShape::Circle);
    assert_eq!(
        pad.size(PcbLayerId::F_CU, None),
        Vector2I::new(500_000, 500_000)
    );
}

/// A reference image in a footprint is in board coordinates: moving the footprint moves it, and
/// turning the footprint turns it about the footprint's anchor.
#[test]
fn a_footprint_reference_image_follows_the_footprint() {
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAIAAACQd1PeAAAACXBIWXMAAA7EAAAOxAGVKw4bAAAADElEQVR42mP4z8AAAAMBAQD3A0FDAAAAAElFTkSuQmCC";
    let child = format!(
        "\t\t(image\n\t\t\t(at 20 0)\n\t\t\t(layer \"F.Fab\")\n\t\t\t(data \"{PNG}\")\n\t\t\t(uuid \"00000000-0000-0000-0000-000000000003\")\n\t\t)\n"
    );
    let image_of = |board: &Board| {
        board
            .items()
            .find_map(|(_, i)| match i {
                BoardItem::ReferenceImage(i) => Some((**i).clone()),
                _ => None,
            })
            .unwrap()
    };
    let mut board = read_board(&board_with_footprint(&child)).unwrap();
    let id = only_footprint(&board);
    let start = image_of(&board).pos;
    board
        .move_footprint(&id, Vector2I::new(10 * MM, 5 * MM))
        .unwrap();
    assert_eq!(image_of(&board).pos, start + Vector2I::new(10 * MM, 5 * MM));
    let footprint_at = footprint(&board, &id).transform.translate;
    board
        .rotate_footprint(&id, footprint_at, EdaAngle(90.0))
        .unwrap();
    let turned = image_of(&board);
    assert_eq!(turned.orientation, EdaAngle(90.0));
    assert_eq!(
        turned.pos,
        (start + Vector2I::new(10 * MM, 5 * MM)).rotate_about(footprint_at, EdaAngle(90.0))
    );
    // A flip mirrors the image about the anchor, top to bottom, and writes its pixels again as
    // a new PNG.
    board
        .flip_footprint(&id, footprint_at, FlipDirection::TopBottom)
        .unwrap();
    let flipped = image_of(&board);
    assert_eq!(flipped.pos.y, 2 * footprint_at.y - turned.pos.y);
    assert_eq!(flipped.orientation, EdaAngle(270.0));
    assert_eq!(flipped.layer, PcbLayerId::B_FAB);
    assert!(flipped.mirrored_y);
    assert_ne!(flipped.data, turned.data);
    // What the file holds after the flip reads back as the same image, less what only memory
    // keeps: the pixels and the mirror flag.
    let again = read_board(&write_board(&board).unwrap()).unwrap();
    assert_eq!(
        image_of(&again),
        lf_board::ReferenceImage {
            pixels: None,
            mirrored_y: false,
            ..flipped
        }
    );
}

/// A footprint holding an image whose data isn't a PNG refuses to flip, and nothing changes.
#[test]
fn a_footprint_with_an_image_that_is_not_a_png_refuses_to_flip() {
    // A JPEG header: start of image, a one pixel frame, end of image.
    let child = "\t\t(image\n\t\t\t(at 20 0)\n\t\t\t(data \"/9j/wAALCAABAAEBAREA/9k=\")\n\t\t\t(uuid \"00000000-0000-0000-0000-000000000003\")\n\t\t)\n";
    let mut board = read_board(&board_with_footprint(child)).unwrap();
    let id = only_footprint(&board);
    let before = board.clone();
    assert!(matches!(
        board.flip_footprint(&id, Vector2I::default(), FlipDirection::TopBottom),
        Err(lf_board::BoardError::ImageUnreadable(_))
    ));
    assert_eq!(board, before);
}

/// A footprint shape's stroke width goes out scaled by the footprint and back, rounding each
/// time (`PCB_SHAPE::GetWidth`, then `unbakeLinear`); a text box's border is divided by the
/// scale when read (`PCB_SHAPE::SetWidth`) and multiplied back when written. The expected
/// widths are what kicad-cli writes for the same board.
#[test]
fn a_scaled_footprint_writes_kicads_stroke_widths() {
    let children = "\t\t(fp_line (start 0 0) (end 1 0) (stroke (width 0.000001) (type solid)) (layer \"F.Fab\") (uuid \"00000000-0000-0000-0000-000000000002\"))\n\t\t(fp_line (start 0 1) (end 1 1) (stroke (width 0.000003) (type solid)) (layer \"F.Fab\") (uuid \"00000000-0000-0000-0000-000000000003\"))\n\t\t(fp_line (start 0 2) (end 1 2) (stroke (width 0.000007) (type solid)) (layer \"F.Fab\") (uuid \"00000000-0000-0000-0000-000000000004\"))\n\t\t(fp_text_box \"T\" (start 0 3) (end 2 4) (margins 0.1 0.1 0.1 0.1) (layer \"F.Fab\") (uuid \"00000000-0000-0000-0000-000000000005\") (effects (font (size 1 1) (thickness 0.15))) (border yes) (stroke (width 0.000007) (type solid)) (knockout no))\n";
    for (scale, widths) in [
        ("1.3 1.3", ["0.000001", "0.000003", "0.000007", "0.000007"]),
        ("0.5 0.5", ["0.000002", "0.000004", "0.000008", "0.000007"]),
        ("0.3 1.3", ["0.000001", "0.000003", "0.000008", "0.000007"]),
    ] {
        let text =
            board_with_footprint(children).replace("(scale 1 1)", &format!("(scale {scale})"));
        let written = write_board(&read_board(&text).unwrap()).unwrap();
        let got: Vec<&str> = written
            .lines()
            .filter_map(|l| l.trim().strip_prefix("(width "))
            .map(|w| w.trim_end_matches(')'))
            .collect();
        assert_eq!(got, widths, "scale {scale}");
    }
}

/// `FOOTPRINT::cmp_drawings` compares ellipses in the board frame: in a footprint turned a
/// quarter turn, the ellipse with the smaller library x comes second, as kicad-cli writes it.
#[test]
fn ellipses_sort_by_their_board_frame_values() {
    let ellipse = |x: &str, y: &str, uuid: &str| {
        format!(
            "\t\t(fp_ellipse (center {x} {y}) (major_radius 0.5) (minor_radius 0.25) (rotation_angle 0) (stroke (width 0.1) (type solid)) (layer \"F.Fab\") (uuid \"00000000-0000-0000-0000-0000000000{uuid}\"))\n"
        )
    };
    let children = format!("{}{}", ellipse("0", "1", "a2"), ellipse("1", "0", "a1"));
    let text = board_with_footprint(&children).replace("(rotate 0)", "(rotate 90)");
    let written = write_board(&read_board(&text).unwrap()).unwrap();
    let at = |uuid: &str| written.find(&format!("0000000000{uuid}\"")).unwrap();
    assert!(at("a1") < at("a2"), "{written}");
}

/// `cmp_drawings` sorts by `GetShape()`, the board-frame kind: in a footprint turned off the
/// quarter turns a rectangle is a polygon of its four corners, so it sorts after an arc and
/// after a three-point polygon, as `kicad-cli pcb upgrade` writes this footprint.
#[test]
fn a_turned_footprints_rectangle_sorts_as_a_polygon() {
    let board = read_board(
        "(kicad_pcb (version 20260206) (generator \"pcbnew\")\n\
         (footprint \"t:t\" (layer \"F.Cu\") (uuid \"00000000-0000-0000-0000-0000000000f1\") (at 100 100 75)\n\
          (fp_rect (start -1 -1) (end 2 2) (stroke (width 0.12) (type solid)) (fill no) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-000000000001\"))\n\
          (fp_arc (start 1 -1) (mid 0 0) (end -1 -1) (stroke (width 0.12) (type solid)) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-000000000002\"))\n\
          (fp_poly (pts (xy 0 0) (xy 1 0) (xy 1 1)) (stroke (width 0.12) (type solid)) (fill no) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-000000000003\"))))",
    )
    .unwrap();
    let text = write_board(&board).unwrap();
    let order: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| ["(fp_rect", "(fp_arc", "(fp_poly"].contains(l))
        .collect();
    assert_eq!(order, ["(fp_arc", "(fp_poly", "(fp_rect"], "{text}");
}
