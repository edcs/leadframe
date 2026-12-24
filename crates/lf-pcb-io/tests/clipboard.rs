// Ported from KiCad: qa/tests/pcbnew/test_clipboard_group.cpp (CopyPasteGroupPreservesMembership, CopyPasteNestedGroupPreservesMembership, CopyPasteLoneFootprintKeepsBody) @ 717864d
// Deliberate differences: the KiCad tests build the items in memory; these read them from board text. The last test isn't KiCad's: it checks what `SaveSelection` does to the copies (moved to the reference point, unlocked, a lone footprint's pads without nets).
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use lf_board::{Board, BoardChild, BoardItem, ItemId, Kiid};
use lf_geom::Vector2I;
use lf_pcb_io::clipboard::{parse_clipboard, save_selection};
use lf_pcb_io::read_board;

const HEADER: &str = "(kicad_pcb (version 20260206) (generator \"pcbnew\")\n";

fn board(body: &str) -> Board {
    read_board(&format!("{HEADER}{body})")).unwrap()
}

fn id(text: &str) -> ItemId {
    Kiid::parse(text).unwrap()
}

/// Copies the items to the clipboard text and reads it back, as `roundTripSelection` does.
fn round_trip(board: &Board, ids: &[ItemId]) -> Board {
    let text = save_selection(board, ids, Vector2I::default()).unwrap();
    parse_clipboard(&text).unwrap()
}

fn groups(board: &Board) -> Vec<(ItemId, &lf_board::Group)> {
    board
        .children
        .iter()
        .filter_map(|c| match c {
            BoardChild::Item(key) => match board.item(key) {
                Some(BoardItem::Group(g)) => Some((*key, &**g)),
                _ => None,
            },
            BoardChild::Raw(_) => None,
        })
        .collect()
}

const LINE: &str = "a0000000-0000-4000-8000-000000000001";
const RECT: &str = "a0000000-0000-4000-8000-000000000002";
const GROUP: &str = "a0000000-0000-4000-8000-000000000003";

#[test]
fn copy_paste_group_preserves_membership() {
    let source = board(&format!(
        r#"(gr_line (start 0 0) (end 5 0) (stroke (width 0.15) (type solid)) (layer "F.SilkS") (uuid "{LINE}"))
        (gr_rect (start 0 0) (end 5 5) (stroke (width 0.15) (type solid)) (fill no) (layer "F.SilkS") (uuid "{RECT}"))
        (group "TestGroup" (uuid "{GROUP}") (members "{LINE}" "{RECT}"))"#
    ));
    let clip = round_trip(&source, &[id(GROUP)]);

    let groups = groups(&clip);
    assert_eq!(groups.len(), 1);
    let (key, group) = groups[0];
    assert_eq!(group.name, "TestGroup");
    assert_eq!(group.members.len(), 2);
    // Each pasted child points back at the pasted group, not orphaned.
    for member in &group.members {
        assert!(clip.item(member).is_some(), "member {member} wasn't pasted");
        assert_eq!(clip.index().named_by_key(member), &[key]);
    }
}

#[test]
fn copy_paste_nested_group_preserves_membership() {
    let shape = |uuid: &str, len: u32| {
        format!(
            r#"(gr_line (start 0 0) (end {len} 0) (stroke (width 0.1) (type solid)) (layer "F.SilkS") (uuid "{uuid}"))"#
        )
    };
    let (inner1, inner2, outer_shape) = (
        "b0000000-0000-4000-8000-000000000001",
        "b0000000-0000-4000-8000-000000000002",
        "b0000000-0000-4000-8000-000000000003",
    );
    let (inner, outer) = (
        "b0000000-0000-4000-8000-000000000004",
        "b0000000-0000-4000-8000-000000000005",
    );
    let source = board(&format!(
        r#"{}{}{}
        (group "InnerGroup" (uuid "{inner}") (members "{inner1}" "{inner2}"))
        (group "OuterGroup" (uuid "{outer}") (members "{inner}" "{outer_shape}"))"#,
        shape(inner1, 1),
        shape(inner2, 2),
        shape(outer_shape, 3)
    ));
    let clip = round_trip(&source, &[id(outer)]);

    let groups = groups(&clip);
    assert_eq!(groups.len(), 2);
    let named = |name: &str| {
        groups
            .iter()
            .find(|(_, g)| g.name == name)
            .copied()
            .unwrap_or_else(|| panic!("no group {name}"))
    };
    let (outer_key, pasted_outer) = named("OuterGroup");
    let (inner_key, pasted_inner) = named("InnerGroup");
    assert_eq!(pasted_outer.members.len(), 2);
    assert_eq!(pasted_inner.members.len(), 2);
    assert_eq!(clip.index().named_by_key(&inner_key), &[outer_key]);
}

const FOOTPRINT: &str = "c0000000-0000-4000-8000-000000000001";

/// A footprint at (50, 50) with one silk line and one SMD pad on `net`.
fn lone_footprint(net: &str, locked: bool) -> Board {
    let locked = if locked { "(locked yes)" } else { "" };
    board(&format!(
        r#"(footprint "TestLib:TestFootprint" {locked} (layer "F.Cu") (uuid "{FOOTPRINT}") (at 50 50)
            (fp_line (start 0 0) (end 2 0) (stroke (width 0.12) (type solid)) (layer "F.SilkS") (uuid "c0000000-0000-4000-8000-000000000002"))
            (pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Mask" "F.Paste") (net "{net}") (uuid "c0000000-0000-4000-8000-000000000003")))"#
    ))
}

#[test]
fn copy_paste_lone_footprint_keeps_body() {
    let source = lone_footprint("GND", false);
    let text = save_selection(&source, &[id(FOOTPRINT)], Vector2I::default()).unwrap();
    // A document, not a bare `(footprint ...)`, so the parser has a header to read it against.
    assert!(text.starts_with("(kicad_pcb"), "{text}");
    let clip = parse_clipboard(&text).unwrap();

    let footprints: Vec<_> = clip
        .items()
        .filter_map(|(_, item)| match item {
            BoardItem::Footprint(fp) => Some(fp),
            _ => None,
        })
        .collect();
    assert_eq!(footprints.len(), 1);
    assert_eq!(footprints[0].pads.len(), 1);
    assert_eq!(footprints[0].drawings.len(), 1);
}

#[test]
fn copies_sit_at_the_reference_point_unlocked_and_a_lone_footprint_loses_its_nets() {
    let source = lone_footprint("GND", true);
    let origin = Vector2I::new(40_000_000, 45_000_000);
    let text = save_selection(&source, &[id(FOOTPRINT)], origin).unwrap();
    let clip = parse_clipboard(&text).unwrap();
    let (_, fp) = clip
        .items()
        .find_map(|(k, item)| match item {
            BoardItem::Footprint(fp) => Some((*k, fp)),
            _ => None,
        })
        .unwrap();
    assert_eq!(fp.position(), Vector2I::new(10_000_000, 5_000_000));
    assert!(!fp.locked);
    let Some(BoardItem::Pad(pad)) = clip.item(&fp.pads[0]) else {
        panic!("no pad");
    };
    assert_eq!(pad.net, None);
    // The source is left as it was.
    let Some(BoardItem::Footprint(original)) = source.item(&id(FOOTPRINT)) else {
        panic!("no footprint");
    };
    assert!(original.locked);
    assert_eq!(original.position(), Vector2I::new(50_000_000, 50_000_000));
}

#[test]
fn bad_text_is_refused() {
    assert!(parse_clipboard("not a board").is_err());
    assert!(parse_clipboard("(gr_line (start 0 0) (end 1 1))").is_err());
}
