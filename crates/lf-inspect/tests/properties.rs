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
    // A radial dimension: value mode and a leader length, but no arrow direction or crossbar.
    // KiCad's panel lists the class's own group (Dimension Properties) after the basic group,
    // then its bases' text group.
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
            "Leader Length",
            "Font",
            "Auto Thickness",
            "Thickness",
            "Italic",
            "Bold",
            "Mirrored",
            "Width",
            "Height",
            "Horizontal Justification",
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

    // An orthogonal dimension is an aligned one: it adds the arrow direction and, last in its
    // dimension group, its crossbar and overshoot. It registers no group of its own, so its
    // text group comes first, as for a centre mark.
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
    assert!(at("Orientation") < at("Prefix"), "{ortho_names:?}");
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

/// Boards that between them hold every kind of item, small enough for a debug test.
const SNAPSHOT_BOARDS: &[&str] = &[
    "demos/pic_programmer/pic_programmer.kicad_pcb",
    "demos/constraints/constraints.kicad_pcb",
    "qa/data/pcbnew/api_kitchen_sink.kicad_pcb",
    "qa/data/pcbnew/padstacks.kicad_pcb",
    "qa/data/pcbnew/tracks_arcs_vias.kicad_pcb",
    "qa/data/pcbnew/via_stacks.kicad_pcb",
    "qa/data/pcbnew/reference_images_load_save.kicad_pcb",
    "qa/data/pcbnew/groups_load_save.kicad_pcb",
    "qa/data/pcbnew/tuning_generators_load_save.kicad_pcb",
    "qa/data/pcbnew/issue24525/issue24525.kicad_pcb",
    "qa/data/pcbnew/issue7567.kicad_pcb",
];

/// FNV-1a, 64 bits: a digest that stays the same across Rust releases.
fn fnv1a(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// Every item's properties, one line per property, in item order, in the page frame and in
/// a frame with its own origin and Y up.
fn dump(board: &Board) -> String {
    let frames = [
        Frame::default(),
        Frame {
            origin: lf_inspect::Origin::Point(12.345, -6.789),
            y_up: true,
        },
    ];
    let mut out = String::new();
    for frame in frames {
        let frame = frame.resolve(board);
        for (id, item) in board.items() {
            out.push_str(&format!("{} {id:?}\n", lf_inspect::kind_name(item)));
            for p in item_properties(board, id, &frame) {
                let unit = p.unit.as_deref().unwrap_or("");
                out.push_str(&format!("  {} = {} {unit}\n", p.name, p.value));
            }
        }
    }
    out
}

/// `get_item`'s properties stay as they were for every item of every kind. The digests in
/// `properties_snapshot.txt` were taken before the property tables replaced the hand-written
/// readers; run with `LF_UPDATE_SNAPSHOT=1` to record new ones after a deliberate change.
#[test]
fn properties_snapshot_every_kind() {
    let path = format!(
        "{}/tests/properties_snapshot.txt",
        env!("CARGO_MANIFEST_DIR")
    );
    let mut kinds = std::collections::BTreeSet::new();
    let mut lines = Vec::new();
    let mut dumps = Vec::new();
    for name in SNAPSHOT_BOARDS {
        let board = demo(&format!("../{name}"));
        kinds.extend(board.items().map(|(_, item)| lf_inspect::kind_name(item)));
        let text = dump(&board);
        lines.push(format!("{name} {:016x}", fnv1a(&text)));
        dumps.push((*name, text));
    }
    assert_eq!(
        kinds.len(),
        lf_inspect::KINDS.len(),
        "the boards hold every kind: {kinds:?}"
    );
    let now = lines.join("\n") + "\n";
    if std::env::var_os("LF_UPDATE_SNAPSHOT").is_some() {
        std::fs::write(&path, &now).expect("the snapshot writes");
    }
    let recorded = std::fs::read_to_string(&path).expect("the snapshot is recorded");
    let changed: Vec<&str> = now
        .lines()
        .filter(|l| !recorded.lines().any(|r| r == *l))
        .collect();
    if changed.is_empty() {
        return;
    }
    // Write each changed board's full dump, to diff against one taken before the change.
    let dir = format!(
        "{}/../../target/tmp/properties-snapshot",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::create_dir_all(&dir).expect("the dump directory");
    for (name, text) in &dumps {
        if changed.iter().any(|l| l.starts_with(&format!("{name} "))) {
            let file = format!("{dir}/{}.txt", name.replace('/', "__"));
            std::fs::write(&file, text).expect("the dump writes");
        }
    }
    panic!("properties changed on: {changed:?}; their dumps are in {dir}");
}
