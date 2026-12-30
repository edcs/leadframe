// Ported from KiCad: pcbnew/dialogs/panel_fp_properties_3d_model.cpp (On3DModelCellChanged, cleanupFilename, OnRemove3DModel), pcbnew/dialogs/dialog_footprint_properties.cpp (TransferDataFromWindow: the panel's list replaces the footprint's), 3d-viewer/dialogs/panel_preview_3d_model.cpp (onOpacitySlider), common/filename_resolver.cpp (FILENAME_RESOLVER::ValidateFileName's alias), common/dialogs/panel_embedded_files.cpp (RemoveEmbeddedFile) @ 97647cd
// Deliberate differences: the list is replaced whole, so a name the footprint doesn't have yet counts as typed into the filename cell, and an embedded file goes when no model and no field names it any more. An empty file name is refused, where KiCad keeps the row in the dialog and its save drops it. An opacity outside 0 to 1, which the dialog's slider can't give, is refused. Values aren't rounded to what the dialog's text boxes show. The extruded body isn't part of the list and is left as it is.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `set_footprint_models`: a footprint's 3D model list, replaced as one change.

use std::collections::HashSet;

use lf_board::{Board, BoardItem, Model3D};
use lf_commit::Change;

use crate::command::Command;
use crate::dispatch::resolve;
use crate::error::ApiError;
use crate::result::FootprintModel;

/// How a board file names a file embedded in it.
const EMBEDDED: &str = "kicad-embed://";

/// The change `set_footprint_models` makes, staged off the board; none when the list is the
/// footprint's already.
pub fn stage_set_footprint_models(
    board: &Board,
    command: &Command,
) -> Result<Vec<Change>, ApiError> {
    let Command::SetFootprintModels { id, models } = command else {
        return Err(ApiError::internal("not set_footprint_models"));
    };
    let key = resolve(board, id)?;
    let Some(before @ BoardItem::Footprint(fp)) = board.item(&key) else {
        return Err(ApiError::invalid(format!("{id} isn't a footprint")));
    };
    let current: HashSet<&str> = fp.models.iter().map(|m| m.filename.as_str()).collect();
    let mut list = Vec::with_capacity(models.len());
    for (n, model) in models.iter().enumerate() {
        let filename = if current.contains(model.filename.as_str()) {
            model.filename.clone()
        } else {
            cleaned(&model.filename)
        };
        list.push(made(n, filename, model)?);
    }
    let mut after = fp.clone();
    let mut named: HashSet<&str> = list.iter().map(|m| m.filename.as_str()).collect();
    named.extend(fp.fields.iter().filter_map(|f| match board.item(f) {
        Some(BoardItem::Field(field)) => Some(field.text.text.text.as_str()),
        _ => None,
    }));
    for gone in fp.models.iter().map(|m| m.filename.as_str()) {
        if !named.contains(gone)
            && let Some(name) = gone.strip_prefix(EMBEDDED)
        {
            after.embedded_files.remove(name);
        }
    }
    after.models = list;
    let after = BoardItem::Footprint(after);
    Ok(if after == *before {
        Vec::new()
    } else {
        vec![Change {
            id: key,
            before: Some(before.clone()),
            after: Some(after),
        }]
    })
}

fn made(n: usize, filename: String, model: &FootprintModel) -> Result<Model3D, ApiError> {
    if filename.is_empty() {
        return Err(ApiError::invalid(format!(
            "models[{n}] needs a filename; leave the model out to remove it"
        )));
    }
    if !(0.0..=1.0).contains(&model.opacity) {
        return Err(ApiError::invalid(format!(
            "models[{n}]: opacity goes from 0 to 1, not {}",
            model.opacity
        )));
    }
    Ok(Model3D {
        filename,
        show: model.show,
        opacity: model.opacity,
        offset: model.offset,
        scale: model.scale,
        rotation: model.rotation,
    })
}

/// `cleanupFilename`: a typed name loses its line breaks and tabs, and one that starts with a
/// path alias (`ALIAS:path`) takes a `:` in front. A name that already has it is left alone.
fn cleaned(filename: &str) -> String {
    let name: String = filename
        .chars()
        .filter(|c| !matches!(c, '\n' | '\r' | '\t'))
        .collect();
    if !name.starts_with(':') && has_alias(&name) {
        format!(":{name}")
    } else {
        name
    }
}

/// Whether `ValidateFileName` finds a path alias in `name`.
fn has_alias(name: &str) -> bool {
    if name.starts_with("file://") || name.starts_with(EMBEDDED) || name.ends_with(':') {
        return false;
    }
    name.find(':').is_some_and(|at| {
        at > 0 && !name[..at].contains(|c| "{}[]()%~<>\"='`;:.,&?/\\|$".contains(c))
    })
}
