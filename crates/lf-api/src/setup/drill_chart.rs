// Ported from KiCad: pcbnew/dialogs/panel_setup_drill_chart.cpp (PANEL_SETUP_DRILL_CHART::groupByBoxes, loadSettings, showTolerance, TransferDataFromWindow), pcbnew/dialogs/panel_setup_drill_chart_base.cpp (the labels and choices), pcbnew/drill/drill_symbol_profile.h (DRILL_TOLERANCE::FromEntry) @ 717864d
// Deliberate differences: the "Group holes by:" check boxes are an object of their own, `group_holes_by`, by label, and a partial one keeps the boxes left out. The tolerance rows are `plated_holes` and `non_plated_holes`, each `{plus, minus}` in millimetres, or `null` for a class left unspecified (both boxes empty); a box left out of a given row keeps what the row shows. "Apply IPC-6012 Class 2" fills the two rows, which can be given instead. "Close and Edit Drill Groups..." opens another dialog and isn't part of the page. The drill symbols the board's charts have assigned stay outside the page and its commits, as in KiCad: a change to the profile reaches them when the charts are rebuilt after the commit. A change that leaves every value as it was makes no revision.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Board Setup > Board Stackup > Drill Chart: the board's drill symbol profile, which decides
//! how holes are grouped into chart rows and marked.

use lf_board::{DrillGroupKey, DrillMarkPolicy, DrillTolerance};
use lf_geom::iu_to_mm;
use serde_json::{Map, Value, json};

use super::{SetupPage, StagedSetup, fields_of, length_cell};
use crate::document::Document;
use crate::error::ApiError;

/// The page.
pub struct DrillChart;

const NAME: &str = "drill_chart";

const GROUP_BY: &str = "group_holes_by";
const MARKS: &str = "default_marks";
const SIZE: &str = "symbol_size";
const WIDTH: &str = "symbol_line_width";
const FREEZE: &str = "keep_existing_symbol_assignments_when_holes_change";
const PLATED: &str = "plated_holes";
const NON_PLATED: &str = "non_plated_holes";

/// The "Group holes by:" boxes, in `groupByBoxes`' order, which is `DrillGroupKey::ALL`'s.
const GROUP_BOXES: [&str; 8] = [
    "hole_size",
    "slot_shape",
    "plating",
    "layer_span",
    "drill_operation",
    "hole_function",
    "ipc_4761_protection",
    "post_machining",
];

/// "Default marks:" choices, in `DRILL_MARK_POLICY`'s order.
const MARK_POLICIES: [&str; 4] = [
    "Curated shapes",
    "Letters",
    "Curated shapes, then letters",
    "Hole size text",
];
const POLICIES: [DrillMarkPolicy; 4] = [
    DrillMarkPolicy::Shapes,
    DrillMarkPolicy::Letters,
    DrillMarkPolicy::ShapesThenLetters,
    DrillMarkPolicy::SizeText,
];

fn invalid(message: impl std::fmt::Display) -> ApiError {
    ApiError::invalid(format!("{NAME}: {message}"))
}

/// `showTolerance`: an unset class shows empty boxes.
fn tolerance(tol: Option<DrillTolerance>) -> Value {
    match tol {
        Some(t) => json!({"plus": iu_to_mm(t.plus), "minus": iu_to_mm(t.minus)}),
        None => Value::Null,
    }
}

/// A tolerance row as given, over what it shows: `FromEntry` of its two boxes, an empty box
/// reading as zero.
fn tolerance_of(
    field: &str,
    shown: Option<DrillTolerance>,
    given: &Value,
) -> Result<Option<DrillTolerance>, ApiError> {
    if given.is_null() {
        return Ok(None);
    }
    let row = given.as_object().ok_or_else(|| {
        invalid(format!(
            "{field} must be {{plus, minus}} in millimetres, or null"
        ))
    })?;
    if let Some(key) = row.keys().find(|k| *k != "plus" && *k != "minus") {
        return Err(invalid(format!("{field} has no {key}; it has plus, minus")));
    }
    let shown = shown.unwrap_or_default();
    let mut boxes = [shown.plus, shown.minus];
    for (n, key) in ["plus", "minus"].into_iter().enumerate() {
        if let Some(cell) = row.get(key) {
            boxes[n] = length_cell(NAME, &format!("{field}.{key}"), cell)?.unwrap_or(0);
        }
    }
    Ok(DrillTolerance::from_entry(boxes[0], boxes[1]))
}

impl SetupPage for DrillChart {
    const NAME: &'static str = NAME;

    /// `loadSettings`.
    fn get(doc: &Document) -> Value {
        let profile = &doc.board.design_settings.drill_symbol_profile;
        let mut group = Map::new();
        for (name, key) in GROUP_BOXES.iter().zip(DrillGroupKey::ALL) {
            group.insert((*name).into(), json!(profile.is_grouped_by(key)));
        }
        let policy = POLICIES
            .iter()
            .position(|p| *p == profile.mark_policy)
            .unwrap_or(0);
        json!({
            GROUP_BY: group,
            MARKS: MARK_POLICIES[policy],
            SIZE: iu_to_mm(profile.symbol_size),
            WIDTH: iu_to_mm(profile.symbol_width),
            FREEZE: profile.freeze_assignments,
            PLATED: tolerance(profile.plated_tolerance),
            NON_PLATED: tolerance(profile.non_plated_tolerance),
        })
    }

    /// `TransferDataFromWindow`.
    fn stage(doc: &Document, fields: &Value) -> Result<StagedSetup, ApiError> {
        let fields = fields_of(
            NAME,
            fields,
            &[GROUP_BY, MARKS, SIZE, WIDTH, FREEZE, PLATED, NON_PLATED],
        )?;
        let before = doc.board.setup();
        let mut after = before.clone();
        let profile = &mut after.design_settings.drill_symbol_profile;

        if let Some(group) = fields.get(GROUP_BY) {
            let group = group.as_object().ok_or_else(|| {
                invalid(format!("{GROUP_BY} must be an object of its check boxes"))
            })?;
            for (name, on) in group {
                let at = GROUP_BOXES.iter().position(|b| b == name).ok_or_else(|| {
                    invalid(format!(
                        "{GROUP_BY} has no {name:?}; its boxes are {}",
                        GROUP_BOXES.join(", ")
                    ))
                })?;
                let on = on
                    .as_bool()
                    .ok_or_else(|| invalid(format!("{GROUP_BY}.{name} must be true or false")))?;
                let key = DrillGroupKey::ALL[at];
                if on {
                    profile.group_by.insert(key);
                } else {
                    profile.group_by.remove(&key);
                }
            }
        }
        if let Some(policy) = fields.get(MARKS) {
            let at = MARK_POLICIES
                .iter()
                .position(|p| Some(*p) == policy.as_str())
                .ok_or_else(|| {
                    invalid(format!(
                        "{MARKS} must be one of {}",
                        MARK_POLICIES.join(", ")
                    ))
                })?;
            profile.mark_policy = POLICIES[at];
        }
        for (field, value) in [
            (SIZE, &mut profile.symbol_size),
            (WIDTH, &mut profile.symbol_width),
        ] {
            if let Some(cell) = fields.get(field) {
                *value = length_cell(NAME, field, cell)?
                    .ok_or_else(|| invalid(format!("{field} must be millimetres")))?;
            }
        }
        if let Some(v) = fields.get(FREEZE) {
            profile.freeze_assignments = v
                .as_bool()
                .ok_or_else(|| invalid(format!("{FREEZE} must be true or false")))?;
        }
        if let Some(row) = fields.get(PLATED) {
            profile.plated_tolerance = tolerance_of(PLATED, profile.plated_tolerance, row)?;
        }
        if let Some(row) = fields.get(NON_PLATED) {
            profile.non_plated_tolerance =
                tolerance_of(NON_PLATED, profile.non_plated_tolerance, row)?;
        }

        if after == before {
            return Ok(StagedSetup::default());
        }
        Ok(StagedSetup {
            board: Some(after),
            ..StagedSetup::default()
        })
    }
}
