// Ported from KiCad: pcbnew/board_stackup_manager/panel_board_stackup.cpp (PANEL_SETUP_BOARD_STACKUP::synchronizeWithBoard, lazyBuildRowUI, computeBoardThickness, transferDataFromUIToStackup, TransferDataFromWindow, onAddDielectricLayer, onRemoveDielectricLayer), pcbnew/board_stackup_manager/panel_board_stackup_base.cpp (the labels), pcbnew/board_stackup_manager/board_stackup.cpp (BOARD_STACKUP_ITEM::FormatDielectricLayerName), pcbnew/dialogs/dialog_board_setup.cpp (the pages Physical Stackup builds with it) @ 97647cd
// Deliberate differences: the copper layer count, which KiCad sets on this page, is a field of `board_editor_layers` (as KiCad has that panel apply it). The grid is matched by layer: a row names its layer as the page shows it ("F.Cu", "Dielectric 1", canonical names where KiCad shows the board's own) and gives any of its cells; rows left out keep their values. A dielectric row's cells are its first sub-layer's, and `sublayers` lists the others, given whole, where KiCad adds and removes them one at a time ("Add Dielectric Layer...", "Remove Dielectric Layer..."); a sub-layer's cells left out take those of the stored sub-layer in its place, or a new one's. The lock column, which has an icon for a label, is `locked`; "Spec Freq" is `spec_freq` in hertz, where the page takes a number and a unit. A colour is one of the panel's choices by name, or a colour of one's own as `#RRGGBB` or `#RRGGBBAA`, where the panel opens a colour picker; anything else is refused. The material's "..." list of known materials, which also fills Epsilon R and the loss tangent, isn't offered: the material is the text box's text. Only the cells given are checked: a stored value the panel would refuse doesn't block a change. A read-only cell (`type` of a layer that isn't a dielectric, `board_thickness`) may be given only as it is. The board thickness is the sum of the layers', as the page shows it, and the change stores it on the board as the page does. Setting the page stores every row as the page's controls give it back, as KiCad's OK does; a change that leaves the board as it was makes no revision, but a board with no stackup gets one, as the page gives it. The Board Finish page that KiCad builds with this one stores its copper finish through its choice, a finish not in KiCad's list becoming "User defined"; the layers page it builds stores nothing new.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Board Setup > Board Stackup > Physical Stackup: the board's stackup, from the top silkscreen
//! down to the bottom one, and the board thickness it sums to.

use lf_board::board_stackup::{
    BoardStackupItem, BoardStackupItemType, DielectricModel, DielectricPrms, KEY_CORE, KEY_PREPREG,
    NOT_SPECIFIED, is_prm_specified, standard_colors, user_color,
};
use lf_board::{Board, LayerSet, PcbLayerId};
use lf_geom::iu_to_mm;
use serde_json::{Map, Value, json};

use super::{SetupPage, StagedSetup, fields_of, length_cell};
use crate::document::Document;
use crate::error::ApiError;

/// The page.
pub struct PhysicalStackup;

const NAME: &str = "physical_stackup";

/// The grid.
const LAYERS: &str = "layers";

/// The dielectric type choice: core, prepreg.
const DIELECTRIC_TYPES: &[&str] = &["Core", "PrePreg"];

/// `m_dielecticModelChoices`.
const MODELS: &[&str] = &["Constant", "Djordjevic-Sarkar"];

/// A sub-layer's cells, a dielectric's extra rows.
const SUB_CELLS: &[&str] = &[
    "material",
    "thickness",
    "locked",
    "color",
    "epsilon_r",
    "loss_tan",
    "spec_freq",
    "dielectric_model",
];

fn invalid(message: impl std::fmt::Display) -> ApiError {
    ApiError::invalid(format!("{NAME}: {message}"))
}

/// The name the page shows in a row's Layer column.
fn layer_name(item: &BoardStackupItem) -> String {
    if item.type_ == BoardStackupItemType::Dielectric {
        format!("Dielectric {}", item.dielectric_layer_id)
    } else {
        item.layer_id.name()
    }
}

/// The text in a row's Type column.
fn type_name(item: &BoardStackupItem) -> String {
    match item.type_ {
        BoardStackupItemType::Dielectric => {
            DIELECTRIC_TYPES[usize::from(item.type_name != KEY_CORE)].to_string()
        }
        BoardStackupItemType::Copper => "Copper".to_string(),
        _ => item.type_name.clone(),
    }
}

/// The cells of sub-layer `sub` of `item` that the page shows.
fn cells(item: &BoardStackupItem, sub: usize, out: &mut Map<String, Value>) {
    if item.is_material_editable() {
        out.insert("material".into(), json!(item.material(sub)));
    }
    if item.is_thickness_editable() {
        out.insert("thickness".into(), json!(iu_to_mm(item.thickness(sub))));
        if item.type_ == BoardStackupItemType::Dielectric {
            out.insert("locked".into(), json!(item.is_thickness_locked(sub)));
        }
    }
    if item.is_color_editable() {
        out.insert("color".into(), json!(item.color(sub)));
    }
    if item.has_epsilon_r_value() {
        out.insert("epsilon_r".into(), json!(item.epsilon_r(sub)));
    }
    if item.has_loss_tangent_value() {
        out.insert("loss_tan".into(), json!(item.loss_tangent(sub)));
    }
    if item.has_spec_freq_value() {
        out.insert("spec_freq".into(), json!(item.spec_freq(sub)));
        let model = item.dielectric_model(sub) == DielectricModel::DjordjevicSarkar;
        out.insert("dielectric_model".into(), json!(MODELS[usize::from(model)]));
    }
}

/// A row of the grid.
fn row(item: &BoardStackupItem) -> Value {
    let mut out = Map::new();
    out.insert("layer".into(), json!(layer_name(item)));
    out.insert("type".into(), json!(type_name(item)));
    cells(item, 0, &mut out);
    if item.type_ == BoardStackupItemType::Dielectric {
        let subs: Vec<Value> = (1..item.sublayers_count())
            .map(|sub| {
                let mut cells_out = Map::new();
                cells(item, sub, &mut cells_out);
                Value::Object(cells_out)
            })
            .collect();
        out.insert("sublayers".into(), Value::Array(subs));
    }
    Value::Object(out)
}

/// The page's rows, as its controls show them.
fn rows(doc: &Document) -> Vec<BoardStackupItem> {
    let board = &doc.board;
    board
        .design_settings
        .stackup
        .page_rows(&board.layers)
        .into_iter()
        .map(|mut item| {
            item.through_page_controls();
            item
        })
        .collect()
}

/// The page's fields, for the rows as its controls show them.
fn page_fields(rows: &[BoardStackupItem], impedance_controlled: bool) -> Value {
    json!({
        "impedance_controlled": impedance_controlled,
        "board_thickness": iu_to_mm(thickness(rows)),
        LAYERS: rows.iter().map(row).collect::<Vec<_>>(),
    })
}

/// A cell's value laid over `item`'s thickness and its lock.
fn overlay_thickness(item: &mut BoardStackupItem, sub: usize, cells: &Value) {
    if let Some(mm) = cells.get("thickness").and_then(Value::as_f64) {
        item.set_thickness((mm * 1_000_000.0).round() as i32, sub);
    }
    if let Some(locked) = cells.get("locked").and_then(Value::as_bool) {
        item.set_thickness_locked(locked, sub);
    }
}

/// The page's fields as its "Copper layers:" leaves them when the board's layers go from
/// those named in `old` to those in `new`, before anything is set on the board
/// ([`BoardStackup::after_copper_count_change`]). `edited` holds rows as the dialog shows
/// them; only what decides the spread of the thickness is read from them (each row's
/// thickness, its lock and its sub-layers), and a layer without a row keeps the board's.
pub fn rows_for_layers(board: &Board, old: &[&str], new: &[&str], edited: &[Value]) -> Value {
    let table = |names: &[&str]| {
        let ids: Vec<PcbLayerId> = names
            .iter()
            .filter_map(|n| PcbLayerId::from_name(n))
            .collect();
        let mut table = board.layers.clone();
        table.set_enabled_layers(LayerSet::from_layers(&ids));
        table
    };
    let (old, new) = (table(old), table(new));
    let mut stackup = board.design_settings.stackup.clone();
    if !edited.is_empty() {
        let row_of = |item: &BoardStackupItem| {
            let name = layer_name(item);
            edited
                .iter()
                .find(|r| r.get("layer").and_then(Value::as_str) == Some(name.as_str()))
        };
        let mut items = stackup.page_rows(&old);
        for item in stackup.page_rows(&new) {
            let name = layer_name(&item);
            if row_of(&item).is_some() && !items.iter().any(|i| layer_name(i) == name) {
                items.push(item);
            }
        }
        for item in &mut items {
            let Some(given) = row_of(item) else { continue };
            if let Some(subs) = given.get("sublayers").and_then(Value::as_array) {
                item.dielectric_prms_list
                    .resize(subs.len() + 1, DielectricPrms::default());
                for (n, sub) in subs.iter().enumerate() {
                    overlay_thickness(item, n + 1, sub);
                }
            }
            overlay_thickness(item, 0, given);
        }
        stackup.items = items;
    }
    let rows = stackup.after_copper_count_change(&old, &new);
    page_fields(&rows, stackup.has_dielectric_constraints)
}

/// `computeBoardThickness`: the thickness of every row that has one.
fn thickness(rows: &[BoardStackupItem]) -> i32 {
    rows.iter()
        .filter(|i| i.is_thickness_editable())
        .flat_map(|i| (0..i.sublayers_count()).map(move |sub| i.thickness(sub)))
        .fold(0i32, i32::wrapping_add)
}

/// The messages `transferDataFromUIToStackup` collects, joined as it joins them.
#[derive(Default)]
struct Errors(String);

impl Errors {
    /// Epsilon R's message, which KiCad appends with no line break.
    fn epsilon(&mut self) {
        self.0.push_str(
            "Incorrect value for Epsilon R (Epsilon R must be positive or null if not used)",
        );
    }

    fn line(&mut self, message: &str) {
        if !self.0.is_empty() {
            self.0.push('\n');
        }
        self.0.push_str(message);
    }
}

/// One sub-layer's given cells laid over `item`'s sub-layer `sub`, in the order the panel reads
/// them: Epsilon R, the loss tangent, the frequency and model, the material, the thickness and
/// its lock, the colour. A value the panel would refuse adds its message to `errors`.
fn apply_cells(
    item: &mut BoardStackupItem,
    sub: usize,
    at: &str,
    given: &Map<String, Value>,
    errors: &mut Errors,
) -> Result<(), ApiError> {
    let shown = {
        let mut m = Map::new();
        cells(item, sub, &mut m);
        m
    };
    for key in given.keys() {
        if SUB_CELLS.contains(&key.as_str()) && !shown.contains_key(key) {
            return Err(invalid(format!("{at} has no {key}")));
        }
    }
    let number = |key: &str| -> Result<Option<f64>, ApiError> {
        given
            .get(key)
            .map(|v| {
                v.as_f64()
                    .filter(|f| f.is_finite())
                    .ok_or_else(|| invalid(format!("{at}: {key} must be a number")))
            })
            .transpose()
    };
    if let Some(v) = number("epsilon_r")? {
        if v >= 0.0 {
            item.set_epsilon_r(v, sub);
        } else {
            errors.epsilon();
        }
    }
    if let Some(v) = number("loss_tan")? {
        if v >= 0.0 {
            item.set_loss_tangent(v, sub);
        } else {
            errors
                .line("Incorrect value for Loss tg (Loss tg must be positive or null if not used)");
        }
    }
    if let Some(model) = given.get("dielectric_model") {
        let at_model = MODELS
            .iter()
            .position(|m| Some(*m) == model.as_str())
            .ok_or_else(|| {
                invalid(format!(
                    "{at}: dielectric_model must be one of {}",
                    MODELS.join(", ")
                ))
            })?;
        let model = if at_model == 1 {
            DielectricModel::DjordjevicSarkar
        } else {
            DielectricModel::Constant
        };
        item.set_dielectric_model(model, sub);
    }
    if let Some(v) = number("spec_freq")? {
        if v >= 0.0 {
            item.set_spec_freq(v, sub);
        } else {
            errors.line(
                "Incorrect value for specified frequency (must be positive or null if not used)",
            );
        }
    }
    if let Some(material) = given.get("material") {
        let material = material
            .as_str()
            .ok_or_else(|| invalid(format!("{at}: material must be text")))?;
        // The keyword, not its translation, for a material that isn't specified.
        let material = if is_prm_specified(material) {
            material
        } else {
            NOT_SPECIFIED
        };
        item.set_material(material, sub);
    }
    if let Some(cell) = given.get("thickness") {
        let t = length_cell(NAME, &format!("{at}: thickness"), cell)?
            .ok_or_else(|| invalid(format!("{at}: thickness must be millimetres")))?;
        item.set_thickness(t, sub);
        if t < 0 {
            errors.line("A layer thickness is < 0. Fix it");
        }
    }
    if let Some(locked) = given.get("locked") {
        let locked = locked
            .as_bool()
            .ok_or_else(|| invalid(format!("{at}: locked must be true or false")))?;
        item.set_thickness_locked(locked, sub);
    }
    if let Some(color) = given.get("color") {
        let choices = standard_colors(item.type_);
        let named = &choices[..choices.len() - 1];
        let color = color.as_str().unwrap_or_default();
        let stored = if let Some(name) = named.iter().find(|c| **c == color) {
            (*name).to_string()
        } else if let Some(hex) = user_color(color) {
            hex
        } else {
            return Err(invalid(format!(
                "{at}: color must be one of {}, or a colour of your own as #RRGGBB or \
                 #RRGGBBAA",
                named.join(", ")
            )));
        };
        item.set_color(&stored, sub);
    }
    Ok(())
}

/// A row of the grid as given, laid over `item`.
fn apply_row(
    item: &mut BoardStackupItem,
    given: &Map<String, Value>,
    errors: &mut Errors,
) -> Result<(), ApiError> {
    let at = layer_name(item);
    let dielectric = item.type_ == BoardStackupItemType::Dielectric;
    for key in given.keys() {
        let known = key == "layer"
            || key == "type"
            || (key == "sublayers" && dielectric)
            || SUB_CELLS.contains(&key.as_str());
        if !known {
            return Err(invalid(format!("{at} has no {key}")));
        }
    }
    if let Some(t) = given.get("type") {
        if dielectric {
            let at_type = DIELECTRIC_TYPES
                .iter()
                .position(|d| Some(*d) == t.as_str())
                .ok_or_else(|| {
                    invalid(format!(
                        "{at}: type must be one of {}",
                        DIELECTRIC_TYPES.join(", ")
                    ))
                })?;
            item.type_name = if at_type == 0 { KEY_CORE } else { KEY_PREPREG }.to_string();
        } else if t.as_str() != Some(type_name(item).as_str()) {
            return Err(invalid(format!(
                "{at}: type is {:?}, which only a dielectric's can change",
                type_name(item)
            )));
        }
    }
    apply_cells(item, 0, &at, given, errors)?;
    if let Some(subs) = given.get("sublayers") {
        let subs = subs
            .as_array()
            .ok_or_else(|| invalid(format!("{at}: sublayers must be a list of sub-layers")))?;
        // A new sub-layer is `AddDielectricPrms`'s, as the page shows it.
        let mut fresh = item.clone();
        fresh.dielectric_prms_list = vec![DielectricPrms::default()];
        fresh.through_page_controls();
        let fresh = fresh.dielectric_prms_list.remove(0);
        item.dielectric_prms_list
            .resize(subs.len() + 1, fresh.clone());
        for (n, sub) in subs.iter().enumerate() {
            let sub_at = format!("{at} sublayers[{n}]");
            let sub = sub
                .as_object()
                .ok_or_else(|| invalid(format!("{sub_at} must be an object of its cells")))?;
            if let Some(key) = sub.keys().find(|k| !SUB_CELLS.contains(&k.as_str())) {
                return Err(invalid(format!("{sub_at} has no {key}")));
            }
            apply_cells(item, n + 1, &sub_at, sub, errors)?;
        }
    }
    Ok(())
}

impl SetupPage for PhysicalStackup {
    const NAME: &'static str = NAME;

    /// `synchronizeWithBoard( true )` and `computeBoardThickness`.
    fn get(doc: &Document) -> Value {
        page_fields(
            &rows(doc),
            doc.board.design_settings.stackup.has_dielectric_constraints,
        )
    }

    /// `transferDataFromUIToStackup`, then `TransferDataFromWindow`.
    fn stage(doc: &Document, fields: &Value) -> Result<StagedSetup, ApiError> {
        let fields = fields_of(
            NAME,
            fields,
            &["impedance_controlled", "board_thickness", LAYERS],
        )?;
        let mut rows = rows(doc);
        let thickness_before = iu_to_mm(thickness(&rows));
        let stackup = &doc.board.design_settings.stackup;
        let impedance_controlled = match fields.get("impedance_controlled") {
            Some(v) => v
                .as_bool()
                .ok_or_else(|| invalid("impedance_controlled must be true or false"))?,
            None => stackup.has_dielectric_constraints,
        };

        if let Some(given) = fields.get(LAYERS) {
            let given = given
                .as_array()
                .ok_or_else(|| invalid("layers must be a list of rows, each naming its layer"))?;
            let mut by_row: Vec<Option<&Map<String, Value>>> = vec![None; rows.len()];
            for entry in given {
                let entry = entry
                    .as_object()
                    .ok_or_else(|| invalid("each row of layers must be an object"))?;
                let layer = entry.get("layer").and_then(Value::as_str).ok_or_else(|| {
                    invalid("each row of layers names its layer, as the page shows it")
                })?;
                let at = rows
                    .iter()
                    .position(|r| layer_name(r) == layer)
                    .ok_or_else(|| {
                        let names: Vec<String> = rows.iter().map(layer_name).collect();
                        invalid(format!(
                            "the page has no row {layer:?}; its rows are {}",
                            names.join(", ")
                        ))
                    })?;
                if by_row[at].replace(entry).is_some() {
                    return Err(invalid(format!("{layer} is given twice")));
                }
            }
            let mut errors = Errors::default();
            for (item, given) in rows.iter_mut().zip(by_row) {
                if let Some(given) = given {
                    apply_row(item, given, &mut errors)?;
                }
            }
            if !errors.0.is_empty() {
                return Err(invalid(errors.0));
            }
        }

        // Read-only: the page read gives the sum before the change, and a caller that adds
        // up the new layers gives the sum after it; either is taken.
        if let Some(t) = fields.get("board_thickness") {
            let given = t.as_f64();
            if given != Some(thickness_before) && given != Some(iu_to_mm(thickness(&rows))) {
                return Err(invalid(
                    "board_thickness is read-only: it is the sum of the layers' thicknesses",
                ));
            }
        }
        let before = doc.board.setup();
        let mut after = before.clone();
        after
            .design_settings
            .store_physical_stackup(rows, impedance_controlled);
        if after == before {
            return Ok(StagedSetup::default());
        }
        Ok(StagedSetup {
            board: Some(after),
            ..StagedSetup::default()
        })
    }
}

/// Physical Stackup's OK for a board whose page nobody edited: what Board Finish stores with
/// it, as KiCad builds the two pages together.
pub(super) fn store_unedited(doc: &Document, after: &mut lf_board::BoardSetup) {
    let impedance_controlled = after.design_settings.stackup.has_dielectric_constraints;
    after
        .design_settings
        .store_physical_stackup(rows(doc), impedance_controlled);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dielectric_s_name_is_its_number() {
        let mut item = BoardStackupItem::new(BoardStackupItemType::Dielectric);
        item.dielectric_layer_id = 3;
        assert_eq!(layer_name(&item), "Dielectric 3");
        item.type_name = "laminate".into();
        assert_eq!(type_name(&item), "PrePreg");
        let mut cu = BoardStackupItem::new(BoardStackupItemType::Copper);
        cu.layer_id = PcbLayerId::IN1_CU;
        assert_eq!(layer_name(&cu), "In1.Cu");
    }
}
