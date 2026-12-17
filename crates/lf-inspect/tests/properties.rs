// Ported from KiCad: none (tests for Leadframe's item properties)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Item properties: names, values and the order KiCad's Properties panel lists them in.

use lf_board::{Board, BoardItem, ItemId, Kiid, PadAttrib};
use lf_inspect::frame::Frame;
use lf_inspect::properties::{Property, item_properties};

fn demo(path: &str) -> Board {
    let path = format!(
        "{}/../../vendor/kicad/demos/{path}",
        env!("CARGO_MANIFEST_DIR")
    );
    let text = std::fs::read_to_string(&path).expect("the demo is in vendor/kicad");
    lf_pcb_io::read_board(&text).expect("the demo reads")
}

fn dimension(board: &Board, uuid: &str) -> ItemId {
    let uuid = Kiid::parse(uuid);
    board
        .items()
        .find(|(_, item)| matches!(item, BoardItem::Dimension(d) if d.text.uuid == uuid))
        .map(|(id, _)| *id)
        .expect("the dimension is on the board")
}

fn props(board: &Board, id: &ItemId) -> Vec<Property> {
    let frame = Frame::default().resolve(board);
    item_properties(board, id, &frame)
}

fn names(props: &[Property]) -> Vec<&str> {
    props.iter().map(|p| p.name.as_str()).collect()
}

fn value<'a>(props: &'a [Property], name: &str) -> &'a str {
    &props.iter().find(|p| p.name == name).expect(name).value
}

#[test]
fn properties_dimension_order() {
    let board = demo("constraints/constraints.kicad_pcb");
    // A radial dimension: value mode, but no arrow direction or crossbar.
    let radial = props(
        &board,
        &dimension(&board, "1b85eaf0-8034-4a99-a6e5-4e1fe6cb017d"),
    );
    assert_eq!(
        names(&radial),
        [
            "Position X",
            "Position Y",
            "Layer",
            "Locked",
            "Prefix",
            "Suffix",
            "Value Mode",
            "Value",
            "Units",
            "Units Format",
            "Precision",
            "Suppress Trailing Zeroes",
            "Line Thickness",
            "Arrow Length",
            "Extension Line Offset",
            "Text Position",
            "Keep Aligned with Dimension",
            "Orientation",
        ]
    );
    assert_eq!(value(&radial, "Prefix"), "R ");
    assert_eq!(value(&radial, "Units"), "Automatic");
    assert_eq!(value(&radial, "Units Format"), "1234.0");
    assert_eq!(value(&radial, "Precision"), "0.0000");
    assert_eq!(value(&radial, "Text Position"), "Outside");

    // An orthogonal dimension is an aligned one: it adds the arrow direction and, last, its
    // crossbar and overshoot.
    let ortho = props(
        &board,
        &dimension(&board, "06670b59-eefe-4a82-a48c-1e196797bb9b"),
    );
    let ortho_names = names(&ortho);
    let at = |n: &str| ortho_names.iter().position(|m| *m == n).expect(n);
    assert!(at("Suppress Trailing Zeroes") + 1 == at("Arrow Direction"));
    assert!(at("Arrow Direction") + 1 == at("Line Thickness"));
    assert_eq!(
        ortho_names[ortho_names.len() - 2..],
        ["Crossbar Height", "Extension Line Overshoot"]
    );
    // Each name shows once, so a lookup by name finds the one meant.
    for list in [&radial, &ortho] {
        let mut seen = std::collections::BTreeSet::new();
        assert!(list.iter().all(|p| seen.insert(p.name.clone())), "{list:?}");
    }
}

#[test]
fn properties_pad_type_names() {
    let mut board = demo("pic_programmer/pic_programmer.kicad_pcb");
    let id = board
        .items()
        .find(|(_, item)| matches!(item, BoardItem::Pad(_)))
        .map(|(id, _)| *id)
        .expect("the board has pads");
    if let Some(BoardItem::Pad(pad)) = board.item_mut(&id) {
        pad.set_attribute(PadAttrib::NonComponent);
    }
    assert_eq!(value(&props(&board, &id), "Pad Type"), "Non-component");
}
