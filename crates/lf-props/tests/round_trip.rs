// Ported from KiCad: none (tests for Leadframe's property tables)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading a property and writing it back, and the rules for when a property shows.

use lf_board::{Board, BoardItem, ItemId, PcbLayerId, ViaType};
use lf_props::frame::{Frame, Origin, ResolvedFrame};
use lf_props::{PropError, PropValue, PropertyDesc, item_properties, parse_value, properties_of};
use serde_json::json;

fn board(path: &str) -> Board {
    let path = format!("{}/../../vendor/kicad/{path}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).expect("the board is in vendor/kicad");
    lf_pcb_io::read_board(&text).expect("the board reads")
}

/// Boards with straight tracks, arcs, and through, blind and micro vias.
const BOARDS: &[&str] = &[
    "demos/pic_programmer/pic_programmer.kicad_pcb",
    "qa/data/pcbnew/tracks_arcs_vias.kicad_pcb",
    "qa/data/pcbnew/padstacks.kicad_pcb",
];

fn kind(item: &BoardItem) -> &'static str {
    lf_props::kind_name(item)
}

fn desc(kind: &str, name: &str) -> &'static PropertyDesc {
    properties_of(kind)
        .iter()
        .copied()
        .find(|d| d.name == name)
        .unwrap_or_else(|| panic!("{kind} has {name}"))
}

fn first(board: &Board, pick: impl Fn(&BoardItem) -> bool) -> ItemId {
    board
        .items()
        .find(|(_, item)| pick(item))
        .map(|(id, _)| *id)
        .expect("the board has one")
}

/// Sets one property on a copy of the item, as a command would.
fn set(
    board: &Board,
    id: &ItemId,
    name: &str,
    raw: serde_json::Value,
    frame: &ResolvedFrame,
) -> Result<BoardItem, PropError> {
    let mut item = board.item(id).expect("the item").clone();
    let desc = desc(kind(&item), name);
    let value = parse_value(desc, &raw)?;
    desc.apply(board, id, &mut item, value, frame)?;
    Ok(item)
}

#[test]
fn track_arc_via_values_go_back_unchanged() {
    let mut checked = std::collections::BTreeMap::<&str, usize>::new();
    for path in BOARDS {
        let board = board(path);
        let frames = [
            Frame::default(),
            Frame {
                origin: Origin::Point(12.345, -6.789),
                y_up: true,
            },
        ];
        for frame in frames {
            let frame = frame.resolve(&board);
            for (id, item) in board.items() {
                let kind = kind(item);
                if !matches!(kind, "track" | "arc" | "via") {
                    continue;
                }
                // Every shown property, read-only ones too: an unchanged value is no change.
                for prop in item_properties(&board, id, &frame) {
                    let desc = desc(kind, &prop.name);
                    let mut copy = item.clone();
                    let value = parse_value(desc, &json!(prop.value))
                        .unwrap_or_else(|e| panic!("{path} {kind} {}: {e}", prop.name));
                    desc.apply(&board, id, &mut copy, value, &frame)
                        .unwrap_or_else(|e| panic!("{path} {kind} {}: {e}", prop.name));
                    assert_eq!(&copy, item, "{path} {kind} {} = {}", prop.name, prop.value);
                    *checked.entry(kind).or_default() += 1;
                }
            }
        }
    }
    for kind in ["track", "arc", "via"] {
        assert!(
            checked.get(kind).is_some_and(|n| *n > 0),
            "{kind}: {checked:?}"
        );
    }
}

#[test]
fn width_sets_the_track_width() {
    let board = board(BOARDS[0]);
    let frame = Frame::default().resolve(&board);
    let id = first(&board, |i| matches!(i, BoardItem::Track(_)));
    for raw in [json!(0.5), json!("0.5")] {
        let item = set(&board, &id, "Width", raw, &frame).expect("the width sets");
        let BoardItem::Track(track) = &item else {
            panic!("a track")
        };
        assert_eq!(track.width, 500_000);
    }
    assert!(matches!(
        set(&board, &id, "Width", json!("wide"), &frame),
        Err(PropError::BadValue(_))
    ));
    assert!(matches!(
        set(&board, &id, "Width", json!(-0.1), &frame),
        Err(PropError::BadValue(_))
    ));
}

#[test]
fn via_type_choices_are_kicads() {
    let desc = desc("via", "Via Type");
    assert_eq!(desc.choices, ["Through", "Blind", "Buried", "Micro"]);
    assert_eq!(desc.group, "Via Properties");
    assert_eq!(desc.class, "PCB_VIA");

    let board = board(BOARDS[0]);
    let frame = Frame::default().resolve(&board);
    let id = first(&board, |i| matches!(i, BoardItem::Via(_)));
    let item = set(&board, &id, "Via Type", json!("Micro"), &frame).expect("the type sets");
    let BoardItem::Via(via) = &item else {
        panic!("a via")
    };
    assert_eq!(via.via_type, ViaType::Microvia);
    assert!(matches!(
        parse_value(desc, &json!("Stacked")),
        Err(PropError::BadValue(_))
    ));
}

#[test]
fn through_via_layers_snap_back() {
    // KiCad gives `Layer Top` and `Layer Bottom` no rule: a through via takes the write, and
    // `SanitizeLayers` puts its ends back on F.Cu and B.Cu.
    let board = board(BOARDS[2]);
    let frame = Frame::default().resolve(&board);
    let id = first(
        &board,
        |i| matches!(i, BoardItem::Via(v) if v.via_type == ViaType::Through),
    );
    let names: Vec<String> = item_properties(&board, &id, &frame)
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert!(!names.iter().any(|n| n == "Layer"), "the via masks Layer");
    for name in ["Layer Top", "Layer Bottom"] {
        assert!(names.iter().any(|n| n == name), "{names:?}");
        let item = set(&board, &id, name, json!("In1.Cu"), &frame).expect("the write succeeds");
        let BoardItem::Via(via) = &item else {
            panic!("a via")
        };
        assert_eq!(via.padstack.drill.start, PcbLayerId::F_CU);
        assert_eq!(via.padstack.drill.end, PcbLayerId::B_CU);
        assert_eq!(&item, board.item(&id).expect("the via"));
    }
}

#[test]
fn a_hidden_property_is_not_shown() {
    // A track on an inner layer has no soldermask, so `Soldermask` isn't shown.
    let mut board = board(BOARDS[0]);
    let frame = Frame::default().resolve(&board);
    let id = first(&board, |i| matches!(i, BoardItem::Track(_)));
    if let Some(BoardItem::Track(mut t)) = board.item(&id).cloned() {
        t.layer = PcbLayerId::IN1_CU;
        board.replace_item(&id, BoardItem::Track(t));
    }
    let names: Vec<String> = item_properties(&board, &id, &frame)
        .into_iter()
        .map(|p| p.name)
        .collect();
    assert!(
        !names.iter().any(|n| n.starts_with("Soldermask")),
        "{names:?}"
    );
    assert!(matches!(
        set(&board, &id, "Soldermask", json!(true), &frame),
        Err(PropError::NotShown)
    ));
}

#[test]
fn a_net_class_hole_goes_back_unchanged() {
    // A via with no drill of its own reports its net class's; sending that back is no change.
    let mut board = board(BOARDS[0]);
    let frame = Frame::default().resolve(&board);
    let id = first(&board, |i| matches!(i, BoardItem::Via(_)));
    if let Some(BoardItem::Via(mut v)) = board.item(&id).cloned() {
        v.padstack.drill.size = lf_geom::Vector2I::new(0, 0);
        board.replace_item(&id, BoardItem::Via(v));
    }
    let hole = item_properties(&board, &id, &frame)
        .into_iter()
        .find(|p| p.name == "Hole")
        .expect("the via shows its hole");
    let item = set(&board, &id, "Hole", json!(hole.value), &frame).expect("the hole sets");
    assert_eq!(&item, board.item(&id).expect("the via"));
    // A different value is a change, made explicit.
    let item = set(&board, &id, "Hole", json!(0.25), &frame).expect("the hole sets");
    let BoardItem::Via(via) = &item else {
        panic!("a via")
    };
    assert_eq!(via.padstack.drill.size.x, 250_000);
}

#[test]
fn unset_values_read_and_clear() {
    // An override that isn't set isn't listed, and `null` clears one that is.
    let board = board(BOARDS[0]);
    let frame = Frame::default().resolve(&board);
    let id = first(
        &board,
        |i| matches!(i, BoardItem::Track(t) if t.layer == PcbLayerId::F_CU || t.layer == PcbLayerId::B_CU),
    );
    let item = set(
        &board,
        &id,
        "Soldermask Margin Override",
        json!(0.05),
        &frame,
    )
    .expect("the margin sets");
    let desc = desc("track", "Soldermask Margin Override");
    let get = desc.get;
    assert_eq!(get(&board, &id, &item, &frame), PropValue::Number(0.05));
    let mut cleared = item.clone();
    desc.apply(
        &board,
        &id,
        &mut cleared,
        parse_value(desc, &json!(null)).unwrap(),
        &frame,
    )
    .expect("the margin clears");
    assert_eq!(get(&board, &id, &cleared, &frame), PropValue::Unset);
}
