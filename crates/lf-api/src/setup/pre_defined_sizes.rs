// Ported from KiCad: pcbnew/dialogs/panel_setup_tracks_and_vias.cpp (PANEL_SETUP_TRACKS_AND_VIAS::TransferDataToWindow, TransferDataFromWindow, Validate), pcbnew/dialogs/panel_setup_tracks_and_vias_base.cpp (the labels), pcbnew/board_design_settings.cpp (the track_widths, via_dimensions and diff_pair_dimensions parameters; ValidateDesignRules: the differential pair check), pcbnew/pcb_track.cpp (PCB_VIA::ValidateViaParameters: the diameter, drill and primary layer checks), include/board_design_settings.h (VIA_DIMENSION and DIFF_PAIR_DIMENSION ordering) @ 717864d
// Deliberate differences: each grid is a list of rows given whole, each row an object of its cells, a cell left empty given as `null` or left out. Only the grids given are checked, where the panel checks every grid it shows, so a stored row the panel would refuse doesn't block a change to another grid. A message names the row and cell the panel points at. A change that leaves every row as it was makes no revision; otherwise all three lists are stored, as the panel stores them.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Board Setup > Design Rules > Pre-defined Sizes: the track widths, via sizes and
//! differential pair sizes the toolbar offers; the project's `board.design_settings`
//! `track_widths`, `via_dimensions` and `diff_pair_dimensions`. Each list starts with the
//! "use net class" slot, a zero entry, which the panel doesn't show.

use lf_board::Board;
use lf_board::layer::PcbLayerId;
use lf_geom::{iu_to_mm, mm_to_iu};
use serde_json::{Map, Value, json};

use super::{SetupPage, StagedSetup, fields_of, length_cell, object_at};
use crate::document::Document;
use crate::error::ApiError;

/// The page.
pub struct PreDefinedSizes;

const NAME: &str = "pre_defined_sizes";

/// `GEOMETRY_MIN_SIZE`: 0.001 mm.
const GEOMETRY_MIN_SIZE: i32 = 1_000;

/// The grids and their columns, by the panel's labels.
const TRACKS: &str = "tracks";
const VIAS: &str = "vias";
const PAIRS: &str = "differential_pairs";
const TRACK_CELLS: &[&str] = &["width"];
const VIA_CELLS: &[&str] = &["diameter", "hole"];
const PAIR_CELLS: &[&str] = &["width", "gap", "via_gap"];

/// The three lists, without the "use net class" slot, in internal units: track widths,
/// via (diameter, drill) and pair (width, gap, via gap), ordered as `operator<` orders them.
#[derive(Debug, Clone, PartialEq)]
struct Sizes {
    tracks: Vec<i32>,
    vias: Vec<(i32, i32)>,
    pairs: Vec<(i32, i32, i32)>,
}

/// The cell of a via `PCB_VIA::ValidateViaParameters` refuses.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum ViaField {
    Diameter,
    Drill,
    Layers,
}

/// `PCB_VIA::ValidateViaParameters` for a via with no backdrills: KiCad's message when the
/// diameter, drill or primary layers don't make a via, and the cell it is about. A value
/// that is none isn't checked. `layers`, when given, must be copper layers the board has
/// (as the layer lists offer them) and not the same.
pub(super) fn via_parameter_error(
    board: &Board,
    diameter: Option<i32>,
    drill: Option<i32>,
    layers: Option<(PcbLayerId, PcbLayerId)>,
) -> Option<(ViaField, String)> {
    let error = |field, message: &str| Some((field, message.to_string()));
    if diameter.is_some_and(|d| d < GEOMETRY_MIN_SIZE) {
        return error(ViaField::Diameter, "Via diameter is too small.");
    }
    if drill.is_some_and(|d| d < GEOMETRY_MIN_SIZE) {
        return error(ViaField::Drill, "Via drill is too small.");
    }
    match (diameter, drill) {
        (Some(_), None) => return error(ViaField::Drill, "No via hole size defined."),
        (None, Some(_)) => return error(ViaField::Diameter, "No via diameter defined."),
        (Some(d), Some(h)) if d <= h => {
            return error(
                ViaField::Drill,
                "Via hole size must be smaller than via diameter",
            );
        }
        _ => {}
    }
    if let Some((start, end)) = layers {
        for layer in [start, end] {
            if !layer.is_copper() {
                return error(ViaField::Layers, "Via layer must be a copper layer.");
            }
            if !board.layers.is_enabled(layer) {
                return Some((
                    ViaField::Layers,
                    format!("{} isn't enabled on the board", layer.name()),
                ));
            }
        }
        if start == end {
            return error(
                ViaField::Layers,
                "Via start layer and end layer cannot be the same",
            );
        }
    }
    None
}

/// A number in a settings tree in millimetres, in internal units (0 where it isn't one; the
/// loader has already dropped what it can't read).
fn iu(v: &Value) -> i32 {
    v.as_f64().map_or(0, mm_to_iu)
}

impl Sizes {
    /// The lists as the project holds them, the first entry of each skipped
    /// (`TransferDataToWindow`).
    fn of(tree: &Value) -> Sizes {
        let bds = &tree["board"]["design_settings"];
        let list = |key: &str| -> Vec<Value> {
            bds[key]
                .as_array()
                .map(|a| a.iter().skip(1).cloned().collect())
                .unwrap_or_default()
        };
        Sizes {
            tracks: list("track_widths").iter().map(iu).collect(),
            vias: list("via_dimensions")
                .iter()
                .map(|v| (iu(&v["diameter"]), iu(&v["drill"])))
                .collect(),
            pairs: list("diff_pair_dimensions")
                .iter()
                .map(|v| (iu(&v["width"]), iu(&v["gap"]), iu(&v["via_gap"])))
                .collect(),
        }
    }

    /// The lists into the project, each behind a zero "use net class" entry, in millimetres
    /// (the end of `TransferDataFromWindow`, then the parameters' writers).
    fn store(&self, tree: &mut Value) {
        let mm = |v: i32| json!(iu_to_mm(v));
        let bds = object_at(tree, &["board", "design_settings"]);
        let tracks: Vec<Value> = std::iter::once(0)
            .chain(self.tracks.iter().copied())
            .map(mm)
            .collect();
        let vias: Vec<Value> = std::iter::once((0, 0))
            .chain(self.vias.iter().copied())
            .map(|(d, h)| json!({"diameter": mm(d), "drill": mm(h)}))
            .collect();
        let pairs: Vec<Value> = std::iter::once((0, 0, 0))
            .chain(self.pairs.iter().copied())
            .map(|(w, g, v)| json!({"width": mm(w), "gap": mm(g), "via_gap": mm(v)}))
            .collect();
        bds.insert("track_widths".into(), Value::Array(tracks));
        bds.insert("via_dimensions".into(), Value::Array(vias));
        bds.insert("diff_pair_dimensions".into(), Value::Array(pairs));
    }
}

fn invalid(message: impl std::fmt::Display) -> ApiError {
    ApiError::invalid(format!("{NAME}: {message}"))
}

/// A cell the grid shows empty when it isn't above zero (`AppendViaSize`, `AppendDiffPairs`).
fn shown_if_positive(v: i32) -> Value {
    if v > 0 {
        json!(iu_to_mm(v))
    } else {
        Value::Null
    }
}

/// A grid given: its rows, each its cells by column, `None` for an empty cell.
fn rows_of(grid: &str, value: &Value, cells: &[&str]) -> Result<Vec<Vec<Option<i32>>>, ApiError> {
    let rows = value.as_array().ok_or_else(|| {
        invalid(format!(
            "{grid} is a list of rows, each an object of its cells ({})",
            cells.join(", ")
        ))
    })?;
    rows.iter()
        .enumerate()
        .map(|(n, row)| {
            let row: &Map<String, Value> = row
                .as_object()
                .ok_or_else(|| invalid(format!("{grid}[{n}] must be an object of its cells")))?;
            if let Some(key) = row.keys().find(|k| !cells.contains(&k.as_str())) {
                return Err(invalid(format!(
                    "{grid}[{n}] has no cell {key:?}; the columns are {}",
                    cells.join(", ")
                )));
            }
            cells
                .iter()
                .map(|cell| {
                    length_cell(
                        NAME,
                        &format!("{grid}[{n}].{cell}"),
                        row.get(*cell).unwrap_or(&Value::Null),
                    )
                })
                .collect()
        })
        .collect()
}

impl SetupPage for PreDefinedSizes {
    const NAME: &'static str = NAME;

    /// `TransferDataToWindow`.
    fn get(doc: &Document) -> Value {
        let sizes = Sizes::of(doc.project().settings());
        let tracks: Vec<Value> = sizes
            .tracks
            .iter()
            .map(|w| json!({"width": iu_to_mm(*w)}))
            .collect();
        let vias: Vec<Value> = sizes
            .vias
            .iter()
            .map(|(d, h)| json!({"diameter": iu_to_mm(*d), "hole": shown_if_positive(*h)}))
            .collect();
        let pairs: Vec<Value> = sizes
            .pairs
            .iter()
            .map(|(w, g, v)| {
                json!({"width": iu_to_mm(*w), "gap": shown_if_positive(*g),
                       "via_gap": shown_if_positive(*v)})
            })
            .collect();
        json!({TRACKS: tracks, VIAS: vias, PAIRS: pairs})
    }

    /// `Validate`, then `TransferDataFromWindow`: rows with an empty first cell are dropped,
    /// and each list is sorted by increasing value.
    fn stage(doc: &Document, fields: &Value) -> Result<StagedSetup, ApiError> {
        let fields = fields_of(NAME, fields, &[TRACKS, VIAS, PAIRS])?;
        let tracks = fields
            .get(TRACKS)
            .map(|v| rows_of(TRACKS, v, TRACK_CELLS))
            .transpose()?;
        let vias = fields
            .get(VIAS)
            .map(|v| rows_of(VIAS, v, VIA_CELLS))
            .transpose()?;
        let pairs = fields
            .get(PAIRS)
            .map(|v| rows_of(PAIRS, v, PAIR_CELLS))
            .transpose()?;

        // `Validate`: the vias, then the pairs.
        for (n, row) in vias.iter().flatten().enumerate() {
            if let Some((field, message)) = via_parameter_error(&doc.board, row[0], row[1], None) {
                let cell = if field == ViaField::Drill {
                    "hole"
                } else {
                    "diameter"
                };
                return Err(invalid(format!("{VIAS}[{n}].{cell}: {message}")));
            }
        }
        for (n, row) in pairs.iter().flatten().enumerate() {
            if let Some(width) = row[0]
                && width > 0
                && row[1].unwrap_or(0) <= 0
            {
                return Err(invalid(format!(
                    "{PAIRS}[{n}].gap: No differential pair gap defined."
                )));
            }
        }

        let before = Sizes::of(doc.project().settings());
        let mut after = before.clone();
        if let Some(rows) = tracks {
            after.tracks = rows.iter().filter_map(|r| r[0]).collect();
            after.tracks.sort();
        }
        if let Some(rows) = vias {
            after.vias = rows
                .iter()
                .filter_map(|r| r[0].map(|d| (d, r[1].unwrap_or(0))))
                .collect();
            after.vias.sort();
        }
        if let Some(rows) = pairs {
            after.pairs = rows
                .iter()
                .filter_map(|r| r[0].map(|w| (w, r[1].unwrap_or(0), r[2].unwrap_or(0))))
                .collect();
            after.pairs.sort();
        }
        if after == before {
            return Ok(StagedSetup::default());
        }
        let mut tree = doc.project().settings().clone();
        after.store(&mut tree);
        Ok(StagedSetup {
            project: Some(tree),
            ..StagedSetup::default()
        })
    }
}
