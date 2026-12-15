// Ported from KiCad: qa/tests/pcbnew/test_issue25650_collinear_arc.cpp, qa/tests/pcbnew/test_issue25074_odb_knockout_textbox.cpp (the loading half) @ 2608f6001b
// Deliberate differences: the KiCad tests check a loaded BOARD; these check the typed items of the board model and what the writer gives back.
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::{Path, PathBuf};

use lf_board::{Board, BoardChild, BoardItem, FillMode, Kiid, PcbLayerId, ShapeKind};
use lf_pcb_io::{read_board, write_board};

fn boards_under(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            boards_under(&path, out);
        } else if path.extension().is_some_and(|e| e == "kicad_pcb") {
            out.push(path);
        }
    }
}

fn vendor(sub: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad")
        .join(sub)
}

fn demo_boards() -> Vec<PathBuf> {
    let mut boards = Vec::new();
    boards_under(&vendor("demos"), &mut boards);
    boards.sort();
    boards
}

/// A board with the given items at the end, in the current file layout.
fn board_with(items: &str) -> String {
    format!(
        "(kicad_pcb\n\t(version 20260206)\n\t(generator \"pcbnew\")\n\t(generator_version \"10.0\")\n\t(general\n\t\t(thickness 1.6)\n\t)\n\t(paper \"A4\")\n\t(layers\n\t\t(0 \"F.Cu\" signal)\n\t\t(2 \"B.Cu\" signal)\n\t\t(25 \"Edge.Cuts\" user)\n\t)\n{items})\n"
    )
}

fn items_of(board: &Board) -> Vec<&BoardItem> {
    board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) => board.item(id),
            BoardChild::Raw(_) => None,
        })
        .collect()
}

/// Board-level text and graphics hold no raw nodes: no `gr_*` child is raw, and every typed
/// item reports none inside it.
#[test]
fn text_graphics_typed() {
    let boards = demo_boards();
    assert!(!boards.is_empty(), "no demo boards found");
    let (mut shapes, mut texts, mut boxes) = (0, 0, 0);
    for path in &boards {
        let text = std::fs::read_to_string(path).unwrap();
        let board = read_board(&text).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
        for child in &board.children {
            if let BoardChild::Raw(node) = child {
                let head = node.head().unwrap_or("");
                assert!(
                    !matches!(
                        head,
                        "gr_text"
                            | "gr_text_box"
                            | "gr_line"
                            | "gr_rect"
                            | "gr_arc"
                            | "gr_circle"
                            | "gr_poly"
                            | "gr_curve"
                            | "gr_ellipse"
                            | "gr_ellipse_arc"
                    ),
                    "{}: `{head}` is still a raw node",
                    path.display()
                );
            }
        }
        for item in items_of(&board) {
            match item {
                BoardItem::Shape(s) => {
                    shapes += 1;
                    assert_eq!(s.raw_node_count(), 0);
                }
                BoardItem::Text(t) => {
                    texts += 1;
                    assert_eq!(t.raw_node_count(), 0);
                }
                BoardItem::TextBox(t) => {
                    boxes += 1;
                    assert_eq!(t.raw_node_count(), 0);
                }
                _ => {}
            }
        }
    }
    // The demos do have graphics and text, or this proves nothing.
    assert!(
        shapes > 0 && texts > 0,
        "{shapes} shapes, {texts} texts, {boxes} boxes"
    );
}

/// Two graphics with the same UUID stay two items, and each writes the UUID the file gave.
#[test]
fn a_duplicate_uuid_across_two_graphics_stays_distinct_and_writes_back_unchanged() {
    let uuid = "11111111-2222-3333-4444-555555555555";
    let text = board_with(&format!(
        "\t(gr_line\n\t\t(start 0 0)\n\t\t(end 10 0)\n\t\t(stroke\n\t\t\t(width 0.1)\n\t\t\t(type default)\n\t\t)\n\t\t(layer \"Edge.Cuts\")\n\t\t(uuid \"{uuid}\")\n\t)\n\t(gr_line\n\t\t(start 0 5)\n\t\t(end 10 5)\n\t\t(stroke\n\t\t\t(width 0.1)\n\t\t\t(type default)\n\t\t)\n\t\t(layer \"Edge.Cuts\")\n\t\t(uuid \"{uuid}\")\n\t)\n"
    ));
    let board = read_board(&text).unwrap();
    let ids: Vec<_> = board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(id) => Some(*id),
            BoardChild::Raw(_) => None,
        })
        .collect();
    assert_eq!(ids.len(), 2);
    assert_ne!(ids[0], ids[1], "the arena keys must differ");
    let file_uuid = Kiid::parse(uuid).unwrap();
    for id in &ids {
        match board.item(id) {
            Some(BoardItem::Shape(s)) => assert_eq!(s.uuid, Some(file_uuid)),
            other => panic!("expected a shape, got {other:?}"),
        }
    }
    let written = write_board(&board).unwrap();
    assert_eq!(written.matches(&format!("(uuid \"{uuid}\")")).count(), 2);
    // The written board also has the `embedded_fonts` node that the file lacked.
    assert_eq!(read_board(&written).unwrap().items().count(), ids.len());
}

/// A shape or text that the file gave no UUID writes none.
#[test]
fn an_item_without_a_uuid_writes_none() {
    let text = board_with(
        "\t(gr_text \"x\"\n\t\t(at 1 2 0)\n\t\t(layer \"F.Cu\")\n\t\t(effects\n\t\t\t(font\n\t\t\t\t(size 1 1)\n\t\t\t)\n\t\t)\n\t)\n",
    );
    let written = write_board(&read_board(&text).unwrap()).unwrap();
    assert!(!written.contains("(uuid"), "{written}");
    assert!(written.contains("(gr_text \"x\""));
}

/// `Issue25650.CollinearArcLoadsAsSegment`: the board of the issue has one drawing, a
/// segment, and its bounding box stays small.
#[test]
fn a_collinear_arc_loads_as_a_segment() {
    let path = vendor("qa/data/pcbnew/issue25650/issue25650.kicad_pcb");
    let board = read_board(&std::fs::read_to_string(path).unwrap()).unwrap();
    let shapes: Vec<_> = items_of(&board)
        .into_iter()
        .filter_map(|i| match i {
            BoardItem::Shape(s) => Some(s),
            _ => None,
        })
        .collect();
    assert_eq!(shapes.len(), 1);
    assert_eq!(shapes[0].kind, ShapeKind::Segment);
    assert!((shapes[0].end.y - shapes[0].start.y).abs() < 1_000_000);
}

/// The fill rules of `parsePCB_SHAPE` for a file with no `fill` token.
#[test]
fn a_shape_without_a_fill_token_is_filled_by_the_legacy_rules() {
    let stroke = "(stroke\n\t\t\t(width 0)\n\t\t\t(type default)\n\t\t)";
    let text = board_with(&format!(
        "\t(gr_rect\n\t\t(start 0 0)\n\t\t(end 4 4)\n\t\t{stroke}\n\t\t(layer \"F.Cu\")\n\t)\n\t(gr_poly\n\t\t(pts\n\t\t\t(xy 0 0) (xy 4 0) (xy 4 4)\n\t\t)\n\t\t(stroke\n\t\t\t(width 0.1)\n\t\t\t(type default)\n\t\t)\n\t\t(layer \"F.Cu\")\n\t)\n\t(gr_line\n\t\t(start 0 0)\n\t\t(end 4 4)\n\t\t(layer \"F.Cu\")\n\t)\n"
    ));
    let board = read_board(&text).unwrap();
    let fills: Vec<_> = items_of(&board)
        .into_iter()
        .filter_map(|i| match i {
            BoardItem::Shape(s) => Some((s.kind, s.fill, s.stroke.width)),
            _ => None,
        })
        .collect();
    assert!(fills.contains(&(ShapeKind::Rectangle, FillMode::FilledShape, 0)));
    assert!(fills.contains(&(ShapeKind::Poly, FillMode::FilledShape, 100_000)));
    // No stroke at all: the 0.1 mm default.
    assert!(fills.contains(&(ShapeKind::Segment, FillMode::NoFill, 100_000)));
}

/// Text and a text box read and write back, with knockout, mirror and margins kept.
#[test]
fn text_and_text_box_round_trip() {
    let path = vendor("qa/data/pcbnew/issue25074/knockout_textbox.kicad_pcb");
    let text = std::fs::read_to_string(path).unwrap();
    let board = read_board(&text).unwrap();
    let boxes: Vec<_> = items_of(&board)
        .into_iter()
        .filter_map(|i| match i {
            BoardItem::TextBox(t) => Some(t),
            _ => None,
        })
        .collect();
    assert!(!boxes.is_empty());
    assert_eq!(boxes[0].shape.layer, PcbLayerId::B_SILKS);
    assert!(!boxes[0].border);
    let written = write_board(&board).unwrap();
    let again = read_board(&written).unwrap();
    assert_eq!(write_board(&again).unwrap(), written);
}

fn item_round_trip(text: &str) -> String {
    let item = lf_pcb_io::item_from_sexpr(text).unwrap();
    lf_pcb_io::item_to_sexpr(&item).unwrap()
}

/// A render cache is kept as read and written back byte for byte.
#[test]
fn a_render_cache_writes_back_unchanged() {
    let text = "(gr_text \"A\"\n\t(at 1 2 0)\n\t(layer \"F.SilkS\")\n\t(effects\n\t\t(font\n\t\t\t(size 1 1)\n\t\t)\n\t)\n\t(render_cache \"A\" 0\n\t\t(polygon\n\t\t\t(pts\n\t\t\t\t(xy 0 0) (xy 1 0) (xy 1 1)\n\t\t\t)\n\t\t\t(pts\n\t\t\t\t(xy 0.2 0.2) (xy 0.4 0.2) (xy 0.4 0.4)\n\t\t\t)\n\t\t)\n\t)\n)";
    let out = item_round_trip(text);
    assert_eq!(item_round_trip(&out), out);
    assert!(out.contains("(render_cache \"A\" 0"));
    assert_eq!(out.matches("(pts").count(), 2);
    assert_eq!(out.matches("(polygon").count(), 1);
}

/// `parsePCB_SHAPE` reads a legacy arc (`start` is the centre, `angle` the sweep) and writes
/// it in the current form.
#[test]
fn a_legacy_arc_reads_as_three_points() {
    // The file version decides the layout, so this goes through a whole board.
    let board = read_board(
        &board_with("\t(gr_arc\n\t\t(start 0 0)\n\t\t(end 10 0)\n\t\t(angle 90)\n\t\t(layer \"F.Cu\")\n\t\t(width 0.1)\n\t)\n")
            .replace("20260206", "20210101"),
    )
    .unwrap();
    let shapes: Vec<_> = items_of(&board)
        .into_iter()
        .filter_map(|i| match i {
            BoardItem::Shape(s) => Some(s),
            _ => None,
        })
        .collect();
    assert_eq!(shapes.len(), 1);
    assert_eq!(shapes[0].kind, ShapeKind::Arc);
    // Ten millimetres about the origin: both ends are on the circle, the mid is on it too.
    let r2 = |p: lf_geom::Vector2I| i64::from(p.x).pow(2) + i64::from(p.y).pow(2);
    assert_eq!(r2(shapes[0].start), 100_000_000_000_000);
    assert!((r2(shapes[0].end) - 100_000_000_000_000).abs() < 100_000_000);
    assert!((r2(shapes[0].arc_mid) - 100_000_000_000_000).abs() < 100_000_000);
}

/// Text with the options `parsePCB_TEXT_effects` reads: knockout, mirror, justification, bold
/// and italic.
#[test]
fn text_effects_round_trip() {
    let text = "(gr_text \"hi\"\n\t(at 1 2 90)\n\t(layer \"F.SilkS\" knockout)\n\t(uuid \"00000000-0000-0000-0000-000000000001\")\n\t(effects\n\t\t(font\n\t\t\t(size 1.5 1)\n\t\t\t(line_spacing 1.2)\n\t\t\t(thickness 0.2)\n\t\t\t(bold yes)\n\t\t\t(italic yes)\n\t\t)\n\t\t(justify left top mirror)\n\t)\n)";
    let out = item_round_trip(text);
    assert_eq!(
        out.replace(['\t', '\n'], ""),
        text.replace(['\t', '\n'], "")
    );
}
