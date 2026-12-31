// Ported from KiCad: none (tests for Leadframe's property tables)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading a property and writing it back, and the rules for when a property shows.

use lf_board::{Board, BoardItem, ItemId, LineStyle, PcbLayerId, ShapeKind, ViaType};
use lf_props::frame::{Frame, Origin, ResolvedFrame};
use lf_props::{
    Linked, PropError, PropType, PropValue, PropertyDesc, item_properties, parse_value,
    properties_of, table_of, user_field_text, user_fields,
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
    "qa/data/pcbnew/issue25021/backdrill.kicad_pcb",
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

/// The property of this item's table named `name`.
fn item_desc(item: &BoardItem, name: &str) -> &'static PropertyDesc {
    table_of(item)
        .iter()
        .copied()
        .find(|d| d.name == name)
        .unwrap_or_else(|| panic!("{} has {name}", kind(item)))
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
                let users = user_fields(&board, item);
                for prop in item_properties(&board, id, &frame) {
                    // A footprint's user field, a dynamic property outside the table.
                    if let Some((_, field)) = users.iter().find(|(name, _)| *name == prop.name) {
                        let text = user_field_text(&board, field, &Linked::new());
                        let shown = PropValue::Text(text).display_as(PropType::Text);
                        assert_eq!(shown, Some(prop.value), "{path} {kind} {}", prop.name);
                        continue;
                    }
                    let desc = item_desc(item, &prop.name);
                    let mut copy = item.clone();
                    let value = parse_value(desc, &json!(prop.value))
                        .unwrap_or_else(|e| panic!("{path} {kind} {}: {e}", prop.name));
                    let mut linked = Linked::new();
                    desc.apply_linked(&board, id, &mut copy, value, &frame, &mut linked)
                        .unwrap_or_else(|e| panic!("{path} {kind} {}: {e}", prop.name));
                    assert_eq!(&copy, item, "{path} {kind} {} = {}", prop.name, prop.value);
                    assert!(
                        linked.is_empty(),
                        "{path} {kind} {} changed others",
                        prop.name
                    );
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

/// The render cache of a board text.
fn cache_of(item: &BoardItem) -> Option<&lf_board::RenderCache> {
    match item {
        BoardItem::Text(t) => t.text.render_cache.as_ref(),
        _ => panic!("a text"),
    }
}

/// Every setter KiCad clears the render cache in clears an outline-font text's cache, `Text`
/// included (`cacheShownText`), for the caller to lay the text out again.
#[test]
fn outline_font_text_change_clears_the_cache() {
    let board = board("demos/royalblue54L_feather/RoyalBlue54L-Feather.kicad_pcb");
    let frame = Frame::default().resolve(&board);
    let id = first_text_where(&board, |t| {
        !lf_board::eda_text::is_stroke_font_name(&t.attributes.font_name)
            && t.render_cache.is_some()
    })
    .expect("an outline font text with a cache");
    let shown = item_properties(&board, &id, &frame);
    for name in [
        "Text",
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
            PropType::Text if name == "Font" => json!("KiCad Font"),
            PropType::Text => json!("hello"),
            _ => json!(now.parse::<f64>().expect("a number") + 1.0),
        };
        let item =
            set(&board, &id, name, other.clone(), &frame).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(cache_of(&item).is_none(), "{name}");
    }
    // Sending back what the text already has changes nothing else.
    let item = board.item(&id).expect("the text");
    for prop in item_properties(&board, &id, &frame) {
        let desc = desc("text", &prop.name);
        let mut copy = item.clone();
        let value = parse_value(desc, &json!(prop.value)).expect("the value parses");
        desc.apply(&board, &id, &mut copy, value, &frame)
            .unwrap_or_else(|e| panic!("{}: {e}", prop.name));
        if let BoardItem::Text(t) = &mut copy {
            t.text.render_cache = cache_of(item).cloned();
        }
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

/// The texts of an item that can hold cached glyphs: a table's are its cells'.
fn texts(item: &BoardItem) -> Vec<&lf_board::EdaText> {
    match item {
        BoardItem::Text(t) => vec![&t.text],
        BoardItem::Field(f) => vec![&f.text.text],
        BoardItem::TextBox(t) => vec![&t.text],
        BoardItem::Table(t) => t.cells.iter().map(|c| &c.text_box.text).collect(),
        _ => Vec::new(),
    }
}

fn texts_mut(item: &mut BoardItem) -> Vec<&mut lf_board::EdaText> {
    match item {
        BoardItem::Text(t) => vec![&mut t.text],
        BoardItem::Field(f) => vec![&mut f.text.text],
        BoardItem::TextBox(t) => vec![&mut t.text],
        BoardItem::Table(t) => t.cells.iter_mut().map(|c| &mut c.text_box.text).collect(),
        _ => Vec::new(),
    }
}

fn cache_points(item: &BoardItem) -> Option<Vec<lf_geom::Vector2I>> {
    let mut points = Vec::new();
    for text in texts(item) {
        for glyph in &text.render_cache.as_ref()?.glyphs {
            glyph.clone().for_each_point_mut(&mut |p| points.push(*p));
        }
    }
    (!points.is_empty()).then_some(points)
}

const CACHE_BOARD: &str = "qa/data/pcbnew/issue22475/issue22475.kicad_pcb";

/// The cached glyphs of a footprint's text in `CACHE_BOARD`, to give to an item the files hold
/// none for.
fn sample_cache() -> lf_board::RenderCache {
    let board = board(CACHE_BOARD);
    board
        .items()
        .find_map(|(id, item)| match item {
            BoardItem::Text(t) if board.owner_of(id).is_some() => t.text.render_cache.clone(),
            _ => None,
        })
        .expect("a footprint text with glyphs")
}

/// Position X on a footprint's child, in a footprint turned a quarter and holding cached
/// glyphs: every glyph point moves by the board-frame difference, and the cache is still the
/// text's.
fn glyphs_follow_position(path: &str, pick: impl Fn(&BoardItem) -> bool) {
    glyphs_follow_board(board(path), pick);
}

fn glyphs_follow_board(mut board: Board, pick: impl Fn(&BoardItem) -> bool) {
    let (id, owner) = board
        .items()
        .find_map(|(id, item)| {
            if !pick(item) {
                return None;
            }
            board.owner_of(id).map(|o| (*id, o))
        })
        .expect("a footprint child");
    let cache = sample_cache();
    let held = texts_mut(board.item_mut(&id).expect("the item"));
    assert!(!held.is_empty(), "a text");
    for text in held {
        text.render_cache = Some(cache.clone());
    }
    let Some(BoardItem::Footprint(fp)) = board.item_mut(&owner) else {
        panic!("a footprint")
    };
    fp.transform.rotate = lf_geom::EdaAngle::from_degrees(90.0);
    let frame = Frame::default().resolve(&board);
    let before = board.item(&id).expect("the item");
    let old = cache_points(before).expect("glyphs");
    // A table's position is its `Start X`.
    let name = match before {
        BoardItem::Table(_) => "Start X",
        _ => "Position X",
    };
    let x = item_properties(&board, &id, &frame)
        .into_iter()
        .find(|p| p.name == name)
        .expect("a position")
        .value
        .parse::<f64>()
        .expect("a number");
    let item = set(&board, &id, name, json!(x + 1.0), &frame).expect("the position sets");
    let new = cache_points(&item).expect("the glyphs are kept");
    assert_eq!(new.len(), old.len());
    for (a, b) in old.iter().zip(&new) {
        assert_eq!(*b - *a, lf_geom::Vector2I::new(1_000_000, 0));
    }
    // The text and angle the cache was made for are untouched, so it is still drawn.
    let header = |i: &BoardItem| {
        texts(i)
            .into_iter()
            .map(|t| t.render_cache.as_ref().map(|c| (c.text.clone(), c.angle)))
            .collect::<Vec<_>>()
    };
    assert_eq!(header(&item), header(before));
}

#[test]
fn footprint_text_glyphs_move_with_position() {
    glyphs_follow_position(CACHE_BOARD, |i| matches!(i, BoardItem::Text(_)));
}

#[test]
fn footprint_field_glyphs_move_with_position() {
    glyphs_follow_position(CACHE_BOARD, |i| matches!(i, BoardItem::Field(_)));
}

#[test]
fn footprint_text_box_glyphs_move_with_position() {
    let (b, _) = footprint_holding(|i| matches!(i, BoardItem::TextBox(_)));
    glyphs_follow_board(b, |i| matches!(i, BoardItem::TextBox(_)));
}

/// One of `CACHE_BOARD`'s footprint drawings swapped for `api_kitchen_sink`'s first item that
/// `pick` takes: no board file holds a text box or a table in a footprint.
fn footprint_holding(pick: impl Fn(&BoardItem) -> bool) -> (Board, ItemId) {
    let mut b = board(CACHE_BOARD);
    let item = board("qa/data/pcbnew/api_kitchen_sink.kicad_pcb")
        .items()
        .find_map(|(_, i)| pick(i).then(|| i.clone()))
        .expect("the kitchen sink has one");
    let id = b
        .items()
        .find(|(id, i)| matches!(i, BoardItem::Shape(_)) && b.owner_of(id).is_some())
        .map(|(id, _)| *id)
        .expect("a footprint drawing");
    b.edit_item(&id, |drawing| *drawing = item)
        .expect("the drawing");
    (b, id)
}

#[test]
fn footprint_table_glyphs_move_with_position() {
    let (b, _) = footprint_holding(|i| matches!(i, BoardItem::Table(_)));
    glyphs_follow_board(b, |i| matches!(i, BoardItem::Table(_)));
}

#[test]
fn board_shape_position_moves_the_shape() {
    let board = board("qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let frame = Frame::default().resolve(&board);
    let id = board
        .items()
        .find(|(id, i)| {
            matches!(i, BoardItem::Shape(s) if s.kind == ShapeKind::Poly)
                && board.owner_of(id).is_none()
        })
        .map(|(id, _)| *id)
        .expect("a board polygon");
    let read = |board: &Board| {
        item_properties(board, &id, &frame)
            .into_iter()
            .find(|p| p.name == "Position X")
            .expect("a position")
            .value
            .parse::<f64>()
            .expect("a number")
    };
    let x = read(&board);
    let item = set(&board, &id, "Position X", json!(x + 2.0), &frame).expect("the position sets");
    let mut moved = board.clone();
    *moved.item_mut(&id).expect("the polygon") = item;
    assert!((read(&moved) - (x + 2.0)).abs() < 1e-9);
}

#[test]
fn table_start_moves_the_table() {
    let board = board("qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let frame = Frame::default().resolve(&board);
    let id = first(&board, |i| matches!(i, BoardItem::Table(_)));
    let BoardItem::Table(old) = board.item(&id).expect("the table") else {
        panic!("a table")
    };
    let x = item_properties(&board, &id, &frame)
        .into_iter()
        .find(|p| p.name == "Start X")
        .expect("a start")
        .value
        .parse::<f64>()
        .expect("a number");
    let item = set(&board, &id, "Start X", json!(x + 1.0), &frame).expect("the start sets");
    let BoardItem::Table(new) = &item else {
        panic!("a table")
    };
    assert_eq!(new.position().x, old.position().x + 1_000_000);
    assert_eq!(new.position().y, old.position().y);
    // A table property: the border width.
    let item = set(&board, &id, "Border Width", json!(0.3), &frame).expect("the width sets");
    let BoardItem::Table(t) = &item else {
        panic!("a table")
    };
    assert_eq!(t.border_stroke.width, 300_000);
}

#[test]
fn ellipse_property_sets() {
    let mut board = board("qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let id = first(
        &board,
        |i| matches!(i, BoardItem::Shape(s) if s.kind == ShapeKind::Circle),
    );
    // No board file holds an ellipse, so a circle becomes one.
    let Some(BoardItem::Shape(s)) = board.item_mut(&id) else {
        panic!("a shape")
    };
    s.kind = ShapeKind::Ellipse;
    s.ellipse.center = s.start;
    s.ellipse.major_radius = 2_000_000;
    s.ellipse.minor_radius = 1_000_000;
    let frame = Frame::default().resolve(&board);
    let item = set(&board, &id, "Major Radius", json!(3.5), &frame).expect("the radius sets");
    let BoardItem::Shape(e) = &item else {
        panic!("a shape")
    };
    assert_eq!(e.ellipse.major_radius, 3_500_000);
    assert_eq!(e.ellipse.minor_radius, 1_000_000);
}

/// Boards with footprints, zones, dimensions, points, barcodes, reference images, groups,
/// constraints, generators, drill maps, drill charts and targets.
const EVERY_ITEM_BOARDS: &[&str] = &[
    "demos/pic_programmer/pic_programmer.kicad_pcb",
    "demos/constraints/constraints.kicad_pcb",
    "qa/data/pcbnew/api_kitchen_sink.kicad_pcb",
    "qa/data/pcbnew/via_stacks.kicad_pcb",
    "qa/data/pcbnew/reference_images_load_save.kicad_pcb",
    "qa/data/pcbnew/groups_load_save.kicad_pcb",
    "qa/data/pcbnew/tuning_generators_load_save.kicad_pcb",
    "qa/data/pcbnew/issue7567.kicad_pcb",
];

/// Boards whose vias and pads have backdrills.
const BACKDRILL_BOARDS: &[&str] = &[
    "qa/data/pcbnew/issue25021/backdrill.kicad_pcb",
    "qa/data/pcbnew/odbpp/pad_backdrill.kicad_pcb",
    "qa/data/pcbnew/odbpp/slot_machining.kicad_pcb",
    "qa/data/pcbnew/odbpp/reverse_backdrill.kicad_pcb",
];

const REMAINING_KINDS: &[&str] = &[
    "footprint",
    "zone",
    "dimension",
    "point",
    "target",
    "barcode",
    "reference_image",
    "group",
    "constraint",
    "generator",
    "drill_map",
    "drill_chart",
];

#[test]
fn remaining_kinds_values_go_back_unchanged() {
    let checked = round_trip(EVERY_ITEM_BOARDS, REMAINING_KINDS);
    let missing: Vec<_> = REMAINING_KINDS
        .iter()
        .filter(|k| !checked.contains_key(**k))
        .collect();
    assert!(missing.is_empty(), "no board has {missing:?}: {checked:?}");
}

/// A property whose setter, given the value its getter reads, can't leave an item as it was:
/// for an item `when` accepts, given the item before and after, with the reason.
struct Difference {
    kind: &'static str,
    name: &'static str,
    when: fn(&Board, &ItemId, &BoardItem, &BoardItem) -> bool,
    why: &'static str,
}

/// A property whose setter refuses the value its getter reads, for an item `when` accepts,
/// with an error `error` accepts.
struct Refusal {
    kind: &'static str,
    name: &'static str,
    when: fn(&Board, &ItemId, &BoardItem) -> bool,
    error: fn(&PropError) -> bool,
    why: &'static str,
}

fn is_arc(_: &Board, _: &ItemId, before: &BoardItem, _: &BoardItem) -> bool {
    matches!(before, BoardItem::Shape(s) if s.kind == ShapeKind::Arc)
}

/// A shape in a turned or scaled footprint whose points moved by one unit at most, with
/// nothing else changed: the library point is the board point through the inverse transform,
/// rounded.
fn rounded_through_footprint(
    board: &Board,
    id: &ItemId,
    before: &BoardItem,
    after: &BoardItem,
) -> bool {
    let (BoardItem::Shape(b), BoardItem::Shape(a)) = (before, after) else {
        return false;
    };
    let transformed = board.items().any(|(_, item)| {
        matches!(item, BoardItem::Footprint(fp)
            if fp.drawings.contains(id)
                && (fp.transform.scale_x != 1.0
                    || fp.transform.scale_y != 1.0
                    || fp.transform.rotate.as_degrees() % 90.0 != 0.0))
    });
    let near = |p: lf_geom::Vector2I, q: lf_geom::Vector2I| {
        (p.x - q.x).abs() <= 1 && (p.y - q.y).abs() <= 1
    };
    let mut restored = a.clone();
    restored.start = b.start;
    restored.end = b.end;
    restored.arc_mid = b.arc_mid;
    transformed
        && near(a.start, b.start)
        && near(a.end, b.end)
        && near(a.arc_mid, b.arc_mid)
        && restored == *b
}

/// `EDA_SHAPE::SetRadius` puts a circle's end straight right of its centre, at the distance it
/// was: the end differs from that point, and the circle is otherwise as it was.
fn circle_end_not_right_of_centre(
    _: &Board,
    _: &ItemId,
    before: &BoardItem,
    after: &BoardItem,
) -> bool {
    let (BoardItem::Shape(b), BoardItem::Shape(a)) = (before, after) else {
        return false;
    };
    if b.kind != ShapeKind::Circle {
        return false;
    }
    let radius =
        lf_geom::ki_round(f64::from(b.end.x - b.start.x).hypot(f64::from(b.end.y - b.start.y)));
    let right = lf_geom::Vector2I::new(b.start.x + radius, b.start.y);
    let mut expected = b.clone();
    expected.end = right;
    b.end != right && a == &expected
}

fn default_line_style(_: &Board, _: &ItemId, before: &BoardItem, _: &BoardItem) -> bool {
    matches!(before, BoardItem::Shape(s) if s.stroke.style == LineStyle::Default)
}

fn table_of_item(item: &BoardItem) -> Option<&lf_board::Table> {
    match item {
        BoardItem::Table(t) => Some(t),
        BoardItem::DrillChart(c) => Some(&c.table),
        _ => None,
    }
}

fn default_border_style(_: &Board, _: &ItemId, before: &BoardItem, _: &BoardItem) -> bool {
    table_of_item(before).is_some_and(|t| t.border_stroke.style == LineStyle::Default)
}

fn default_separators_style(_: &Board, _: &ItemId, before: &BoardItem, _: &BoardItem) -> bool {
    table_of_item(before).is_some_and(|t| t.separators_stroke.style == LineStyle::Default)
}

fn unset_thickness(_: &Board, _: &ItemId, before: &BoardItem, _: &BoardItem) -> bool {
    let width = match before {
        BoardItem::Text(t) => t.text.attributes.stroke_width,
        BoardItem::Field(f) => f.text.text.attributes.stroke_width,
        BoardItem::Dimension(d) => d.text.text.attributes.stroke_width,
        _ => return false,
    };
    width == 0
}

fn in_scaled_footprint(board: &Board, id: &ItemId, _: &BoardItem, _: &BoardItem) -> bool {
    board.items().any(|(_, item)| {
        matches!(item, BoardItem::Footprint(fp)
            if (fp.transform.scale_x != 1.0 || fp.transform.scale_y != 1.0)
                && fp.fields.iter().chain(&fp.drawings).any(|c| c == id))
    })
}

fn no_top_post_machining(_: &Board, _: &ItemId, before: &BoardItem, _: &BoardItem) -> bool {
    matches!(before, BoardItem::Pad(p) if p.padstack.front_post_machining.mode.is_none())
}

fn no_bottom_post_machining(_: &Board, _: &ItemId, before: &BoardItem, _: &BoardItem) -> bool {
    matches!(before, BoardItem::Pad(p) if p.padstack.back_post_machining.mode.is_none())
}

/// A via whose post-machining mode on one side was unset, read as `Not post-machined`, and is
/// now that and nothing else.
fn via_post_machining_made_explicit(front: bool, before: &BoardItem, after: &BoardItem) -> bool {
    let (BoardItem::Via(b), BoardItem::Via(a)) = (before, after) else {
        return false;
    };
    let mut expected = b.clone();
    let machining = if front {
        &mut expected.padstack.front_post_machining
    } else {
        &mut expected.padstack.back_post_machining
    };
    if machining.mode.is_some() {
        return false;
    }
    machining.mode = Some(lf_board::padstack::PostMachiningMode::NotPostMachined);
    *a == expected
}

fn via_front_post_machining(_: &Board, _: &ItemId, b: &BoardItem, a: &BoardItem) -> bool {
    via_post_machining_made_explicit(true, b, a)
}

fn via_back_post_machining(_: &Board, _: &ItemId, b: &BoardItem, a: &BoardItem) -> bool {
    via_post_machining_made_explicit(false, b, a)
}

/// `SetBackdrillMode` and `SetBackdrillSize` give a backdrill a round shape: the item is as it
/// was, but for the backdrills the file gave no shape, which are now round. A size sets one
/// side's, and the mode sets both.
fn backdrill_made_round(sides: [bool; 2], before: &BoardItem, after: &BoardItem) -> bool {
    use lf_board::padstack::DrillShape;
    let mut expected = before.clone();
    let slots = match &mut expected {
        BoardItem::Via(v) => [
            &mut v.padstack.secondary_drill,
            &mut v.padstack.tertiary_drill,
        ],
        BoardItem::Pad(p) => [
            &mut p.padstack.secondary_drill,
            &mut p.padstack.tertiary_drill,
        ],
        _ => return false,
    };
    for drill in slots {
        let [top, bottom] = sides;
        let on_side =
            (top && drill.start == PcbLayerId::F_CU) || (bottom && drill.start == PcbLayerId::B_CU);
        if on_side && drill.size.x > 0 && drill.shape == DrillShape::Undefined {
            drill.shape = DrillShape::Circle;
        }
    }
    &expected == after && before != after
}

fn backdrill_mode_made_round(_: &Board, _: &ItemId, b: &BoardItem, a: &BoardItem) -> bool {
    backdrill_made_round([true, true], b, a)
}

fn top_backdrill_made_round(_: &Board, _: &ItemId, b: &BoardItem, a: &BoardItem) -> bool {
    backdrill_made_round([true, false], b, a)
}

fn bottom_backdrill_made_round(_: &Board, _: &ItemId, b: &BoardItem, a: &BoardItem) -> bool {
    backdrill_made_round([false, true], b, a)
}

/// The pad's corner ratio before and after, and `after` with the ratio put back: it equals
/// `before` when only the ratio moved.
fn ratio_change(before: &BoardItem, after: &BoardItem) -> Option<(f64, f64, bool, i32)> {
    let (BoardItem::Pad(b), BoardItem::Pad(a)) = (before, after) else {
        return None;
    };
    let layer = PcbLayerId::F_CU;
    let (rb, ra) = (
        b.padstack.round_rect_radius_ratio(layer),
        a.padstack.round_rect_radius_ratio(layer),
    );
    let mut restored = a.clone();
    restored.padstack.set_round_rect_radius_ratio(rb, layer);
    let size = b.padstack.size(layer);
    Some((rb, ra, restored == *b, size.x.min(size.y)))
}

/// `Corner Radius Size` is a length in whole nanometres, so the ratio worked out from it again
/// is off by the rounding of that length over the shorter side: half a nanometre, and in a
/// scaled footprint, where the length is shown and set through the scale, half a nanometre
/// of the shown length (half of one over the smaller scale in the pad's own) plus the
/// half a nanometre the set length rounds by. Only the ratio moved.
fn ratio_noise(board: &Board, id: &ItemId, before: &BoardItem, after: &BoardItem) -> bool {
    let Some((rb, ra, only_ratio, shorter)) = ratio_change(before, after) else {
        return false;
    };
    let scale = board
        .index()
        .listed_by(id)
        .iter()
        .find_map(|o| match board.item(o) {
            Some(BoardItem::Footprint(fp)) => {
                Some(fp.transform.scale_x.abs().min(fp.transform.scale_y.abs()))
            }
            _ => None,
        })
        .unwrap_or(1.0);
    let size_error = if scale == 1.0 { 0.5 } else { 0.5 / scale + 0.5 };
    shorter > 0 && only_ratio && (rb - ra).abs() <= size_error / f64::from(shorter) + 1e-12
}

/// `get_item` shows a ratio to six decimals; a ratio the file gave with more comes back
/// rounded to them. Only the ratio moved, and to the shown value.
fn ratio_beyond_display(_: &Board, _: &ItemId, before: &BoardItem, after: &BoardItem) -> bool {
    let Some((rb, ra, only_ratio, _)) = ratio_change(before, after) else {
        return false;
    };
    let shown = (rb * 1e6).round() / 1e6;
    only_ratio && shown != rb && (ra - shown).abs() < 1e-12
}

/// A QR, micro QR or Data Matrix code that isn't square.
fn unsquare_2d_code(_: &Board, _: &ItemId, before: &BoardItem, _: &BoardItem) -> bool {
    use lf_board::BarcodeKind::{DataMatrix, MicroQrCode, QrCode};
    matches!(before, BoardItem::Barcode(b)
        if matches!(b.kind, QrCode | MicroQrCode | DataMatrix) && b.width != b.height)
}

const ARC: &str = "an arc's centre is worked out again from its points, which can move it a unit";
const ROUNDED: &str =
    "a turned or scaled footprint's inverse transform rounds the library point by a unit";
const DEFAULT_STYLE: &str = "the default line style reads as Solid, which is then stored";
const UNSET_THICKNESS: &str = "an unset thickness (0) reads as the pen width it draws with";
const SCALED_TEXT: &str =
    "the size reads through the footprint's scale and is set without undoing it, as KiCad does";
const BACKDRILL_ROUND: &str = "a backdrill the file gave no shape is made round, as `SetBackdrillMode` and `SetBackdrillSize` do";
const NO_POST_MACHINING: &str = "no post-machining reads as `Not post-machined`, which is stored";
const SQUARE: &str = "`SetBarcodeWidth` and `SetBarcodeHeight` make a 2D code square";

const EXPECTED_DIFFERENCES: &[Difference] = &[
    Difference {
        kind: "shape",
        name: "Start X",
        when: is_arc,
        why: ARC,
    },
    Difference {
        kind: "shape",
        name: "Start X",
        when: rounded_through_footprint,
        why: ROUNDED,
    },
    Difference {
        kind: "shape",
        name: "Start Y",
        when: is_arc,
        why: ARC,
    },
    Difference {
        kind: "shape",
        name: "Start Y",
        when: rounded_through_footprint,
        why: ROUNDED,
    },
    Difference {
        kind: "shape",
        name: "End X",
        when: is_arc,
        why: ARC,
    },
    Difference {
        kind: "shape",
        name: "End X",
        when: rounded_through_footprint,
        why: ROUNDED,
    },
    Difference {
        kind: "shape",
        name: "End Y",
        when: is_arc,
        why: ARC,
    },
    Difference {
        kind: "shape",
        name: "End Y",
        when: rounded_through_footprint,
        why: ROUNDED,
    },
    Difference {
        kind: "shape",
        name: "Angle",
        when: is_arc,
        why: ARC,
    },
    Difference {
        kind: "shape",
        name: "Radius",
        when: is_arc,
        why: ARC,
    },
    Difference {
        kind: "shape",
        name: "Radius",
        when: circle_end_not_right_of_centre,
        why: "`SetRadius` puts the circle's end straight right of its centre",
    },
    Difference {
        kind: "shape",
        name: "Line Style",
        when: default_line_style,
        why: DEFAULT_STYLE,
    },
    Difference {
        kind: "drill_chart",
        name: "Border Style",
        when: default_border_style,
        why: DEFAULT_STYLE,
    },
    Difference {
        kind: "drill_chart",
        name: "Separators Style",
        when: default_separators_style,
        why: DEFAULT_STYLE,
    },
    Difference {
        kind: "table",
        name: "Border Style",
        when: default_border_style,
        why: DEFAULT_STYLE,
    },
    Difference {
        kind: "table",
        name: "Separators Style",
        when: default_separators_style,
        why: DEFAULT_STYLE,
    },
    Difference {
        kind: "field",
        name: "Thickness",
        when: unset_thickness,
        why: UNSET_THICKNESS,
    },
    Difference {
        kind: "text",
        name: "Thickness",
        when: unset_thickness,
        why: UNSET_THICKNESS,
    },
    Difference {
        kind: "dimension",
        name: "Thickness",
        when: unset_thickness,
        why: UNSET_THICKNESS,
    },
    Difference {
        kind: "field",
        name: "Width",
        when: in_scaled_footprint,
        why: SCALED_TEXT,
    },
    Difference {
        kind: "field",
        name: "Height",
        when: in_scaled_footprint,
        why: SCALED_TEXT,
    },
    Difference {
        kind: "text",
        name: "Width",
        when: in_scaled_footprint,
        why: SCALED_TEXT,
    },
    Difference {
        kind: "text",
        name: "Height",
        when: in_scaled_footprint,
        why: SCALED_TEXT,
    },
    Difference {
        kind: "pad",
        name: "Top Post-machining",
        when: no_top_post_machining,
        why: NO_POST_MACHINING,
    },
    Difference {
        kind: "pad",
        name: "Bottom Post-machining",
        when: no_bottom_post_machining,
        why: NO_POST_MACHINING,
    },
    Difference {
        kind: "via",
        name: "Front Post-machining",
        when: via_front_post_machining,
        why: NO_POST_MACHINING,
    },
    Difference {
        kind: "via",
        name: "Back Post-machining",
        when: via_back_post_machining,
        why: NO_POST_MACHINING,
    },
    Difference {
        kind: "via",
        name: "Backdrill Mode",
        when: backdrill_mode_made_round,
        why: BACKDRILL_ROUND,
    },
    Difference {
        kind: "via",
        name: "Bottom Backdrill Size",
        when: bottom_backdrill_made_round,
        why: BACKDRILL_ROUND,
    },
    Difference {
        kind: "via",
        name: "Top Backdrill Size",
        when: top_backdrill_made_round,
        why: BACKDRILL_ROUND,
    },
    Difference {
        kind: "pad",
        name: "Backdrill Mode",
        when: backdrill_mode_made_round,
        why: BACKDRILL_ROUND,
    },
    Difference {
        kind: "pad",
        name: "Bottom Backdrill Size",
        when: bottom_backdrill_made_round,
        why: BACKDRILL_ROUND,
    },
    Difference {
        kind: "pad",
        name: "Top Backdrill Size",
        when: top_backdrill_made_round,
        why: BACKDRILL_ROUND,
    },
    Difference {
        kind: "pad",
        name: "Corner Radius Size",
        when: ratio_noise,
        why: "the ratio is worked out again from the size, in floating point",
    },
    Difference {
        kind: "pad",
        name: "Corner Radius Ratio",
        when: ratio_beyond_display,
        why: "the display keeps six decimals, and the file's ratio has more",
    },
    Difference {
        kind: "barcode",
        name: "Width",
        when: unsquare_2d_code,
        why: SQUARE,
    },
    Difference {
        kind: "barcode",
        name: "Height",
        when: unsquare_2d_code,
        why: SQUARE,
    },
];

fn always(_: &Board, _: &ItemId, _: &BoardItem) -> bool {
    true
}

fn bad_value(e: &PropError) -> bool {
    matches!(e, PropError::BadValue(_))
}

fn unsupported(e: &PropError) -> bool {
    matches!(e, PropError::Unsupported(_))
}

fn spoke_below_minimum(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    matches!(item, BoardItem::Pad(p)
        if p.padstack.thermal_spoke_width(PcbLayerId::F_CU).is_none_or(|w| w < 25_000))
}

fn rectangle(item: &BoardItem) -> Option<&lf_board::Shape> {
    match item {
        BoardItem::Shape(s) if s.kind == ShapeKind::Rectangle => Some(s),
        _ => None,
    }
}

fn leftward_rectangle(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    rectangle(item).is_some_and(|s| s.end.x < s.start.x)
}

fn upward_rectangle(_: &Board, _: &ItemId, item: &BoardItem) -> bool {
    rectangle(item).is_some_and(|s| s.end.y < s.start.y)
}

fn rectangle_with_a_negative_side(b: &Board, id: &ItemId, item: &BoardItem) -> bool {
    leftward_rectangle(b, id, item) || upward_rectangle(b, id, item)
}

fn driving_dimension(board: &Board, id: &ItemId, item: &BoardItem) -> bool {
    let frame = Frame::default().resolve(board);
    let mode = item_desc(item, "Value Mode");
    (mode.get)(board, id, item, &frame).display().as_deref() == Some("Driving")
}

const LATER: &str = "waits for later work";

const EXPECTED_REFUSALS: &[Refusal] = &[
    Refusal {
        kind: "pad",
        name: "Thermal Relief Spoke Width",
        when: spoke_below_minimum,
        error: bad_value,
        why: "an unset width reads as 0, below the validator's minimum",
    },
    Refusal {
        kind: "shape",
        name: "Width",
        when: leftward_rectangle,
        error: bad_value,
        why: "a rectangle drawn leftwards has a negative width, which a size can't take",
    },
    Refusal {
        kind: "shape",
        name: "Height",
        when: upward_rectangle,
        error: bad_value,
        why: "a rectangle drawn upwards has a negative height, which a size can't take",
    },
    Refusal {
        kind: "shape",
        name: "Corner Radius",
        when: rectangle_with_a_negative_side,
        error: bad_value,
        why: "a rectangle with a negative side allows no radius",
    },
    Refusal {
        kind: "dimension",
        name: "Value",
        when: driving_dimension,
        error: unsupported,
        why: "a driving dimension's value is its constraint's",
    },
    Refusal {
        kind: "footprint",
        name: "Scale X",
        when: always,
        error: unsupported,
        why: LATER,
    },
    Refusal {
        kind: "footprint",
        name: "Scale Y",
        when: always,
        error: unsupported,
        why: LATER,
    },
    Refusal {
        kind: "drill_map",
        name: "Hole Span",
        when: always,
        error: unsupported,
        why: LATER,
    },
    Refusal {
        kind: "drill_chart",
        name: "Row Height",
        when: always,
        error: unsupported,
        why: LATER,
    },
    Refusal {
        kind: "drill_chart",
        name: "Font Name",
        when: always,
        error: unsupported,
        why: LATER,
    },
    Refusal {
        kind: "drill_chart",
        name: "Font Size",
        when: always,
        error: unsupported,
        why: LATER,
    },
    Refusal {
        kind: "point",
        name: "Locked",
        when: always,
        error: unsupported,
        why: "the board file keeps no lock for a point",
    },
    Refusal {
        kind: "target",
        name: "Locked",
        when: always,
        error: unsupported,
        why: "the board file keeps no lock for a target",
    },
];

/// Turns and scales the first footprint with pads, so values read through its transform.
fn turned_and_scaled(mut board: Board) -> (Board, ItemId) {
    let id = first(
        &board,
        |i| matches!(i, BoardItem::Footprint(fp) if fp.pads.len() > 1),
    );
    if let Some(BoardItem::Footprint(fp)) = board.item_mut(&id) {
        fp.transform.scale_x = 1.5;
        fp.transform.scale_y = 0.75;
    }
    board
        .set_footprint_orientation(&id, lf_geom::EdaAngle::from_degrees(33.0))
        .expect("the footprint turns");
    (board, id)
}

/// For every writable shown property of every item, the setter given the value the getter
/// reads leaves the item as it was, unless the property is listed with its reason.
#[test]
fn setters_invert_getters() {
    let (scaled, scaled_fp) = turned_and_scaled(board(EVERY_ITEM_BOARDS[0]));
    let mut boards: Vec<(String, Board)> = EVERY_ITEM_BOARDS[..3]
        .iter()
        .map(|p| (p.to_string(), board(p)))
        .collect();
    boards.push(("turned and scaled".into(), scaled));
    for path in BACKDRILL_BOARDS {
        boards.push((path.to_string(), board(path)));
    }
    boards.push((
        "dimension in a turned footprint".into(),
        turned_dimension().0,
    ));
    let mut problems = Vec::new();
    let mut checked = 0usize;
    for (path, board) in &boards {
        for frame in [
            Frame::default(),
            Frame {
                origin: Origin::Point(12.345, -6.789),
                y_up: true,
            },
        ] {
            let frame = frame.resolve(board);
            for (id, item) in board.items() {
                let kind = kind(item);
                for desc in table_of(item) {
                    if !(desc.available)(board, id, item) || !desc.is_writable(board, id, item) {
                        continue;
                    }
                    let got = (desc.get)(board, id, item, &frame);
                    let Some(shown) = got.display_as(desc.ty) else {
                        continue;
                    };
                    let value = parse_value(desc, &json!(shown))
                        .unwrap_or_else(|e| panic!("{path} {kind} {}: {e}", desc.name));
                    let mut copy = item.clone();
                    let mut linked = Linked::new();
                    let result = match (desc.set, desc.set_linked) {
                        (Some(set), _) => set(board, id, &mut copy, value, &frame),
                        (None, Some(set)) => set(board, id, &mut copy, value, &frame, &mut linked),
                        (None, None) => continue,
                    };
                    match result {
                        Err(e)
                            if EXPECTED_REFUSALS.iter().any(|r| {
                                r.kind == kind
                                    && r.name == desc.name
                                    && (r.when)(board, id, item)
                                    && (r.error)(&e)
                                    && !r.why.is_empty()
                            }) =>
                        {
                            continue;
                        }
                        Err(e) => {
                            problems.push(format!("{path} {kind} {} = {shown}: {e}", desc.name));
                            continue;
                        }
                        Ok(()) => {}
                    }
                    let others_same = linked
                        .iter()
                        .all(|(other, after)| board.item(other) == Some(after));
                    let expected = EXPECTED_DIFFERENCES.iter().any(|d| {
                        d.kind == kind
                            && d.name == desc.name
                            && (d.when)(board, id, item, &copy)
                            && !d.why.is_empty()
                    });
                    if (&copy != item || !others_same) && !expected {
                        let detail = match item {
                            BoardItem::Shape(s) => format!("{:?}", s.kind),
                            _ => String::new(),
                        };
                        problems.push(format!(
                            "{path} {kind} {} = {shown} changes it {detail} {}",
                            desc.name,
                            first_difference(item, &copy)
                        ));
                    }
                    checked += 1;
                }
            }
        }
    }
    problems.sort();
    problems.dedup();
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert!(checked > 1000, "{checked} checked");
    // The scaled footprint's pads went through its transform.
    let scaled = &boards[3].1;
    let BoardItem::Footprint(fp) = scaled.item(&scaled_fp).expect("the footprint") else {
        panic!("a footprint")
    };
    assert!(!fp.pads.is_empty());
}

/// The first line where two items' debug forms differ, for a failure message.
fn first_difference(a: &BoardItem, b: &BoardItem) -> String {
    let (a, b) = (format!("{a:#?}"), format!("{b:#?}"));
    let (a, b): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
    a.iter()
        .zip(&b)
        .position(|(x, y)| x != y)
        .map(|i| {
            let from = i.saturating_sub(3);
            format!(
                "[{} | {} -> {}]",
                a[from..i].join(" ").trim(),
                a[i].trim(),
                b[i].trim()
            )
        })
        .unwrap_or_default()
}

#[test]
fn reference_set_on_footprint() {
    let board = board(EVERY_ITEM_BOARDS[0]);
    let frame = Frame::default().resolve(&board);
    let id = first(&board, |i| matches!(i, BoardItem::Footprint(_)));
    let desc = item_desc(board.item(&id).expect("the footprint"), "Reference");
    let mut fp = board.item(&id).expect("the footprint").clone();
    // A field is another item, so the plain setter refuses a change.
    assert!(matches!(
        desc.apply(&board, &id, &mut fp, PropValue::Text("U99".into()), &frame),
        Err(PropError::Unsupported(_))
    ));
    let mut linked = Linked::new();
    desc.apply_linked(
        &board,
        &id,
        &mut fp,
        PropValue::Text("U99".into()),
        &frame,
        &mut linked,
    )
    .expect("the reference sets");
    assert_eq!(
        &fp,
        board.item(&id).expect("the footprint"),
        "the footprint itself is unchanged"
    );
    assert_eq!(linked.len(), 1);
    let mut staged = board.clone();
    for (field, item) in linked {
        let BoardItem::Field(f) = &item else {
            panic!("the reference field")
        };
        assert_eq!(f.name(), "Reference");
        staged.replace_item(&field, item);
    }
    let props = item_properties(&staged, &id, &frame);
    let reference = props
        .iter()
        .find(|p| p.name == "Reference")
        .expect("Reference");
    assert_eq!(reference.value, "U99");
}

#[test]
fn zone_clearance_change_marks_fill_stale() {
    let board = board(EVERY_ITEM_BOARDS[0]);
    let frame = Frame::default().resolve(&board);
    let id = first(
        &board,
        |i| matches!(i, BoardItem::Zone(z) if !z.is_rule_area),
    );
    let BoardItem::Zone(before) = board.item(&id).expect("the zone") else {
        panic!("a zone")
    };
    assert!(
        !before.fill_stale,
        "a zone read from a file has a fresh fill"
    );
    let item = set(&board, &id, "Clearance", json!(0.61), &frame).expect("the clearance sets");
    let BoardItem::Zone(after) = &item else {
        panic!("a zone")
    };
    assert_eq!(after.zone_clearance, 610_000);
    assert!(after.fill_stale);
    assert_eq!(after.filled, before.filled, "the fill is kept");
    assert_eq!(after.islands, before.islands);
    // The same clearance is no change.
    let same = format!("{}", f64::from(before.zone_clearance) / 1e6);
    let item = set(&board, &id, "Clearance", json!(same), &frame).expect("no change");
    assert_eq!(&item, board.item(&id).expect("the zone"));
    // A setting the fill doesn't depend on leaves it fresh.
    let item = set(&board, &id, "Name", json!("renamed"), &frame).expect("the name sets");
    let BoardItem::Zone(renamed) = &item else {
        panic!("a zone")
    };
    assert!(!renamed.fill_stale);
}

#[test]
fn dimension_units_choice_is_kicads() {
    let board = board("qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let frame = Frame::default().resolve(&board);
    let id = first(
        &board,
        |i| matches!(i, BoardItem::Dimension(d) if d.kind == lf_board::DimensionKind::Aligned),
    );
    let units = item_desc(board.item(&id).expect("the dimension"), "Units");
    assert_eq!(
        units.choices,
        ["Inches", "Mils", "Millimeters", "Automatic"]
    );
    assert_eq!(units.group, "Dimension Properties");
    assert_eq!(units.class, "PCB_DIMENSION_BASE");
    let format = item_desc(board.item(&id).expect("the dimension"), "Units Format");
    assert_eq!(format.choices, ["1234.0", "1234.0 mm", "1234.0 (mm)"]);
    for (choice, mode) in [
        ("Inches", 0),
        ("Mils", 1),
        ("Millimeters", 2),
        ("Automatic", 3),
    ] {
        let item = set(&board, &id, "Units", json!(choice), &frame).expect("the units set");
        let BoardItem::Dimension(d) = &item else {
            panic!("a dimension")
        };
        assert_eq!(d.units_mode(), mode, "{choice}");
    }
    assert!(matches!(
        set(&board, &id, "Units", json!("Furlongs"), &frame),
        Err(PropError::BadValue(_))
    ));
}

/// A footprint whose Reference field is in an outline font and keeps its glyphs.
const FIELD_WITH_GLYPHS: &str = "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")\n\
  (footprint \"G\" (layer \"F.Cu\") (at 20 30 15)\n\
    (property \"Reference\" \"G1\" (at 1 -2 15) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-0000000000b1\")\n\
      (effects (font (face \"Liberation Mono\") (size 1.8 1.8) (thickness 0.15)))\n\
      (render_cache \"G1\" 15 (polygon (pts (xy 20.5 27.5) (xy 21.5 27.5) (xy 21.5 28.5) (xy 20.5 28.5)))))\n\
    (pad \"1\" smd rect (at 0 0 15) (size 1 1) (layers \"F.Cu\") (uuid \"00000000-0000-0000-0000-0000000000b2\"))\n\
  )\n)\n";

/// The first footprint with a child `cached` accepts.
fn footprint_with(board: &Board, cached: impl Fn(&BoardItem) -> bool) -> ItemId {
    board
        .items()
        .find(|(_, item)| {
            matches!(item, BoardItem::Footprint(fp)
                if fp.drawings.iter().chain(&fp.fields).any(|c| board.item(c).is_some_and(&cached)))
        })
        .map(|(id, _)| *id)
        .expect("a footprint with such a child")
}

/// Flips, turns and moves footprint `id` through its properties and `footprint_children`, and
/// checks the board is the one lf-board's own functions make.
fn children_match_lf_board(board: &Board, id: ItemId) {
    let frame = Frame::default().resolve(board);
    let BoardItem::Footprint(old) = board.item(&id).expect("the footprint") else {
        panic!("a footprint")
    };
    let (x, y) = (old.position().x, old.position().y);
    let other_side = if old.layer == PcbLayerId::F_CU {
        "B.Cu"
    } else {
        "F.Cu"
    };
    let mut fp = board.item(&id).expect("the footprint").clone();
    let x_mm = f64::from(x) / 1e6 + 2.5;
    for (name, value) in [
        ("Layer", json!(other_side)),
        ("Orientation", json!(45.0)),
        ("Position X", json!(x_mm)),
    ] {
        let desc = item_desc(&fp, name);
        let v = parse_value(desc, &value).expect("the value parses");
        desc.apply(board, &id, &mut fp, v, &frame)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    let mut linked = Linked::new();
    lf_props::footprint_children(board, &id, &fp, &mut linked).expect("the children follow");
    assert!(!linked.is_empty());
    let mut ours = board.clone();
    ours.replace_item(&id, fp);
    for (child, item) in linked {
        ours.replace_item(&child, item);
    }

    let mut theirs = board.clone();
    theirs
        .flip_footprint(
            &id,
            lf_geom::Vector2I::new(x, y),
            lf_geom::FlipDirection::LeftRight,
        )
        .expect("the flip");
    theirs
        .set_footprint_orientation(&id, lf_geom::EdaAngle::from_degrees(45.0))
        .expect("the turn");
    theirs
        .set_footprint_position(&id, lf_geom::Vector2I::new(x + 2_500_000, y))
        .expect("the move");
    let differ: Vec<String> = theirs
        .items()
        .filter(|(id, item)| ours.item(id) != Some(*item))
        .map(|(id, item)| {
            format!(
                "{} {}",
                kind(item),
                first_difference(item, ours.item(id).expect("kept"))
            )
        })
        .collect();
    assert!(
        differ.is_empty(),
        "differs from lf-board's own change: {differ:?}"
    );
    assert!(
        ours == theirs,
        "the same change through lf-board's functions"
    );
}

/// A second call for one footprint, once its first result and the footprint are in `linked`,
/// would replay the moves on children already moved.
#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "footprint_children runs once per footprint")]
fn footprint_children_twice_panics() {
    let board = board("demos/pic_programmer/pic_programmer.kicad_pcb");
    let id = *board
        .items()
        .find(|(_, item)| matches!(item, BoardItem::Footprint(_)))
        .map(|(id, _)| id)
        .expect("a footprint");
    let fp = board.item(&id).expect("the footprint").clone();
    let mut linked = Linked::new();
    lf_props::footprint_children(&board, &id, &fp, &mut linked).expect("the first call");
    linked.insert(id, fp.clone());
    let _ = lf_props::footprint_children(&board, &id, &fp, &mut linked);
}

#[test]
fn footprint_children_match_lf_boards_transforms() {
    // A footprint text that keeps its glyphs.
    let board = board("demos/tiny_tapeout/tinytapeout-demo.kicad_pcb");
    let id = footprint_with(
        &board,
        |c| matches!(c, BoardItem::Text(t) if t.text.render_cache.is_some()),
    );
    children_match_lf_board(&board, id);
    // A field that keeps its glyphs.
    let board = lf_pcb_io::read_board(FIELD_WITH_GLYPHS).expect("the fixture reads");
    let id = footprint_with(
        &board,
        |c| matches!(c, BoardItem::Field(f) if f.text.text.render_cache.is_some()),
    );
    children_match_lf_board(&board, id);
}

/// Setting Reference and moving the footprint in one change: the moved field has the new
/// text, and its glyphs moved with it.
#[test]
fn reference_and_move_in_one_change() {
    let board = lf_pcb_io::read_board(FIELD_WITH_GLYPHS).expect("the fixture reads");
    let frame = Frame::default().resolve(&board);
    let id = first(&board, |i| matches!(i, BoardItem::Footprint(_)));
    let field = first(&board, |i| matches!(i, BoardItem::Field(_)));
    let mut fp = board.item(&id).expect("the footprint").clone();
    let mut linked = Linked::new();
    for (name, value) in [("Reference", json!("G42")), ("Position X", json!(25.0))] {
        let desc = item_desc(&fp, name);
        let v = parse_value(desc, &value).expect("the value parses");
        desc.apply_linked(&board, &id, &mut fp, v, &frame, &mut linked)
            .unwrap_or_else(|e| panic!("{name}: {e}"));
    }
    lf_props::footprint_children(&board, &id, &fp, &mut linked).expect("the children follow");
    let Some(BoardItem::Field(moved)) = linked.get(&field) else {
        panic!("the field changed")
    };
    let Some(BoardItem::Field(before)) = board.item(&field) else {
        panic!("a field")
    };
    assert_eq!(moved.text.text.text, "G42");
    assert_ne!(
        moved.text.text.render_cache, before.text.text.render_cache,
        "the glyphs moved"
    );
    let mut staged = board.clone();
    staged.replace_item(&id, fp);
    for (child, item) in linked {
        staged.replace_item(&child, item);
    }
    let props = item_properties(&staged, &field, &frame);
    let value = |n: &str| props.iter().find(|p| p.name == n).expect(n).value.clone();
    let before_props = item_properties(&board, &field, &frame);
    let before_x: f64 = before_props
        .iter()
        .find(|p| p.name == "Position X")
        .expect("Position X")
        .value
        .parse()
        .expect("a number");
    let after_x: f64 = value("Position X").parse().expect("a number");
    assert!(
        (after_x - before_x - 5.0).abs() < 1e-6,
        "{before_x} -> {after_x}"
    );
    assert_eq!(value("Text"), "G42");
}

#[test]
fn a_net_the_board_lacks_is_an_unknown_net() {
    let board = board(BOARDS[0]);
    let frame = Frame::default().resolve(&board);
    for pick in [
        (|i: &BoardItem| matches!(i, BoardItem::Track(_))) as fn(&BoardItem) -> bool,
        |i: &BoardItem| matches!(i, BoardItem::Via(_)),
    ] {
        let id = first(&board, pick);
        assert!(matches!(
            set(&board, &id, "Net", json!("NO_SUCH_NET"), &frame),
            Err(PropError::UnknownNet(n)) if n == "NO_SUCH_NET"
        ));
    }
}

#[test]
fn drill_chart_settings_rebuild_its_cells() {
    let board = board(EVERY_ITEM_BOARDS[2]);
    let frame = Frame::default().resolve(&board);
    let id = first(&board, |i| matches!(i, BoardItem::DrillChart(_)));
    let BoardItem::DrillChart(before) = board.item(&id).expect("the chart") else {
        panic!("a drill chart")
    };
    let item = set(&board, &id, "Vias", json!(!before.filter.vias), &frame).expect("it sets");
    let mut expected = before.clone();
    expected.filter.vias = !before.filter.vias;
    let mut refresh = lf_board::GeneratedTableRefresh::default();
    expected.rebuild_cells_with(&board, &mut refresh);
    assert_eq!(
        refresh.drill_profile(&board),
        &board.design_settings.drill_symbol_profile,
        "no hole class needs a new symbol"
    );
    assert_eq!(item, BoardItem::DrillChart(expected));
    let BoardItem::DrillChart(after) = &item else {
        panic!("a drill chart")
    };
    assert_ne!(
        after.table.cells, before.table.cells,
        "the cells were laid out again"
    );
}

/// A drill chart goes on a documentation layer, as KiCad's reader refuses one anywhere else.
#[test]
fn a_drill_chart_is_kept_on_a_documentation_layer() {
    let board = board(EVERY_ITEM_BOARDS[2]);
    let frame = Frame::default().resolve(&board);
    let id = first(&board, |i| matches!(i, BoardItem::DrillChart(_)));
    let result = set(&board, &id, "Layer", json!("F.Cu"), &frame);
    assert!(
        matches!(&result, Err(PropError::BadValue(m)) if m.contains("documentation layer")),
        "{result:?}"
    );
    let item = set(&board, &id, "Layer", json!("Cmts.User"), &frame).expect("it sets");
    let BoardItem::DrillChart(chart) = &item else {
        panic!("a drill chart")
    };
    assert_eq!(chart.table.layer, lf_board::PcbLayerId::CMTS_USER);
}

/// A setting that would give a hole class a new drill symbol changes the board's symbol
/// profile, which a property can't, so it is refused until board-wide tools come.
#[test]
fn drill_chart_setting_needing_a_new_symbol_is_refused() {
    let mut board = board(EVERY_ITEM_BOARDS[2]);
    board
        .design_settings
        .drill_symbol_profile
        .assignments
        .clear();
    let frame = Frame::default().resolve(&board);
    let id = first(&board, |i| matches!(i, BoardItem::DrillChart(_)));
    let BoardItem::DrillChart(before) = board.item(&id).expect("the chart") else {
        panic!("a drill chart")
    };
    let result = set(
        &board,
        &id,
        "Units",
        json!(
            if before.units == lf_board::pcb_drill_chart::GeneratedUnits::Mils {
                "Millimeters"
            } else {
                "Mils"
            }
        ),
        &frame,
    );
    assert!(
        matches!(&result, Err(PropError::Unsupported(m)) if m.contains("board-wide tools")),
        "{result:?}"
    );
}

/// With the assignments not frozen, a rebuild hands the marks out again in key order, so a
/// chart setting can move the mark of a hole class already charted.
#[test]
fn a_drill_chart_setting_that_shifts_charted_symbols_says_so() {
    let mut board = board(EVERY_ITEM_BOARDS[2]);
    let profile = &mut board.design_settings.drill_symbol_profile;
    profile.freeze_assignments = false;
    let keys: Vec<String> = profile.assignments.keys().cloned().collect();
    assert!(keys.len() >= 2, "the board charts several hole classes");
    // Swap the marks of the first and last class, so a fresh hand-out disagrees.
    let head = profile.assignments[&keys[0]].clone();
    let last = profile.assignments[&keys[keys.len() - 1]].clone();
    assert_ne!(head, last);
    profile.assignments.insert(keys[0].clone(), last);
    profile
        .assignments
        .insert(keys[keys.len() - 1].clone(), head);
    let frame = Frame::default().resolve(&board);
    let id = first(&board, |i| matches!(i, BoardItem::DrillChart(_)));
    let BoardItem::DrillChart(before) = board.item(&id).expect("the chart") else {
        panic!("a drill chart")
    };
    let result = set(&board, &id, "Vias", json!(!before.filter.vias), &frame);
    assert!(
        matches!(&result, Err(PropError::Unsupported(m)) if m.contains("already charted")),
        "{result:?}"
    );
}

#[test]
fn unported_changes_are_refused_with_their_owner() {
    let board = board(EVERY_ITEM_BOARDS[2]);
    let frame = Frame::default().resolve(&board);
    let fp = first(&board, |i| matches!(i, BoardItem::Footprint(_)));
    let refused = |r: Result<BoardItem, PropError>, owner: &str| matches!(r, Err(PropError::Unsupported(m)) if m.contains(owner));
    assert!(refused(
        set(&board, &fp, "Scale X", json!(2.0), &frame),
        "footprint editor"
    ));
    let map = first(&board, |i| matches!(i, BoardItem::DrillMap(_)));
    assert!(refused(
        set(&board, &map, "Hole Span", json!(7), &frame),
        "board-wide tools"
    ));
}

/// A board with one footprint turned 30°, holding an aligned dimension whose text is at 10°
/// on the board.
const TURNED_DIMENSION: &str = "(kicad_pcb (version 20261031) (generator \"pcbnew\") (generator_version \"10.99\")\n\
  (footprint \"D\" (layer \"F.Cu\") (at 50 50 30)\n\
    (property \"Reference\" \"D1\" (at 0 0 30) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-0000000000a1\"))\n\
    (dimension (type aligned) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-0000000000a2\")\n\
      (pts (xy 45 50) (xy 55 50)) (height 3)\n\
      (format (prefix \"\") (suffix \"\") (units 2) (units_format 1) (precision 2))\n\
      (style (thickness 0.1) (arrow_length 1.27) (text_position_mode 2) (arrow_direction outward)\n\
        (extension_height 0.58642) (extension_offset 0.5))\n\
      (gr_text \"10.00 mm\" (at 50 47 10) (layer \"F.SilkS\") (uuid \"00000000-0000-0000-0000-0000000000a3\")\n\
        (effects (font (size 1 1) (thickness 0.1)))))\n\
  )\n)\n";

fn turned_dimension() -> (Board, ItemId) {
    let board = lf_pcb_io::read_board(TURNED_DIMENSION).expect("the fixture reads");
    let id = first(&board, |i| matches!(i, BoardItem::Dimension(_)));
    (board, id)
}

#[test]
fn dimension_orientation_in_a_turned_footprint_is_the_board_angle() {
    let (board, id) = turned_dimension();
    let frame = Frame::default().resolve(&board);
    let read = |board: &Board| {
        item_properties(board, &id, &frame)
            .into_iter()
            .find(|p| p.name == "Orientation")
            .expect("Orientation")
            .value
    };
    assert_eq!(read(&board), "10");
    let item = set(&board, &id, "Orientation", json!(30), &frame).expect("it sets");
    let mut staged = board.clone();
    staged.replace_item(&id, item);
    assert_eq!(read(&staged), "30");
}

/// A linked property that can't be written refuses a change as read-only, as any other does.
#[test]
fn a_read_only_linked_property_is_read_only() {
    fn get(_: &Board, _: &ItemId, _: &BoardItem, _: &ResolvedFrame) -> PropValue {
        PropValue::Text("old".into())
    }
    fn set(
        _: &Board,
        _: &ItemId,
        _: &mut BoardItem,
        _: PropValue,
        _: &ResolvedFrame,
        _: &mut Linked,
    ) -> Result<(), PropError> {
        Ok(())
    }
    fn never(_: &Board, _: &ItemId, _: &BoardItem) -> bool {
        false
    }
    static DESC: PropertyDesc = PropertyDesc::new("Test", "Basic", "TEST", PropType::Text, get)
        .with_set_linked(set)
        .with_writable(never);
    let board = board(BOARDS[0]);
    let frame = Frame::default().resolve(&board);
    let id = first(&board, |i| matches!(i, BoardItem::Footprint(_)));
    let mut item = board.item(&id).expect("the footprint").clone();
    let new = PropValue::Text("new".into());
    assert!(matches!(
        DESC.apply(&board, &id, &mut item, new.clone(), &frame),
        Err(PropError::ReadOnly)
    ));
    assert!(matches!(
        DESC.apply_linked(&board, &id, &mut item, new, &frame, &mut Linked::new()),
        Err(PropError::ReadOnly)
    ));
}

// Via tenting, covering, plugging, capping, filling, backdrill and post-machining.

/// A through via with a drill of its own, so a backdrill can be sized from it.
fn drilled_via() -> (Board, ItemId) {
    let mut board = board(BOARDS[0]);
    let id = first(
        &board,
        |i| matches!(i, BoardItem::Via(v) if v.via_type == ViaType::Through),
    );
    if let Some(BoardItem::Via(v)) = board.item_mut(&id) {
        v.padstack.drill.size = lf_geom::Vector2I::new(300_000, 300_000);
        v.padstack.secondary_drill = lf_board::padstack::DrillProps::undefined();
        v.padstack.tertiary_drill = lf_board::padstack::DrillProps::undefined();
    }
    (board, id)
}

fn with_item(board: &Board, id: &ItemId, item: BoardItem) -> Board {
    let mut b = board.clone();
    b.replace_item(id, item);
    b
}

/// A board file with its whitespace folded, so a form reads on one line.
fn flat(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace("( ", "(")
        .replace(" )", ")")
}

fn shown(board: &Board, id: &ItemId) -> Vec<String> {
    let frame = Frame::default().resolve(board);
    item_properties(board, id, &frame)
        .into_iter()
        .map(|p| p.name)
        .collect()
}

fn shown_value(board: &Board, id: &ItemId, name: &str) -> String {
    let frame = Frame::default().resolve(board);
    item_properties(board, id, &frame)
        .into_iter()
        .find(|p| p.name == name)
        .unwrap_or_else(|| panic!("{name} is shown"))
        .value
}

fn via_of(item: &BoardItem) -> &lf_board::Via {
    match item {
        BoardItem::Via(v) => v,
        _ => panic!("a via"),
    }
}

#[test]
fn via_tenting_sets_both_sides_independently() {
    let (board, id) = drilled_via();
    let frame = Frame::default().resolve(&board);
    let before = via_of(board.item(&id).expect("the via")).clone();
    assert_eq!(before.padstack.front_outer.has_solder_mask, None);
    assert_eq!(before.padstack.back_outer.has_solder_mask, None);

    let item = set(&board, &id, "Front Tenting", json!("Tented"), &frame).expect("it sets");
    let via = via_of(&item);
    assert_eq!(via.padstack.front_outer.has_solder_mask, Some(true));
    assert_eq!(via.padstack.back_outer, before.padstack.back_outer);
    let tented = with_item(&board, &id, item);
    assert_eq!(shown_value(&tented, &id, "Front Tenting"), "Tented");
    assert_eq!(
        shown_value(&tented, &id, "Back Tenting"),
        "From board stackup"
    );
    // The file says what KiCad's `(tenting (front yes) (back none))` does.
    let text = flat(&lf_pcb_io::write_board(&tented).expect("the board writes"));
    assert!(text.contains("(tenting (front yes) (back none))"));

    let item = set(&tented, &id, "Back Tenting", json!("Not tented"), &frame).expect("it sets");
    let via = via_of(&item);
    assert_eq!(via.padstack.front_outer.has_solder_mask, Some(true));
    assert_eq!(via.padstack.back_outer.has_solder_mask, Some(false));
    let both = with_item(&tented, &id, item);
    let text = flat(&lf_pcb_io::write_board(&both).expect("the board writes"));
    assert!(text.contains("(tenting (front yes) (back no))"));

    // "From board stackup" clears a side again.
    let item = set(
        &both,
        &id,
        "Front Tenting",
        json!("From board stackup"),
        &frame,
    )
    .expect("it sets");
    assert_eq!(via_of(&item).padstack.front_outer.has_solder_mask, None);
    assert_eq!(
        via_of(&item).padstack.back_outer.has_solder_mask,
        Some(false)
    );
}

#[test]
fn via_covering_plugging_capping_and_filling_set_their_own_fields() {
    let (board, id) = drilled_via();
    let frame = Frame::default().resolve(&board);
    type Field = fn(&lf_board::Via) -> Option<bool>;
    let cases: [(&str, &str, Field); 6] = [
        ("Front Covering", "Covered", |v| {
            v.padstack.front_outer.has_covering
        }),
        ("Back Covering", "Not covered", |v| {
            v.padstack.back_outer.has_covering
        }),
        ("Front Plugging", "Plugged", |v| {
            v.padstack.front_outer.has_plugging
        }),
        ("Back Plugging", "Not plugged", |v| {
            v.padstack.back_outer.has_plugging
        }),
        ("Capping", "Capped", |v| v.padstack.drill.is_capped),
        ("Filling", "Not filled", |v| v.padstack.drill.is_filled),
    ];
    for (name, choice, field) in cases {
        let item = set(&board, &id, name, json!(choice), &frame).expect("it sets");
        let want = !choice.starts_with("Not");
        assert_eq!(field(via_of(&item)), Some(want), "{name}");
        // Nothing else changed: the other five fields are as they were.
        for (other, _, other_field) in cases {
            if other != name {
                assert_eq!(
                    other_field(via_of(&item)),
                    other_field(via_of(board.item(&id).expect("the via"))),
                    "{name} changed {other}"
                );
            }
        }
    }
}

#[test]
fn backdrill_size_shown_only_with_a_backdrill_mode() {
    let (board, id) = drilled_via();
    let frame = Frame::default().resolve(&board);
    let sizes = [
        "Bottom Backdrill Size",
        "Bottom Backdrill Must-Cut",
        "Top Backdrill Size",
        "Top Backdrill Must-Cut",
    ];
    // A through via shows its mode; with no backdrill, no size.
    let names = shown(&board, &id);
    assert!(names.iter().any(|n| n == "Backdrill Mode"), "{names:?}");
    for n in sizes {
        assert!(!names.iter().any(|x| x == n), "{n} {names:?}");
    }
    assert!(matches!(
        set(&board, &id, "Bottom Backdrill Size", json!(0.4), &frame),
        Err(PropError::NotShown)
    ));

    // Backdrill bottom: a size 1.1 times the hole, one layer to cut, and the bottom's two.
    let item = set(
        &board,
        &id,
        "Backdrill Mode",
        json!("Backdrill bottom"),
        &frame,
    )
    .expect("the mode sets");
    let bottom = with_item(&board, &id, item);
    let names = shown(&bottom, &id);
    assert!(
        names.iter().any(|n| n == "Bottom Backdrill Size"),
        "{names:?}"
    );
    assert!(
        names.iter().any(|n| n == "Bottom Backdrill Must-Cut"),
        "{names:?}"
    );
    assert!(
        !names.iter().any(|n| n.starts_with("Top Backdrill")),
        "{names:?}"
    );
    assert_eq!(
        shown_value(&bottom, &id, "Backdrill Mode"),
        "Backdrill bottom"
    );
    assert_eq!(shown_value(&bottom, &id, "Bottom Backdrill Size"), "0.33");
    assert_eq!(
        shown_value(&bottom, &id, "Bottom Backdrill Must-Cut"),
        "B.Cu"
    );
    assert!(matches!(
        set(&bottom, &id, "Top Backdrill Size", json!(0.4), &frame),
        Err(PropError::NotShown)
    ));

    // Both: all four.
    let item = set(
        &bottom,
        &id,
        "Backdrill Mode",
        json!("Backdrill both"),
        &frame,
    )
    .expect("the mode sets");
    let both = with_item(&bottom, &id, item);
    let names = shown(&both, &id);
    for n in sizes {
        assert!(names.iter().any(|x| x == n), "{n} {names:?}");
    }
    // The bottom side kept its size; the top took KiCad's slot for it (the secondary drill).
    let via = via_of(both.item(&id).expect("the via"));
    assert_eq!(via.padstack.secondary_drill.start, PcbLayerId::F_CU);
    assert_eq!(via.padstack.tertiary_drill.start, PcbLayerId::B_CU);

    // Top only, then no backdrill, clear a side.
    let item =
        set(&both, &id, "Backdrill Mode", json!("Backdrill top"), &frame).expect("the mode sets");
    let top = with_item(&both, &id, item);
    let names = shown(&top, &id);
    assert!(names.iter().any(|n| n == "Top Backdrill Size"), "{names:?}");
    assert!(
        !names.iter().any(|n| n.starts_with("Bottom Backdrill")),
        "{names:?}"
    );
    let item =
        set(&top, &id, "Backdrill Mode", json!("No backdrill"), &frame).expect("the mode sets");
    assert_eq!(
        via_of(&item).padstack.secondary_drill.size,
        lf_geom::Vector2I::new(0, 0)
    );

    // A blind via with no backdrill has no mode to show.
    let item = set(&board, &id, "Via Type", json!("Blind"), &frame).expect("the type sets");
    let blind = with_item(&board, &id, item);
    let names = shown(&blind, &id);
    assert!(!names.iter().any(|n| n == "Backdrill Mode"), "{names:?}");
}

#[test]
fn backdrill_sizes_and_must_cut_layers_set_and_clear() {
    let (board, id) = drilled_via();
    let frame = Frame::default().resolve(&board);
    let item = set(
        &board,
        &id,
        "Backdrill Mode",
        json!("Backdrill both"),
        &frame,
    )
    .expect("the mode sets");
    let both = with_item(&board, &id, item);
    let item = set(&both, &id, "Top Backdrill Size", json!(0.5), &frame).expect("it sets");
    let via = via_of(&item);
    assert_eq!(via.padstack.secondary_drill.size.x, 500_000);
    assert_eq!(via.padstack.secondary_drill.size.y, 500_000);
    let item = set(&both, &id, "Top Backdrill Must-Cut", json!("B.Cu"), &frame).expect("it sets");
    assert_eq!(via_of(&item).padstack.secondary_drill.end, PcbLayerId::B_CU);
    // `null` clears a side, as `SetBackdrillSize( nullopt )` does.
    let item = set(&both, &id, "Top Backdrill Size", json!(null), &frame).expect("it clears");
    let cleared = with_item(&both, &id, item);
    assert_eq!(
        shown_value(&cleared, &id, "Backdrill Mode"),
        "Backdrill bottom"
    );
}

#[test]
fn post_machining_depth_and_angle_follow_the_mode() {
    let (board, id) = drilled_via();
    let frame = Frame::default().resolve(&board);
    let front = [
        "Front Post-machining Size",
        "Front Post-machining Depth",
        "Front Post-machining Angle",
    ];
    let names = shown(&board, &id);
    assert!(
        names.iter().any(|n| n == "Front Post-machining"),
        "{names:?}"
    );
    assert!(
        names.iter().any(|n| n == "Back Post-machining"),
        "{names:?}"
    );
    for n in front {
        assert!(!names.iter().any(|x| x == n), "{n} {names:?}");
    }
    assert_eq!(
        shown_value(&board, &id, "Front Post-machining"),
        "Not post-machined"
    );

    // A counterbore has a size and a depth.
    let item = set(
        &board,
        &id,
        "Front Post-machining",
        json!("Counterbore"),
        &frame,
    )
    .expect("the mode sets");
    let bore = with_item(&board, &id, item);
    let names = shown(&bore, &id);
    assert!(names.iter().any(|n| n == front[0]), "{names:?}");
    assert!(names.iter().any(|n| n == front[1]), "{names:?}");
    assert!(!names.iter().any(|n| n == front[2]), "{names:?}");
    assert!(
        !names.iter().any(|n| n.starts_with("Back Post-machining ")),
        "{names:?}"
    );
    assert!(matches!(
        set(&bore, &id, front[2], json!(90), &frame),
        Err(PropError::NotShown)
    ));
    let item = set(&bore, &id, front[1], json!(0.4), &frame).expect("the depth sets");
    assert_eq!(via_of(&item).padstack.front_post_machining.depth, 400_000);

    // A countersink has a size and an angle, in tenths of a degree.
    let item = set(
        &bore,
        &id,
        "Front Post-machining",
        json!("Countersink"),
        &frame,
    )
    .expect("the mode sets");
    let sink = with_item(&bore, &id, item);
    let names = shown(&sink, &id);
    assert!(names.iter().any(|n| n == front[0]), "{names:?}");
    assert!(!names.iter().any(|n| n == front[1]), "{names:?}");
    assert!(names.iter().any(|n| n == front[2]), "{names:?}");
    let item = set(&sink, &id, front[2], json!(82.5), &frame).expect("the angle sets");
    assert_eq!(via_of(&item).padstack.front_post_machining.angle, 825);
    let item = with_item(&sink, &id, item);
    assert_eq!(shown_value(&item, &id, front[2]), "82.5");

    // The back follows its own mode.
    let item = set(
        &sink,
        &id,
        "Back Post-machining",
        json!("Counterbore"),
        &frame,
    )
    .expect("the mode sets");
    let back = with_item(&sink, &id, item);
    let names = shown(&back, &id);
    assert!(
        names.iter().any(|n| n == "Back Post-machining Depth"),
        "{names:?}"
    );
    assert!(
        !names.iter().any(|n| n == "Back Post-machining Angle"),
        "{names:?}"
    );
    assert!(names.iter().any(|n| n == front[2]), "{names:?}");
}

#[test]
fn a_via_hole_can_not_be_wider_than_its_backdrill() {
    // `viaDrillPropertyValidator` hands `ValidateViaParameters` the backdrill sizes.
    let (board, id) = drilled_via();
    let frame = Frame::default().resolve(&board);
    let item = set(
        &board,
        &id,
        "Backdrill Mode",
        json!("Backdrill top"),
        &frame,
    )
    .expect("the mode sets");
    let drilled = with_item(&board, &id, item);
    // The backdrill is 0.33 mm; a 0.35 mm hole would be wider.
    assert_eq!(
        set(&drilled, &id, "Hole", json!(0.35), &frame),
        Err(PropError::BadValue(
            "Backdrill diameter is too small.".into()
        ))
    );
    assert!(set(&drilled, &id, "Hole", json!(0.32), &frame).is_ok());
}

/// KiCad's via validators pass an undefined layer as no layer, so a backdrill whose must-cut
/// layer isn't set yet doesn't stop later edits to the hole or the layers.
#[test]
fn a_backdrill_with_no_must_cut_layer_leaves_the_via_editable() {
    // A bottom backdrill with its size set and its must-cut layer left undefined, as a file or
    // an edit through the padstack can leave it.
    let (mut drilled, id) = drilled_via();
    if let Some(BoardItem::Via(v)) = drilled.item_mut(&id) {
        v.padstack.set_backdrill_size(false, Some(400_000));
        assert_eq!(v.padstack.secondary_drill.end, PcbLayerId::UNDEFINED);
    }
    let frame = Frame::default().resolve(&drilled);
    assert!(set(&drilled, &id, "Hole", json!(0.32), &frame).is_ok());
    assert!(set(&drilled, &id, "Layer Top", json!("F.Cu"), &frame).is_ok());
    assert!(set(&drilled, &id, "Layer Bottom", json!("B.Cu"), &frame).is_ok());
}

/// A shape inside a footprint stores library coordinates, so a board value set at an odd angle
/// reads back to within a nanometre, not exactly.
#[test]
fn a_shape_point_in_a_rotated_footprint_reads_back_within_a_nanometre() {
    let mut board = board("demos/pic_programmer/pic_programmer.kicad_pcb");
    let id = first(
        &board,
        |i| matches!(i, BoardItem::Shape(s) if s.kind == ShapeKind::Segment),
    );
    let owner = board.owner_of(&id).expect("the segment is in a footprint");
    board
        .set_footprint_orientation(&owner, lf_geom::EdaAngle::from_degrees(33.0))
        .expect("the footprint turns");
    let frame = Frame::default().resolve(&board);
    let x: f64 = shown_value(&board, &id, "Start X").parse().unwrap();
    let wanted = x + 0.123456789;
    let item = set(&board, &id, "Start X", json!(wanted), &frame).expect("the point sets");
    let mut moved = board.clone();
    *moved.item_mut(&id).expect("the shape") = item;
    let read: f64 = shown_value(&moved, &id, "Start X").parse().unwrap();
    assert!((read - wanted).abs() <= 1e-6, "{read} against {wanted}");
}

// Shapes in a turned footprint, read in the board frame as KiCad bakes them.

const PIC_PROGRAMMER: &str = "demos/pic_programmer/pic_programmer.kicad_pcb";

fn item_with_uuid(board: &Board, uuid: &str) -> ItemId {
    board
        .items()
        .find(|(_, item)| match item {
            BoardItem::Shape(s) => s.uuid.is_some_and(|u| u.to_string() == uuid),
            _ => false,
        })
        .map(|(id, _)| *id)
        .unwrap_or_else(|| panic!("an item {uuid}"))
}

fn vec2(x: f64, y: f64) -> lf_geom::Vector2I {
    lf_geom::Vector2I::new(ki(x), ki(y))
}

fn shown_mm(board: &Board, id: &ItemId, name: &str) -> f64 {
    shown_value(board, id, name)
        .parse()
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

/// `PCB_SHAPE::rebakeFromTransform`: a rectangle in a footprint turned a quarter is the box
/// round its four turned corners; at an angle that isn't a quarter it is a polygon.
#[test]
fn a_rotated_footprints_rectangle_reads_in_the_board_frame() {
    let board = board(PIC_PROGRAMMER);
    // U2's courtyard, `(start -1.45 -1.53) (end 9.07 16.77)` in a footprint at 90 degrees.
    let id = item_with_uuid(&board, "dfc07b77-db8a-47ba-a131-764f0962b989");
    let owner = board.owner_of(&id).expect("the rectangle is in U2");
    for (name, mm) in [
        ("Start X", 114.04),
        ("Start Y", 110.31),
        ("End X", 132.34),
        ("End Y", 120.83),
        ("Width", 18.3),
        ("Height", 10.52),
    ] {
        let read = shown_mm(&board, &id, name);
        assert!((read - mm).abs() < 1e-9, "{name} reads {read}, not {mm}");
    }
    let frame = Frame::default().resolve(&board);
    let item = set(&board, &id, "Width", json!(20), &frame).expect("the width sets");
    // `syncLibCoords`: the library corners are the board box's start and end turned back.
    let BoardItem::Shape(s) = &item else {
        panic!("a shape")
    };
    assert_eq!((s.start, s.end), (vec2(9.07, -1.53), vec2(-1.45, 18.47)));
    let widened = with_item(&board, &id, item);
    let end_x = shown_mm(&widened, &id, "End X");
    assert!((end_x - 134.04).abs() < 1e-9, "End X reads {end_x}");
    let mut turned = widened;
    turned
        .set_footprint_orientation(&owner, lf_geom::EdaAngle::from_degrees(30.0))
        .expect("the footprint turns");
    let names = shown(&turned, &id);
    for hidden in ["Start X", "End X", "Width", "Height"] {
        assert!(!names.iter().any(|n| n == hidden), "{hidden}: {names:?}");
    }
    // The board shape is a polygon, placed by its position.
    assert_eq!(shown_value(&turned, &id, "Shape"), "Polygon");
    for shown in ["Position X", "Position Y"] {
        assert!(names.iter().any(|n| n == shown), "{shown}: {names:?}");
    }
}

/// The footprint whose Reference is `reference`.
fn footprint_named(board: &Board, reference: &str) -> ItemId {
    board
        .items()
        .find_map(|(id, item)| match item {
            BoardItem::Field(f) if f.name() == "Reference" && f.text.text.text == reference => {
                board.owner_of(id)
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("a footprint {reference}"))
}

fn footprint_transform(board: &Board, id: &ItemId) -> lf_geom::TransformTrs {
    match board.item(id) {
        Some(BoardItem::Footprint(fp)) => fp.transform,
        _ => panic!("a footprint"),
    }
}

fn swap_corners(board: &mut Board, id: &ItemId) {
    let Some(BoardItem::TextBox(tb)) = board.item_mut(id) else {
        panic!("a text box")
    };
    std::mem::swap(&mut tb.shape.start, &mut tb.shape.end);
}

fn position_of(board: &Board, id: &ItemId) -> lf_geom::Vector2I {
    lf_geom::Vector2I::new(
        ki(shown_mm(board, id, "Position X")),
        ki(shown_mm(board, id, "Position Y")),
    )
}

/// `PCB_TEXTBOX::OnFootprintTransformed` puts a footprint text box's start at its turned
/// centre less its half size, which `getPosition` reads; off a footprint it is the file's.
#[test]
fn a_footprint_text_box_position_is_its_min_corner() {
    let (mut b, id) = footprint_holding(|i| matches!(i, BoardItem::TextBox(_)));
    swap_corners(&mut b, &id);
    let owner = b.owner_of(&id).expect("the box is in a footprint");
    let BoardItem::TextBox(tb) = b.item(&id).expect("the box") else {
        panic!("a text box")
    };
    let (start, end) = (tb.shape.start, tb.shape.end);
    assert_eq!(tb.shape.kind, ShapeKind::Rectangle);
    assert!(start.x > end.x && start.y > end.y, "reversed corners");
    for degrees in [90.0, 30.0] {
        b.set_footprint_orientation(&owner, lf_geom::EdaAngle::from_degrees(degrees))
            .expect("the footprint turns");
        let t = footprint_transform(&b, &owner);
        let centre = t.apply(lf_geom::Vector2I::new(
            (start.x + end.x) / 2,
            (start.y + end.y) / 2,
        ));
        let half_w = lf_geom::ki_round(f64::from((end.x - start.x).abs() / 2) * t.scale_x).abs();
        let half_h = lf_geom::ki_round(f64::from((end.y - start.y).abs() / 2) * t.scale_y).abs();
        assert_eq!(
            position_of(&b, &id),
            lf_geom::Vector2I::new(centre.x - half_w, centre.y - half_h),
            "at {degrees} degrees"
        );
    }

    let mut board = board("qa/data/pcbnew/api_kitchen_sink.kicad_pcb");
    let id = first(&board, |i| matches!(i, BoardItem::TextBox(_)));
    assert!(board.owner_of(&id).is_none());
    swap_corners(&mut board, &id);
    let BoardItem::TextBox(tb) = board.item(&id).expect("the box") else {
        panic!("a text box")
    };
    assert_eq!(position_of(&board, &id), tb.shape.start);
}

/// `PCB_SHAPE::Flip` mirrors an arc and swaps its ends, and a turn keeps its sweep, so its
/// `Angle` is the same after both.
#[test]
fn an_arcs_angle_survives_a_footprint_flip() {
    let mut board = board(PIC_PROGRAMMER);
    let owner = footprint_named(&board, "P3");
    let arcs: Vec<ItemId> = board
        .items()
        .filter(|(id, i)| {
            matches!(i, BoardItem::Shape(s) if s.kind == ShapeKind::Arc)
                && board.owner_of(id) == Some(owner)
        })
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(arcs.len(), 4);
    let angles = |board: &Board| -> Vec<f64> {
        arcs.iter()
            .map(|id| shown_value(board, id, "Angle").parse().expect("a number"))
            .collect()
    };
    let before = angles(&board);
    let centre = footprint_transform(&board, &owner).translate;
    board
        .flip_footprint(&owner, centre, lf_geom::FlipDirection::LeftRight)
        .expect("the footprint flips");
    let flipped = angles(&board);
    board
        .set_footprint_orientation(&owner, lf_geom::EdaAngle::from_degrees(30.0))
        .expect("the footprint turns");
    let turned = angles(&board);
    for ((a, f), t) in before.iter().zip(&flipped).zip(&turned) {
        assert!((a - f).abs() <= 1e-6, "{a} flipped to {f}");
        assert!((a - t).abs() <= 1e-6, "{a} turned to {t}");
    }
}

/// `PCB_SHAPE::GetWidth` scales the line width but doesn't turn it, and a text box's
/// `Border Width` is its stroke's, so a quarter turn leaves both.
#[test]
fn line_and_border_width_dont_turn_with_the_footprint() {
    let turned = |mut board: Board, id: ItemId, name: &str| {
        let owner = board.owner_of(&id).expect("a footprint's");
        let before = shown_value(&board, &id, name);
        let angle =
            footprint_transform(&board, &owner).rotate + lf_geom::EdaAngle::from_degrees(90.0);
        board
            .set_footprint_orientation(&owner, angle)
            .expect("the footprint turns");
        assert_eq!(shown_value(&board, &id, name), before, "{name}");
    };
    let pic = board(PIC_PROGRAMMER);
    let rect = item_with_uuid(&pic, "dfc07b77-db8a-47ba-a131-764f0962b989");
    turned(pic, rect, "Line Width");
    let (b, text_box) = footprint_holding(|i| matches!(i, BoardItem::TextBox(_)));
    turned(b, text_box, "Border Width");
}
