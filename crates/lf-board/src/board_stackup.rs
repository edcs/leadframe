// Ported from KiCad: pcbnew/board_stackup_manager/board_stackup.cpp (BOARD_STACKUP_ITEM, DIELECTRIC_PRMS, BOARD_STACKUP: constructors, BuildDefaultStackupList, BuildBoardThicknessFromStackup, IsPrmSpecified, GetLayerDistance, GetDrillDepth), pcbnew/board.cpp (BOARD::GetStackupOrDefault), pcbnew/board_stackup_manager/panel_board_stackup.cpp (PANEL_SETUP_BOARD_STACKUP: buildLayerStackPanel, showOnlyActiveLayers, computeBoardThickness, onCopperLayersSelCount, setDefaultLayerWidths, TransferDataFromWindow), pcbnew/board_stackup_manager/board_stackup.h, pcbnew/board_stackup_manager/stackup_predefined_prms.h @ 717864d
// Deliberate differences: the stackup item's `m_LayerName` (never read or written by a board file) and the protobuf serialisation aren't ported, nor `SynchronizeWithBoard` (Append Board's). The Physical Stackup page is ported only as far as a change of its copper layer count goes, with the page's own controls holding the values they were loaded with: its rows are the stackup items, its text boxes their thicknesses in millimetres, which read back exactly. A dielectric sub-layer's parameters live in `DielectricPrms` as in KiCad; the setters ignore an out-of-range sub-layer index as KiCad's do. `BuildDefaultStackupList` takes the layer table, board thickness and copper layer count that `BOARD_DESIGN_SETTINGS` would supply. The `_HKI` type names are stored untranslated, as KiCad stores them.
// SPDX-License-Identifier: GPL-3.0-or-later

use lf_geom::mm_to_iu;

use crate::{LayerSet, LayerTable, PcbLayerId};

/// `KEY_CORE`.
pub const KEY_CORE: &str = "core";
/// `KEY_PREPREG`.
pub const KEY_PREPREG: &str = "prepreg";
/// `KEY_COPPER`.
pub const KEY_COPPER: &str = "copper";
/// `NotSpecifiedPrm`: the text for a parameter nobody has set.
pub const NOT_SPECIFIED: &str = "Not specified";
/// `DEFAULT_SOLDERMASK_OPACITY`.
pub const DEFAULT_SOLDERMASK_OPACITY: f64 = 0.83;
/// `DEFAULT_EPSILON_R_SOLDERMASK`.
pub const DEFAULT_EPSILON_R_SOLDERMASK: f64 = 3.3;
/// `DEFAULT_EPSILON_R_SILKSCREEN`.
pub const DEFAULT_EPSILON_R_SILKSCREEN: f64 = 1.0;

/// `IsPrmSpecified`: not empty and not "Not specified" (compared without case).
pub fn is_prm_specified(value: &str) -> bool {
    !value.is_empty() && !value.eq_ignore_ascii_case(NOT_SPECIFIED)
}

/// `BOARD_STACKUP_ITEM_TYPE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoardStackupItemType {
    Undefined,
    Copper,
    Dielectric,
    SolderPaste,
    SolderMask,
    Silkscreen,
}

/// `BS_EDGE_CONNECTOR_CONSTRAINTS`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EdgeConnectorConstraints {
    None = 0,
    InUse = 1,
    Bevelled = 2,
}

/// `DIELECTRIC_MODEL`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DielectricModel {
    Constant,
    DjordjevicSarkar,
}

/// `DIELECTRIC_PRMS`.
#[derive(Debug, Clone, PartialEq)]
pub struct DielectricPrms {
    pub material: String,
    /// The physical layer thickness in internal units.
    pub thickness: i32,
    pub thickness_locked: bool,
    pub epsilon_r: f64,
    pub loss_tangent: f64,
    pub spec_freq: f64,
    pub dielectric_model: DielectricModel,
    pub color: String,
}

impl Default for DielectricPrms {
    /// `DIELECTRIC_PRMS::DIELECTRIC_PRMS`.
    fn default() -> Self {
        DielectricPrms {
            material: String::new(),
            thickness: 0,
            thickness_locked: false,
            epsilon_r: 1.0,
            loss_tangent: 0.0,
            spec_freq: 0.0,
            dielectric_model: DielectricModel::Constant,
            color: String::new(),
        }
    }
}

/// `BOARD_STACKUP_ITEM`.
#[derive(Debug, Clone, PartialEq)]
pub struct BoardStackupItem {
    /// `m_LayerId`: [`PcbLayerId::UNDEFINED`] for a dielectric.
    pub layer_id: PcbLayerId,
    /// `m_DielectricLayerId`.
    pub dielectric_layer_id: i32,
    pub type_: BoardStackupItemType,
    pub enabled: bool,
    /// `m_DielectricPrmsList`: at least one entry; more are `addsublayer` entries.
    pub dielectric_prms_list: Vec<DielectricPrms>,
    pub type_name: String,
}

impl BoardStackupItem {
    /// `GetCopperDefaultThickness`.
    pub fn copper_default_thickness() -> i32 {
        mm_to_iu(0.035)
    }

    /// `GetMaskDefaultThickness`.
    pub fn mask_default_thickness() -> i32 {
        mm_to_iu(0.01)
    }

    /// `BOARD_STACKUP_ITEM::BOARD_STACKUP_ITEM`: the defaults for each type.
    pub fn new(type_: BoardStackupItemType) -> BoardStackupItem {
        let mut item = BoardStackupItem {
            layer_id: PcbLayerId::UNDEFINED,
            dielectric_layer_id: 1,
            type_,
            enabled: true,
            dielectric_prms_list: vec![DielectricPrms::default()],
            type_name: String::new(),
        };
        match type_ {
            BoardStackupItemType::Copper => {
                item.type_name = KEY_COPPER.to_string();
                item.set_thickness(Self::copper_default_thickness(), 0);
            }
            BoardStackupItemType::Dielectric => {
                item.type_name = KEY_CORE.to_string();
                item.set_color(NOT_SPECIFIED, 0);
                item.set_material("FR4", 0);
                item.set_loss_tangent(0.02, 0);
                item.set_epsilon_r(4.5, 0);
                item.set_spec_freq(1e9, 0);
                item.set_dielectric_model(DielectricModel::Constant, 0);
            }
            BoardStackupItemType::SolderPaste => {
                item.type_name = "solderpaste".to_string();
            }
            BoardStackupItemType::SolderMask => {
                item.type_name = "soldermask".to_string();
                item.set_color(NOT_SPECIFIED, 0);
                item.set_material(NOT_SPECIFIED, 0);
                item.set_thickness(Self::mask_default_thickness(), 0);
                item.set_epsilon_r(DEFAULT_EPSILON_R_SOLDERMASK, 0);
            }
            BoardStackupItemType::Silkscreen => {
                item.type_name = "silkscreen".to_string();
                item.set_color(NOT_SPECIFIED, 0);
                item.set_material(NOT_SPECIFIED, 0);
                item.set_epsilon_r(DEFAULT_EPSILON_R_SILKSCREEN, 0);
            }
            BoardStackupItemType::Undefined => {}
        }
        item
    }

    /// `GetSublayersCount`.
    pub fn sublayers_count(&self) -> usize {
        self.dielectric_prms_list.len()
    }

    /// `AddDielectricPrms`: insert default parameters at `idx`.
    pub fn add_dielectric_prms(&mut self, idx: usize) {
        let at = idx.min(self.dielectric_prms_list.len());
        self.dielectric_prms_list
            .insert(at, DielectricPrms::default());
    }

    pub fn color(&self, sub: usize) -> &str {
        &self.dielectric_prms_list[sub].color
    }

    pub fn thickness(&self, sub: usize) -> i32 {
        self.dielectric_prms_list[sub].thickness
    }

    pub fn loss_tangent(&self, sub: usize) -> f64 {
        self.dielectric_prms_list[sub].loss_tangent
    }

    pub fn spec_freq(&self, sub: usize) -> f64 {
        self.dielectric_prms_list[sub].spec_freq
    }

    pub fn dielectric_model(&self, sub: usize) -> DielectricModel {
        self.dielectric_prms_list[sub].dielectric_model
    }

    pub fn epsilon_r(&self, sub: usize) -> f64 {
        self.dielectric_prms_list[sub].epsilon_r
    }

    pub fn is_thickness_locked(&self, sub: usize) -> bool {
        self.dielectric_prms_list[sub].thickness_locked
    }

    pub fn material(&self, sub: usize) -> &str {
        &self.dielectric_prms_list[sub].material
    }

    pub fn set_color(&mut self, color: &str, sub: usize) {
        if let Some(p) = self.dielectric_prms_list.get_mut(sub) {
            p.color = color.to_string();
        }
    }

    pub fn set_thickness(&mut self, thickness: i32, sub: usize) {
        if let Some(p) = self.dielectric_prms_list.get_mut(sub) {
            p.thickness = thickness;
        }
    }

    pub fn set_loss_tangent(&mut self, tg: f64, sub: usize) {
        if let Some(p) = self.dielectric_prms_list.get_mut(sub) {
            p.loss_tangent = tg;
        }
    }

    pub fn set_spec_freq(&mut self, freq: f64, sub: usize) {
        if let Some(p) = self.dielectric_prms_list.get_mut(sub) {
            p.spec_freq = freq;
        }
    }

    pub fn set_dielectric_model(&mut self, model: DielectricModel, sub: usize) {
        if let Some(p) = self.dielectric_prms_list.get_mut(sub) {
            p.dielectric_model = model;
        }
    }

    pub fn set_epsilon_r(&mut self, epsilon: f64, sub: usize) {
        if let Some(p) = self.dielectric_prms_list.get_mut(sub) {
            p.epsilon_r = epsilon;
        }
    }

    pub fn set_thickness_locked(&mut self, locked: bool, sub: usize) {
        if let Some(p) = self.dielectric_prms_list.get_mut(sub) {
            p.thickness_locked = locked;
        }
    }

    pub fn set_material(&mut self, material: &str, sub: usize) {
        if let Some(p) = self.dielectric_prms_list.get_mut(sub) {
            p.material = material.to_string();
        }
    }

    /// `HasEpsilonRValue`.
    pub fn has_epsilon_r_value(&self) -> bool {
        matches!(
            self.type_,
            BoardStackupItemType::Dielectric | BoardStackupItemType::SolderMask
        )
    }

    /// `HasLossTangentValue`.
    pub fn has_loss_tangent_value(&self) -> bool {
        self.has_epsilon_r_value()
    }

    /// `HasSpecFreqValue`.
    pub fn has_spec_freq_value(&self) -> bool {
        self.type_ == BoardStackupItemType::Dielectric
    }

    /// `IsMaterialEditable`.
    pub fn is_material_editable(&self) -> bool {
        matches!(
            self.type_,
            BoardStackupItemType::Dielectric
                | BoardStackupItemType::SolderMask
                | BoardStackupItemType::Silkscreen
        )
    }

    /// `HasMaterialValue`.
    pub fn has_material_value(&self, sub: usize) -> bool {
        self.is_material_editable() && is_prm_specified(self.material(sub))
    }

    /// `IsColorEditable`.
    pub fn is_color_editable(&self) -> bool {
        self.is_material_editable()
    }

    /// `IsThicknessEditable`.
    pub fn is_thickness_editable(&self) -> bool {
        matches!(
            self.type_,
            BoardStackupItemType::Copper
                | BoardStackupItemType::Dielectric
                | BoardStackupItemType::SolderMask
        )
    }
}

/// `BOARD_STACKUP`.
#[derive(Debug, Clone, PartialEq)]
pub struct BoardStackup {
    /// `m_list`.
    pub items: Vec<BoardStackupItem>,
    /// `m_HasDielectricConstrains`.
    pub has_dielectric_constraints: bool,
    /// `m_HasThicknessConstrains`.
    pub has_thickness_constraints: bool,
    /// `m_EdgeConnectorConstraints`.
    pub edge_connector_constraints: EdgeConnectorConstraints,
    /// `m_EdgePlating`.
    pub edge_plating: bool,
    /// `m_FinishType`.
    pub finish_type: String,
}

impl Default for BoardStackup {
    /// `BOARD_STACKUP::BOARD_STACKUP`.
    fn default() -> Self {
        BoardStackup {
            items: Vec::new(),
            has_dielectric_constraints: false,
            has_thickness_constraints: false,
            edge_connector_constraints: EdgeConnectorConstraints::None,
            edge_plating: false,
            finish_type: "None".to_string(),
        }
    }
}

impl BoardStackup {
    /// `GetLayerDistance`: the thickness between two copper layers, an inner copper layer
    /// counting half its own.
    pub fn layer_distance(&self, first: PcbLayerId, second: PcbLayerId) -> i32 {
        let (mut first, mut second) = (first, second);
        if first == second {
            return 0;
        }
        // B.Cu is always the last copper layer but doesn't have the last numerical value.
        if second != PcbLayerId::B_CU && (second.0 < first.0 || first == PcbLayerId::B_CU) {
            std::mem::swap(&mut first, &mut second);
        }
        let outer = |l: PcbLayerId| l == PcbLayerId::F_CU || l == PcbLayerId::B_CU;
        let mut total: i32 = 0;
        let mut start = false;
        let mut half = false;
        for item in &self.items {
            // UNDEFINED for dielectrics.
            let layer = item.layer_id;
            if layer != PcbLayerId::UNDEFINED && !layer.is_copper() {
                continue;
            }
            if !start && layer != PcbLayerId::UNDEFINED && layer == first {
                start = true;
                // Only half of each inner copper layer counts.
                if !outer(first) {
                    half = true;
                }
            } else if !start {
                continue;
            }
            if start && layer != PcbLayerId::UNDEFINED && layer == second && !outer(second) {
                half = true;
            }
            for sub in 0..item.sublayers_count() {
                let t = item.thickness(sub);
                total = total.wrapping_add(if half { t / 2 } else { t });
            }
            half = false;
            if layer != PcbLayerId::UNDEFINED && layer == second {
                break;
            }
        }
        total
    }

    /// `GetDrillDepth`: the depth a backdrill from the `first` side cuts to reach `second`,
    /// counted from that surface and taking half of the item past `second`.
    pub fn drill_depth(&self, first: PcbLayerId, second: PcbLayerId) -> i32 {
        let mut total: i32 = 0;
        let mut half = false;
        // Whether the item past `second` has been counted.
        let mut process = |item: &BoardStackupItem| -> bool {
            // UNDEFINED for dielectrics.
            let layer = item.layer_id;
            if layer != PcbLayerId::UNDEFINED && !layer.is_copper() {
                // Silk or mask layer.
                return false;
            }
            if item.sublayers_count() > 0 {
                for sub in 0..item.sublayers_count() {
                    let t = item.thickness(sub);
                    total = total.wrapping_add(if half { t / 2 } else { t });
                }
            } else if layer.is_copper() {
                total = total.wrapping_add(BoardStackupItem::copper_default_thickness());
            }
            if half {
                return true;
            }
            if layer == second {
                half = true;
            }
            false
        };
        if crate::pcb_track::is_copper_layer_lower_than(second, first) {
            for item in &self.items {
                if process(item) {
                    break;
                }
            }
        } else {
            for item in self.items.iter().rev() {
                if process(item) {
                    break;
                }
            }
        }
        total
    }

    /// `GetCount`.
    pub fn count(&self) -> usize {
        self.items.len()
    }

    /// `BuildBoardThicknessFromStackup`.
    pub fn build_board_thickness_from_stackup(&self) -> i32 {
        let mut thickness = 0i32;
        for item in &self.items {
            if item.is_thickness_editable() && item.enabled {
                thickness = thickness.wrapping_add(item.thickness(0));
                // Dielectric layers can have more than one main layer.
                for idx in 1..item.sublayers_count() {
                    thickness = thickness.wrapping_add(item.thickness(idx));
                }
            }
        }
        thickness
    }

    /// `BuildDefaultStackupList` for settings that exist: `layers` are the enabled layers
    /// (`GetEnabledLayers`, `GetCopperLayerCount`) and `board_thickness` is
    /// `GetBoardThickness`. The other stackup settings are copied from `source`, as KiCad
    /// copies them from the settings' own stackup descriptor.
    pub fn build_default_stackup_list(
        &mut self,
        layers: &LayerTable,
        board_thickness: i32,
        source: &BoardStackup,
    ) {
        let active_cu_layer_count = layers.copper_layer_count() as i32;
        self.build_list(layers, active_cu_layer_count, board_thickness, Some(source));
    }

    /// `BuildDefaultStackupList` with no settings (`aSettings == nullptr`): a stackup of every
    /// layer a stackup can hold, 32 copper layers among them, with the dielectric thickness of a
    /// 1.6 mm board of `active_cu_layer_count` copper layers, as the Physical Stackup page builds
    /// it to hide what the board doesn't use.
    fn build_full_list(&mut self, active_cu_layer_count: i32) {
        let mut all = LayerSet::all_cu_mask_of(32);
        for layer in STACKUP_TECH_LAYERS {
            all.set(layer);
        }
        let mut layers = LayerTable::default();
        layers.set_enabled_layers(all);
        self.build_list(&layers, active_cu_layer_count, mm_to_iu(1.6), None);
    }

    /// The body of `BuildDefaultStackupList`: `layers` are the enabled layers, and `source` the
    /// settings' stackup, when there are settings.
    fn build_list(
        &mut self,
        layers: &LayerTable,
        active_cu_layer_count: i32,
        board_thickness: i32,
        source: Option<&BoardStackup>,
    ) {
        use BoardStackupItemType as T;

        // We need to calculate a suitable dielectric layer thickness.
        let mut diel_thickness = board_thickness
            .wrapping_sub(BoardStackupItem::copper_default_thickness() * active_cu_layer_count);

        // Take in account the solder mask thickness.
        let sm_count = [PcbLayerId::F_MASK, PcbLayerId::B_MASK]
            .into_iter()
            .filter(|l| layers.is_enabled(*l))
            .count() as i32;
        diel_thickness -= BoardStackupItem::mask_default_thickness() * sm_count;
        diel_thickness /= (active_cu_layer_count - 1).max(1);

        let add_tech = |this: &mut BoardStackup, layer: PcbLayerId, t: T, name: &str| {
            if layers.is_enabled(layer) {
                let mut item = BoardStackupItem::new(t);
                item.layer_id = layer;
                item.type_name = name.to_string();
                this.items.push(item);
            }
        };

        // Add silk screen, solder mask and solder paste layers on top.
        add_tech(self, PcbLayerId::F_SILKS, T::Silkscreen, "Top Silk Screen");
        add_tech(
            self,
            PcbLayerId::F_PASTE,
            T::SolderPaste,
            "Top Solder Paste",
        );
        add_tech(self, PcbLayerId::F_MASK, T::SolderMask, "Top Solder Mask");

        // Add copper and dielectric layers.
        for (dielectric_idx, layer) in (0i32..).zip(layers.cu_stack()) {
            let mut item = BoardStackupItem::new(T::Copper);
            item.layer_id = layer;
            item.type_name = KEY_COPPER.to_string();
            self.items.push(item);

            if layer == PcbLayerId::B_CU {
                break;
            }

            // Add the dielectric layer.
            let mut item = BoardStackupItem::new(T::Dielectric);
            item.set_thickness(diel_thickness, 0);
            item.dielectric_layer_id = dielectric_idx + 1;
            item.type_name = if dielectric_idx & 1 == 0 {
                KEY_CORE.to_string()
            } else {
                KEY_PREPREG.to_string()
            };
            item.set_material("FR4", 0);
            self.items.push(item);
        }

        // Add silk screen, solder mask and solder paste layers on bottom.
        add_tech(
            self,
            PcbLayerId::B_MASK,
            T::SolderMask,
            "Bottom Solder Mask",
        );
        add_tech(
            self,
            PcbLayerId::B_PASTE,
            T::SolderPaste,
            "Bottom Solder Paste",
        );
        add_tech(
            self,
            PcbLayerId::B_SILKS,
            T::Silkscreen,
            "Bottom Silk Screen",
        );

        // Transfer other stackup settings.
        if let Some(source) = source {
            self.edge_connector_constraints = source.edge_connector_constraints;
            self.has_dielectric_constraints = source.has_dielectric_constraints;
            self.edge_plating = source.edge_plating;
            self.finish_type = source.finish_type.clone();
        }
    }
}

/// `StackupAllowedBrdLayers` without copper: the technical layers a stackup holds.
const STACKUP_TECH_LAYERS: [PcbLayerId; 6] = [
    PcbLayerId::F_SILKS,
    PcbLayerId::F_PASTE,
    PcbLayerId::F_MASK,
    PcbLayerId::B_MASK,
    PcbLayerId::B_PASTE,
    PcbLayerId::B_SILKS,
];

impl BoardStackup {
    /// The stackup Board Setup's Physical Stackup page stores when its "Copper layers:" goes
    /// from the board's count (`old`) to that of `new`, this being the board's stackup.
    ///
    /// The page builds a stackup of every layer (`buildLayerStackPanel`) and gives each layer
    /// the board's values for it, a dielectric matched by its number; it shows the layers `old`
    /// has (`showOnlyActiveLayers`), and its board thickness is theirs
    /// (`computeBoardThickness`). The change shows those of `new` and spreads that thickness
    /// over the dielectric layers again (`onCopperLayersSelCount`, `setDefaultLayerWidths`).
    /// OK stores the layers shown (`TransferDataFromWindow`); the board's thickness becomes the
    /// stackup's ([`BoardStackup::build_board_thickness_from_stackup`]), which is the caller's
    /// to store, with `m_HasStackup`.
    pub fn after_copper_count_change(&self, old: &LayerTable, new: &LayerTable) -> BoardStackup {
        let mut panel = BoardStackup::default();
        panel.build_full_list(old.copper_layer_count() as i32);
        for item in &mut panel.items {
            let board_item = self.items.iter().find(|board_item| {
                if item.layer_id != PcbLayerId::UNDEFINED {
                    board_item.layer_id == item.layer_id
                } else {
                    board_item.layer_id == PcbLayerId::UNDEFINED
                        && board_item.dielectric_layer_id == item.dielectric_layer_id
                }
            });
            if let Some(board_item) = board_item {
                *item = board_item.clone();
            }
        }

        // `showOnlyActiveLayers`: a dielectric by its number, which counts from 1.
        let shown = |item: &BoardStackupItem, layers: &LayerTable| {
            if item.type_ == BoardStackupItemType::Dielectric {
                (item.dielectric_layer_id as usize) < layers.copper_layer_count()
            } else {
                layers.is_enabled(item.layer_id)
            }
        };
        for item in &mut panel.items {
            item.enabled = shown(item, old);
        }
        let old_board_width = panel.build_board_thickness_from_stackup();
        for item in &mut panel.items {
            item.enabled = shown(item, new);
        }
        panel.set_default_layer_widths(new.copper_layer_count() as i32, old_board_width);

        let mut stackup = self.clone();
        stackup.items = panel.items.into_iter().filter(|i| i.enabled).collect();
        stackup
    }

    /// `PANEL_SETUP_BOARD_STACKUP::setDefaultLayerWidths`: the enabled dielectric layers that
    /// aren't locked alternate prepreg and core (core first on a two-layer board), each prepreg
    /// 0.1 mm and the cores sharing what's left of `target_thickness`, or all of them sharing it
    /// when a core would be thinner than a prepreg. Copper, solder mask, a dielectric's extra
    /// sub-layers and locked layers keep their thickness.
    fn set_default_layer_widths(&mut self, copper_layer_count: i32, target_thickness: i32) {
        use BoardStackupItemType as T;
        let pre_preg_default_thickness = mm_to_iu(0.1);

        // This code is for a symmetrical PCB stackup with even copper layer count.
        let dielectric_layer_count = copper_layer_count - 1;
        let mut core_layer_count = copper_layer_count / 2 - 1;
        let mut current_layer_is_core = false;

        // Start with prepreg layer on the outside, except when creating two-layer-board.
        if copper_layer_count == 2 {
            core_layer_count = 1;
            current_layer_is_core = true;
        }
        let pre_preg_layer_count = dielectric_layer_count - core_layer_count;

        // Each sub-layer is a row of the page; only a dielectric's first has a type choice.
        let mut total_width_of_fixed_items = 0i32;
        for item in self
            .items
            .iter()
            .filter(|i| i.is_thickness_editable() && i.enabled)
        {
            for sub in 0..item.sublayers_count() {
                let dielectric = item.type_ == T::Dielectric;
                if (dielectric && sub > 0)
                    || item.type_ == T::SolderMask
                    || item.type_ == T::Copper
                    || (dielectric && item.is_thickness_locked(sub))
                {
                    total_width_of_fixed_items += item.thickness(sub);
                }
            }
        }

        // Width that hasn't been allocated by fixed items.
        let mut remaining_width = target_thickness
            - total_width_of_fixed_items
            - pre_preg_default_thickness * pre_preg_layer_count;
        let mut pre_preg_thickness = pre_preg_default_thickness;
        let mut core_thickness = remaining_width / core_layer_count;
        if core_thickness < pre_preg_thickness {
            // There's not enough room for prepreg and core layers of at least 0.1 mm, so adjust
            // both down.
            remaining_width = target_thickness - total_width_of_fixed_items;
            pre_preg_thickness = (remaining_width / dielectric_layer_count).max(0);
            core_thickness = pre_preg_thickness;
        }

        for item in self
            .items
            .iter_mut()
            .filter(|i| i.type_ == T::Dielectric && i.enabled)
        {
            if item.is_thickness_locked(0) {
                current_layer_is_core = !current_layer_is_core;
                // Don't override width of locked layer.
                continue;
            }
            let layer_thickness = if current_layer_is_core {
                core_thickness
            } else {
                pre_preg_thickness
            };
            item.type_name = if current_layer_is_core {
                KEY_CORE
            } else {
                KEY_PREPREG
            }
            .to_string();
            item.set_thickness(layer_thickness, 0);
            current_layer_is_core = !current_layer_is_core;
        }
    }
}

impl crate::Board {
    /// `BOARD::GetStackupOrDefault`: the stackup the file gave, or the default one for the
    /// board's layers.
    pub fn stackup_or_default(&self) -> BoardStackup {
        let bds = &self.design_settings;
        if bds.has_stackup {
            return bds.stackup.clone();
        }
        let mut stackup = BoardStackup::default();
        stackup.items.clear();
        stackup.build_default_stackup_list(&self.layers, bds.board_thickness, &bds.stackup);
        stackup
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_layer_table() -> LayerTable {
        let mut t = LayerTable::empty();
        for id in [
            PcbLayerId::F_CU,
            PcbLayerId::B_CU,
            PcbLayerId::F_MASK,
            PcbLayerId::B_MASK,
            PcbLayerId::F_SILKS,
            PcbLayerId::B_SILKS,
            PcbLayerId::F_PASTE,
            PcbLayerId::B_PASTE,
        ] {
            t.set_layer(id, crate::LayerDef::default_for(id));
        }
        t
    }

    #[test]
    fn item_defaults_follow_the_constructor() {
        let d = BoardStackupItem::new(BoardStackupItemType::Dielectric);
        assert_eq!(d.type_name, "core");
        assert_eq!(d.material(0), "FR4");
        assert_eq!(d.epsilon_r(0), 4.5);
        assert_eq!(d.spec_freq(0), 1e9);
        let m = BoardStackupItem::new(BoardStackupItemType::SolderMask);
        assert_eq!(m.thickness(0), mm_to_iu(0.01));
        assert_eq!(m.epsilon_r(0), 3.3);
        let c = BoardStackupItem::new(BoardStackupItemType::Copper);
        assert_eq!(c.thickness(0), mm_to_iu(0.035));
    }

    #[test]
    fn default_two_layer_stackup_is_a_1_6_mm_board() {
        let mut s = BoardStackup::default();
        let source = BoardStackup::default();
        s.build_default_stackup_list(&two_layer_table(), mm_to_iu(1.6), &source);
        assert_eq!(s.count(), 9);
        assert_eq!(s.items[0].type_name, "Top Silk Screen");
        assert_eq!(s.items[4].type_, BoardStackupItemType::Dielectric);
        assert_eq!(s.build_board_thickness_from_stackup(), mm_to_iu(1.6));
    }

    #[test]
    fn prm_specified_ignores_case() {
        assert!(!is_prm_specified(""));
        assert!(!is_prm_specified("not SPECIFIED"));
        assert!(is_prm_specified("Black"));
    }
}
