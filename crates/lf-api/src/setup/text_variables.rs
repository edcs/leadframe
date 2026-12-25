// Ported from KiCad: common/dialogs/panel_text_variables.cpp (PANEL_TEXT_VARIABLES constructor's name validator, TransferDataToWindow, TransferDataFromWindow) @ 717864d
// Deliberate differences: the grid is a list of `{name, value}` given whole. A name holding a character the name cell's validator keeps out is refused, where the cell never takes it.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Board Setup > Text & Graphics > Text Variables: the project's `text_variables`.

use serde_json::{Map, Value, json};

use super::{SetupPage, StagedSetup, fields_of, text_variables};
use crate::document::Document;
use crate::error::ApiError;

/// The page.
pub struct TextVariables;

/// The characters the name cell's validator keeps out (`m_nameValidator`).
const EXCLUDED: &str = "{}[]()%~<>\"='`;:.,&?/\\|$";

impl SetupPage for TextVariables {
    const NAME: &'static str = "text_variables";

    /// `TransferDataToWindow`: one row a variable, in the order of the project's map, which is
    /// by name.
    fn get(doc: &Document) -> Value {
        let rows: Vec<Value> = text_variables(doc.project().settings())
            .into_iter()
            .map(|(name, value)| json!({"name": name, "value": value}))
            .collect();
        json!({ "variables": rows })
    }

    /// `TransferDataFromWindow`: no row may have an empty name, and the rows replace the
    /// project's variables, a later row of the same name winning, as the map takes them.
    fn stage(doc: &Document, fields: &Value) -> Result<StagedSetup, ApiError> {
        let fields = fields_of(Self::NAME, fields, &["variables"])?;
        let Some(rows) = fields.get("variables") else {
            return Ok(StagedSetup::default());
        };
        let rows = rows.as_array().ok_or_else(shape_error)?;
        let mut variables = Map::new();
        for row in rows {
            let (name, value) = row_of(row)?;
            if name.is_empty() {
                return Err(ApiError::invalid(format!(
                    "{}: Variable name cannot be empty.",
                    Self::NAME
                )));
            }
            if let Some(c) = name.chars().find(|c| EXCLUDED.contains(*c)) {
                return Err(ApiError::invalid(format!(
                    "{}: the variable name {name:?} holds {c:?}, which KiCad's name cell \
                     doesn't take (none of {EXCLUDED})",
                    Self::NAME
                )));
            }
            variables.insert(name.to_string(), Value::String(value.to_string()));
        }
        let mut tree = doc.project().settings().clone();
        if let Value::Object(root) = &mut tree {
            root.insert("text_variables".into(), Value::Object(variables));
        }
        Ok(StagedSetup {
            project: Some(tree),
            ..StagedSetup::default()
        })
    }
}

/// A row's name and value.
fn row_of(row: &Value) -> Result<(&str, &str), ApiError> {
    let Value::Object(row) = row else {
        return Err(shape_error());
    };
    if row.len() != 2 {
        return Err(shape_error());
    }
    match (
        row.get("name").and_then(Value::as_str),
        row.get("value").and_then(Value::as_str),
    ) {
        (Some(name), Some(value)) => Ok((name, value)),
        _ => Err(shape_error()),
    }
}

fn shape_error() -> ApiError {
    ApiError::invalid(format!(
        "{}: variables is a list of {{\"name\": ..., \"value\": ...}}, both text",
        TextVariables::NAME
    ))
}
