// Ported from KiCad: pcbnew/dialogs/panel_setup_layers.cpp (PANEL_SETUP_LAYERS::initialize_layers_controls, append_user_layer, TransferDataToWindow, showLayerTypes, TransferDataFromWindow, transferDataFromWindow, testLayerNames, getRemovedLayersWithItems, addUserDefinedLayer, mandatoryLayerCbSetup), common/layer_id.cpp (ForbiddenLayerNameChars, LayerNameError), pcbnew/board.cpp (BOARD::HasItemsOnLayer, RemoveAllItemsOnLayer), pcbnew/pcb_shape.cpp (PCB_SHAPE::SetLayerSet), pcbnew/pcb_track.cpp (PCB_TRACK::SetLayerSet), pcbnew/board_stackup_manager/panel_board_stackup.cpp (onCopperLayersSelCount, TransferDataFromWindow: the stackup and board thickness a new copper count stores), pcbnew/board_stackup_manager/panel_board_stackup_base.cpp ("Copper layers:"), pcbnew/dialogs/dialog_board_setup.cpp (onPageChanged: the Zones page made when the Physical Stackup page opens), pcbnew/dialogs/panel_setup_zone_hatch_offsets.cpp (loadHatchOffsets, TransferDataFromWindow) @ 97647cd
// Deliberate differences: the copper layer count is a field of this page, `copper_layers`, where KiCad sets it on the Physical Stackup page and has this panel apply it (as its own comment says), and `user_defined_layers` sets the user-defined layers as `BOARD::SetUserDefinedLayerCount` does, where the panel adds them one at a time ("Add User Defined Layer..."). The layer grid is matched by layer: a row names its layer and gives any of `name`, `type` and `enabled`, rows left out keep their values, and a user-defined layer the board lacks is added by a row that enables it. A row the panel doesn't show (an inner layer beyond the count, Rescue) is refused, as is disabling a layer whose check box KiCad disables. Names are checked for the layers enabled after the change. Removing a layer with items goes ahead without KiCad's confirmations, and the result lists what went; it is one commit, so the undo brings it back, where KiCad clears its undo history. A new copper count changes the stackup as the Physical Stackup page does when its count changes, for a board with no stackup too, which gets one, and stores a zone hatch offset row for each copper layer the board had, as the Zones page the dialog makes beside it does at OK; a change that keeps the copper count leaves the stackup alone, as a dialog that never shows that page does. KiCad's API (`SetBoardEnabledLayers`) changes no stackup. A group whose members all go stays (empty), where KiCad deletes it when it is collected before them; KiCad's save drops an empty group either way.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Board Setup > Board Stackup > Board Editor Layers: which layers the board has, their names
//! and types, and the number of copper layers.

use lf_board::{
    Board, BoardChild, BoardItem, BoardSetup, ItemId, LayerSet, LayerTable, LayerType, PcbLayerId,
    ViaType,
};
use lf_commit::{Change, Commit};
use serde_json::{Map, Value, json};

use super::{SetupPage, StagedSetup, fields_of};
use crate::document::Document;
use crate::error::ApiError;

/// The page.
pub struct BoardEditorLayers;

const NAME: &str = "board_editor_layers";

/// The technical layers the panel lists before the copper layers, in its order
/// (`initialize_front_tech_layers`).
const FRONT_TECH: [PcbLayerId; 6] = [
    PcbLayerId::F_CRTYD,
    PcbLayerId::F_FAB,
    PcbLayerId::F_ADHES,
    PcbLayerId::F_PASTE,
    PcbLayerId::F_SILKS,
    PcbLayerId::F_MASK,
];

/// The layers it lists after them, before the user-defined ones (`initialize_back_tech_layers`).
const BACK_TECH: [PcbLayerId; 12] = [
    PcbLayerId::B_MASK,
    PcbLayerId::B_SILKS,
    PcbLayerId::B_PASTE,
    PcbLayerId::B_ADHES,
    PcbLayerId::B_FAB,
    PcbLayerId::B_CRTYD,
    PcbLayerId::EDGE_CUTS,
    PcbLayerId::MARGIN,
    PcbLayerId::ECO1_USER,
    PcbLayerId::ECO2_USER,
    PcbLayerId::CMTS_USER,
    PcbLayerId::DWGS_USER,
];

/// The technical layers whose check box is always ticked and disabled (`mandatoryLayerCbSetup`).
const MANDATORY: [PcbLayerId; 4] = [
    PcbLayerId::F_CRTYD,
    PcbLayerId::B_CRTYD,
    PcbLayerId::EDGE_CUTS,
    PcbLayerId::MARGIN,
];

/// The choices of a copper layer's type, by index.
const COPPER_TYPES: [&str; 4] = ["signal", "power plane", "mixed", "jumper"];

/// The choices of a user-defined layer's type, by index.
const USER_TYPES: [&str; 3] = ["Auxiliary", "Off-board, front", "Off-board, back"];

/// The most user-defined layers a board has: User.1 to User.45.
const MAX_USER_LAYERS: usize = 45;

/// What kind of row a layer is in the panel.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A technical or fixed user layer: a check box and a name, no type.
    Tech,
    /// A copper layer: a type among [`COPPER_TYPES`].
    Copper,
    /// A user-defined layer: a type among [`USER_TYPES`].
    User,
}

fn kind_of(layer: PcbLayerId) -> Option<Kind> {
    if layer.is_copper() {
        Some(Kind::Copper)
    } else if LayerSet::user_defined_layers_mask(MAX_USER_LAYERS).contains(layer) {
        Some(Kind::User)
    } else if FRONT_TECH.contains(&layer) || BACK_TECH.contains(&layer) {
        Some(Kind::Tech)
    } else {
        None
    }
}

/// The choice `showLayerTypes` selects for a copper layer of type `t`.
fn copper_choice(t: LayerType) -> usize {
    match t {
        LayerType::Power => 1,
        LayerType::Mixed => 2,
        LayerType::Jumper => 3,
        _ => 0,
    }
}

/// The choice `showLayerTypes` selects for a user-defined layer of type `t`.
fn user_choice(t: LayerType) -> usize {
    match t {
        LayerType::Front => 1,
        LayerType::Back => 2,
        _ => 0,
    }
}

/// The layers the panel shows for `enabled`, in its order: the front technical layers, the
/// copper stack, the back technical and fixed user layers, then the enabled user-defined layers.
fn panel_rows(enabled: LayerSet) -> Vec<PcbLayerId> {
    let mut rows: Vec<PcbLayerId> = FRONT_TECH.to_vec();
    let copper = LayerSet(enabled.0 & LayerSet::all_cu_mask().0);
    rows.extend(cu_stack(copper));
    rows.extend(BACK_TECH);
    rows.extend(LayerSet(enabled.0 & LayerSet::user_defined_layers_mask(MAX_USER_LAYERS).0).seq());
    rows
}

/// `LSET::CuStack` of a set: F.Cu, the inner layers in order, B.Cu.
fn cu_stack(set: LayerSet) -> Vec<PcbLayerId> {
    let mut stack = Vec::new();
    if set.contains(PcbLayerId::F_CU) {
        stack.push(PcbLayerId::F_CU);
    }
    stack.extend(
        set.seq()
            .into_iter()
            .filter(|l| l.is_copper() && *l >= PcbLayerId::IN1_CU),
    );
    if set.contains(PcbLayerId::B_CU) {
        stack.push(PcbLayerId::B_CU);
    }
    stack
}

impl SetupPage for BoardEditorLayers {
    const NAME: &'static str = NAME;

    /// `TransferDataToWindow`, with the copper count the Physical Stackup page shows.
    fn get(doc: &Document) -> Value {
        let table = &doc.board.layers;
        let mut enabled = table.enabled_layers();
        // Rescue may be enabled, but isn't shown.
        enabled.0 &= !LayerSet::from_layers(&[PcbLayerId::RESCUE]).0;
        let rows: Vec<Value> = panel_rows(enabled)
            .into_iter()
            .map(|layer| {
                let mut row = Map::new();
                row.insert("layer".into(), json!(layer.name()));
                row.insert("name".into(), json!(table.layer_name(layer)));
                match kind_of(layer) {
                    Some(Kind::Copper) => {
                        let t = COPPER_TYPES[copper_choice(table.layer_type(layer))];
                        row.insert("type".into(), json!(t));
                    }
                    Some(Kind::User) => {
                        let t = USER_TYPES[user_choice(table.layer_type(layer))];
                        row.insert("type".into(), json!(t));
                    }
                    _ => {}
                }
                row.insert("enabled".into(), json!(enabled.contains(layer)));
                Value::Object(row)
            })
            .collect();
        json!({
            "copper_layers": table.copper_layer_count(),
            "user_defined_layers": table.user_defined_layer_count(),
            "layers": rows,
        })
    }

    /// `TransferDataFromWindow`: the names checked, the items on removed layers removed, then
    /// the layers, names and types set.
    fn stage(doc: &Document, fields: &Value) -> Result<StagedSetup, ApiError> {
        let fields = fields_of(
            NAME,
            fields,
            &["copper_layers", "user_defined_layers", "layers"],
        )?;
        let board = &doc.board;
        let table = &board.layers;
        let mut ui = Ui::of(table);

        if let Some(v) = fields.get("copper_layers") {
            let count = v
                .as_u64()
                .filter(|n| (2..=32).contains(n) && n % 2 == 0)
                .ok_or_else(|| {
                    invalid("copper_layers must be an even number of copper layers, 2 to 32")
                })?;
            ui.enabled = LayerSet(
                (ui.enabled.0 & !LayerSet::all_cu_mask().0)
                    | LayerSet::all_cu_mask_of(count as usize).0,
            );
        }
        if let Some(v) = fields.get("user_defined_layers") {
            let count = v
                .as_u64()
                .filter(|n| *n <= MAX_USER_LAYERS as u64)
                .ok_or_else(|| {
                    invalid(format!(
                        "user_defined_layers must be a number of user-defined layers, 0 to \
                         {MAX_USER_LAYERS}"
                    ))
                })?;
            // The page reads the number of user layers the board has, which may leave gaps
            // (User.3 and User.5 are two), so the count it read changes nothing and the rows
            // decide. Another count gives the board User.1 to User.N.
            if count as usize != table.user_defined_layer_count() {
                let all = LayerSet::user_defined_layers_mask(MAX_USER_LAYERS);
                ui.enabled = LayerSet(
                    (ui.enabled.0 & !all.0) | LayerSet::user_defined_layers_mask(count as usize).0,
                );
            }
        }
        if let Some(grid) = fields.get("layers") {
            ui.take_grid(grid)?;
        }
        ui.test_layer_names()?;

        let mut staged = StagedSetup::default();
        let old = table.enabled_layers();
        let new = ui.enabled;
        if new != old {
            staged.changes = removal_changes(board, old, new)?;
        }

        let mut after = board.setup();
        transfer(&mut after, &ui, old, new);
        // A new copper count goes through the Physical Stackup page, which stores its stackup
        // and the board thickness that gives.
        if after.layers.copper_layer_count() != table.copper_layer_count() {
            let rows = board
                .design_settings
                .stackup
                .after_copper_count_change(table, &after.layers);
            let bds = &mut after.design_settings;
            let impedance_controlled = bds.stackup.has_dielectric_constraints;
            bds.store_physical_stackup(rows, impedance_controlled);
            // Opening the Physical Stackup page makes the dialog's Zones page, whose hatch
            // offset grid lists the copper layers the board has then, and OK stores a row for
            // each (`PANEL_SETUP_ZONE_HATCH_OFFSETS::TransferDataFromWindow`).
            for layer in LayerSet::all_cu_mask_of(table.copper_layer_count()).seq() {
                bds.zone_layer_properties.entry(layer).or_default();
            }
        }
        if after != board.setup() {
            staged.board = Some(after);
        }
        Ok(staged)
    }
}

fn invalid(message: impl std::fmt::Display) -> ApiError {
    ApiError::invalid(format!("{NAME}: {message}"))
}

/// The panel's controls: which layers are ticked, and the name and type choice of each layer
/// the call gives.
struct Ui<'a> {
    table: &'a LayerTable,
    /// `GetUILayerMask`.
    enabled: LayerSet,
    names: std::collections::BTreeMap<PcbLayerId, String>,
    choices: std::collections::BTreeMap<PcbLayerId, usize>,
}

impl<'a> Ui<'a> {
    /// The controls as `TransferDataToWindow` fills them.
    fn of(table: &'a LayerTable) -> Ui<'a> {
        let mut enabled = table.enabled_layers();
        enabled.0 &= !LayerSet::from_layers(&[PcbLayerId::RESCUE]).0;
        Ui {
            table,
            enabled,
            names: Default::default(),
            choices: Default::default(),
        }
    }

    /// The name in `layer`'s text box: the one given, else the board's name for it (the
    /// standard name for a layer the board lacks, as a new row shows).
    fn name(&self, layer: PcbLayerId) -> String {
        self.names
            .get(&layer)
            .cloned()
            .unwrap_or_else(|| self.table.layer_name(layer))
    }

    /// The selected choice of `layer`'s type.
    fn choice(&self, layer: PcbLayerId, kind: Kind) -> usize {
        self.choices.get(&layer).copied().unwrap_or_else(|| {
            let t = self.table.layer_type(layer);
            match kind {
                Kind::User => user_choice(t),
                _ => copper_choice(t),
            }
        })
    }

    /// Takes the rows of the `layers` grid.
    fn take_grid(&mut self, grid: &Value) -> Result<(), ApiError> {
        let rows = grid.as_array().ok_or_else(|| {
            invalid(
                "layers is a list of {\"layer\": ..., \"name\": ..., \"type\": ..., \
                 \"enabled\": ...}, by layer",
            )
        })?;
        let mut seen = LayerSet::new();
        for (i, row) in rows.iter().enumerate() {
            let row = row
                .as_object()
                .ok_or_else(|| invalid(format!("layers[{i}] must be an object")))?;
            if let Some(key) = row
                .keys()
                .find(|k| !["layer", "name", "type", "enabled"].contains(&k.as_str()))
            {
                return Err(invalid(format!(
                    "layers[{i}] has no field {key:?}; a row's fields are layer, name, type, \
                     enabled"
                )));
            }
            let name = row
                .get("layer")
                .and_then(Value::as_str)
                .ok_or_else(|| invalid(format!("layers[{i}] needs its layer, by name")))?;
            let layer = PcbLayerId::from_name(name).filter(|l| kind_of(*l).is_some());
            let Some(layer) = layer else {
                return Err(invalid(format!(
                    "layers[{i}]: the panel has no layer {name:?}"
                )));
            };
            let kind = kind_of(layer).unwrap_or(Kind::Tech);
            if seen.contains(layer) {
                return Err(invalid(format!("layers[{i}]: {name} is given twice")));
            }
            seen.set(layer);
            if kind == Kind::Copper && !self.enabled.contains(layer) {
                return Err(invalid(format!(
                    "{name} isn't on a board of {} copper layers",
                    LayerSet(self.enabled.0 & LayerSet::all_cu_mask().0).count()
                )));
            }
            if let Some(v) = row.get("enabled") {
                let on = v
                    .as_bool()
                    .ok_or_else(|| invalid(format!("{name}: enabled must be true or false")))?;
                if !on && MANDATORY.contains(&layer) {
                    return Err(invalid(format!(
                        "{name}: This layer is required and cannot be disabled"
                    )));
                }
                if !on && kind == Kind::Copper {
                    return Err(invalid(format!(
                        "{name}: copper layers can't be disabled; copper_layers sets how many \
                         the board has"
                    )));
                }
                if on {
                    self.enabled.set(layer);
                } else {
                    self.enabled.0 &= !LayerSet::from_layers(&[layer]).0;
                }
            }
            if kind == Kind::User && !self.enabled.contains(layer) && row.get("enabled").is_none() {
                return Err(invalid(format!(
                    "{name} isn't on the board; a row with \"enabled\": true adds it"
                )));
            }
            if let Some(v) = row.get("name") {
                let text = v
                    .as_str()
                    .ok_or_else(|| invalid(format!("{name}: name must be text")))?;
                self.names.insert(layer, text.to_string());
            }
            if let Some(v) = row.get("type") {
                let choices: &[&str] = match kind {
                    Kind::Copper => &COPPER_TYPES,
                    Kind::User => &USER_TYPES,
                    Kind::Tech => {
                        return Err(invalid(format!("{name} has no type")));
                    }
                };
                let index = v
                    .as_str()
                    .and_then(|t| choices.iter().position(|c| *c == t))
                    .ok_or_else(|| {
                        invalid(format!(
                            "{name}: type must be one of {}",
                            choices
                                .iter()
                                .map(|c| format!("{c:?}"))
                                .collect::<Vec<_>>()
                                .join(", ")
                        ))
                    })?;
                self.choices.insert(layer, index);
            }
        }
        Ok(())
    }

    /// `testLayerNames`: every enabled layer's name, in layer order, is a valid name no
    /// earlier layer has.
    fn test_layer_names(&self) -> Result<(), ApiError> {
        let mut names: Vec<String> = Vec::new();
        for layer in self.enabled.seq() {
            let name = self.name(layer);
            if let Some(error) = layer_name_error(&name) {
                return Err(invalid(format!("{}: {error}", layer.name())));
            }
            if names.contains(&name) {
                return Err(invalid(format!(
                    "{}: Layer name '{name}' already in use.",
                    layer.name()
                )));
            }
            names.push(name);
        }
        Ok(())
    }
}

/// `ForbiddenLayerNameChars`: `wxFileName::GetForbiddenChars( wxPATH_DOS )` and `%`.
const FORBIDDEN: &str = "*?\\/:\"<>|%";

/// `LayerNameError`: why a layer can't take `name`, if it can't.
fn layer_name_error(name: &str) -> Option<String> {
    if name.is_empty() {
        return Some("Layer names cannot be blank.".into());
    }
    if let Some(c) = name.chars().find(|c| FORBIDDEN.contains(*c)) {
        return Some(format!(
            "'{name}' contains '{c}'. Forbidden characters are: {FORBIDDEN}"
        ));
    }
    if name == "signal" {
        return Some("Layer name 'signal' is reserved.".into());
    }
    None
}

/// The changes `RemoveAllItemsOnLayer` makes for each layer of `old` that `new` drops, in
/// layer order, and those `transferDataFromWindow` makes to pads when the layers change: a
/// pad with a hole on copper gets every inner layer.
fn removal_changes(board: &Board, old: LayerSet, new: LayerSet) -> Result<Vec<Change>, ApiError> {
    let dropped: Vec<PcbLayerId> = LayerSet(old.0 & !new.0).seq();
    // The board's own items, as `GENERAL_COLLECTOR::BoardLevelItems` finds them: neither a
    // footprint nor what it owns is changed.
    let mut removed: Vec<ItemId> = Vec::new();
    let mut zones: Vec<(ItemId, Box<lf_board::Zone>)> = Vec::new();
    let mut unmasked: Vec<(ItemId, BoardItem)> = Vec::new();
    for child in &board.children {
        let BoardChild::Item(id) = child else {
            continue;
        };
        let Some(item) = board.item(id) else {
            continue;
        };
        match item {
            BoardItem::Footprint(_)
            | BoardItem::Group(_)
            | BoardItem::Generator(_)
            | BoardItem::Constraint(_) => {}
            // A through via stays; another goes when its top or bottom layer does.
            BoardItem::Via(via) => {
                let (start, end) = (via.padstack.drill.start, via.padstack.drill.end);
                if via.via_type != ViaType::Through
                    && dropped.iter().any(|l| *l == start || *l == end)
                {
                    removed.push(*id);
                }
            }
            BoardItem::Zone(zone) => {
                let layers = zone.layer_set();
                let left = LayerSet(layers.0 & !LayerSet::from_layers(&dropped).0);
                if left == layers {
                    continue;
                }
                if left.count() == 0 {
                    removed.push(*id);
                } else {
                    // Layer by layer, as KiCad takes them off.
                    let mut zone = zone.clone();
                    let mut set = layers;
                    for layer in &dropped {
                        if set.contains(*layer) {
                            set.0 &= !LayerSet::from_layers(&[*layer]).0;
                            zone.set_layer_set(set);
                        }
                    }
                    zones.push((*id, zone));
                }
            }
            // A single-layer item goes with its layer. One on copper that also counts its mask
            // layer keeps its copper layer, and `SetLayerSet` clears its mask opening unless a
            // mask layer is left (`PCB_SHAPE::SetLayerSet`, `PCB_TRACK::SetLayerSet`).
            _ => {
                let layers = board.layer_set_of(item);
                let hit = dropped.iter().any(|l| layers.contains(*l));
                let left = LayerSet(layers.0 & !LayerSet::from_layers(&dropped).0);
                if hit && left.count() == 0 {
                    removed.push(*id);
                } else if hit {
                    let mask =
                        left.contains(PcbLayerId::F_MASK) || left.contains(PcbLayerId::B_MASK);
                    let mut after = item.clone();
                    let flag = match &mut after {
                        BoardItem::Track(t) => Some(&mut t.has_solder_mask),
                        BoardItem::Arc(a) => Some(&mut a.track.has_solder_mask),
                        BoardItem::Shape(s) => Some(&mut s.has_solder_mask),
                        BoardItem::TextBox(t) => Some(&mut t.shape.has_solder_mask),
                        _ => None,
                    };
                    if let Some(flag) = flag
                        && *flag != mask
                    {
                        *flag = mask;
                        unmasked.push((*id, after));
                    }
                }
            }
        }
    }
    let mut changes = Commit::removal_changes(board, &removed)
        .map_err(|e| ApiError::internal(format!("the items on the removed layers: {e}")))?;
    for (id, zone) in zones {
        changes.push(Change {
            id,
            before: board.item(&id).cloned(),
            after: Some(BoardItem::Zone(zone)),
        });
    }
    for (id, after) in unmasked {
        changes.push(Change {
            id,
            before: board.item(&id).cloned(),
            after: Some(after),
        });
    }
    // Through-hole pads have every inner copper layer, enabled or not.
    for (id, item) in board.items() {
        if let BoardItem::Pad(pad) = item {
            let drill = pad.padstack.drill.size;
            let set = pad.layer_set();
            if drill.x > 0 && drill.y > 0 && set.0 & LayerSet::all_cu_mask().0 != 0 {
                let wider = set | LayerSet::internal_cu_mask();
                if wider != set {
                    let mut after = pad.clone();
                    after.set_layer_set(wider);
                    changes.push(Change {
                        id: *id,
                        before: Some(item.clone()),
                        after: Some(BoardItem::Pad(after)),
                    });
                }
            }
        }
    }
    Ok(changes)
}

/// `transferDataFromWindow` onto `setup`: the enabled layers when they changed, then each
/// enabled layer's name and type where they differ.
fn transfer(setup: &mut BoardSetup, ui: &Ui, old: LayerSet, new: LayerSet) {
    let table = &mut setup.layers;
    if new != old {
        table.set_enabled_layers(new);
    }
    for layer in table.enabled_layers().seq() {
        let name = ui.name(layer);
        if table.layer_name(layer) != name {
            table.set_layer_name(layer, &name);
        }
        match kind_of(layer) {
            Some(Kind::Copper) => {
                let t = match ui.choice(layer, Kind::Copper) {
                    1 => LayerType::Power,
                    2 => LayerType::Mixed,
                    3 => LayerType::Jumper,
                    _ => LayerType::Signal,
                };
                if table.layer_type(layer) != t {
                    table.set_layer_type(layer, t);
                }
            }
            Some(Kind::User) => {
                let mut t = match ui.choice(layer, Kind::User) {
                    1 => LayerType::Front,
                    2 => LayerType::Back,
                    _ => LayerType::Aux,
                };
                // A user layer loaded as "user" has no type and shows as auxiliary: it keeps
                // its type.
                if t == LayerType::Aux && table.layer_type(layer) == LayerType::Undefined {
                    t = LayerType::Undefined;
                }
                if table.layer_type(layer) != t {
                    table.set_layer_type(layer, t);
                }
            }
            _ => {}
        }
    }
}
