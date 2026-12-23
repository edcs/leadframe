// Ported from KiCad: none (Leadframe's public command interface)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `align_items`, `distribute_items`, `position_relative`, `swap_positions` and
//! `swap_pad_nets`.

#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;

use lf_api::{ApiError, Command, Envelope, ErrorCode, Workspace};
use lf_board::{BoardItem, ItemId};
use lf_commit::Origin;
use serde_json::{Value, json};

const DEMO: &str = "pic_programmer";
/// Four footprints of different sizes near the top of the demo, at different X and Y.
const SELECTION: [&str; 4] = ["R10", "C5", "R7", "C9"];

fn demo(name: &str) -> Workspace {
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer")
        .join(format!("{DEMO}.kicad_pcb"));
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-arrange")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = format!("{DEMO}.kicad_pcb");
    std::fs::copy(src, dir.join(&file)).unwrap();
    let mut ws = Workspace::new(dir);
    run(&mut ws, json!({"command": "open_board", "path": file})).unwrap();
    ws
}

/// The demo board with `extra` items added to the end of its file.
fn demo_with(name: &str, extra: &str) -> Workspace {
    let src = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/demos/pic_programmer")
        .join(format!("{DEMO}.kicad_pcb"));
    let text = std::fs::read_to_string(src).unwrap();
    let end = text.trim_end().rfind(')').unwrap();
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/tmp/lf-api-arrange")
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = format!("{DEMO}.kicad_pcb");
    std::fs::write(dir.join(&file), format!("{}{extra}\n)\n", &text[..end])).unwrap();
    let mut ws = Workspace::new(dir);
    run(&mut ws, json!({"command": "open_board", "path": file})).unwrap();
    ws
}

fn run(ws: &mut Workspace, command: Value) -> Result<Value, ApiError> {
    let command: Command = serde_json::from_value(command).unwrap();
    ws.execute(
        Envelope::new(command),
        Origin::Agent {
            client: "test".into(),
        },
    )
    .map(|(v, _)| v)
}

fn key(ws: &Workspace, reference: &str) -> ItemId {
    let board = &ws.documents()[0].board;
    board
        .items()
        .find_map(|(k, item)| match item {
            BoardItem::Footprint(fp)
                if lf_api::view::field_text(board, fp, "Reference") == reference =>
            {
                Some(*k)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no {reference}"))
}

/// A footprint's box without its text, as Align and Distribute use it: left, top, right,
/// bottom in nanometres.
fn bbox(ws: &Workspace, reference: &str) -> [i64; 4] {
    item(ws, &key(ws, reference))
}

/// An item's box as Align and Distribute use it.
fn item(ws: &Workspace, id: &ItemId) -> [i64; 4] {
    let doc = &ws.documents()[0];
    let other = |id: &ItemId| {
        doc.inspector()
            .fresh_bounding_box(&doc.board, id)
            .map(|[x0, y0, x1, y1]| {
                lf_geom::Box2I::new(
                    lf_geom::Vector2I::new(x0 as i32, y0 as i32),
                    lf_geom::Vector2I::new((x1 - x0) as i32, (y1 - y0) as i32),
                )
            })
    };
    let b = lf_board::item_box::item_box(&doc.board, id, true, &other).unwrap();
    [
        i64::from(b.origin.x),
        i64::from(b.origin.y),
        i64::from(b.right()),
        i64::from(b.bottom()),
    ]
}

fn boxes(ws: &Workspace) -> Vec<[i64; 4]> {
    SELECTION.iter().map(|r| bbox(ws, r)).collect()
}

/// `BOX2I::Centre` along one axis: the start plus half the size, rounded toward zero.
fn centre(b: &[i64; 4], axis: usize) -> i64 {
    b[axis] + (b[axis + 2] - b[axis]) / 2
}

fn align(to: &str) -> (Vec<[i64; 4]>, Vec<[i64; 4]>) {
    let mut ws = demo(&format!("align-{to}"));
    let before = boxes(&ws);
    let result = run(
        &mut ws,
        json!({"command": "align_items", "ids": SELECTION, "to": to}),
    )
    .unwrap();
    assert_eq!(result["revision"], 1, "{result}");
    (before, boxes(&ws))
}

/// Every box moved along `axis` only (0 for X, 1 for Y), by the same amount at both edges.
fn moved_along(before: &[[i64; 4]], after: &[[i64; 4]], axis: usize) {
    let other = 1 - axis;
    for (b, a) in before.iter().zip(after) {
        assert_eq!(
            (b[other], b[other + 2]),
            (a[other], a[other + 2]),
            "{b:?} {a:?}"
        );
        assert_eq!(a[axis] - b[axis], a[axis + 2] - b[axis + 2], "{b:?} {a:?}");
    }
}

#[test]
fn align_top_meets_the_highest_top() {
    let (before, after) = align("top");
    moved_along(&before, &after, 1);
    let top = before.iter().map(|b| b[1]).min().unwrap();
    assert!(after.iter().all(|b| b[1] == top), "{after:?}");
}

#[test]
fn align_bottom_meets_the_lowest_bottom() {
    let (before, after) = align("bottom");
    moved_along(&before, &after, 1);
    let bottom = before.iter().map(|b| b[3]).max().unwrap();
    assert!(after.iter().all(|b| b[3] == bottom), "{after:?}");
}

#[test]
fn align_left_meets_the_leftmost_edge() {
    let (before, after) = align("left");
    moved_along(&before, &after, 0);
    let left = before.iter().map(|b| b[0]).min().unwrap();
    assert!(after.iter().all(|b| b[0] == left), "{after:?}");
}

#[test]
fn align_right_meets_the_rightmost_edge() {
    let (before, after) = align("right");
    moved_along(&before, &after, 0);
    let right = before.iter().map(|b| b[2]).max().unwrap();
    assert!(after.iter().all(|b| b[2] == right), "{after:?}");
}

#[test]
fn align_center_x_meets_the_leftmost_centre() {
    let (before, after) = align("center_x");
    moved_along(&before, &after, 0);
    let x = before.iter().map(|b| centre(b, 0)).min().unwrap();
    assert!(after.iter().all(|b| centre(b, 0) == x), "{after:?}");
}

#[test]
fn align_center_y_meets_the_highest_centre() {
    let (before, after) = align("center_y");
    moved_along(&before, &after, 1);
    let y = before.iter().map(|b| centre(b, 1)).min().unwrap();
    assert!(after.iter().all(|b| centre(b, 1) == y), "{after:?}");
}

fn distribute(test: &str, by: &str) -> (Vec<[i64; 4]>, Vec<[i64; 4]>) {
    let mut ws = demo(&format!("{test}-{by}"));
    let before = boxes(&ws);
    let result = run(
        &mut ws,
        json!({"command": "distribute_items", "ids": SELECTION, "by": by}),
    )
    .unwrap();
    assert_eq!(result["revision"], 1, "{result}");
    (before, boxes(&ws))
}

/// The boxes in the order of `key`, before and after.
fn sorted_by(
    before: &[[i64; 4]],
    after: &[[i64; 4]],
    key: impl Fn(&[i64; 4]) -> i64,
) -> Vec<([i64; 4], [i64; 4])> {
    let mut pairs: Vec<_> = before.iter().copied().zip(after.iter().copied()).collect();
    pairs.sort_by_key(|(b, _)| key(b));
    pairs
}

fn even(values: &[i64]) {
    let steps: Vec<i64> = values.windows(2).map(|w| w[1] - w[0]).collect();
    let (lo, hi) = (steps.iter().min().unwrap(), steps.iter().max().unwrap());
    assert!(hi - lo <= 1, "{values:?}: steps {steps:?}");
}

fn distribute_centres(by: &str, axis: usize) {
    let (before, after) = distribute("centres", by);
    moved_along(&before, &after, axis);
    let pairs = sorted_by(&before, &after, |b| centre(b, axis));
    let centres: Vec<i64> = pairs.iter().map(|(_, a)| centre(a, axis)).collect();
    even(&centres);
}

fn distribute_gaps(by: &str, axis: usize) {
    let (before, after) = distribute("gaps", by);
    moved_along(&before, &after, axis);
    let pairs = sorted_by(&before, &after, |b| b[axis]);
    let gaps: Vec<i64> = pairs
        .windows(2)
        .map(|w| w[1].1[axis] - w[0].1[axis + 2])
        .collect();
    let (lo, hi) = (gaps.iter().min().unwrap(), gaps.iter().max().unwrap());
    assert!(hi - lo <= 1, "gaps {gaps:?}");
}

#[test]
fn distribute_horizontal_centers_spaces_the_centres_evenly() {
    distribute_centres("horizontal_centers", 0);
}

#[test]
fn distribute_vertical_centers_spaces_the_centres_evenly() {
    distribute_centres("vertical_centers", 1);
}

#[test]
fn distribute_horizontal_gaps_leaves_even_gaps() {
    distribute_gaps("horizontal_gaps", 0);
}

#[test]
fn distribute_vertical_gaps_leaves_even_gaps() {
    distribute_gaps("vertical_gaps", 1);
}

#[test]
fn distribute_keeps_the_outer_items() {
    for (by, axis) in [
        ("horizontal_centers", 0),
        ("horizontal_gaps", 0),
        ("vertical_centers", 1),
        ("vertical_gaps", 1),
    ] {
        let (before, after) = distribute("outer", by);
        let pairs = if by.ends_with("centers") {
            sorted_by(&before, &after, |b| centre(b, axis))
        } else {
            sorted_by(&before, &after, |b| b[axis])
        };
        let (first, last) = (pairs[0], pairs[pairs.len() - 1]);
        assert_eq!(first.0, first.1, "{by}");
        assert_eq!(last.0, last.1, "{by}");
        assert!(pairs.iter().any(|(b, a)| b != a), "{by}: nothing moved");
    }
}

#[test]
fn align_one_item_keeps_the_revision() {
    let mut ws = demo("align-one");
    let before = ws.documents()[0].board.clone();
    let result = run(
        &mut ws,
        json!({"command": "align_items", "ids": ["R10"], "to": "top"}),
    )
    .unwrap();
    assert_eq!(result["revision"], 0, "{result}");
    assert_eq!(result["changed"], json!([]));
    // Two pads of one footprint are one item.
    let result = run(
        &mut ws,
        json!({"command": "align_items", "ids": ["C5.1", "C5.2"], "to": "left"}),
    )
    .unwrap();
    assert_eq!(result["revision"], 0, "{result}");
    // Two items for a distribution are too few.
    let result = run(
        &mut ws,
        json!({"command": "distribute_items", "ids": ["R10", "C5"], "by": "horizontal_gaps"}),
    )
    .unwrap();
    assert_eq!(result["revision"], 0, "{result}");
    let board = &ws.documents()[0].board;
    assert!(board.items().all(|(k, i)| before.item(k) == Some(i)));
}

#[test]
fn align_goes_in_a_batch() {
    let mut ws = demo("align-batch");
    let result = run(
        &mut ws,
        json!({"command": "batch", "commands": [
            {"command": "align_items", "ids": SELECTION, "to": "top"},
            {"command": "distribute_items", "ids": SELECTION, "by": "horizontal_gaps"},
        ]}),
    )
    .unwrap();
    assert_eq!(result["revision"], 1, "{result}");
    let after = boxes(&ws);
    // The distribution saw the aligned boxes: every top is still the same.
    assert!(after.windows(2).all(|w| w[0][1] == w[1][1]), "{after:?}");
    run(&mut ws, json!({"command": "undo"})).unwrap();
    let mut fresh = demo("align-batch-fresh");
    assert_eq!(boxes(&ws), boxes(&fresh));
    // The same two commands one at a time give the same boxes.
    run(
        &mut fresh,
        json!({"command": "align_items", "ids": SELECTION, "to": "top"}),
    )
    .unwrap();
    run(
        &mut fresh,
        json!({"command": "distribute_items", "ids": SELECTION, "by": "horizontal_gaps"}),
    )
    .unwrap();
    assert_eq!(after, boxes(&fresh));
}

/// A pad stands for its footprint, with the pad's own box.
#[test]
fn a_pad_aligns_its_footprint_by_the_pad() {
    let mut ws = demo("align-pad");
    let fp_before = bbox(&ws, "C5");
    let r10 = bbox(&ws, "R10");
    run(
        &mut ws,
        json!({"command": "align_items", "ids": ["R10", "C5.2"], "to": "top"}),
    )
    .unwrap();
    let fp_after = bbox(&ws, "C5");
    // Either the pad's top met R10's, or R10's met the pad's: one of them moved.
    let dy = fp_after[1] - fp_before[1];
    let r10_after = bbox(&ws, "R10");
    assert!(dy != 0 || r10_after != r10);
    assert_eq!(fp_after[0], fp_before[0]);
}

/// A locked item is the one aligned to, and stays; with `include_locked` it moves too.
#[test]
fn a_locked_item_is_aligned_to() {
    let mut ws = demo("align-locked");
    run(
        &mut ws,
        json!({"command": "set_properties", "ids": ["R7"], "properties": {"Locked": true}}),
    )
    .unwrap();
    let before = boxes(&ws);
    run(
        &mut ws,
        json!({"command": "align_items", "ids": SELECTION, "to": "top"}),
    )
    .unwrap();
    let after = boxes(&ws);
    let r7 = SELECTION.iter().position(|r| *r == "R7").unwrap();
    assert_eq!(after[r7], before[r7]);
    assert!(after.iter().all(|b| b[1] == before[r7][1]), "{after:?}");

    let mut ws = demo("align-locked-included");
    run(
        &mut ws,
        json!({"command": "set_properties", "ids": ["R7"], "properties": {"Locked": true}}),
    )
    .unwrap();
    run(
        &mut ws,
        json!({"command": "align_items", "ids": SELECTION, "to": "top", "include_locked": true}),
    )
    .unwrap();
    let top = before.iter().map(|b| b[1]).min().unwrap();
    assert!(boxes(&ws).iter().all(|b| b[1] == top));
}

/// Distribute refuses a locked item, as the editor does nothing for it, unless
/// `include_locked`.
#[test]
fn distribute_refuses_a_locked_item() {
    let mut ws = demo("distribute-locked");
    run(
        &mut ws,
        json!({"command": "set_properties", "ids": ["C5"], "properties": {"Locked": true}}),
    )
    .unwrap();
    let e = run(
        &mut ws,
        json!({"command": "distribute_items", "ids": SELECTION, "by": "horizontal_centers"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(
        e.message.contains("C5") && e.message.contains("locked"),
        "{e:?}"
    );
    let result = run(
        &mut ws,
        json!({"command": "distribute_items", "ids": SELECTION, "by": "horizontal_centers",
               "include_locked": true}),
    )
    .unwrap();
    assert_eq!(result["revision"], 2, "{result}");
}

#[test]
fn an_unknown_alignment_is_refused() {
    let mut ws = demo("align-unknown");
    let e = run(
        &mut ws,
        json!({"command": "align_items", "ids": SELECTION, "to": "middle"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(e.message.contains("center_x"), "{e:?}");
    let e = run(
        &mut ws,
        json!({"command": "distribute_items", "ids": SELECTION, "by": "evenly"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
}

/// A footprint's field named with its footprint stays with it, though its box can be the
/// target, as in KiCad; named alone, it would move, and that is refused.
#[test]
fn a_footprint_child_stays_when_its_footprint_is_named() {
    let mut ws = demo("align-field");
    let field = {
        let board = &ws.documents()[0].board;
        let Some(BoardItem::Footprint(fp)) = board.item(&key(&ws, "C9")) else {
            panic!("no C9");
        };
        fp.fields[0].to_string()
    };
    run(
        &mut ws,
        json!({"command": "align_items", "ids": ["R10", "C5", "C9", field], "to": "top"}),
    )
    .unwrap();
    let after: Vec<[i64; 4]> = ["R10", "C5", "C9"].iter().map(|r| bbox(&ws, r)).collect();
    assert!(after.windows(2).all(|w| w[0][1] == w[1][1]), "{after:?}");

    let mut ws = demo("align-field-alone");
    let e = run(
        &mut ws,
        json!({"command": "align_items", "ids": ["R10", field], "to": "left"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument, "{e:?}");
}

/// An unlocked group holding a locked item is refused unless `include_locked`, as the moves
/// refuse it.
#[test]
fn a_group_holding_a_locked_item_is_refused() {
    const GROUP: &str = "a0000000-0000-4000-8000-000000000003";
    let extra = format!(
        r#"
	(gr_rect (start 150 50) (end 160 55) (stroke (width 0.2) (type solid)) (fill no)
		(layer "F.SilkS") (uuid "a0000000-0000-4000-8000-000000000001"))
	(gr_rect (start 165 50) (end 175 55) (stroke (width 0.2) (type solid)) (fill no) (locked yes)
		(layer "F.SilkS") (uuid "a0000000-0000-4000-8000-000000000002"))
	(group "Shapes" (uuid "{GROUP}") (members "a0000000-0000-4000-8000-000000000001"
		"a0000000-0000-4000-8000-000000000002"))"#
    );
    let mut ws = demo_with("align-group", &extra);
    let e = run(
        &mut ws,
        json!({"command": "align_items", "ids": ["R10", GROUP], "to": "top"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(
        e.message.contains(GROUP) && e.message.contains("locked"),
        "{e:?}"
    );
    let result = run(
        &mut ws,
        json!({"command": "align_items", "ids": ["R10", GROUP], "to": "top", "include_locked": true}),
    )
    .unwrap();
    assert_eq!(result["revision"], 1, "{result}");
}

/// A pad named with its footprint goes with it, as `FilterCollectorForHierarchy` drops it: C9
/// stays the fixed last item, as without the pad.
#[test]
fn distribute_drops_a_pad_named_with_its_footprint() {
    let mut with_pad = demo("distribute-pad");
    run(
        &mut with_pad,
        json!({"command": "distribute_items", "ids": ["R10", "C5", "C9", "C9.1"],
               "by": "horizontal_gaps"}),
    )
    .unwrap();
    let mut without = demo("distribute-no-pad");
    let c9 = bbox(&without, "C9");
    run(
        &mut without,
        json!({"command": "distribute_items", "ids": ["R10", "C5", "C9"], "by": "horizontal_gaps"}),
    )
    .unwrap();
    assert_eq!(bbox(&with_pad, "C9"), c9);
    for r in ["R10", "C5", "C9"] {
        assert_eq!(bbox(&with_pad, r), bbox(&without, r), "{r}");
    }
    // A footprint, its pad and one other are two items, too few, as KiCad does nothing.
    let mut few = demo("distribute-pad-few");
    let result = run(
        &mut few,
        json!({"command": "distribute_items", "ids": ["R10", "C9", "C9.1"], "by": "horizontal_gaps"}),
    )
    .unwrap();
    assert_eq!(result["revision"], 0, "{result}");
}

/// A group's box is its members' ported boxes grown by 0.25 mm (`PCB_GROUP::GetBoundingBox`),
/// a track's with the unit its box adds at the right and bottom.
#[test]
fn a_group_holding_a_track_aligns_by_the_ported_track_box() {
    const GROUP: &str = "a0000000-0000-4000-8000-000000000004";
    const TRACK: &str = "0a53cf87-4439-45d5-abab-22c3eec00414";
    let extra = format!(r#"(group "" (uuid "{GROUP}") (members "{TRACK}"))"#);
    for (to, edge) in [("right", 2), ("bottom", 3)] {
        let mut ws = demo_with(&format!("align-group-track-{to}"), &extra);
        run(
            &mut ws,
            json!({"command": "align_items", "ids": ["R10", GROUP], "to": to}),
        )
        .unwrap();
        let doc = &ws.documents()[0];
        let track = lf_board::Kiid::parse(TRACK).unwrap();
        let tb =
            lf_board::bounding_box::bounding_box(&doc.board, doc.board.item(&track).unwrap(), None)
                .unwrap();
        let group_edge = [tb.origin.x, tb.origin.y, tb.right(), tb.bottom()][edge] as i64 + 250_000;
        assert_eq!(bbox(&ws, "R10")[edge], group_edge, "{to}");
    }
}

/// Align runs no hierarchy filter (`GetSelections`): a pad named before its footprint gives the
/// footprint the pad's box, as the first named wins; named after it, the footprint's own box.
/// Leadframe goes by the order named; KiCad's order follows pointer order (`SELECTION::Add`
/// keeps its items sorted by address), so its choice can differ.
#[test]
fn align_takes_the_first_named_box_of_a_footprint() {
    let aligned = |name: &str, ids: Value| {
        let mut ws = demo(name);
        run(
            &mut ws,
            json!({"command": "align_items", "ids": ids, "to": "top"}),
        )
        .unwrap();
        (bbox(&ws, "C9"), bbox(&ws, "R10"))
    };
    let pad_first = aligned("align-pad-first", json!(["C9.1", "C9", "R10"]));
    let pad_alone = aligned("align-pad-alone", json!(["C9.1", "R10"]));
    let fp_first = aligned("align-fp-first", json!(["C9", "C9.1", "R10"]));
    let fp_alone = aligned("align-fp-alone", json!(["C9", "R10"]));
    assert_eq!(pad_first, pad_alone);
    assert_eq!(fp_first, fp_alone);
    assert_ne!(pad_first, fp_first);
}

/// A field named with its footprint is an item of its own: it can be the target, and it stays
/// with its footprint.
#[test]
fn align_can_line_up_on_a_field_named_with_its_footprint() {
    let mut ws = demo("align-field-target");
    let c9 = key(&ws, "C9");
    let field = {
        let Some(BoardItem::Footprint(fp)) = ws.documents()[0].board.item(&c9) else {
            panic!("no C9");
        };
        fp.fields[0]
    };
    let field_top = item(&ws, &field)[1];
    assert!(field_top < bbox(&ws, "C9")[1] && field_top < bbox(&ws, "C5")[1]);
    run(
        &mut ws,
        json!({"command": "align_items", "ids": ["C5", "C9", field.to_string()], "to": "top"}),
    )
    .unwrap();
    assert_eq!(bbox(&ws, "C5")[1], field_top);
    assert_eq!(bbox(&ws, "C9")[1], field_top);
}

/// A group holding C9, named with C9's field or pad: the field is selected through the group and
/// stays, the pad's footprint is already carried by the group and is dropped, and C9 moves once.
#[test]
fn align_moves_a_footprint_once_under_a_named_group() {
    const GROUP: &str = "a0000000-0000-4000-8000-000000000005";
    let extra =
        format!(r#"(group "G" (uuid "{GROUP}") (members "00000000-0000-0000-0000-00005a250c34"))"#);
    let field = {
        let ws = demo("align-group-c9-probe");
        let Some(BoardItem::Footprint(fp)) = ws.documents()[0].board.item(&key(&ws, "C9")) else {
            panic!("no C9");
        };
        fp.fields[0].to_string()
    };
    for (name, child) in [("field", field.as_str()), ("pad", "C9.1")] {
        let mut ws = demo_with(&format!("align-group-c9-{name}"), &extra);
        let field_key = lf_board::Kiid::parse(&field).unwrap();
        let (c9_before, field_before) = (bbox(&ws, "C9"), item(&ws, &field_key));
        let result = run(
            &mut ws,
            json!({"command": "align_items", "ids": ["R10", GROUP, child], "to": "bottom"}),
        )
        .unwrap();
        assert_eq!(result["revision"], 1, "{name}: {result}");
        // C9 and its field moved together, by one offset: C9 moved once.
        let (c9_after, field_after) = (bbox(&ws, "C9"), item(&ws, &field_key));
        let dy = c9_after[1] - c9_before[1];
        assert_eq!(c9_after[0], c9_before[0], "{name}");
        assert_eq!(field_after[1] - field_before[1], dy, "{name}");
        if name == "pad" {
            // The pad is dropped: the same as the group with R10 alone.
            let mut alone = demo_with(&format!("align-group-c9-{name}-alone"), &extra);
            run(
                &mut alone,
                json!({"command": "align_items", "ids": ["R10", GROUP], "to": "bottom"}),
            )
            .unwrap();
            assert_eq!(c9_after, bbox(&alone, "C9"));
            assert_eq!(bbox(&ws, "R10"), bbox(&alone, "R10"));
        }
    }
}

fn run_envelope(ws: &mut Workspace, envelope: Value) -> Result<Value, ApiError> {
    let envelope: Envelope = serde_json::from_value(envelope).unwrap();
    ws.execute(
        envelope,
        Origin::Agent {
            client: "test".into(),
        },
    )
    .map(|(v, _)| v)
}

fn pad_key(ws: &Workspace, name: &str) -> ItemId {
    lf_inspect::pad_by_ref(&ws.documents()[0].board, name)
        .unwrap()
        .unwrap_or_else(|| panic!("no {name}"))
}

/// An item's `GetPosition()`.
fn position(ws: &Workspace, id: &ItemId) -> lf_geom::Vector2I {
    lf_board::selection::item_position(&ws.documents()[0].board, id, &|_| None).unwrap()
}

fn footprint(ws: &Workspace, reference: &str) -> lf_board::Footprint {
    match ws.documents()[0].board.item(&key(ws, reference)) {
        Some(BoardItem::Footprint(fp)) => (**fp).clone(),
        _ => unreachable!(),
    }
}

fn net_of(ws: &Workspace, id: &ItemId) -> Option<String> {
    ws.documents()[0]
        .board
        .item(id)
        .and_then(|i| i.net())
        .map(str::to_string)
}

/// The selection's anchor (its top-left footprint's position) goes to the pad's position plus
/// the offset.
#[test]
fn position_relative_to_a_pad() {
    let mut ws = demo("position-relative-pad");
    let pad = position(&ws, &pad_key(&ws, "C5.1"));
    // The pad's board position, near C5, not its place in C5's own frame.
    let c5 = position(&ws, &key(&ws, "C5"));
    assert!(
        (pad - c5).x.abs() < 5_000_000 && (pad - c5).y.abs() < 5_000_000,
        "{pad:?}"
    );
    let (r10, r7) = (
        position(&ws, &key(&ws, "R10")),
        position(&ws, &key(&ws, "R7")),
    );
    let result = run(
        &mut ws,
        json!({"command": "position_relative", "ids": ["R7", "R10"], "reference": "C5.1",
               "dx": 2.54, "dy": -1.27}),
    )
    .unwrap();
    assert_eq!(result["revision"], 1, "{result}");
    let target = pad + lf_geom::Vector2I::new(2_540_000, -1_270_000);
    assert_eq!(position(&ws, &key(&ws, "R10")), target);
    // R7 moves by the same offset.
    assert_eq!(position(&ws, &key(&ws, "R7")) - r7, target - r10);
}

/// `origin` is the request frame's origin (the page's top-left corner without a frame), and
/// the offset is in that frame; `grid_origin` is the board's grid origin.
#[test]
fn position_relative_to_the_origin() {
    let mut ws = demo("position-relative-origin");
    run(
        &mut ws,
        json!({"command": "position_relative", "ids": ["C5", "R10"], "reference": "origin",
               "dx": 10, "dy": 20}),
    )
    .unwrap();
    assert_eq!(
        position(&ws, &key(&ws, "R10")),
        lf_geom::Vector2I::new(10_000_000, 20_000_000)
    );

    let mut ws = demo("position-relative-frame");
    run_envelope(
        &mut ws,
        json!({"command": "position_relative", "ids": ["R10"], "reference": "origin",
               "dx": 10, "dy": 20, "frame": {"origin": [50, 60], "y_up": true}}),
    )
    .unwrap();
    assert_eq!(
        position(&ws, &key(&ws, "R10")),
        lf_geom::Vector2I::new(60_000_000, 40_000_000)
    );

    let mut ws = demo("position-relative-grid");
    let (gx, gy) = ws.documents()[0].board.design_settings.grid_origin;
    run(
        &mut ws,
        json!({"command": "position_relative", "ids": ["R10"], "reference": "grid_origin",
               "dx": 1, "dy": 2}),
    )
    .unwrap();
    assert_eq!(
        position(&ws, &key(&ws, "R10")),
        lf_geom::Vector2I::new(gx + 1_000_000, gy + 2_000_000)
    );
}

/// A locked item refuses the call unless `include_locked`.
#[test]
fn position_relative_refuses_a_locked_item() {
    let mut ws = demo("position-relative-locked");
    run(
        &mut ws,
        json!({"command": "set_properties", "ids": ["R10"], "properties": {"Locked": true}}),
    )
    .unwrap();
    let command = json!({"command": "position_relative", "ids": ["R10"], "reference": "origin",
                         "dx": 10, "dy": 20});
    let e = run(&mut ws, command.clone()).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(e.message.contains("R10"), "{e:?}");
    let mut with = command;
    with["include_locked"] = json!(true);
    assert_eq!(run(&mut ws, with).unwrap()["revision"], 2);
}

/// Two footprints on different sides swap places, sides and orientations, as KiCad's Swap
/// flips both and gives each the other's angle.
#[test]
fn swap_two_footprints_swaps_side_and_angle() {
    let mut ws = demo("swap-footprints");
    let (jp1, r13) = (footprint(&ws, "JP1"), footprint(&ws, "R13"));
    assert!(jp1.is_flipped() && !r13.is_flipped());
    let result = run(
        &mut ws,
        json!({"command": "swap_positions", "ids": ["JP1", "R13"]}),
    )
    .unwrap();
    assert_eq!(result["revision"], 1, "{result}");
    let (jp1_after, r13_after) = (footprint(&ws, "JP1"), footprint(&ws, "R13"));
    assert_eq!(jp1_after.position(), r13.position());
    assert_eq!(r13_after.position(), jp1.position());
    assert!(!jp1_after.is_flipped() && r13_after.is_flipped());
    assert_eq!(jp1_after.orientation(), r13.orientation());
    assert_eq!(r13_after.orientation(), jp1.orientation());
}

/// Three items pass their positions along in the order named: each takes the next one's, and
/// the last takes the first's.
#[test]
fn swap_three_items_rotates_positions() {
    let mut ws = demo("swap-three");
    let before: Vec<_> = ["R10", "C5", "C9"]
        .iter()
        .map(|r| position(&ws, &key(&ws, r)))
        .collect();
    run(
        &mut ws,
        json!({"command": "swap_positions", "ids": ["R10", "C5", "C9"]}),
    )
    .unwrap();
    let after: Vec<_> = ["R10", "C5", "C9"]
        .iter()
        .map(|r| position(&ws, &key(&ws, r)))
        .collect();
    assert_eq!(after, vec![before[1], before[2], before[0]]);
}

/// A pad stands for its footprint, a track is refused, and a locked footprint refuses the call
/// unless `include_locked`.
#[test]
fn swap_positions_takes_footprints_for_pads() {
    let mut ws = demo("swap-pads");
    let (r10, c5) = (
        position(&ws, &key(&ws, "R10")),
        position(&ws, &key(&ws, "C5")),
    );
    run(
        &mut ws,
        json!({"command": "swap_positions", "ids": ["R10.1", "C5.2"]}),
    )
    .unwrap();
    assert_eq!(position(&ws, &key(&ws, "R10")), c5);
    assert_eq!(position(&ws, &key(&ws, "C5")), r10);

    let track = "00000000-0000-0000-0000-000054033055";
    let e = run(
        &mut ws,
        json!({"command": "swap_positions", "ids": ["R10", track]}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(e.message.contains(track), "{e:?}");

    run(
        &mut ws,
        json!({"command": "set_properties", "ids": ["C9"], "properties": {"Locked": true}}),
    )
    .unwrap();
    let e = run(
        &mut ws,
        json!({"command": "swap_positions", "ids": ["R10", "C9"]}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(
        e.message.contains("C9") && e.message.contains("locked"),
        "{e:?}"
    );
    let result = run(
        &mut ws,
        json!({"command": "swap_positions", "ids": ["R10", "C9"], "include_locked": true}),
    )
    .unwrap();
    assert_eq!(result["revision"], 3, "{result}");
}

/// The first copper the connectivity engine joins to a pad on its own net, other than pads.
fn connected_copper(ws: &mut Workspace, pad: &str) -> ItemId {
    let list = run(
        ws,
        json!({"command": "list_connected", "id": pad, "exclude_zones": true}),
    )
    .unwrap();
    let net = net_of(ws, &pad_key(ws, pad));
    let found = list["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["kind"] == "track" && i["net"].as_str() == net.as_deref())
        .unwrap_or_else(|| panic!("no track on {pad}: {list}"));
    lf_board::Kiid::parse(found["id"].as_str().unwrap()).unwrap()
}

/// The pads' nets rotate in the order named, the copper joined to each pad on its net follows,
/// and one undo takes it all back.
#[test]
fn swap_pad_nets_swaps_and_undoes() {
    let mut ws = demo("swap-pad-nets");
    let (a, b) = (pad_key(&ws, "R10.1"), pad_key(&ws, "R10.2"));
    let (net_a, net_b) = (net_of(&ws, &a), net_of(&ws, &b));
    assert_ne!(net_a, net_b);
    let track = connected_copper(&mut ws, "R10.1");
    let result = run(
        &mut ws,
        json!({"command": "swap_pad_nets", "ids": ["R10.1", "R10.2"]}),
    )
    .unwrap();
    assert_eq!(result["revision"], 1, "{result}");
    assert_eq!(net_of(&ws, &a), net_b);
    assert_eq!(net_of(&ws, &b), net_a);
    assert_eq!(net_of(&ws, &track), net_b);

    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert_eq!(net_of(&ws, &a), net_a);
    assert_eq!(net_of(&ws, &b), net_b);
    assert_eq!(net_of(&ws, &track), net_a);

    // Only pads go: a footprint is refused.
    let e = run(
        &mut ws,
        json!({"command": "swap_pad_nets", "ids": ["R10.1", "C5"]}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(e.message.contains("C5"), "{e:?}");

    // A locked footprint's pad refuses the call unless `include_locked`.
    run(
        &mut ws,
        json!({"command": "set_properties", "ids": ["R10"], "properties": {"Locked": true}}),
    )
    .unwrap();
    let e = run(
        &mut ws,
        json!({"command": "swap_pad_nets", "ids": ["R10.1", "R10.2"]}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(e.message.contains("locked"), "{e:?}");
    run(
        &mut ws,
        json!({"command": "swap_pad_nets", "ids": ["R10.1", "R10.2"], "include_locked": true}),
    )
    .unwrap();
    assert_eq!(net_of(&ws, &a), net_b);
}

/// A swap of positions and a swap of pad nets go in one batch: one revision, one undo.
#[test]
fn swaps_go_in_a_batch() {
    let mut ws = demo("swap-batch");
    let (r10, c5) = (
        position(&ws, &key(&ws, "R10")),
        position(&ws, &key(&ws, "C5")),
    );
    let (a, b) = (pad_key(&ws, "C9.1"), pad_key(&ws, "C9.2"));
    let (net_a, net_b) = (net_of(&ws, &a), net_of(&ws, &b));
    let result = run(
        &mut ws,
        json!({"command": "batch", "commands": [
            {"command": "swap_positions", "ids": ["R10", "C5"]},
            {"command": "swap_pad_nets", "ids": ["C9.1", "C9.2"]},
            {"command": "position_relative", "ids": ["R7"], "reference": "R10", "dx": 0,
             "dy": 5},
        ]}),
    )
    .unwrap();
    assert_eq!(result["revision"], 1, "{result}");
    assert_eq!(position(&ws, &key(&ws, "R10")), c5);
    assert_eq!(position(&ws, &key(&ws, "C5")), r10);
    assert_eq!(net_of(&ws, &a), net_b);
    assert_eq!(net_of(&ws, &b), net_a);
    // The position is R10's after the swap.
    assert_eq!(
        position(&ws, &key(&ws, "R7")),
        c5 + lf_geom::Vector2I::new(0, 5_000_000)
    );
    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert_eq!(position(&ws, &key(&ws, "R10")), r10);
    assert_eq!(net_of(&ws, &a), net_a);
}

/// U3's Reference field and its first drawn line, with each one's board position: its library
/// position through U3's transform, as KiCad's `GetPosition()` gives it.
fn u3_children(ws: &Workspace) -> [(ItemId, lf_geom::Vector2I); 2] {
    let board = &ws.documents()[0].board;
    let fp = footprint(ws, "U3");
    let t = fp.transform;
    let field = fp
        .fields
        .iter()
        .find(|f| matches!(board.item(f), Some(BoardItem::Field(f)) if f.name() == "Reference"))
        .copied()
        .unwrap();
    let Some(BoardItem::Field(f)) = board.item(&field) else {
        unreachable!()
    };
    let field_at = t.apply(f.text.text.pos);
    let (line, line_at) = fp
        .drawings
        .iter()
        .find_map(|d| match board.item(d) {
            Some(BoardItem::Shape(s)) if s.kind == lf_board::ShapeKind::Segment => {
                Some((*d, t.apply(s.start)))
            }
            _ => None,
        })
        .unwrap();
    // Both sit by U3 on the board, not near the page's corner.
    for p in [field_at, line_at] {
        assert!((p - fp.position()).x.abs() < 20_000_000, "{p:?}");
        assert!(p.x > 50_000_000, "{p:?}");
    }
    [(field, field_at), (line, line_at)]
}

/// A footprint's field as the reference: its board position, as the dialog's picker takes it.
#[test]
fn position_relative_to_a_field() {
    let mut ws = demo("position-relative-field");
    let [(field, field_at), _] = u3_children(&ws);
    run(
        &mut ws,
        json!({"command": "position_relative", "ids": ["R7"], "reference": field.to_string(),
               "dx": 0, "dy": 0}),
    )
    .unwrap();
    assert_eq!(position(&ws, &key(&ws, "R7")), field_at);
}

/// `about: "anchor"` with a footprint's field or drawn line named first turns about its board
/// position, the same as naming that point.
#[test]
fn the_anchor_of_a_footprint_child_is_its_board_position() {
    let ws = demo("anchor-children");
    for (i, (child, at)) in u3_children(&ws).into_iter().enumerate() {
        let mut by_anchor = demo(&format!("anchor-child-{i}"));
        run(
            &mut by_anchor,
            json!({"command": "rotate_items", "ids": [child.to_string(), "U3"], "angle": 90,
                   "about": "anchor"}),
        )
        .unwrap();
        let mut by_point = demo(&format!("anchor-child-{i}-point"));
        let mm = |v: i32| f64::from(v) / 1_000_000.0;
        run(
            &mut by_point,
            json!({"command": "rotate_items", "ids": ["U3"], "angle": 90,
                   "about": {"x": mm(at.x), "y": mm(at.y)}}),
        )
        .unwrap();
        assert_eq!(
            footprint(&by_anchor, "U3"),
            footprint(&by_point, "U3"),
            "{i}"
        );
        assert_ne!(
            footprint(&by_anchor, "U3").position(),
            footprint(&ws, "U3").position()
        );
    }
}

/// A pad of another footprint that the copper of `pad`'s net reaches, as `REF.PAD`.
fn reached_pad(ws: &mut Workspace, pad: &str) -> String {
    let list = run(
        ws,
        json!({"command": "list_connected", "id": pad, "exclude_zones": true}),
    )
    .unwrap();
    let net = net_of(ws, &pad_key(ws, pad));
    let reference = pad.split('.').next().unwrap();
    list["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["kind"] == "pad" && i["net"].as_str() == net.as_deref())
        .filter_map(|i| i["ref"].as_str())
        .find(|r| !r.starts_with(&format!("{reference}.")))
        .unwrap_or_else(|| panic!("no other pad on {pad}'s net: {list}"))
        .to_string()
}

/// Copper that reaches a pad not named takes the new net, but that pad keeps its own, as the
/// editor's "Ignore Unselected Pads" leaves it; the commit's net spreading leaves the track
/// joined to both with the new net, as KiCad's skips a cluster whose pads disagree.
#[test]
fn swap_pad_nets_leaves_unselected_pads() {
    let mut ws = demo("swap-pad-nets-unselected");
    let other = reached_pad(&mut ws, "R10.1");
    let (a, b, o) = (
        pad_key(&ws, "R10.1"),
        pad_key(&ws, "R10.2"),
        pad_key(&ws, &other),
    );
    let (net_a, net_b) = (net_of(&ws, &a), net_of(&ws, &b));
    assert_eq!(net_of(&ws, &o), net_a);
    let track = connected_copper(&mut ws, "R10.1");
    run(
        &mut ws,
        json!({"command": "swap_pad_nets", "ids": ["R10.1", "R10.2"]}),
    )
    .unwrap();
    assert_eq!(net_of(&ws, &a), net_b);
    assert_eq!(net_of(&ws, &o), net_a, "{other} keeps its net");
    assert_eq!(net_of(&ws, &track), net_b);
}

/// Copper joined to two of the pads that would take two different nets refuses the call, and
/// nothing changes.
#[test]
fn swap_pad_nets_refuses_copper_taking_two_nets() {
    let mut ws = demo("swap-pad-nets-conflict");
    let other = reached_pad(&mut ws, "R10.1");
    // R10.1 keeps its net and the other pad takes R10.2's, so the copper joining them would
    // take both.
    let e = run(
        &mut ws,
        json!({"command": "swap_pad_nets", "ids": ["R10.1", other, "R10.2"]}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(e.message.contains("two different nets"), "{e:?}");
    assert_eq!(ws.documents()[0].revision(), 0);
}

/// The demo's "+8/12V" text on F.Cu.
const TEXT: &str = "14a6c3ac-e639-40b6-838b-1677460b7b74";

/// A text's or field's justification and position.
fn justified(ws: &Workspace, id: &ItemId) -> (lf_board::HorizAlign, lf_geom::Vector2I) {
    match ws.documents()[0].board.item(id) {
        Some(BoardItem::Text(t)) => (t.text.attributes.h_align, t.text.pos),
        Some(BoardItem::Field(f)) => (f.text.text.attributes.h_align, f.text.text.pos),
        other => panic!("{other:?}"),
    }
}

fn reference_field(ws: &Workspace, reference: &str) -> ItemId {
    let board = &ws.documents()[0].board;
    footprint(ws, reference)
        .fields
        .iter()
        .find(|f| matches!(board.item(f), Some(BoardItem::Field(f)) if f.name() == "Reference"))
        .copied()
        .unwrap()
}

/// Left Justify sets a text's and a field's justification and leaves their positions, as
/// `SetHorizJustify` does, so the text reads from its anchor. Undo puts both back; a
/// footprint named is no text and changes nothing.
#[test]
fn justify_left_keeps_the_text_in_place() {
    use lf_board::HorizAlign;
    let mut ws = demo("justify-left");
    let text = ItemId::parse(TEXT).unwrap();
    let field = reference_field(&ws, "R10");
    let (text_was, field_was) = (justified(&ws, &text), justified(&ws, &field));
    assert_eq!(text_was.0, HorizAlign::Center);
    let result = run(
        &mut ws,
        json!({"command": "justify_text", "ids": [TEXT, field.to_string()], "justify": "left"}),
    )
    .unwrap();
    assert_eq!(result["revision"], 1, "{result}");
    assert_eq!(justified(&ws, &text), (HorizAlign::Left, text_was.1));
    assert_eq!(justified(&ws, &field), (HorizAlign::Left, field_was.1));
    run(
        &mut ws,
        json!({"command": "justify_text", "ids": [TEXT], "justify": "right"}),
    )
    .unwrap();
    assert_eq!(justified(&ws, &text), (HorizAlign::Right, text_was.1));
    run(&mut ws, json!({"command": "undo"})).unwrap();
    run(&mut ws, json!({"command": "undo"})).unwrap();
    assert_eq!(justified(&ws, &text), text_was);
    assert_eq!(justified(&ws, &field), field_was);

    // A footprint isn't a text: nothing changes, as KiCad's handler skips it.
    let result = run(
        &mut ws,
        json!({"command": "justify_text", "ids": ["R10"], "justify": "left"}),
    )
    .unwrap();
    assert_eq!(result["changed"], json!([]));
    let e = run(
        &mut ws,
        json!({"command": "justify_text", "ids": [TEXT], "justify": "middle"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
}

/// A locked text refuses the call unless `include_locked`.
#[test]
fn justify_refuses_a_locked_text() {
    let mut ws = demo("justify-locked");
    run(
        &mut ws,
        json!({"command": "set_properties", "ids": [TEXT], "properties": {"Locked": true}}),
    )
    .unwrap();
    let e = run(
        &mut ws,
        json!({"command": "justify_text", "ids": [TEXT], "justify": "left"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert!(
        e.message.contains(TEXT) && e.message.contains("locked"),
        "{e:?}"
    );
    let text = ItemId::parse(TEXT).unwrap();
    assert_eq!(justified(&ws, &text).0, lf_board::HorizAlign::Center);
    run(
        &mut ws,
        json!({"command": "justify_text", "ids": [TEXT], "justify": "left",
               "include_locked": true}),
    )
    .unwrap();
    assert_eq!(justified(&ws, &text).0, lf_board::HorizAlign::Left);
}

/// A field of a locked footprint is justified without `include_locked`, as KiCad's
/// `IsLocked()` doesn't ask a field's footprint.
#[test]
fn a_locked_footprints_field_is_justified() {
    let mut ws = demo("justify-locked-footprint");
    let field = reference_field(&ws, "R10");
    run(
        &mut ws,
        json!({"command": "set_properties", "ids": ["R10"], "properties": {"Locked": true}}),
    )
    .unwrap();
    run(
        &mut ws,
        json!({"command": "justify_text", "ids": [field.to_string()], "justify": "left"}),
    )
    .unwrap();
    assert_eq!(justified(&ws, &field).0, lf_board::HorizAlign::Left);
    // A pad of the locked footprint is locked (`PAD::IsLocked`), so the call is refused.
    let e = run(
        &mut ws,
        json!({"command": "justify_text", "ids": [TEXT, "R10.1"], "justify": "left"}),
    )
    .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
}
