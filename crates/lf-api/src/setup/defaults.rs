// Ported from KiCad: pcbnew/dialogs/panel_setup_defaults.cpp (PANEL_SETUP_DEFAULTS::TransferDataToWindow, TransferDataFromWindow), pcbnew/dialogs/panel_setup_text_and_graphics.cpp (TransferDataToWindow, TransferDataFromWindow: the disabled cells, the range checks and their messages), pcbnew/dialogs/panel_setup_text_and_graphics_base.cpp (the grid's row and column labels), pcbnew/dialogs/panel_setup_dimensions.cpp (LoadFromSettings, TransferDataFromWindow), pcbnew/dialogs/panel_setup_dimensions_base.cpp (the labels and choices), common/eda_units.cpp (EDA_UNIT_UTILS::UI::StringFromValue in millimetres, for the messages) @ 717864d
// Deliberate differences: each grid row is a field of its own, an object of the row's cells, and a cell left out keeps its value. A cell the panel disables (the text cells of Edge Cuts and Courtyards) is refused, where the panel's cell can't be edited. The panel's messages give lengths in the frame's units; here they are always millimetres. A text thickness out of range is refused with the panel's message, which says it "will be truncated": the panel truncates the cell but still refuses to close, so here nothing changes either. `precision` also takes the four precisions the file can hold and the panel's list leaves out (`0.00 / 0 / 0.0` and the like), so a value read back can be given back. `arrow_length` and `extension_line_offset` are checked to fit KiCad's internal units, which the panel leaves to its text box.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Board Setup > Text & Graphics > Defaults: the line widths and text styles new items take, by
//! layer class, and the defaults of new dimensions; the project's
//! `board.design_settings.defaults`.

use lf_board::design_settings::LayerClass;
use lf_board::footprint_defaults::ItemStyles;
use lf_geom::{iu_to_mm, mm_to_iu};
use serde_json::{Map, Value, json};

use super::{SetupPage, StagedSetup, fields_of, object_at};
use crate::document::Document;
use crate::error::ApiError;

/// The page.
pub struct Defaults;

const NAME: &str = "defaults";

/// One row of the grid: its field, its label, its layer class, the file's key for its line
/// width and, for a row with text cells, the prefix of its text keys.
struct Row {
    field: &'static str,
    label: &'static str,
    class: LayerClass,
    line_key: &'static str,
    text_prefix: Option<&'static str>,
}

/// The grid's rows, in its order (`ROW_SILK` to `ROW_OTHERS`).
const ROWS: &[Row] = &[
    Row {
        field: "silk_layers",
        label: "Silk Layers",
        class: LayerClass::Silk,
        line_key: "silk_line_width",
        text_prefix: Some("silk"),
    },
    Row {
        field: "copper_layers",
        label: "Copper Layers",
        class: LayerClass::Copper,
        line_key: "copper_line_width",
        text_prefix: Some("copper"),
    },
    Row {
        field: "edge_cuts",
        label: "Edge Cuts",
        class: LayerClass::Edges,
        line_key: "board_outline_line_width",
        text_prefix: None,
    },
    Row {
        field: "courtyards",
        label: "Courtyards",
        class: LayerClass::Courtyard,
        line_key: "courtyard_line_width",
        text_prefix: None,
    },
    Row {
        field: "fab_layers",
        label: "Fab Layers",
        class: LayerClass::Fab,
        line_key: "fab_line_width",
        text_prefix: Some("fab"),
    },
    Row {
        field: "other_layers",
        label: "Other Layers",
        class: LayerClass::Others,
        line_key: "other_line_width",
        text_prefix: Some("other"),
    },
];

/// The grid's columns.
const CELLS: &[&str] = &[
    "line_thickness",
    "text_width",
    "text_height",
    "text_thickness",
    "italic",
    "keep_upright",
];

/// The dimension fields.
const DIMENSION_FIELDS: &[&str] = &[
    "units",
    "text_position",
    "units_format",
    "keep_text_aligned",
    "precision",
    "arrow_length",
    "suppress_trailing_zeroes",
    "extension_line_offset",
];

/// The Units choices, by `DIM_UNITS_MODE`.
const UNITS: &[&str] = &["Inches", "Mils", "Millimeters", "Automatic"];
/// The Text position choices, by `DIM_TEXT_POSITION` (manual isn't offered).
const TEXT_POSITIONS: &[&str] = &["Outside", "Inline"];
/// The Units format choices, by `DIM_UNITS_FORMAT`.
const UNITS_FORMATS: &[&str] = &["1234", "1234 mm", "1234 (mm)"];
/// The Precision choices, by `DIM_PRECISION`: the panel's six, then the four only the file
/// holds, named as `pcb_dimension.h` names them.
const PRECISIONS: &[&str] = &[
    "0",
    "0.0",
    "0.00",
    "0.000",
    "0.0000",
    "0.00000",
    "0.00 / 0 / 0.0",
    "0.000 / 0 / 0.00",
    "0.0000 / 0.0 / 0.000",
    "0.00000 / 0.00 / 0.0000",
];

/// `MINIMUM_LINE_WIDTH_MM` and `MAXIMUM_LINE_WIDTH_MM`.
const MINIMUM_LINE_WIDTH_MM: f64 = 0.005;
const MAXIMUM_LINE_WIDTH_MM: f64 = 100.0;
/// `TEXT_MIN_SIZE_MM` and `TEXT_MAX_SIZE_MM`.
const TEXT_MIN_SIZE_MM: f64 = 0.001;
const TEXT_MAX_SIZE_MM: f64 = 250.0;

impl SetupPage for Defaults {
    const NAME: &'static str = NAME;

    /// `TransferDataToWindow` of the text and graphics grid and of the dimension defaults:
    /// the values new items take, as [`ItemStyles::of`] reads them for placing a footprint.
    fn get(doc: &Document) -> Value {
        fields_of_styles(&ItemStyles::of(&doc.board, doc.project_settings()))
    }

    /// `TransferDataFromWindow`, with the grid's checks.
    fn stage(doc: &Document, fields: &Value) -> Result<StagedSetup, ApiError> {
        let known: Vec<&str> = ROWS
            .iter()
            .map(|r| r.field)
            .chain(DIMENSION_FIELDS.iter().copied())
            .collect();
        let fields = fields_of(NAME, fields, &known)?;
        let before = ItemStyles::of(&doc.board, doc.project_settings());
        let mut styles = before.clone();
        for row in ROWS {
            if let Some(cells) = fields.get(row.field) {
                set_row(&mut styles, row, cells)?;
            }
        }
        check_grid(&styles)?;
        set_dimensions(&mut styles, fields)?;
        if styles == before {
            return Ok(StagedSetup::default());
        }
        let mut tree = doc.project().settings().clone();
        store(&mut tree, &styles);
        Ok(StagedSetup {
            project: Some(tree),
            ..StagedSetup::default()
        })
    }
}

/// The page's fields for `styles`.
fn fields_of_styles(s: &ItemStyles) -> Value {
    let mut fields = Map::new();
    for row in ROWS {
        let at = row.class as usize;
        let mut cells = Map::new();
        cells.insert(
            "line_thickness".into(),
            json!(iu_to_mm(s.line_thickness[at])),
        );
        if row.text_prefix.is_some() {
            cells.insert("text_width".into(), json!(iu_to_mm(s.text_size[at].0)));
            cells.insert("text_height".into(), json!(iu_to_mm(s.text_size[at].1)));
            cells.insert(
                "text_thickness".into(),
                json!(iu_to_mm(s.text_thickness[at])),
            );
            cells.insert("italic".into(), json!(s.text_italic[at]));
            cells.insert("keep_upright".into(), json!(s.text_upright[at]));
        }
        fields.insert(row.field.into(), Value::Object(cells));
    }
    let name = |names: &[&'static str], n: i32| {
        json!(usize::try_from(n).ok().and_then(|n| names.get(n)).copied())
    };
    fields.insert("units".into(), name(UNITS, s.dimension_units_mode));
    fields.insert(
        "text_position".into(),
        name(TEXT_POSITIONS, s.dimension_text_position),
    );
    fields.insert(
        "units_format".into(),
        name(UNITS_FORMATS, s.dimension_units_format),
    );
    fields.insert(
        "keep_text_aligned".into(),
        json!(s.dimension_keep_text_aligned),
    );
    fields.insert("precision".into(), name(PRECISIONS, s.dimension_precision));
    fields.insert(
        "arrow_length".into(),
        json!(iu_to_mm(s.dimension_arrow_length)),
    );
    fields.insert(
        "suppress_trailing_zeroes".into(),
        json!(s.dimension_suppress_zeroes),
    );
    fields.insert(
        "extension_line_offset".into(),
        json!(iu_to_mm(s.dimension_extension_offset)),
    );
    Value::Object(fields)
}

fn invalid(message: impl std::fmt::Display) -> ApiError {
    ApiError::invalid(format!("{NAME}: {message}"))
}

/// Millimetres in internal units, saturating at the ends of an `int`, as a grid cell's value
/// is read; the range checks then refuse it.
fn length_iu(mm: f64) -> i32 {
    let iu = (mm * 1_000_000.0).round();
    if iu >= f64::from(i32::MAX) {
        i32::MAX
    } else if iu <= f64::from(i32::MIN) {
        i32::MIN
    } else {
        mm_to_iu(mm)
    }
}

/// One row's cells onto `styles`.
fn set_row(styles: &mut ItemStyles, row: &Row, cells: &Value) -> Result<(), ApiError> {
    let field = row.field;
    let cells = cells
        .as_object()
        .ok_or_else(|| invalid(format!("{field} must be an object of the row's cells")))?;
    if let Some(key) = cells.keys().find(|k| !CELLS.contains(&k.as_str())) {
        return Err(invalid(format!(
            "{field} has no cell {key:?}; the columns are {}",
            CELLS.join(", ")
        )));
    }
    if row.text_prefix.is_none()
        && let Some(key) = cells.keys().find(|k| *k != "line_thickness")
    {
        return Err(invalid(format!(
            "{field}.{key} can't be set: KiCad's panel disables the {} row's text cells",
            row.label
        )));
    }
    let length = |cell: &str| -> Result<Option<i32>, ApiError> {
        cells
            .get(cell)
            .map(|v| {
                v.as_f64()
                    .filter(|f| f.is_finite())
                    .map(length_iu)
                    .ok_or_else(|| invalid(format!("{field}.{cell} must be millimetres")))
            })
            .transpose()
    };
    let flag = |cell: &str| -> Result<Option<bool>, ApiError> {
        cells
            .get(cell)
            .map(|v| {
                v.as_bool()
                    .ok_or_else(|| invalid(format!("{field}.{cell} must be true or false")))
            })
            .transpose()
    };
    let at = row.class as usize;
    if let Some(v) = length("line_thickness")? {
        styles.line_thickness[at] = v;
    }
    if let Some(v) = length("text_width")? {
        styles.text_size[at].0 = v;
    }
    if let Some(v) = length("text_height")? {
        styles.text_size[at].1 = v;
    }
    if let Some(v) = length("text_thickness")? {
        styles.text_thickness[at] = v;
    }
    if let Some(v) = flag("italic")? {
        styles.text_italic[at] = v;
    }
    if let Some(v) = flag("keep_upright")? {
        styles.text_upright[at] = v;
    }
    Ok(())
}

/// `StringFromValue` with the unit, in millimetres: ten decimals, trailing zeroes dropped.
pub(super) fn mm_text(iu: i32) -> String {
    let text = format!("{:.10}", iu_to_mm(iu));
    let text = text.trim_end_matches('0').trim_end_matches('.');
    format!("{text} mm")
}

/// The grid's checks (`PANEL_SETUP_TEXT_AND_GRAPHICS::TransferDataFromWindow`), every row's
/// messages together, as the panel shows them in one dialog.
fn check_grid(s: &ItemStyles) -> Result<(), ApiError> {
    let min_width = mm_to_iu(MINIMUM_LINE_WIDTH_MM);
    let max_width = mm_to_iu(MAXIMUM_LINE_WIDTH_MM);
    let min_size = mm_to_iu(TEXT_MIN_SIZE_MM);
    let max_size = mm_to_iu(TEXT_MAX_SIZE_MM);
    let mut errors: Vec<String> = Vec::new();
    for row in ROWS {
        let at = row.class as usize;
        let label = row.label;
        let line = s.line_thickness[at];
        if line < min_width || line > max_width {
            errors.push(format!(
                "{label}: Incorrect line width.\nIt must be between {} and {}",
                mm_text(min_width),
                mm_text(max_width)
            ));
        }
        if row.text_prefix.is_none() {
            continue;
        }
        let (width, height) = s.text_size[at];
        let thickness = s.text_thickness[at];
        if width < min_size || height < min_size || width > max_size || height > max_size {
            errors.push(format!(
                "{label}: Text size is incorrect.\nSize must be between {} and {}",
                mm_text(min_size),
                mm_text(max_size)
            ));
            continue;
        }
        // Text thickness cannot be > text size / 4 to be readable.
        let max_thickness = max_width.min(width.min(height) / 4);
        if thickness > max_thickness {
            errors.push(format!(
                "{label}: Text thickness is too large.\nIt will be truncated to {}",
                mm_text(max_thickness)
            ));
        } else if thickness < min_width {
            errors.push(format!(
                "{label}: Text thickness is too small.\nIt will be truncated to {}",
                mm_text(min_width)
            ));
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(invalid(errors.join("\n\n")))
    }
}

/// The dimension fields onto `styles` (`PANEL_SETUP_DIMENSIONS::TransferDataFromWindow`).
fn set_dimensions(styles: &mut ItemStyles, fields: &Map<String, Value>) -> Result<(), ApiError> {
    let choice = |field: &str, names: &[&str]| -> Result<Option<i32>, ApiError> {
        fields
            .get(field)
            .map(|v| {
                v.as_str()
                    .and_then(|s| names.iter().position(|n| *n == s))
                    .map(|n| n as i32)
                    .ok_or_else(|| invalid(format!("{field} must be one of {}", names.join(", "))))
            })
            .transpose()
    };
    let flag = |field: &str| -> Result<Option<bool>, ApiError> {
        fields
            .get(field)
            .map(|v| {
                v.as_bool()
                    .ok_or_else(|| invalid(format!("{field} must be true or false")))
            })
            .transpose()
    };
    let length = |field: &str| -> Result<Option<i32>, ApiError> {
        fields
            .get(field)
            .map(|v| {
                v.as_f64()
                    .map(|mm| (mm * 1_000_000.0).round())
                    .filter(|iu| iu.abs() <= f64::from(i32::MAX))
                    .map(|iu| iu as i32)
                    .ok_or_else(|| {
                        invalid(format!(
                            "{field} must be millimetres, within ±{}",
                            mm_text(i32::MAX)
                        ))
                    })
            })
            .transpose()
    };
    if let Some(v) = choice("units", UNITS)? {
        styles.dimension_units_mode = v;
    }
    if let Some(v) = choice("text_position", TEXT_POSITIONS)? {
        styles.dimension_text_position = v;
    }
    if let Some(v) = choice("units_format", UNITS_FORMATS)? {
        styles.dimension_units_format = v;
    }
    if let Some(v) = flag("keep_text_aligned")? {
        styles.dimension_keep_text_aligned = v;
    }
    if let Some(v) = choice("precision", PRECISIONS)? {
        styles.dimension_precision = v;
    }
    if let Some(v) = length("arrow_length")? {
        styles.dimension_arrow_length = v;
    }
    if let Some(v) = flag("suppress_trailing_zeroes")? {
        styles.dimension_suppress_zeroes = v;
    }
    if let Some(v) = length("extension_line_offset")? {
        styles.dimension_extension_offset = v;
    }
    Ok(())
}

/// `styles` into the project's `board.design_settings.defaults`, as `BOARD_DESIGN_SETTINGS`
/// stores them: lengths in millimetres, the choices by number, and the arrow length and
/// extension offset in internal units. Every value is written, as the panel transfers every
/// cell, so values a board without a project file holds itself are kept.
pub(super) fn store(tree: &mut Value, s: &ItemStyles) {
    let defaults = object_at(tree, &["board", "design_settings", "defaults"]);
    for row in ROWS {
        let at = row.class as usize;
        defaults.insert(row.line_key.into(), json!(iu_to_mm(s.line_thickness[at])));
        let Some(prefix) = row.text_prefix else {
            continue;
        };
        let (width, height) = s.text_size[at];
        defaults.insert(format!("{prefix}_text_size_h"), json!(iu_to_mm(width)));
        defaults.insert(format!("{prefix}_text_size_v"), json!(iu_to_mm(height)));
        defaults.insert(
            format!("{prefix}_text_thickness"),
            json!(iu_to_mm(s.text_thickness[at])),
        );
        defaults.insert(format!("{prefix}_text_italic"), json!(s.text_italic[at]));
        defaults.insert(format!("{prefix}_text_upright"), json!(s.text_upright[at]));
    }
    defaults.insert("dimension_units".into(), json!(s.dimension_units_mode));
    defaults.insert("dimension_precision".into(), json!(s.dimension_precision));
    let dimensions = object_at(
        tree,
        &["board", "design_settings", "defaults", "dimensions"],
    );
    dimensions.insert("units_format".into(), json!(s.dimension_units_format));
    dimensions.insert("suppress_zeroes".into(), json!(s.dimension_suppress_zeroes));
    dimensions.insert("text_position".into(), json!(s.dimension_text_position));
    dimensions.insert(
        "keep_text_aligned".into(),
        json!(s.dimension_keep_text_aligned),
    );
    dimensions.insert("arrow_length".into(), json!(s.dimension_arrow_length));
    dimensions.insert(
        "extension_offset".into(),
        json!(s.dimension_extension_offset),
    );
}
