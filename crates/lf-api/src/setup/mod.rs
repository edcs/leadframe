// Ported from KiCad: pcbnew/dialogs/dialog_board_setup.cpp (DIALOG_BOARD_SETUP constructor: the page titles), pcbnew/pcb_edit_frame.cpp (ShowBoardSetupDialog, RefreshProjectSettings), pcbnew/board.cpp (BOARD::SynchronizeProperties) @ 97647cd
// Deliberate differences: KiCad's dialog stages every page and applies them all at OK, outside the undo history. Here each page is read and changed on its own, by its title in snake case, and a change is one commit: one revision and one undo step, with its change set. Pages for design rules, zones, teardrops and length tuning aren't offered and are refused by name.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Board Setup by page: `get_board_setup` and `set_board_setup`.
//!
//! Each page is a [`SetupPage`]: it reads its fields from the document and stages a change from
//! a partial map of them, as the panel's `TransferDataToWindow` and `TransferDataFromWindow`
//! do. A page lives in a module of its own and is listed once, in [`PAGES`]. What is common to
//! every page (finding it, checking the field names, copying the project's text variables into
//! the board's properties as KiCad does when the dialog closes) is here.

pub mod board_editor_layers;
pub mod board_finish;
pub mod component_classes;
pub mod defaults;
pub mod drill_chart;
pub mod embedded_files;
pub mod formatting;
pub mod microvia_stacks;
pub mod net_classes;
pub mod physical_stackup;
pub mod pre_defined_sizes;
pub mod solder_mask_paste;
pub mod text_variables;

use lf_board::{BoardEmbedded, BoardSetup};
use lf_commit::{Change, SetupChange};
use serde_json::{Map, Value};

use crate::document::Document;
use crate::error::ApiError;

/// One page of Board Setup.
pub trait SetupPage {
    /// The page's name: KiCad's page title in snake case.
    const NAME: &'static str;

    /// The page's fields, by the panel's labels in snake case, as an object.
    fn get(doc: &Document) -> Value;

    /// The change `fields`, a partial map of the page's fields, makes, with the panel's checks
    /// and KiCad's messages. Fields left out keep their values. The document is left as it was.
    fn stage(doc: &Document, fields: &Value) -> Result<StagedSetup, ApiError>;
}

/// What a page's change makes: the board's setup, the project's settings tree and the board's
/// embedded files as they would be after it (`None` for one it leaves alone), and the changes to
/// items it makes with them,
/// such as removing the items on a layer it drops.
#[derive(Debug, Clone, Default)]
pub struct StagedSetup {
    pub board: Option<BoardSetup>,
    pub project: Option<Value>,
    pub embedded: Option<BoardEmbedded>,
    pub changes: Vec<Change>,
}

/// A page, as the table lists it.
pub struct Page {
    pub name: &'static str,
    pub get: fn(&Document) -> Value,
    pub stage: fn(&Document, &Value) -> Result<StagedSetup, ApiError>,
}

const fn page<P: SetupPage>() -> Page {
    Page {
        name: P::NAME,
        get: P::get,
        stage: P::stage,
    }
}

/// Every page offered, in the dialog's order.
pub const PAGES: &[Page] = &[
    page::<board_editor_layers::BoardEditorLayers>(),
    page::<physical_stackup::PhysicalStackup>(),
    page::<board_finish::BoardFinish>(),
    page::<drill_chart::DrillChart>(),
    page::<defaults::Defaults>(),
    page::<formatting::Formatting>(),
    page::<text_variables::TextVariables>(),
    page::<solder_mask_paste::SolderMaskPaste>(),
    page::<pre_defined_sizes::PreDefinedSizes>(),
    page::<microvia_stacks::MicroviaStacks>(),
    page::<net_classes::NetClasses>(),
    page::<component_classes::ComponentClasses>(),
    page::<embedded_files::EmbeddedFiles>(),
];

/// What KiCad's pages that aren't offered wait for.
const RULES: &str = "design rule checks";
const ZONES: &str = "zones and teardrops";
const ROUTING: &str = "routing";

/// KiCad's pages that aren't offered, each with the work it waits for. Their settings are kept
/// as they were read and written back unchanged.
const NOT_OFFERED: &[(&str, &str)] = &[
    ("constraints", RULES),
    ("clearance", RULES),
    ("tracks_and_vias", RULES),
    ("holes", RULES),
    ("silkscreen", RULES),
    ("mask_and_paste", RULES),
    ("high_speed", RULES),
    ("footprints", RULES),
    ("custom_rules", RULES),
    ("violation_severity", RULES),
    ("zones", ZONES),
    ("teardrops", ZONES),
    ("length_tuning_patterns", ROUTING),
    ("tuning_profiles", ROUTING),
];

/// The page called `name`, or `invalid_argument` naming it.
pub fn find(name: &str) -> Result<&'static Page, ApiError> {
    if let Some(page) = PAGES.iter().find(|p| p.name == name) {
        return Ok(page);
    }
    if let Some((_, owner)) = NOT_OFFERED.iter().find(|(p, _)| *p == name) {
        return Err(ApiError::invalid(format!(
            "Board Setup's {name:?} page isn't edited yet: it comes with {owner}. Its \
             settings are kept as they were read."
        )));
    }
    let names: Vec<&str> = PAGES.iter().map(|p| p.name).collect();
    Err(ApiError::invalid(format!(
        "Board Setup has no page {name:?}; the pages are {}",
        names.join(", ")
    )))
}

/// `fields` as an object whose every key is one of `known`, or `invalid_argument` naming the
/// first that isn't.
pub fn fields_of<'a>(
    page: &str,
    fields: &'a Value,
    known: &[&str],
) -> Result<&'a Map<String, Value>, ApiError> {
    let Value::Object(map) = fields else {
        return Err(ApiError::invalid(format!(
            "{page}: fields must be an object of the page's fields by name"
        )));
    };
    if let Some(key) = map.keys().find(|k| !known.contains(&k.as_str())) {
        return Err(ApiError::invalid(format!(
            "{page} has no field {key:?}; its fields are {}",
            known.join(", ")
        )));
    }
    Ok(map)
}

/// The object at `path` in a settings tree, made (and a value that isn't an object replaced)
/// where it isn't one.
pub fn object_at<'a>(tree: &'a mut Value, path: &[&str]) -> &'a mut Map<String, Value> {
    let mut node = tree;
    for key in path {
        if !node.is_object() {
            *node = Value::Object(Map::new());
        }
        node = node
            .as_object_mut()
            .unwrap()
            .entry(*key)
            .or_insert_with(|| Value::Object(Map::new()));
    }
    if !node.is_object() {
        *node = Value::Object(Map::new());
    }
    node.as_object_mut().unwrap()
}

/// A length cell in millimetres, in internal units: `None` for a cell left empty (`null`), and
/// `invalid_argument` naming the cell at `at` for anything but a number that fits an `int` of
/// internal units, as a grid's unit cell reads its text.
pub fn length_cell(page: &str, at: &str, cell: &Value) -> Result<Option<i32>, ApiError> {
    if cell.is_null() {
        return Ok(None);
    }
    cell.as_f64()
        .map(|mm| (mm * 1_000_000.0).round())
        .filter(|iu| iu.abs() <= f64::from(i32::MAX))
        .map(|iu| Some(iu as i32))
        .ok_or_else(|| {
            ApiError::invalid(format!(
                "{page}: {at} must be millimetres, within ±2147.483647 mm, or null"
            ))
        })
}

/// The project's text variables in a settings tree, as `PROJECT::GetTextVars` gives them.
pub fn text_variables(tree: &Value) -> std::collections::BTreeMap<String, String> {
    tree.get("text_variables")
        .and_then(Value::as_object)
        .map(|vars| {
            vars.iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

/// The change one page makes to the document: the changes to items, and the change to the
/// board's setup and the project's settings, with what KiCad does when the dialog closes
/// (`RefreshProjectSettings`): the board's properties take the project's text variables
/// (`BOARD::SynchronizeProperties`).
pub fn staged_change(
    doc: &Document,
    page: &str,
    fields: &Value,
) -> Result<(Vec<Change>, Option<SetupChange>), ApiError> {
    let page = find(page)?;
    let staged = (page.stage)(doc, fields)?;
    let before = doc.board.setup();
    let mut after = staged.board.unwrap_or_else(|| before.clone());
    let project = staged
        .project
        .filter(|tree| tree != doc.project().settings());
    after.properties = text_variables(project.as_ref().unwrap_or(doc.project().settings()));
    let board = (after != before).then(|| (Box::new(before), Box::new(after)));
    let project = project.map(|tree| (Box::new(doc.project().settings().clone()), Box::new(tree)));
    let embedded = staged
        .embedded
        .map(|after| (Box::new(doc.board.embedded()), Box::new(after)))
        .filter(|(before, after)| before != after);
    let setup = SetupChange {
        board,
        project,
        embedded,
    };
    Ok((staged.changes, (!setup.is_empty()).then_some(setup)))
}
