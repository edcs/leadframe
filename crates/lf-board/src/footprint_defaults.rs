// Ported from KiCad: pcbnew/footprint.cpp (FOOTPRINT::ApplyDefaultSettings), pcbnew/pcb_text.cpp, pcb_textbox.cpp, pcb_shape.cpp, pcb_dimension.cpp and pcb_barcode.cpp (StyleFromSettings), pcbnew/board_design_settings.cpp (the `defaults.*` parameters: line widths, text styles, dimension settings, the arrow length and extension offset, and `apply_defaults_to_fp_*`) @ 717864d
// Deliberate differences: a text's size and thickness are stored at the library size, the board size over the footprint's scale, as Leadframe's other text setters store them. A restyled text in an outline font loses its render cache, as KiCad's does, and Leadframe can't lay its glyphs out again yet. A text's side is `IsBackLayer` of its layer, not `BOARD::IsBackLayer`, as for a text read from a file.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The board setup's styles, and `FOOTPRINT::ApplyDefaultSettings`, which gives a footprint
//! loaded from a library those styles where the setup asks for them.

use lf_geom::{Vector2I, ki_round, mm_to_iu};
use serde_json::Value;

use crate::design_settings::{LAYER_CLASS_COUNT, LayerClass};
use crate::eda_text::EdaText;
use crate::padstack::is_back_layer;
use crate::project::ProjectSettings;
use crate::{Board, BoardItem, ItemId, PcbLayerId};

/// The line widths, text styles and dimension settings Board Setup gives new items, by layer
/// class (`BOARD_DESIGN_SETTINGS`'s `m_LineThickness`, `m_TextSize` and the rest).
#[derive(Debug, Clone, PartialEq)]
pub struct ItemStyles {
    /// `m_LineThickness`, by [`LayerClass`].
    pub line_thickness: [i32; LAYER_CLASS_COUNT],
    /// `m_TextSize`, by [`LayerClass`]: width and height.
    pub text_size: [(i32, i32); LAYER_CLASS_COUNT],
    /// `m_TextThickness`.
    pub text_thickness: [i32; LAYER_CLASS_COUNT],
    /// `m_TextItalic`.
    pub text_italic: [bool; LAYER_CLASS_COUNT],
    /// `m_TextUpright`.
    pub text_upright: [bool; LAYER_CLASS_COUNT],
    /// `m_DimensionUnitsMode` (`DIM_UNITS_MODE`): inch, mils, mm, automatic.
    pub dimension_units_mode: i32,
    /// `m_DimensionPrecision` (`DIM_PRECISION`).
    pub dimension_precision: i32,
    /// `m_DimensionUnitsFormat` (`DIM_UNITS_FORMAT`).
    pub dimension_units_format: i32,
    /// `m_DimensionSuppressZeroes`.
    pub dimension_suppress_zeroes: bool,
    /// `m_DimensionTextPosition` (`DIM_TEXT_POSITION`).
    pub dimension_text_position: i32,
    /// `m_DimensionKeepTextAligned`.
    pub dimension_keep_text_aligned: bool,
    /// `m_DimensionArrowLength`, which the dimension tools give a new dimension.
    pub dimension_arrow_length: i32,
    /// `m_DimensionExtensionOffset`, likewise.
    pub dimension_extension_offset: i32,
}

impl ItemStyles {
    /// The styles of a board and its project: the project's `board.design_settings.defaults`,
    /// and the board's own (the `BOARD_DESIGN_SETTINGS` constructor's, or a legacy file's
    /// `setup`) for any it lacks.
    pub fn of(board: &Board, project: Option<&ProjectSettings>) -> ItemStyles {
        let legacy = &board.design_settings.legacy;
        let mut styles = ItemStyles {
            line_thickness: legacy.line_thickness,
            text_size: legacy.text_size,
            text_thickness: legacy.text_thickness,
            text_italic: legacy.text_italic,
            text_upright: legacy.text_upright,
            dimension_units_mode: legacy.dimension_units_mode,
            dimension_precision: legacy.dimension_precision,
            // The `BOARD_DESIGN_SETTINGS` constructor's: no suffix, zeroes suppressed, text
            // outside, kept aligned.
            dimension_units_format: 0,
            dimension_suppress_zeroes: true,
            dimension_text_position: 0,
            dimension_keep_text_aligned: true,
            // `DEFAULT_DIMENSION_ARROW_LENGTH` (50 mils) and
            // `DEFAULT_DIMENSION_EXTENSION_OFFSET` (0.5 mm).
            dimension_arrow_length: mm_to_iu(1.27),
            dimension_extension_offset: mm_to_iu(0.5),
        };
        if let Some(json) = project.map(|p| &p.design_defaults) {
            styles.read_project(json);
        }
        styles
    }

    /// The `defaults.*` parameters `BOARD_DESIGN_SETTINGS` reads from the project file.
    fn read_project(&mut self, json: &Value) {
        let length = |key: &str| json.get(key).and_then(Value::as_f64).map(mm_to_iu);
        let flag = |key: &str| json.get(key).and_then(Value::as_bool);
        let lines = [
            ("silk_line_width", LayerClass::Silk),
            ("copper_line_width", LayerClass::Copper),
            ("board_outline_line_width", LayerClass::Edges),
            ("courtyard_line_width", LayerClass::Courtyard),
            ("fab_line_width", LayerClass::Fab),
            ("other_line_width", LayerClass::Others),
        ];
        for (key, class) in lines {
            if let Some(v) = length(key) {
                self.line_thickness[class as usize] = v;
            }
        }
        let texts = [
            ("silk", LayerClass::Silk),
            ("copper", LayerClass::Copper),
            ("fab", LayerClass::Fab),
            ("other", LayerClass::Others),
        ];
        for (name, class) in texts {
            let at = class as usize;
            if let Some(v) = length(&format!("{name}_text_size_h")) {
                self.text_size[at].0 = v;
            }
            if let Some(v) = length(&format!("{name}_text_size_v")) {
                self.text_size[at].1 = v;
            }
            if let Some(v) = length(&format!("{name}_text_thickness")) {
                self.text_thickness[at] = v;
            }
            if let Some(v) = flag(&format!("{name}_text_italic")) {
                self.text_italic[at] = v;
            }
            if let Some(v) = flag(&format!("{name}_text_upright")) {
                self.text_upright[at] = v;
            }
        }
        // `PARAM_ENUM`s within their ranges; text position leaves out manual.
        let choice = |v: Option<&Value>, max: i64| {
            v.and_then(Value::as_i64)
                .filter(|n| (0..=max).contains(n))
                .map(|n| n as i32)
        };
        let dims = json.get("dimensions");
        if let Some(v) = choice(json.get("dimension_units"), 3) {
            self.dimension_units_mode = v;
        }
        if let Some(v) = choice(json.get("dimension_precision"), 9) {
            self.dimension_precision = v;
        }
        if let Some(v) = choice(dims.and_then(|d| d.get("units_format")), 2) {
            self.dimension_units_format = v;
        }
        if let Some(v) = choice(dims.and_then(|d| d.get("text_position")), 1) {
            self.dimension_text_position = v;
        }
        if let Some(v) = dims
            .and_then(|d| d.get("suppress_zeroes"))
            .and_then(Value::as_bool)
        {
            self.dimension_suppress_zeroes = v;
        }
        if let Some(v) = dims
            .and_then(|d| d.get("keep_text_aligned"))
            .and_then(Value::as_bool)
        {
            self.dimension_keep_text_aligned = v;
        }
        // `PARAM<int>`s: whole internal units, as the file holds them; a fraction is cut off,
        // as nlohmann's `get<int>` cuts it.
        let int = |key: &str| {
            let v = dims.and_then(|d| d.get(key))?;
            match v.as_i64() {
                Some(n) => i32::try_from(n).ok(),
                None => v
                    .as_f64()
                    .filter(|f| f.abs() <= f64::from(i32::MAX))
                    .map(|f| f as i32),
            }
        };
        if let Some(v) = int("arrow_length") {
            self.dimension_arrow_length = v;
        }
        if let Some(v) = int("extension_offset") {
            self.dimension_extension_offset = v;
        }
    }
}

/// What Board Setup asks of a footprint loaded from a library: which of its children take the
/// board's styles (`m_StyleFPFields` and the rest, all off unless the project sets them), and
/// those styles.
#[derive(Debug, Clone, PartialEq)]
pub struct FpDefaults {
    /// `defaults.apply_defaults_to_fp_fields`.
    pub fields: bool,
    /// `defaults.apply_defaults_to_fp_text`: texts and text boxes.
    pub text: bool,
    /// `defaults.apply_defaults_to_fp_shapes`: shapes off copper.
    pub shapes: bool,
    /// `defaults.apply_defaults_to_fp_dimensions`.
    pub dimensions: bool,
    /// `defaults.apply_defaults_to_fp_barcodes`.
    pub barcodes: bool,
    /// The styles they take.
    pub styles: ItemStyles,
}

impl FpDefaults {
    /// The flags of the project's `board.design_settings.defaults`, false when absent, with
    /// the styles of [`ItemStyles::of`].
    pub fn of(board: &Board, project: Option<&ProjectSettings>) -> FpDefaults {
        let flag = |key: &str| {
            project
                .and_then(|p| p.design_defaults.get(key))
                .and_then(Value::as_bool)
                .unwrap_or(false)
        };
        FpDefaults {
            fields: flag("apply_defaults_to_fp_fields"),
            text: flag("apply_defaults_to_fp_text"),
            shapes: flag("apply_defaults_to_fp_shapes"),
            dimensions: flag("apply_defaults_to_fp_dimensions"),
            barcodes: flag("apply_defaults_to_fp_barcodes"),
            styles: ItemStyles::of(board, project),
        }
    }
}

/// `FOOTPRINT::ApplyDefaultSettings`: the footprint's fields, texts and text boxes, shapes off
/// copper, dimensions and barcodes take the board's styles for their layers, each kind as
/// `defaults` asks. Anything but a footprint is left alone.
pub fn apply_default_settings(board: &mut Board, footprint: ItemId, defaults: &FpDefaults) {
    let Some(BoardItem::Footprint(fp)) = board.item(&footprint) else {
        return;
    };
    let transform = fp.transform;
    let (fields, drawings) = (fp.fields.clone(), fp.drawings.clone());
    // Text sizes are stored at the library size.
    let scale = (transform.scale_x.abs(), transform.scale_y.abs());
    let s = &defaults.styles;
    let style_text = |text: &mut EdaText, layer: PcbLayerId| {
        // `PCB_TEXT::StyleFromSettings( settings, true )` for a footprint's text.
        let class = LayerClass::of(layer) as usize;
        let (w, h) = s.text_size[class];
        text.set_text_size(Vector2I::new(
            ki_round(f64::from(w) / scale.0),
            ki_round(f64::from(h) / scale.1),
        ));
        text.attributes.stroke_width =
            ki_round(f64::from(s.text_thickness[class]) / ((scale.0 + scale.1) * 0.5));
        text.attributes.italic = s.text_italic[class];
        text.attributes.keep_upright = s.text_upright[class];
        text.attributes.mirrored = is_back_layer(layer);
        text.render_cache = None;
    };
    let line = |layer: PcbLayerId| s.line_thickness[LayerClass::of(layer) as usize];

    if defaults.fields {
        for key in &fields {
            if let Some(BoardItem::Field(field)) = board.item_mut(key) {
                style_text(&mut field.text.text, field.text.layer);
            }
        }
    }
    for key in &drawings {
        match board.item_mut(key) {
            Some(BoardItem::Text(text)) if defaults.text => style_text(&mut text.text, text.layer),
            Some(BoardItem::TextBox(tb)) if defaults.text => {
                // `PCB_SHAPE::StyleFromSettings` first.
                tb.shape.stroke.width = line(tb.shape.layer);
                style_text(&mut tb.text, tb.shape.layer);
            }
            Some(BoardItem::Shape(shape)) if defaults.shapes && !shape.layer.is_copper() => {
                shape.stroke.width = line(shape.layer);
            }
            Some(BoardItem::Dimension(dim)) if defaults.dimensions => {
                // `PCB_DIMENSION_BASE::StyleFromSettings`, then `Update`.
                style_text(&mut dim.text.text, dim.text.layer);
                dim.line_thickness = line(dim.text.layer);
                dim.set_units_mode(s.dimension_units_mode);
                dim.units_format = s.dimension_units_format;
                dim.precision = s.dimension_precision;
                dim.suppress_zeroes = s.dimension_suppress_zeroes;
                dim.text_position = s.dimension_text_position;
                dim.keep_text_aligned = s.dimension_keep_text_aligned;
                dim.update(Some(&transform));
            }
            Some(BoardItem::Barcode(barcode)) if defaults.barcodes => {
                let class = LayerClass::of(barcode.layer) as usize;
                barcode.set_text_size(s.text_size[class].1);
            }
            _ => {}
        }
    }
}
