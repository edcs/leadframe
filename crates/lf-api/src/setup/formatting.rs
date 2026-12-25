// Ported from KiCad: pcbnew/dialogs/panel_setup_formatting.cpp (PANEL_SETUP_FORMATTING::TransferDataToWindow, TransferDataFromWindow), pcbnew/dialogs/panel_setup_formatting_base.cpp (the labels) @ 717864d
// Deliberate differences: the dash and gap lengths are numbers, where the panel reads them from text (`DoubleValueFromString`); as there, any number is taken. The panel also redraws the board's shapes with the new ratios; here the change set carries the board's new setup and every browser draws again.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Board Setup > Text & Graphics > Formatting: the dashed line ratios of the board's plot
//! options, and the project's choices of which footprint children take the board's defaults
//! when a footprint is added.

use lf_board::footprint_defaults::{FpDefaults, ItemStyles};
use serde_json::{Map, Value, json};

use super::{SetupPage, StagedSetup, defaults, fields_of, object_at};
use crate::document::Document;
use crate::error::ApiError;

/// The page.
pub struct Formatting;

const NAME: &str = "formatting";

/// The check boxes: each field, the project key it sets (`m_StyleFPFields` and the rest), and
/// how to read it from [`FpDefaults`].
type Flag = (&'static str, &'static str, fn(&mut FpDefaults) -> &mut bool);
const FLAGS: &[Flag] = &[
    (
        "apply_board_defaults_to_footprint_fields",
        "apply_defaults_to_fp_fields",
        |d| &mut d.fields,
    ),
    (
        "apply_board_defaults_to_footprint_text",
        "apply_defaults_to_fp_text",
        |d| &mut d.text,
    ),
    (
        "apply_board_defaults_to_non_copper_footprint_shapes",
        "apply_defaults_to_fp_shapes",
        |d| &mut d.shapes,
    ),
    (
        "apply_board_defaults_to_footprint_dimensions",
        "apply_defaults_to_fp_dimensions",
        |d| &mut d.dimensions,
    ),
    (
        "apply_board_defaults_to_footprint_barcodes",
        "apply_defaults_to_fp_barcodes",
        |d| &mut d.barcodes,
    ),
];

impl SetupPage for Formatting {
    const NAME: &'static str = NAME;

    /// `TransferDataToWindow`.
    fn get(doc: &Document) -> Value {
        let plot = &doc.board.design_settings.plot_params;
        let mut flags = FpDefaults::of(&doc.board, doc.project_settings());
        let mut fields = Map::new();
        fields.insert("dash_length".into(), json!(plot.dashed_line_dash_ratio));
        fields.insert("gap_length".into(), json!(plot.dashed_line_gap_ratio));
        for (field, _, flag) in FLAGS {
            fields.insert((*field).into(), json!(*flag(&mut flags)));
        }
        Value::Object(fields)
    }

    /// `TransferDataFromWindow`: the ratios onto the board's plot options, the check boxes
    /// into the project.
    fn stage(doc: &Document, fields: &Value) -> Result<StagedSetup, ApiError> {
        let known: Vec<&str> = ["dash_length", "gap_length"]
            .into_iter()
            .chain(FLAGS.iter().map(|(f, _, _)| *f))
            .collect();
        let fields = fields_of(NAME, fields, &known)?;
        let ratio = |field: &str| -> Result<Option<f64>, ApiError> {
            fields
                .get(field)
                .map(|v| {
                    v.as_f64().filter(|f| f.is_finite()).ok_or_else(|| {
                        ApiError::invalid(format!("{NAME}: {field} must be a number"))
                    })
                })
                .transpose()
        };
        let mut staged = StagedSetup::default();

        let before = doc.board.setup();
        let mut board = before.clone();
        let plot = &mut board.design_settings.plot_params;
        if let Some(v) = ratio("dash_length")? {
            plot.dashed_line_dash_ratio = v;
        }
        if let Some(v) = ratio("gap_length")? {
            plot.dashed_line_gap_ratio = v;
        }

        let old = FpDefaults::of(&doc.board, doc.project_settings());
        let mut flags = old.clone();
        for (field, _, flag) in FLAGS {
            if let Some(v) = fields.get(*field) {
                *flag(&mut flags) = v.as_bool().ok_or_else(|| {
                    ApiError::invalid(format!("{NAME}: {field} must be true or false"))
                })?;
            }
        }

        if board != before {
            staged.board = Some(board);
        }
        if flags != old {
            let mut tree = doc.project().settings().clone();
            // The other defaults go with them, as the dialog stores every setting: a board
            // with no project file keeps those its own file gives.
            defaults::store(
                &mut tree,
                &ItemStyles::of(&doc.board, doc.project_settings()),
            );
            let section = object_at(&mut tree, &["board", "design_settings", "defaults"]);
            for (_, key, flag) in FLAGS {
                section.insert((*key).into(), json!(*flag(&mut flags)));
            }
            staged.project = Some(tree);
        }
        Ok(staged)
    }
}
