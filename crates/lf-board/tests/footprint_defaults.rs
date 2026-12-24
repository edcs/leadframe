// Ported from KiCad: none (Leadframe's own tests of pcbnew/footprint.cpp FOOTPRINT::ApplyDefaultSettings and the `defaults.apply_defaults_to_fp_*` parameters of pcbnew/board_design_settings.cpp)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `FpDefaults` and `apply_default_settings`: a library footprint styled as the board's setup
//! asks when it is loaded.

use lf_board::design_settings::{LayerClass, LegacyDesignSettings};
use lf_board::footprint_defaults::{FpDefaults, apply_default_settings};
use lf_board::project::ProjectSettings;
use lf_board::{Board, BoardItem, ItemId};
use lf_geom::mm_to_iu;
use serde_json::json;

/// A footprint with a field on the silkscreen, a text on F.Fab and one on B.SilkS, a silk line
/// and a copper line.
const FOOTPRINT: &str = r#"(footprint "Styled"
	(version 20241229)
	(generator "pcbnew")
	(layer "F.Cu")
	(property "Reference" "REF**"
		(at 0 -2 0)
		(layer "F.SilkS")
		(effects (font (size 0.8 0.8) (thickness 0.12)))
	)
	(property "Value" "Styled"
		(at 0 2 0)
		(layer "F.Fab")
		(effects (font (size 0.8 0.8) (thickness 0.12)))
	)
	(fp_line (start -1 -1) (end 1 -1) (stroke (width 0.12) (type solid)) (layer "F.SilkS"))
	(fp_line (start -1 1) (end 1 1) (stroke (width 0.3) (type solid)) (layer "F.Cu"))
	(fp_text user "${REFERENCE}" (at 0 0 0) (layer "F.Fab")
		(effects (font (size 0.4 0.4) (thickness 0.06)))
	)
	(fp_text user "back" (at 0 1 0) (layer "B.SilkS")
		(effects (font (size 0.4 0.4) (thickness 0.06)))
	)
	(pad "1" smd rect (at 0 0) (size 1 1) (layers "F.Cu" "F.Paste" "F.Mask"))
)
"#;

fn read() -> (Board, ItemId) {
    let board = lf_pcb_io::read_footprint(FOOTPRINT).unwrap();
    let id = board
        .items()
        .find_map(|(id, item)| matches!(item, BoardItem::Footprint(_)).then_some(*id))
        .unwrap();
    (board, id)
}

fn project(defaults: serde_json::Value) -> ProjectSettings {
    ProjectSettings {
        design_defaults: defaults,
        ..ProjectSettings::default()
    }
}

/// The footprint's Reference and Value fields, then its drawings, each as (kind and layer, text
/// height, text thickness, line width, mirrored).
fn children(board: &Board, id: &ItemId) -> Vec<(String, i32, i32, i32, bool)> {
    let Some(BoardItem::Footprint(fp)) = board.item(id) else {
        panic!("no footprint");
    };
    fp.fields[..2]
        .iter()
        .chain(&fp.drawings)
        .map(|key| match board.item(key) {
            Some(BoardItem::Field(f)) => (
                format!("field {}", f.text.layer.name()),
                f.text.text.attributes.size.y,
                f.text.text.attributes.stroke_width,
                0,
                f.text.text.attributes.mirrored,
            ),
            Some(BoardItem::Text(t)) => (
                format!("text {}", t.layer.name()),
                t.text.attributes.size.y,
                t.text.attributes.stroke_width,
                0,
                t.text.attributes.mirrored,
            ),
            Some(BoardItem::Shape(s)) => (
                format!("shape {}", s.layer.name()),
                0,
                0,
                s.stroke.width,
                false,
            ),
            other => panic!("unexpected child {other:?}"),
        })
        .collect()
}

#[test]
fn without_a_project_nothing_is_applied_and_the_styles_are_the_boards() {
    let (board, _) = read();
    let defaults = FpDefaults::of(&board, None);
    assert!(!defaults.fields);
    assert!(!defaults.text);
    assert!(!defaults.shapes);
    assert!(!defaults.dimensions);
    assert!(!defaults.barcodes);
    let legacy = LegacyDesignSettings::default();
    assert_eq!(defaults.styles.line_thickness, legacy.line_thickness);
    assert_eq!(defaults.styles.text_size, legacy.text_size);
    assert_eq!(defaults.styles.text_thickness, legacy.text_thickness);
}

#[test]
fn the_flags_and_styles_come_from_the_project() {
    let (board, _) = read();
    let p = project(json!({
        "apply_defaults_to_fp_fields": true,
        "apply_defaults_to_fp_text": true,
        "apply_defaults_to_fp_shapes": false,
        "apply_defaults_to_fp_dimensions": true,
        "apply_defaults_to_fp_barcodes": true,
        "fab_text_size_v": 1.5,
        "silk_line_width": 0.2,
    }));
    let defaults = FpDefaults::of(&board, Some(&p));
    assert!(defaults.fields && defaults.text && defaults.dimensions && defaults.barcodes);
    assert!(!defaults.shapes);
    assert_eq!(
        defaults.styles.text_size[LayerClass::Fab as usize].1,
        mm_to_iu(1.5)
    );
    assert_eq!(
        defaults.styles.line_thickness[LayerClass::Silk as usize],
        mm_to_iu(0.2)
    );
}

#[test]
fn with_no_flags_the_footprint_is_left_as_it_is() {
    let (mut board, id) = read();
    let before = children(&board, &id);
    let defaults = FpDefaults::of(&board, None);
    apply_default_settings(&mut board, id, &defaults);
    assert_eq!(children(&board, &id), before);
}

#[test]
fn text_takes_its_layer_class_style_and_a_back_text_is_mirrored() {
    let (mut board, id) = read();
    let p = project(json!({"apply_defaults_to_fp_text": true}));
    let defaults = FpDefaults::of(&board, Some(&p));
    apply_default_settings(&mut board, id, &defaults);
    let got = children(&board, &id);
    // The fields and shapes keep the library's style.
    assert_eq!(
        got[0],
        (
            "field F.SilkS".into(),
            mm_to_iu(0.8),
            mm_to_iu(0.12),
            0,
            false
        )
    );
    assert_eq!(
        got[2],
        ("shape F.SilkS".into(), 0, 0, mm_to_iu(0.12), false)
    );
    // The texts take the fab and silk defaults: 1 mm, 0.15 and 0.1 thick.
    assert_eq!(
        got[4],
        ("text F.Fab".into(), mm_to_iu(1.0), mm_to_iu(0.15), 0, false)
    );
    assert_eq!(
        got[5],
        ("text B.SilkS".into(), mm_to_iu(1.0), mm_to_iu(0.1), 0, true)
    );
}

#[test]
fn fields_and_shapes_take_their_styles_but_copper_shapes_do_not() {
    let (mut board, id) = read();
    let p = project(json!({
        "apply_defaults_to_fp_fields": true,
        "apply_defaults_to_fp_shapes": true,
        "silk_line_width": 0.2,
    }));
    let defaults = FpDefaults::of(&board, Some(&p));
    apply_default_settings(&mut board, id, &defaults);
    let got = children(&board, &id);
    assert_eq!(
        got[0],
        (
            "field F.SilkS".into(),
            mm_to_iu(1.0),
            mm_to_iu(0.1),
            0,
            false
        )
    );
    assert_eq!(
        got[1],
        (
            "field F.Fab".into(),
            mm_to_iu(1.0),
            mm_to_iu(0.15),
            0,
            false
        )
    );
    assert_eq!(got[2], ("shape F.SilkS".into(), 0, 0, mm_to_iu(0.2), false));
    assert_eq!(got[3], ("shape F.Cu".into(), 0, 0, mm_to_iu(0.3), false));
    // The texts aren't touched.
    assert_eq!(got[4].1, mm_to_iu(0.4));
}
