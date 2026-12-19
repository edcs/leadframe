// Ported from KiCad: none (tests for Leadframe's property tables)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading a property and writing it back, and the rules for when a property shows.

use lf_board::{Board, BoardItem, ItemId, PcbLayerId, ShapeKind, ViaType};
use lf_props::frame::{Frame, Origin, ResolvedFrame};
use lf_props::{
    PropError, PropType, PropValue, PropertyDesc, item_properties, parse_value, properties_of,
};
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

/// Boards with shapes of every kind, board and footprint texts, fields, text boxes and tables.
const DRAWING_BOARDS: &[&str] = &[
    "demos/pic_programmer/pic_programmer.kicad_pcb",
    "qa/data/pcbnew/api_kitchen_sink.kicad_pcb",
    "qa/data/pcbnew/issue24525/issue24525.kicad_pcb",
    "qa/data/pcbnew/issue14549.kicad_pcb",
];

const DRAWING_KINDS: &[&str] = &["shape", "text", "field", "text_box", "table"];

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

/// Every shown property of every item of `kinds`, sent back as `get_item` reports it.
fn round_trip(paths: &[&str], kinds: &[&str]) -> std::collections::BTreeMap<String, usize> {
    let mut checked = std::collections::BTreeMap::<String, usize>::new();
    for path in paths {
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
                if !kinds.contains(&kind) {
                    continue;
                }
                for prop in item_properties(&board, id, &frame) {
                    let desc = desc(kind, &prop.name);
                    let mut copy = item.clone();
                    let value = parse_value(desc, &json!(prop.value))
                        .unwrap_or_else(|e| panic!("{path} {kind} {}: {e}", prop.name));
                    desc.apply(&board, id, &mut copy, value, &frame)
                        .unwrap_or_else(|e| panic!("{path} {kind} {}: {e}", prop.name));
                    assert_eq!(&copy, item, "{path} {kind} {} = {}", prop.name, prop.value);
                    *checked.entry(kind.to_string()).or_default() += 1;
                }
            }
        }
    }
    checked
}

#[test]
fn shape_text_field_text_box_table_values_go_back_unchanged() {
    let checked = round_trip(DRAWING_BOARDS, DRAWING_KINDS);
    for kind in DRAWING_KINDS {
        assert!(
            checked.get(*kind).is_some_and(|n| *n > 0),
            "{kind}: {checked:?}"
        );
    }
}

fn names(board: &Board, id: &ItemId, frame: &ResolvedFrame) -> Vec<String> {
    item_properties(board, id, frame)
        .into_iter()
        .map(|p| p.name)
        .collect()
}

#[test]
fn rectangle_corner_radius_shown_only_for_rectangles() {
    let board = board("qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let frame = Frame::default().resolve(&board);
    let mut rectangles = 0;
    let mut others = 0;
    for (id, item) in board.items() {
        let BoardItem::Shape(shape) = item else {
            continue;
        };
        let names = names(&board, id, &frame);
        if shape.kind == ShapeKind::Rectangle {
            rectangles += 1;
            assert!(names.iter().any(|n| n == "Corner Radius"), "{names:?}");
            assert!(names.iter().any(|n| n == "Width"), "{names:?}");
        } else {
            others += 1;
            assert!(!names.iter().any(|n| n == "Corner Radius"), "{names:?}");
            assert!(matches!(
                set(&board, id, "Corner Radius", json!(0), &frame),
                Err(PropError::NotShown)
            ));
        }
        // A circle shows its centre and radius, and no end.
        if shape.kind == ShapeKind::Circle {
            for shown in ["Center X", "Center Y", "Radius"] {
                assert!(names.iter().any(|n| n == shown), "{names:?}");
            }
            assert!(!names.iter().any(|n| n == "End X"), "{names:?}");
        }
    }
    assert!(rectangles > 0 && others > 0);
}

#[test]
fn rectangle_corner_radius_is_limited_to_half_the_shorter_side() {
    let board = board("qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let frame = Frame::default().resolve(&board);
    let id = first(
        &board,
        |i| matches!(i, BoardItem::Shape(s) if s.kind == ShapeKind::Rectangle),
    );
    let BoardItem::Shape(shape) = board.item(&id).expect("the shape") else {
        panic!("a shape")
    };
    let shorter = (shape.end.x - shape.start.x)
        .abs()
        .min((shape.end.y - shape.start.y).abs());
    let ok = f64::from(shorter) / 2.0 / 1e6;
    let item = set(&board, &id, "Corner Radius", json!(ok), &frame).expect("half the side fits");
    let BoardItem::Shape(set) = &item else {
        panic!("a shape")
    };
    assert_eq!(set.corner_radius, ki(ok));
    assert!(matches!(
        self::set(&board, &id, "Corner Radius", json!(ok + 1.0), &frame),
        Err(PropError::BadValue(_))
    ));
}

fn ki(mm: f64) -> i32 {
    lf_geom::ki_round(mm * lf_geom::IU_PER_MM)
}

fn first_text_where(board: &Board, pick: impl Fn(&lf_board::EdaText) -> bool) -> Option<ItemId> {
    board
        .items()
        .find(|(_, item)| {
            matches!(item, BoardItem::Text(t) if pick(&t.text))
                || matches!(item, BoardItem::TextBox(t) if pick(&t.text))
        })
        .map(|(id, _)| *id)
}

#[test]
fn stroke_font_text_can_change() {
    let board = board("demos/pic_programmer/pic_programmer.kicad_pcb");
    let frame = Frame::default().resolve(&board);
    let id = first_text_where(&board, |t| {
        lf_board::eda_text::is_stroke_font_name(&t.attributes.font_name)
    })
    .expect("a stroke font text");
    for (name, raw) in [
        ("Text", json!("hello")),
        ("Bold", json!(true)),
        ("Italic", json!(true)),
        ("Mirrored", json!(true)),
        ("Width", json!(2.0)),
        ("Height", json!(2.5)),
        ("Thickness", json!(0.3)),
        ("Horizontal Justification", json!("Right")),
        ("Vertical Justification", json!("Top")),
        ("Orientation", json!(45.0)),
    ] {
        let before = board.item(&id).expect("the text").clone();
        let item = set(&board, &id, name, raw.clone(), &frame)
            .unwrap_or_else(|e| panic!("{name} = {raw}: {e}"));
        assert_ne!(item, before, "{name} = {raw} changes the text");
    }
    let item = set(&board, &id, "Thickness", json!(0.3), &frame).expect("the thickness sets");
    let BoardItem::Text(text) = &item else {
        panic!("a text")
    };
    assert_eq!(text.text.attributes.stroke_width, ki(0.3));
    assert!(!text.text.auto_thickness());
    let item = set(&board, &id, "Auto Thickness", json!(true), &frame).expect("auto sets");
    let BoardItem::Text(text) = &item else {
        panic!("a text")
    };
    assert_eq!(text.text.attributes.stroke_width, 0);
}

#[test]
fn outline_font_text_change_is_unsupported() {
    let board = board("demos/royalblue54L_feather/RoyalBlue54L-Feather.kicad_pcb");
    let frame = Frame::default().resolve(&board);
    let id = first_text_where(&board, |t| {
        !lf_board::eda_text::is_stroke_font_name(&t.attributes.font_name)
    })
    .expect("an outline font text");
    let message = "outline-font text can't be changed until text layout is ported";
    let shown = item_properties(&board, &id, &frame);
    for name in [
        "Bold",
        "Italic",
        "Mirrored",
        "Width",
        "Height",
        "Thickness",
        "Orientation",
        "Font",
        "Horizontal Justification",
    ] {
        let now = &shown.iter().find(|p| p.name == name).expect(name).value;
        let desc = desc("text", name);
        // A value different from the one the text has.
        let other = match desc.ty {
            PropType::Bool => json!(now != "true"),
            PropType::Choice => json!(desc.choices.iter().find(|c| *c != now).expect("another")),
            PropType::Text => json!("KiCad Font"),
            _ => json!(now.parse::<f64>().expect("a number") + 1.0),
        };
        match set(&board, &id, name, other.clone(), &frame) {
            Err(PropError::Unsupported(m)) => assert_eq!(m, message, "{name}"),
            other => panic!("{name} = {other:?}"),
        }
    }
    // What KiCad changes without touching the glyphs still works, and so does sending back
    // what the text already has.
    set(&board, &id, "Text", json!("hello"), &frame).expect("the text sets");
    let item = board.item(&id).expect("the text");
    for prop in item_properties(&board, &id, &frame) {
        let desc = desc("text", &prop.name);
        let mut copy = item.clone();
        let value = parse_value(desc, &json!(prop.value)).expect("the value parses");
        desc.apply(&board, &id, &mut copy, value, &frame)
            .unwrap_or_else(|e| panic!("{}: {e}", prop.name));
        assert_eq!(&copy, item, "{}", prop.name);
    }
}

#[test]
fn field_visible_and_text_set() {
    let board = board(BOARDS_DRAWING_FIELDS);
    let frame = Frame::default().resolve(&board);
    let fp = first(&board, |i| matches!(i, BoardItem::Footprint(_)));
    let BoardItem::Footprint(footprint) = board.item(&fp).expect("the footprint") else {
        panic!("a footprint")
    };
    let id = footprint
        .fields
        .iter()
        .find(|f| matches!(board.item(f), Some(BoardItem::Field(f)) if f.name() == "Value"))
        .copied()
        .expect("a Value field");
    assert!(names(&board, &id, &frame).iter().any(|n| n == "Visible"));
    let item = set(&board, &id, "Visible", json!(false), &frame).expect("visible sets");
    let BoardItem::Field(field) = &item else {
        panic!("a field")
    };
    assert!(!field.text.text.visible);
    let item = set(&board, &id, "Text", json!("10k"), &frame).expect("the text sets");
    let BoardItem::Field(field) = &item else {
        panic!("a field")
    };
    assert_eq!(field.text.text.text, "10k");
    // A plain text doesn't show `Visible`: KiCad's panel offers it to fields only.
    let text = first(&board, |i| matches!(i, BoardItem::Text(_)));
    assert!(!names(&board, &text, &frame).iter().any(|n| n == "Visible"));
    assert!(matches!(
        set(&board, &text, "Visible", json!(false), &frame),
        Err(PropError::NotShown)
    ));
}

const BOARDS_DRAWING_FIELDS: &str = "demos/pic_programmer/pic_programmer.kicad_pcb";

#[test]
fn read_only_unchanged_value_is_accepted() {
    // `Shape` has no setter in KiCad (`NO_SETTER`): the panel shows it and can't edit it.
    let board = board("qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let frame = Frame::default().resolve(&board);
    let id = first(&board, |i| matches!(i, BoardItem::Shape(_)));
    assert!(desc("shape", "Shape").set.is_none());
    let shown = item_properties(&board, &id, &frame)
        .into_iter()
        .find(|p| p.name == "Shape")
        .expect("the shape shows its Shape");
    let item = set(&board, &id, "Shape", json!(shown.value), &frame)
        .expect("the unchanged value is a no-op");
    assert_eq!(&item, board.item(&id).expect("the shape"));
}

#[test]
fn read_only_changed_value_is_refused() {
    let board = board("qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let frame = Frame::default().resolve(&board);
    let id = first(&board, |i| matches!(i, BoardItem::Shape(_)));
    let shown = item_properties(&board, &id, &frame)
        .into_iter()
        .find(|p| p.name == "Shape")
        .expect("the shape shows its Shape");
    let other = desc("shape", "Shape")
        .choices
        .iter()
        .find(|c| **c != shown.value)
        .expect("another shape");
    assert!(matches!(
        set(&board, &id, "Shape", json!(other), &frame),
        Err(PropError::ReadOnly)
    ));
    // A hidden property is still not shown, whatever the value.
    let rect = first(
        &board,
        |i| matches!(i, BoardItem::Shape(s) if s.kind != ShapeKind::Rectangle),
    );
    assert!(matches!(
        set(&board, &rect, "Width", json!(1.0), &frame),
        Err(PropError::NotShown)
    ));
}

#[test]
fn circle_centre_and_radius_set() {
    let board = board("qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let frame = Frame::default().resolve(&board);
    let id = first(
        &board,
        |i| matches!(i, BoardItem::Shape(s) if s.kind == ShapeKind::Circle),
    );
    let BoardItem::Shape(old) = board.item(&id).expect("the circle") else {
        panic!("a shape")
    };
    let item = set(&board, &id, "Radius", json!(1.5), &frame).expect("the radius sets");
    let BoardItem::Shape(c) = &item else {
        panic!("a shape")
    };
    assert_eq!(c.start, old.start);
    assert_eq!(c.end, old.start + lf_geom::Vector2I::new(1_500_000, 0));
    // The centre carries the point on the circle along with it.
    let x = frame.to_frame(old.start).x + 2.0;
    let item = set(&board, &id, "Center X", json!(x), &frame).expect("the centre sets");
    let BoardItem::Shape(c) = &item else {
        panic!("a shape")
    };
    assert_eq!(c.start.x, old.start.x + 2_000_000);
    assert_eq!(c.end.x, old.end.x + 2_000_000);
    assert_eq!(c.end.y, old.end.y);
}

#[test]
fn line_style_reports_solid_for_the_default_style() {
    // `EDA_SHAPE::GetLineStyle` reports the default style as solid, so the value sent back is
    // one of the panel's choices.
    let board = board("qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let frame = Frame::default().resolve(&board);
    let id = first(
        &board,
        |i| matches!(i, BoardItem::Shape(s) if s.stroke.style == lf_board::LineStyle::Default),
    );
    let style = item_properties(&board, &id, &frame)
        .into_iter()
        .find(|p| p.name == "Line Style")
        .expect("a line style");
    assert_eq!(style.value, "Solid");
}

#[test]
fn arc_end_moves_with_its_centre_held() {
    let board = board("qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let frame = Frame::default().resolve(&board);
    let id = board
        .items()
        .find(|(id, i)| {
            matches!(i, BoardItem::Shape(s) if s.kind == ShapeKind::Arc)
                && board.owner_of(id).is_none()
        })
        .map(|(id, _)| *id)
        .expect("a board arc");
    let BoardItem::Shape(old) = board.item(&id).expect("the arc") else {
        panic!("an arc")
    };
    let centre = lf_geom::arc::calc_arc_center(old.start, old.arc_mid, old.end);
    let x = frame.to_frame(old.end).x + 0.5;
    let item = set(&board, &id, "End X", json!(x), &frame).expect("the end sets");
    let BoardItem::Shape(arc) = &item else {
        panic!("an arc")
    };
    assert_eq!(arc.end.x, old.end.x + 500_000);
    assert_eq!(arc.start, old.start);
    // The middle point follows, on the circle round the same centre.
    let mid = lf_board::pcb_shape::computed_arc_mid(arc.start, arc.end, centre);
    assert_eq!(arc.arc_mid, mid);
}
