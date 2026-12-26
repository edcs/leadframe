// Ported from KiCad: pcbnew/dialogs/panel_setup_via_stacks.cpp (PANEL_SETUP_VIA_STACKS::loadFrom, nameIsFree, onAdd, onCellChanged, TransferDataFromWindow), pcbnew/dialogs/dialog_microvia_stack.cpp (DIALOG_MICROVIA_STACK::TransferDataToWindow, TransferDataFromWindow), pcbnew/dialogs/dialog_microvia_stack_base.cpp (the labels and type choices), pcbnew/board_design_settings.cpp (the via_stack_presets parameter's writer), include/board_design_settings.h (VIA_STACK_PRESET's defaults), common/eda_units.cpp (EDA_UNIT_UTILS::UI::MessageTextFromValue in millimetres, for the pitch message) @ 717864d
// Deliberate differences: the panel's grid shows each preset in summary and edits it in a dialog; here the presets are a list of rows given whole, each row an object of the dialog's fields by its labels, plus the name. A row's fields left out take those of the stored preset of the same name, or a new preset's. A row equal to its stored preset isn't checked, as the panel only checks the presets its dialog edits. An empty name is refused, where the panel's name dialog closes without adding a preset or its grid puts the old name back. A layer the board doesn't have is refused, where the dialog's layer lists don't offer it. A stacked stack's pitch, which the dialog hides but stores, must be between zero and the most a staggered one can have, as the loader clamps it. The toolbar's chosen preset, which KiCad doesn't keep in the project, isn't part of the page.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Board Setup > Design Rules > Microvia Stacks: the named microvia stack presets; the
//! project's `board.design_settings.via_stack_presets`.

use lf_board::layer::PcbLayerId;
use lf_geom::{iu_to_mm, mm_to_iu};
use serde_json::{Map, Value, json};

use super::pre_defined_sizes::via_parameter_error;
use super::{SetupPage, StagedSetup, fields_of, length_cell, object_at};
use crate::document::Document;
use crate::error::ApiError;

/// The page.
pub struct MicroviaStacks;

const NAME: &str = "microvia_stacks";

/// The grid.
const PRESETS: &str = "presets";

/// A row's fields: the name, then the dialog's labels.
const CELLS: &[&str] = &[
    "name",
    "type",
    "start_layer",
    "end_layer",
    "via_diameter",
    "via_hole",
    "use_netclass_values",
    "copper_filled",
    "capped",
    "pitch",
];

/// The Type choices: stacked, staggered.
const TYPES: &[&str] = &["Stacked", "Staggered"];

/// `MAX_MICROVIA_STACK_PITCH_MM`.
const MAX_MICROVIA_STACK_PITCH_MM: f64 = 25.0;

/// `VIA_STACK_PRESET`, lengths in internal units.
#[derive(Debug, Clone, PartialEq)]
struct Preset {
    name: String,
    start_layer: PcbLayerId,
    end_layer: PcbLayerId,
    staggered: bool,
    via_size: i32,
    via_drill: i32,
    use_netclass: bool,
    filled: bool,
    capped: bool,
    pitch: i32,
}

impl Preset {
    /// A new preset, as `VIA_STACK_PRESET`'s defaults make it.
    fn new(name: &str) -> Preset {
        Preset {
            name: name.to_string(),
            start_layer: PcbLayerId::F_CU,
            end_layer: PcbLayerId::IN1_CU,
            staggered: false,
            via_size: 0,
            via_drill: 0,
            use_netclass: false,
            filled: true,
            capped: false,
            pitch: 0,
        }
    }

    /// A preset as the project holds it, after the loader's checks.
    fn of(entry: &Value) -> Preset {
        let layer = |key: &str, fallback| {
            entry[key]
                .as_str()
                .and_then(PcbLayerId::from_name)
                .unwrap_or(fallback)
        };
        let flag = |key: &str, fallback| entry[key].as_bool().unwrap_or(fallback);
        let length = |key: &str| entry[key].as_f64().map_or(0, mm_to_iu);
        Preset {
            name: entry["name"].as_str().unwrap_or_default().to_string(),
            start_layer: layer("start_layer", PcbLayerId::F_CU),
            end_layer: layer("end_layer", PcbLayerId::IN1_CU),
            staggered: flag("staggered", false),
            via_size: length("via_size"),
            via_drill: length("via_drill"),
            use_netclass: flag("use_netclass", false),
            filled: flag("filled", true),
            capped: flag("capped", false),
            pitch: length("pitch"),
        }
    }

    /// The parameter's writer.
    fn stored(&self) -> Value {
        json!({
            "name": self.name,
            "start_layer": self.start_layer.name(),
            "end_layer": self.end_layer.name(),
            "staggered": self.staggered,
            "via_size": iu_to_mm(self.via_size),
            "via_drill": iu_to_mm(self.via_drill),
            "use_netclass": self.use_netclass,
            "filled": self.filled,
            "capped": self.capped,
            "pitch": iu_to_mm(self.pitch),
        })
    }

    /// The row the page shows.
    fn row(&self) -> Value {
        json!({
            "name": self.name,
            "type": TYPES[usize::from(self.staggered)],
            "start_layer": self.start_layer.name(),
            "end_layer": self.end_layer.name(),
            "via_diameter": iu_to_mm(self.via_size),
            "via_hole": iu_to_mm(self.via_drill),
            "use_netclass_values": self.use_netclass,
            "copper_filled": self.filled,
            "capped": self.capped,
            "pitch": iu_to_mm(self.pitch),
        })
    }
}

/// The presets the project holds.
fn presets_of(tree: &Value) -> Vec<Preset> {
    tree["board"]["design_settings"]["via_stack_presets"]
        .as_array()
        .map(|a| a.iter().map(Preset::of).collect())
        .unwrap_or_default()
}

fn invalid(message: impl std::fmt::Display) -> ApiError {
    ApiError::invalid(format!("{NAME}: {message}"))
}

/// `wxString::CmpNoCase(..) == 0`.
fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// One row's fields onto `preset`.
fn apply(preset: &mut Preset, n: usize, row: &Map<String, Value>) -> Result<(), ApiError> {
    let at = |cell: &str| format!("{PRESETS}[{n}].{cell}");
    let flag = |cell: &str| -> Result<Option<bool>, ApiError> {
        row.get(cell)
            .map(|v| {
                v.as_bool()
                    .ok_or_else(|| invalid(format!("{} must be true or false", at(cell))))
            })
            .transpose()
    };
    let layer = |cell: &str| -> Result<Option<PcbLayerId>, ApiError> {
        row.get(cell)
            .map(|v| {
                let name = v
                    .as_str()
                    .ok_or_else(|| invalid(format!("{} must be a layer's name", at(cell))))?;
                PcbLayerId::from_name(name)
                    .ok_or_else(|| invalid(format!("{}: no layer is named {name:?}", at(cell))))
            })
            .transpose()
    };
    let length = |cell: &str| -> Result<Option<i32>, ApiError> {
        match row.get(cell) {
            None => Ok(None),
            Some(v) if v.is_null() => Err(invalid(format!("{} must be millimetres", at(cell)))),
            Some(v) => length_cell(NAME, &at(cell), v),
        }
    };
    if let Some(v) = row.get("type") {
        let name = v.as_str().unwrap_or_default();
        let index = TYPES.iter().position(|t| *t == name).ok_or_else(|| {
            invalid(format!(
                "{} must be one of {}",
                at("type"),
                TYPES.join(", ")
            ))
        })?;
        preset.staggered = index == 1;
    }
    if let Some(v) = layer("start_layer")? {
        preset.start_layer = v;
    }
    if let Some(v) = layer("end_layer")? {
        preset.end_layer = v;
    }
    if let Some(v) = length("via_diameter")? {
        preset.via_size = v;
    }
    if let Some(v) = length("via_hole")? {
        preset.via_drill = v;
    }
    if let Some(v) = flag("use_netclass_values")? {
        preset.use_netclass = v;
    }
    if let Some(v) = flag("copper_filled")? {
        preset.filled = v;
    }
    if let Some(v) = flag("capped")? {
        preset.capped = v;
    }
    if let Some(v) = length("pitch")? {
        preset.pitch = v;
    }
    Ok(())
}

/// `DIALOG_MICROVIA_STACK::TransferDataFromWindow`: the checks, then what the dialog stores.
fn edited(doc: &Document, mut preset: Preset) -> Result<Preset, ApiError> {
    let name = preset.name.clone();
    let layers = Some((preset.start_layer, preset.end_layer));
    let error = if preset.use_netclass {
        via_parameter_error(&doc.board, None, None, layers)
    } else {
        via_parameter_error(
            &doc.board,
            Some(preset.via_size),
            Some(preset.via_drill),
            layers,
        )
    };
    if let Some((_, message)) = error {
        return Err(invalid(format!("{name}: {message}")));
    }
    let max_pitch = mm_to_iu(MAX_MICROVIA_STACK_PITCH_MM);
    if preset.staggered {
        if preset.pitch <= 0 {
            return Err(invalid(format!(
                "{name}: Staggered stacks need a pitch greater than zero."
            )));
        }
        if preset.pitch > max_pitch {
            // `MessageTextFromValue` in millimetres: four decimals and the unit.
            return Err(invalid(format!(
                "{name}: The pitch must be {:.4} mm or less.",
                iu_to_mm(max_pitch)
            )));
        }
    } else if !(0..=max_pitch).contains(&preset.pitch) {
        return Err(invalid(format!(
            "{name}: a stacked stack's pitch must be between 0 and {MAX_MICROVIA_STACK_PITCH_MM} mm"
        )));
    }
    if preset.use_netclass {
        preset.via_size = 0;
        preset.via_drill = 0;
    }
    // Stacked stacks land on filled copper, so fill is forced on.
    if !preset.staggered {
        preset.filled = true;
    }
    Ok(preset)
}

impl SetupPage for MicroviaStacks {
    const NAME: &'static str = NAME;

    /// `TransferDataToWindow`.
    fn get(doc: &Document) -> Value {
        let rows: Vec<Value> = presets_of(doc.project().settings())
            .iter()
            .map(Preset::row)
            .collect();
        json!({ PRESETS: rows })
    }

    /// The panel's adds, renames and edits, then `TransferDataFromWindow`.
    fn stage(doc: &Document, fields: &Value) -> Result<StagedSetup, ApiError> {
        let fields = fields_of(NAME, fields, &[PRESETS])?;
        let Some(rows) = fields.get(PRESETS) else {
            return Ok(StagedSetup::default());
        };
        let rows = rows.as_array().ok_or_else(|| {
            invalid(format!(
                "{PRESETS} is a list of rows, each an object of its fields ({})",
                CELLS.join(", ")
            ))
        })?;
        let before = presets_of(doc.project().settings());
        let mut after: Vec<Preset> = Vec::new();
        for (n, row) in rows.iter().enumerate() {
            let row = row.as_object().ok_or_else(|| {
                invalid(format!("{PRESETS}[{n}] must be an object of its fields"))
            })?;
            if let Some(key) = row.keys().find(|k| !CELLS.contains(&k.as_str())) {
                return Err(invalid(format!(
                    "{PRESETS}[{n}] has no field {key:?}; its fields are {}",
                    CELLS.join(", ")
                )));
            }
            let name = row
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid(format!("{PRESETS}[{n}] needs its name, as text")))?
                .trim();
            if name.is_empty() {
                return Err(invalid(format!("{PRESETS}[{n}]: a preset needs a name")));
            }
            // `nameIsFree`.
            if after.iter().any(|p| same_name(&p.name, name)) {
                return Err(invalid(format!(
                    "A preset named \"{name}\" already exists."
                )));
            }
            let stored = before.iter().find(|p| p.name == name);
            let mut preset = stored.cloned().unwrap_or_else(|| Preset::new(name));
            apply(&mut preset, n, row)?;
            if stored != Some(&preset) {
                preset = edited(doc, preset)?;
            }
            after.push(preset);
        }
        if after == before {
            return Ok(StagedSetup::default());
        }
        let mut tree = doc.project().settings().clone();
        object_at(&mut tree, &["board", "design_settings"]).insert(
            "via_stack_presets".into(),
            Value::Array(after.iter().map(Preset::stored).collect()),
        );
        Ok(StagedSetup {
            project: Some(tree),
            ..StagedSetup::default()
        })
    }
}
