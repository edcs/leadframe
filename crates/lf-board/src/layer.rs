// Ported from KiCad: include/layer_ids.h (PCB_LAYER_ID), common/lset.cpp (LSET::Name, NameToLayer, CuStack, TechAndUserUIOrder, AllCuMask, InternalCuMask, UserDefinedLayersMask, PhysicalLayersMask, SeqStackupForPlotting), include/base_set.h (BASE_SET::FmtHex, ParseHex), common/layer_id.cpp (LayerName), pcbnew/board.h (LAYER, LAYER_T), pcbnew/board.cpp (BOARD::BOARD layer defaults, GetLayerName, GetLayerType, SetLayerName, SetLayerType, LAYER::ShowType, LAYER::ParseType), pcbnew/board_design_settings.cpp (SetEnabledLayers, SetCopperLayerCount, SetUserDefinedLayerCount) @ 717864d
// Deliberate differences: KiCad keeps a descriptor for every layer id in BOARD::m_layers and an enabled-layers bit set in the design settings; here the table holds a descriptor only for enabled layers, and a layer is enabled when it has one, so a layer enabled again starts with the default descriptor where KiCad would give back the name and type it had before it was disabled in the same session (a save and a load forget them in KiCad too). The `m_opposite` link (recalcOpposites) is derived data and isn't kept. LSET::Name, NameToLayer and LayerName are ported as methods on PcbLayerId rather than on LSET.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;

/// `PCB_LAYER_ID`: KiCad's layer numbers. Copper layers are the even numbers up to 62, and
/// everything else is odd. Not every number is a layer the board model uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PcbLayerId(pub i32);

impl PcbLayerId {
    pub const UNDEFINED: PcbLayerId = PcbLayerId(-1);
    pub const F_CU: PcbLayerId = PcbLayerId(0);
    pub const B_CU: PcbLayerId = PcbLayerId(2);
    pub const IN1_CU: PcbLayerId = PcbLayerId(4);
    pub const IN30_CU: PcbLayerId = PcbLayerId(62);
    pub const F_MASK: PcbLayerId = PcbLayerId(1);
    pub const B_MASK: PcbLayerId = PcbLayerId(3);
    pub const F_SILKS: PcbLayerId = PcbLayerId(5);
    pub const B_SILKS: PcbLayerId = PcbLayerId(7);
    pub const F_ADHES: PcbLayerId = PcbLayerId(9);
    pub const B_ADHES: PcbLayerId = PcbLayerId(11);
    pub const F_PASTE: PcbLayerId = PcbLayerId(13);
    pub const B_PASTE: PcbLayerId = PcbLayerId(15);
    pub const DWGS_USER: PcbLayerId = PcbLayerId(17);
    pub const CMTS_USER: PcbLayerId = PcbLayerId(19);
    pub const ECO1_USER: PcbLayerId = PcbLayerId(21);
    pub const ECO2_USER: PcbLayerId = PcbLayerId(23);
    pub const EDGE_CUTS: PcbLayerId = PcbLayerId(25);
    pub const MARGIN: PcbLayerId = PcbLayerId(27);
    pub const B_CRTYD: PcbLayerId = PcbLayerId(29);
    pub const F_CRTYD: PcbLayerId = PcbLayerId(31);
    pub const B_FAB: PcbLayerId = PcbLayerId(33);
    pub const F_FAB: PcbLayerId = PcbLayerId(35);
    pub const RESCUE: PcbLayerId = PcbLayerId(37);
    pub const USER_1: PcbLayerId = PcbLayerId(39);

    /// `PCB_LAYER_ID_COUNT`.
    pub const COUNT: i32 = 128;

    /// `IsCopperLayer`: F.Cu, B.Cu and the inner layers.
    pub fn is_copper(self) -> bool {
        self.0 >= Self::F_CU.0 && self.0 <= Self::IN30_CU.0 && self.0 & 1 == 0
    }

    /// `LSET::AllCuMask( copper_count ).Contains( self )`: F.Cu and B.Cu, and the first inner
    /// layers a board of `copper_count` copper layers has.
    pub fn in_copper_stack(self, copper_count: usize) -> bool {
        if self == Self::F_CU || self == Self::B_CU {
            return true;
        }
        if !self.is_copper() {
            return false;
        }
        let inner = (self.0 - Self::IN1_CU.0) / 2;
        (inner as usize) < copper_count.saturating_sub(2)
    }

    /// `::FlipLayer`: the layer on the other side. Inner copper layers swap only on a board
    /// with at least four copper layers; layers with no partner stay as they are.
    pub fn flipped(self, copper_layer_count: usize) -> PcbLayerId {
        let pairs = [
            (Self::B_CU, Self::F_CU),
            (Self::B_SILKS, Self::F_SILKS),
            (Self::B_ADHES, Self::F_ADHES),
            (Self::B_MASK, Self::F_MASK),
            (Self::B_PASTE, Self::F_PASTE),
            (Self::B_CRTYD, Self::F_CRTYD),
            (Self::B_FAB, Self::F_FAB),
        ];
        for (back, front) in pairs {
            if self == back {
                return front;
            }
            if self == front {
                return back;
            }
        }
        let is_copper = self.0 & 1 == 0 && self.0 < Self::COUNT && self.0 >= 0;
        let count = copper_layer_count as i32;
        if is_copper && count >= 4 {
            let inner_index = (self.0 - Self::IN1_CU.0) / 2;
            let max_index = count - 3;
            let flipped_index = (count - 3 - inner_index).clamp(0, max_index);
            return PcbLayerId(Self::IN1_CU.0 + flipped_index * 2);
        }
        self
    }

    /// `LSET::Name`: the fixed name a board file uses for the layer.
    pub fn name(self) -> String {
        self.name_str()
            .map_or_else(|| self.make_name(), str::to_string)
    }

    /// [`PcbLayerId::name`] of a layer below [`PcbLayerId::COUNT`], from a table made once:
    /// geometry names each layer of every pad it gives.
    fn name_str(self) -> Option<&'static str> {
        static NAMES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
        let names = NAMES.get_or_init(|| {
            (0..Self::COUNT)
                .map(|n| PcbLayerId(n).make_name())
                .collect()
        });
        usize::try_from(self.0)
            .ok()
            .and_then(|n| names.get(n))
            .map(String::as_str)
    }

    fn make_name(self) -> String {
        let fixed = match self {
            Self::F_CU => "F.Cu",
            Self::B_CU => "B.Cu",
            Self::B_ADHES => "B.Adhes",
            Self::F_ADHES => "F.Adhes",
            Self::B_PASTE => "B.Paste",
            Self::F_PASTE => "F.Paste",
            Self::B_SILKS => "B.SilkS",
            Self::F_SILKS => "F.SilkS",
            Self::B_MASK => "B.Mask",
            Self::F_MASK => "F.Mask",
            Self::DWGS_USER => "Dwgs.User",
            Self::CMTS_USER => "Cmts.User",
            Self::ECO1_USER => "Eco1.User",
            Self::ECO2_USER => "Eco2.User",
            Self::EDGE_CUTS => "Edge.Cuts",
            Self::MARGIN => "Margin",
            Self::F_CRTYD => "F.CrtYd",
            Self::B_CRTYD => "B.CrtYd",
            Self::F_FAB => "F.Fab",
            Self::B_FAB => "B.Fab",
            Self::RESCUE => "Rescue",
            _ => "",
        };
        if !fixed.is_empty() {
            return fixed.to_string();
        }
        if self.0 < 0 {
            "UNDEFINED".to_string()
        } else if self.0 & 1 == 1 {
            format!("User.{}", (self.0 - Self::RESCUE.0) / 2)
        } else {
            format!("In{}.Cu", (self.0 - Self::B_CU.0) / 2)
        }
    }

    /// `LayerName` (what `BOARD::GetStandardLayerName` returns): the name a layer shows when
    /// nobody has given it one.
    pub fn standard_name(self) -> String {
        let n = match self {
            Self::F_CU => "F.Cu",
            Self::B_CU => "B.Cu",
            Self::B_ADHES => "B.Adhesive",
            Self::F_ADHES => "F.Adhesive",
            Self::B_PASTE => "B.Paste",
            Self::F_PASTE => "F.Paste",
            Self::B_SILKS => "B.Silkscreen",
            Self::F_SILKS => "F.Silkscreen",
            Self::B_MASK => "B.Mask",
            Self::F_MASK => "F.Mask",
            Self::DWGS_USER => "User.Drawings",
            Self::CMTS_USER => "User.Comments",
            Self::ECO1_USER => "User.Eco1",
            Self::ECO2_USER => "User.Eco2",
            Self::EDGE_CUTS => "Edge.Cuts",
            Self::MARGIN => "Margin",
            Self::F_CRTYD => "F.Courtyard",
            Self::B_CRTYD => "B.Courtyard",
            Self::F_FAB => "F.Fab",
            Self::B_FAB => "B.Fab",
            Self::RESCUE => "Rescue",
            _ => "",
        };
        if !n.is_empty() {
            return n.to_string();
        }
        if self.0 > 0 && self.0 < Self::COUNT && self.0 & 1 == 1 {
            format!("User.{}", (self.0 - Self::USER_1.0) / 2 + 1)
        } else {
            format!("In{}.Cu", (self.0 - Self::IN1_CU.0) / 2 + 1)
        }
    }

    /// The `m_layerIndices` lookup the file parser starts from: a layer by its fixed name.
    pub fn from_name(name: &str) -> Option<PcbLayerId> {
        (0..Self::COUNT)
            .map(PcbLayerId)
            .find(|id| id.name() == name)
    }

    /// `LSET::NameToLayer`: the layer number a name implies, or -1. Used to number inner
    /// copper layers.
    pub fn name_to_layer(name: &str) -> i32 {
        let fixed = match name {
            "F.Cu" => Some(Self::F_CU),
            "B.Cu" => Some(Self::B_CU),
            "F.Adhes" => Some(Self::F_ADHES),
            "B.Adhes" => Some(Self::B_ADHES),
            "F.Paste" => Some(Self::F_PASTE),
            "B.Paste" => Some(Self::B_PASTE),
            "F.SilkS" => Some(Self::F_SILKS),
            "B.SilkS" => Some(Self::B_SILKS),
            "F.Mask" => Some(Self::F_MASK),
            "B.Mask" => Some(Self::B_MASK),
            "Dwgs.User" => Some(Self::DWGS_USER),
            "Cmts.User" => Some(Self::CMTS_USER),
            "Eco1.User" => Some(Self::ECO1_USER),
            "Eco2.User" => Some(Self::ECO2_USER),
            "Edge.Cuts" => Some(Self::EDGE_CUTS),
            "Margin" => Some(Self::MARGIN),
            "F.CrtYd" => Some(Self::F_CRTYD),
            "B.CrtYd" => Some(Self::B_CRTYD),
            "F.Fab" => Some(Self::F_FAB),
            "B.Fab" => Some(Self::B_FAB),
            "Rescue" => Some(Self::RESCUE),
            _ => None,
        };
        if let Some(id) = fixed {
            return id.0;
        }
        if let Some(rest) = name.strip_prefix("User.")
            && let Some(n) = to_long(rest)
            && n > 0
        {
            return Self::USER_1.0 + (n as i32 - 1) * 2;
        }
        if name.starts_with("In") {
            // `Mid( 2 )` then `RemoveLast( 3 )` to drop ".Cu".
            let rest: Vec<char> = name.chars().skip(2).collect();
            let digits: String = rest[..rest.len().saturating_sub(3)].iter().collect();
            if let Some(n) = to_long(&digits)
                && n > 0
            {
                return Self::IN1_CU.0 + (n as i32 - 1) * 2;
            }
        }
        -1
    }
}

/// `wxString::ToLong`: the whole string must be a (signed) integer.
fn to_long(s: &str) -> Option<i64> {
    let t = s.trim_start();
    if t.is_empty() || t.starts_with('+') && t.len() == 1 {
        return None;
    }
    t.parse::<i64>().ok()
}

/// `LAYER_T`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerType {
    Undefined,
    Signal,
    Power,
    Mixed,
    Jumper,
    Aux,
    Front,
    Back,
}

impl LayerType {
    /// `LAYER::ParseType`: anything unknown, including "user", is undefined.
    pub fn parse(text: &str) -> LayerType {
        match text {
            "signal" => LayerType::Signal,
            "power" => LayerType::Power,
            "mixed" => LayerType::Mixed,
            "jumper" => LayerType::Jumper,
            "auxiliary" => LayerType::Aux,
            "front" => LayerType::Front,
            "back" => LayerType::Back,
            _ => LayerType::Undefined,
        }
    }

    /// `LAYER::ShowType`: an undefined type shows as "signal".
    pub fn show(self) -> &'static str {
        match self {
            LayerType::Power => "power",
            LayerType::Mixed => "mixed",
            LayerType::Jumper => "jumper",
            LayerType::Aux => "auxiliary",
            LayerType::Front => "front",
            LayerType::Back => "back",
            LayerType::Signal | LayerType::Undefined => "signal",
        }
    }
}

/// `LAYER`: what a board knows about one enabled layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerDef {
    /// `m_name`: the canonical name as the file gave it.
    pub name: String,
    /// `m_userName`: the name the user gave the layer, empty when there is none.
    pub user_name: String,
    /// `m_type`.
    pub layer_type: LayerType,
    /// `m_visible`: false when the file marks the layer `hide`.
    pub visible: bool,
}

impl LayerDef {
    /// The descriptor `BOARD::BOARD` gives a layer nobody has described: its standard name, no
    /// user name, and a type from where the layer sits.
    pub fn default_for(id: PcbLayerId) -> LayerDef {
        let layer_type = if id.is_copper() {
            LayerType::Signal
        } else if id >= PcbLayerId::USER_1 && id.0 & 1 == 1 {
            LayerType::Aux
        } else {
            LayerType::Undefined
        };
        LayerDef {
            name: id.standard_name(),
            user_name: String::new(),
            layer_type,
            visible: true,
        }
    }
}

/// The board's layers: the enabled ones, each with its descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerTable {
    layers: BTreeMap<PcbLayerId, LayerDef>,
}

impl Default for LayerTable {
    /// The layers of a board nobody has configured: `BOARD_DESIGN_SETTINGS` starts with every
    /// layer enabled, then sets two copper layers and four user layers.
    fn default() -> Self {
        let mut table = LayerTable {
            layers: BTreeMap::new(),
        };
        for id in [PcbLayerId::F_CU, PcbLayerId::B_CU] {
            table.enable(id);
        }
        // Every odd layer up to and including Rescue, then User.1 to User.4.
        for n in (1..=PcbLayerId::RESCUE.0).step_by(2) {
            table.enable(PcbLayerId(n));
        }
        for n in 0..4 {
            table.enable(PcbLayerId(PcbLayerId::USER_1.0 + 2 * n));
        }
        table
    }
}

impl LayerTable {
    /// A table with no layers enabled. Callers add layers with [`LayerTable::set_layer`].
    pub fn empty() -> LayerTable {
        LayerTable {
            layers: BTreeMap::new(),
        }
    }

    fn enable(&mut self, id: PcbLayerId) {
        self.layers
            .entry(id)
            .or_insert_with(|| LayerDef::default_for(id));
    }

    /// `BOARD::SetLayerDescr` for a layer that is also enabled.
    pub fn set_layer(&mut self, id: PcbLayerId, def: LayerDef) {
        self.layers.insert(id, def);
    }

    /// The part of `BOARD_DESIGN_SETTINGS::SetEnabledLayers` that adds layers a board can't do
    /// without, whatever the file lists. Each gets the default descriptor.
    pub fn enable_mandatory(&mut self) {
        for id in [
            PcbLayerId::B_CU,
            PcbLayerId::F_CU,
            PcbLayerId::B_CRTYD,
            PcbLayerId::F_CRTYD,
            PcbLayerId::EDGE_CUTS,
            PcbLayerId::MARGIN,
        ] {
            self.enable(id);
        }
    }

    pub fn is_enabled(&self, id: PcbLayerId) -> bool {
        self.layers.contains_key(&id)
    }

    pub fn get(&self, id: PcbLayerId) -> Option<&LayerDef> {
        self.layers.get(&id)
    }

    /// Every enabled layer, in layer-number order.
    pub fn iter(&self) -> impl Iterator<Item = (PcbLayerId, &LayerDef)> {
        self.layers.iter().map(|(id, def)| (*id, def))
    }

    /// The number of enabled copper layers: `GetCopperLayerCount`.
    pub fn copper_layer_count(&self) -> usize {
        self.layers.keys().filter(|id| id.is_copper()).count()
    }

    /// `BOARD::GetLayerType`.
    pub fn layer_type(&self, id: PcbLayerId) -> LayerType {
        if let Some(def) = self.layers.get(&id) {
            return def.layer_type;
        }
        if id >= PcbLayerId::USER_1 && !id.is_copper() {
            LayerType::Aux
        } else if id.is_copper() {
            LayerType::Signal
        } else {
            LayerType::Undefined
        }
    }

    /// `BOARD::GetLayerName`: the user's name for an enabled layer, else the standard one.
    pub fn layer_name(&self, id: PcbLayerId) -> String {
        match self.layers.get(&id) {
            Some(def) if !def.user_name.is_empty() => def.user_name.clone(),
            _ => id.standard_name(),
        }
    }

    /// `BOARD::recalcOpposites`: each layer's opposite, by layer number. Copper and the
    /// technical layers pair as `::FlipLayer` pairs them; then front and back user layers pair
    /// up, first by the part of their user names after the first `.`, then as consecutive
    /// front/back pairs whose names were both changed.
    pub fn opposites(&self) -> Vec<PcbLayerId> {
        let count = self.copper_layer_count();
        let mut opposite: Vec<PcbLayerId> = (0..PcbLayerId::COUNT)
            .map(|n| PcbLayerId(n).flipped(count))
            .collect();
        let unpaired = |opp: &[PcbLayerId], n: i32| opp[n as usize] == PcbLayerId(n);
        let side_type = |n: i32| {
            let t = self.layer_type(PcbLayerId(n));
            (t == LayerType::Front || t == LayerType::Back).then_some(t)
        };
        let user_name = |n: i32| {
            self.layers
                .get(&PcbLayerId(n))
                .map_or(String::new(), |d| d.user_name.clone())
        };
        let after_first_dot = |s: &str| {
            s.split_once('.')
                .map_or(String::new(), |(_, b)| b.to_string())
        };

        // Match up similarly named front/back user layers.
        let mut layer = PcbLayerId::USER_1.0;
        while layer < PcbLayerId::COUNT {
            if unpaired(&opposite, layer)
                && let Some(t) = side_type(layer)
            {
                let principal = after_first_dot(&user_name(layer));
                let mut ii = layer + 2;
                while ii < PcbLayerId::COUNT {
                    if unpaired(&opposite, ii)
                        && let Some(t2) = side_type(ii)
                        && t2 != t
                    {
                        let candidate = after_first_dot(&user_name(ii));
                        if !candidate.is_empty() && candidate == principal {
                            opposite[layer as usize] = PcbLayerId(ii);
                            opposite[ii as usize] = PcbLayerId(layer);
                            break;
                        }
                    }
                    ii += 2;
                }
            }
            layer += 2;
        }

        // Match up non-custom-named consecutive front/back user layer pairs.
        let renamed = |n: i32| {
            self.layers
                .get(&PcbLayerId(n))
                .is_some_and(|d| d.user_name != d.name)
        };
        let mut layer = PcbLayerId::USER_1.0;
        while layer < PcbLayerId::COUNT - 2 {
            let next = layer + 2;
            if unpaired(&opposite, layer)
                && unpaired(&opposite, next)
                && self.layer_type(PcbLayerId(layer)) == LayerType::Front
                && self.layer_type(PcbLayerId(next)) == LayerType::Back
                && renamed(layer)
                && renamed(next)
            {
                opposite[layer as usize] = PcbLayerId(next);
                opposite[next as usize] = PcbLayerId(layer);
            }
            layer += 2;
        }
        opposite
    }

    /// `BOARD::FlipLayer`: the layer's opposite on this board.
    pub fn flip_layer(&self, layer: PcbLayerId) -> PcbLayerId {
        if !(0..PcbLayerId::COUNT).contains(&layer.0) {
            return layer;
        }
        self.opposites()[layer.0 as usize]
    }

    /// `BOARD::GetEnabledLayers`.
    pub fn enabled_layers(&self) -> LayerSet {
        self.layers.keys().copied().collect()
    }

    /// `BOARD_DESIGN_SETTINGS::SetEnabledLayers`: exactly `set`, with the layers a board can't
    /// do without. A layer that stays keeps its descriptor; a new one gets the default.
    pub fn set_enabled_layers(&mut self, set: LayerSet) {
        self.layers.retain(|id, _| set.contains(*id));
        for id in set.seq() {
            self.enable(id);
        }
        self.enable_mandatory();
    }

    /// `BOARD_DESIGN_SETTINGS::SetCopperLayerCount`: F.Cu, B.Cu and the first inner layers,
    /// `count` copper layers in all; the other layers are left alone.
    pub fn set_copper_layer_count(&mut self, count: usize) {
        let mut set = LayerSet(self.enabled_layers().0 & !LayerSet::all_cu_mask().0);
        if count > 0 {
            set = set | LayerSet::all_cu_mask_of(count);
        }
        self.layers.retain(|id, _| set.contains(*id));
        for id in set.seq() {
            self.enable(id);
        }
    }

    /// `GetUserDefinedLayerCount`: the enabled layers of `LSET::UserDefinedLayersMask`.
    pub fn user_defined_layer_count(&self) -> usize {
        LayerSet(self.enabled_layers().0 & LayerSet::user_defined_layers_mask(45).0).count()
    }

    /// `BOARD_DESIGN_SETTINGS::SetUserDefinedLayerCount`: User.1 to User.`count`, and no other
    /// user-defined layer.
    pub fn set_user_defined_layer_count(&mut self, count: usize) {
        let all = LayerSet::user_defined_layers_mask(45);
        let set = LayerSet(
            (self.enabled_layers().0 & !all.0) | LayerSet::user_defined_layers_mask(count).0,
        );
        self.layers.retain(|id, _| set.contains(*id));
        for id in set.seq() {
            self.enable(id);
        }
    }

    /// `BOARD::SetLayerName`: an empty name clears the user's name; otherwise an enabled layer
    /// takes it, unless it holds a `"`. Gives whether the name was taken.
    pub fn set_layer_name(&mut self, id: PcbLayerId, name: &str) -> bool {
        let Some(def) = self.layers.get_mut(&id) else {
            return false;
        };
        if name.is_empty() {
            def.user_name.clear();
            return false;
        }
        if name.contains('"') {
            return false;
        }
        def.user_name = name.to_string();
        true
    }

    /// `BOARD::SetLayerType`: only an enabled layer takes one.
    pub fn set_layer_type(&mut self, id: PcbLayerId, layer_type: LayerType) -> bool {
        match self.layers.get_mut(&id) {
            Some(def) => {
                def.layer_type = layer_type;
                true
            }
            None => false,
        }
    }

    /// `LSET::CuStack`: enabled copper layers from front to back: F.Cu, the inner layers
    /// top-down, B.Cu last.
    pub fn cu_stack(&self) -> Vec<PcbLayerId> {
        let mut stack = Vec::new();
        if self.is_enabled(PcbLayerId::F_CU) {
            stack.push(PcbLayerId::F_CU);
        }
        stack.extend(
            self.layers
                .keys()
                .copied()
                .filter(|id| id.is_copper() && *id >= PcbLayerId::IN1_CU),
        );
        if self.is_enabled(PcbLayerId::B_CU) {
            stack.push(PcbLayerId::B_CU);
        }
        stack
    }

    /// `LSET::TechAndUserUIOrder`: the enabled non-copper layers in the order the board file
    /// lists them: the technical and fixed user layers in a set order, then the numbered user
    /// layers.
    pub fn tech_and_user_order(&self) -> Vec<PcbLayerId> {
        let fixed = [
            PcbLayerId::F_ADHES,
            PcbLayerId::B_ADHES,
            PcbLayerId::F_PASTE,
            PcbLayerId::B_PASTE,
            PcbLayerId::F_SILKS,
            PcbLayerId::B_SILKS,
            PcbLayerId::F_MASK,
            PcbLayerId::B_MASK,
            PcbLayerId::DWGS_USER,
            PcbLayerId::CMTS_USER,
            PcbLayerId::ECO1_USER,
            PcbLayerId::ECO2_USER,
            PcbLayerId::EDGE_CUTS,
            PcbLayerId::MARGIN,
            PcbLayerId::F_CRTYD,
            PcbLayerId::B_CRTYD,
            PcbLayerId::F_FAB,
            PcbLayerId::B_FAB,
        ];
        let mut order: Vec<PcbLayerId> = fixed
            .into_iter()
            .filter(|id| self.is_enabled(*id))
            .collect();
        order.extend(
            self.layers
                .keys()
                .copied()
                .filter(|id| id.0 & 1 == 1 && *id >= PcbLayerId::USER_1),
        );
        order
    }
}

/// `LSET`: a set of layers, one bit per `PCB_LAYER_ID` (128 of them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub struct LayerSet(pub u128);

impl LayerSet {
    pub const fn new() -> LayerSet {
        LayerSet(0)
    }

    /// `LSET( { ... } )`.
    pub fn from_layers(layers: &[PcbLayerId]) -> LayerSet {
        let mut set = LayerSet::new();
        for l in layers {
            set.set(*l);
        }
        set
    }

    /// `LSET::AllCuMask`: F.Cu, B.Cu and the thirty inner layers.
    pub fn all_cu_mask() -> LayerSet {
        // `MAX_CU_LAYERS` is 32: the even bits 0 to 62.
        LayerSet(0x5555_5555_5555_5555)
    }

    /// `LSET::AllCuMask( count )`: F.Cu, B.Cu and the first `count - 2` inner layers.
    pub fn all_cu_mask_of(count: usize) -> LayerSet {
        (0..PcbLayerId::COUNT)
            .map(PcbLayerId)
            .filter(|l| l.in_copper_stack(count))
            .collect()
    }

    /// `LSET::InternalCuMask`: the thirty inner copper layers.
    pub fn internal_cu_mask() -> LayerSet {
        LayerSet(
            LayerSet::all_cu_mask().0
                & !LayerSet::from_layers(&[PcbLayerId::F_CU, PcbLayerId::B_CU]).0,
        )
    }

    /// `LSET::UserDefinedLayersMask( count )`: User.1 to User.`count`, at most User.45.
    pub fn user_defined_layers_mask(count: usize) -> LayerSet {
        (0..count.min(45))
            .map(|n| PcbLayerId(PcbLayerId::USER_1.0 + 2 * n as i32))
            .collect()
    }

    pub fn set(&mut self, id: PcbLayerId) {
        if (0..PcbLayerId::COUNT).contains(&id.0) {
            self.0 |= 1u128 << id.0;
        }
    }

    pub fn contains(&self, id: PcbLayerId) -> bool {
        (0..PcbLayerId::COUNT).contains(&id.0) && self.0 & (1u128 << id.0) != 0
    }

    /// `BASE_SET::FmtHex`: 32 nibbles, most significant first, with `_` after every eighth.
    pub fn fmt_hex(&self) -> String {
        let digits = format!("{:032x}", self.0);
        let mut out = String::with_capacity(36);
        for (i, c) in digits.chars().enumerate() {
            if i > 0 && i % 8 == 0 {
                out.push('_');
            }
            out.push(c);
        }
        out
    }

    /// `BASE_SET::ParseHex` on a set of `size` bits: reads from the end of the text, skips
    /// `_`, and stops at the first character that isn't a hex digit or once the set is full.
    pub fn parse_hex(text: &str, size: u32) -> LayerSet {
        let mut tmp = 0u128;
        let mut nibble_ndx = 0u32;
        for c in text.bytes().rev() {
            if c == b'_' {
                continue;
            }
            let nibble = match c {
                b'0'..=b'9' => u128::from(c - b'0'),
                b'a'..=b'f' => u128::from(c - b'a' + 10),
                b'A'..=b'F' => u128::from(c - b'A' + 10),
                _ => break,
            };
            let mut bit = nibble_ndx * 4;
            for ndx in 0..4 {
                if bit >= size {
                    break;
                }
                if nibble & (1 << ndx) != 0 {
                    tmp |= 1u128 << bit;
                }
                bit += 1;
            }
            if bit >= size {
                break;
            }
            nibble_ndx += 1;
        }
        LayerSet(tmp)
    }

    /// `LSET::Seq`: the set layers in layer-number order.
    pub fn seq(&self) -> Vec<PcbLayerId> {
        // Each set bit, lowest first: the layers in order of their number. All 128 bits
        // are layers (`PcbLayerId::COUNT`).
        let mut bits = self.0;
        let mut out = Vec::with_capacity(bits.count_ones() as usize);
        while bits != 0 {
            out.push(PcbLayerId(bits.trailing_zeros() as i32));
            bits &= bits - 1;
        }
        out
    }

    /// `LSET::count`.
    pub fn count(&self) -> usize {
        self.0.count_ones() as usize
    }

    /// `LSET::SideSpecificMask`: the front and back technical layers and every copper layer.
    pub fn side_specific_mask() -> LayerSet {
        let tech = LayerSet::from_layers(&[
            PcbLayerId::B_SILKS,
            PcbLayerId::B_MASK,
            PcbLayerId::B_ADHES,
            PcbLayerId::B_PASTE,
            PcbLayerId::B_CRTYD,
            PcbLayerId::B_FAB,
            PcbLayerId::F_SILKS,
            PcbLayerId::F_MASK,
            PcbLayerId::F_ADHES,
            PcbLayerId::F_PASTE,
            PcbLayerId::F_CRTYD,
            PcbLayerId::F_FAB,
        ]);
        tech | LayerSet::all_cu_mask()
    }

    /// `LSET::PhysicalLayersMask`: every copper layer, and the silkscreen, mask, adhesive and
    /// paste layers of both sides.
    pub fn physical_layers_mask() -> LayerSet {
        let tech = LayerSet::from_layers(&[
            PcbLayerId::B_SILKS,
            PcbLayerId::B_MASK,
            PcbLayerId::B_ADHES,
            PcbLayerId::B_PASTE,
            PcbLayerId::F_SILKS,
            PcbLayerId::F_MASK,
            PcbLayerId::F_ADHES,
            PcbLayerId::F_PASTE,
        ]);
        tech | LayerSet::all_cu_mask()
    }

    /// `LSET::SeqStackupForPlotting`: the set layers in plotting order, bottom to top.
    pub fn seq_stackup_for_plotting(&self) -> Vec<PcbLayerId> {
        let seq = |ids: &[PcbLayerId]| -> Vec<PcbLayerId> {
            ids.iter().copied().filter(|l| self.contains(*l)).collect()
        };
        let mut out = seq(&[
            PcbLayerId::B_CU,
            PcbLayerId::B_MASK,
            PcbLayerId::B_PASTE,
            PcbLayerId::B_SILKS,
            PcbLayerId::B_ADHES,
            PcbLayerId::B_CRTYD,
            PcbLayerId::B_FAB,
        ]);
        // Copper layers, back to front, without B.Cu (already in the sequence).
        let copper: Vec<PcbLayerId> = (0..PcbLayerId::COUNT)
            .map(PcbLayerId)
            .filter(|l| l.is_copper() && *l != PcbLayerId::B_CU && self.contains(*l))
            .collect();
        out.extend(copper.into_iter().rev());
        out.extend(seq(&[
            PcbLayerId::F_MASK,
            PcbLayerId::F_PASTE,
            PcbLayerId::F_SILKS,
            PcbLayerId::F_ADHES,
            PcbLayerId::F_CRTYD,
            PcbLayerId::F_FAB,
            PcbLayerId::DWGS_USER,
            PcbLayerId::CMTS_USER,
            PcbLayerId::ECO1_USER,
            PcbLayerId::ECO2_USER,
        ]));
        let user: Vec<PcbLayerId> = (0..PcbLayerId::COUNT)
            .map(PcbLayerId)
            .filter(|l| !l.is_copper() && *l >= PcbLayerId::USER_1 && self.contains(*l))
            .collect();
        out.extend(user.into_iter().rev());
        out.extend(seq(&[PcbLayerId::MARGIN, PcbLayerId::EDGE_CUTS]));
        out
    }
}

impl std::ops::BitOr for LayerSet {
    type Output = LayerSet;

    fn bitor(self, rhs: LayerSet) -> LayerSet {
        LayerSet(self.0 | rhs.0)
    }
}

impl FromIterator<PcbLayerId> for LayerSet {
    fn from_iter<T: IntoIterator<Item = PcbLayerId>>(iter: T) -> LayerSet {
        let mut set = LayerSet::new();
        for l in iter {
            set.set(l);
        }
        set
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The layers of a set are those of its bits, lowest first, for sets of every kind.
    #[test]
    fn a_sets_layers_are_its_bits_in_order() {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut sets = vec![0u128, u128::MAX, 1, 1 << 127, LayerSet::all_cu_mask().0];
        for _ in 0..1000 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let hi = u128::from(seed);
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            sets.push((hi << 64 | u128::from(seed)) & u128::from(seed).rotate_left(7));
        }
        for bits in sets {
            let set = LayerSet(bits);
            let each: Vec<PcbLayerId> = (0..PcbLayerId::COUNT)
                .map(PcbLayerId)
                .filter(|l| set.contains(*l))
                .collect();
            assert_eq!(set.seq(), each, "{bits:x}");
        }
    }

    /// The copper and user-defined counts set those layers and leave the rest; a layer that
    /// comes back starts with its default descriptor.
    #[test]
    fn the_layer_counts_set_their_layers() {
        let mut table = LayerTable::default();
        assert!(table.set_layer_name(PcbLayerId::B_CU, "Bottom"));
        table.set_copper_layer_count(6);
        assert_eq!(table.copper_layer_count(), 6);
        assert!(table.is_enabled(PcbLayerId(4 + 2 * 3)));
        assert!(!table.is_enabled(PcbLayerId(4 + 2 * 4)));
        assert_eq!(table.layer_name(PcbLayerId::B_CU), "Bottom");
        assert_eq!(table.user_defined_layer_count(), 4);
        table.set_user_defined_layer_count(1);
        assert_eq!(table.user_defined_layer_count(), 1);
        assert!(table.is_enabled(PcbLayerId::USER_1));
        assert!(table.is_enabled(PcbLayerId::DWGS_USER));
        assert!(table.set_layer_name(PcbLayerId::USER_1, "Notes"));
        assert!(!table.set_layer_name(PcbLayerId::USER_1, "a\"b"));
        table.set_user_defined_layer_count(0);
        table.set_user_defined_layer_count(1);
        assert_eq!(table.layer_name(PcbLayerId::USER_1), "User.1");
        assert!(!table.set_layer_name(PcbLayerId(41), "Off"));
        table.set_copper_layer_count(2);
        assert_eq!(
            LayerSet(table.enabled_layers().0 & LayerSet::all_cu_mask().0),
            LayerSet::from_layers(&[PcbLayerId::F_CU, PcbLayerId::B_CU])
        );
    }

    #[test]
    fn names_follow_lset_name() {
        assert_eq!(PcbLayerId::F_CU.name(), "F.Cu");
        assert_eq!(PcbLayerId(4).name(), "In1.Cu");
        assert_eq!(PcbLayerId(62).name(), "In30.Cu");
        assert_eq!(PcbLayerId::USER_1.name(), "User.1");
        assert_eq!(PcbLayerId(127).name(), "User.45");
        assert_eq!(PcbLayerId::RESCUE.name(), "Rescue");
    }

    #[test]
    fn standard_names_are_the_long_ones() {
        assert_eq!(PcbLayerId::F_ADHES.standard_name(), "F.Adhesive");
        assert_eq!(PcbLayerId::F_CRTYD.standard_name(), "F.Courtyard");
        assert_eq!(PcbLayerId::DWGS_USER.standard_name(), "User.Drawings");
        assert_eq!(PcbLayerId(41).standard_name(), "User.2");
        assert_eq!(PcbLayerId(6).standard_name(), "In2.Cu");
    }

    #[test]
    fn name_to_layer_numbers_inner_layers() {
        assert_eq!(PcbLayerId::name_to_layer("In3.Cu"), 8);
        assert_eq!(PcbLayerId::name_to_layer("User.2"), 41);
        assert_eq!(PcbLayerId::name_to_layer("Inner1.Cu"), -1);
        assert_eq!(PcbLayerId::name_to_layer("nonsense"), -1);
    }

    #[test]
    fn default_table_is_a_two_layer_board_with_four_user_layers() {
        let t = LayerTable::default();
        assert_eq!(t.copper_layer_count(), 2);
        assert_eq!(t.cu_stack(), vec![PcbLayerId::F_CU, PcbLayerId::B_CU]);
        let order = t.tech_and_user_order();
        assert_eq!(order.first(), Some(&PcbLayerId::F_ADHES));
        assert_eq!(order.last(), Some(&PcbLayerId(45)));
        assert!(!order.contains(&PcbLayerId::RESCUE));
    }

    #[test]
    fn layer_set_hex_matches_the_lset_formatting_test() {
        let set = LayerSet::from_layers(&[PcbLayerId::F_CU, PcbLayerId::IN1_CU, PcbLayerId(6)]);
        assert_eq!(set.fmt_hex(), "00000000_00000000_00000000_00000051");
        assert_eq!(LayerSet::parse_hex(&set.fmt_hex(), 128), set);
    }

    #[test]
    fn layer_set_parse_hex_stops_at_the_size_and_at_junk() {
        // Only 8 bits fit.
        assert_eq!(LayerSet::parse_hex("ffff", 8), LayerSet(0xff));
        // Junk stops the read: the digits before it are not seen.
        assert_eq!(LayerSet::parse_hex("1fxz1", 128), LayerSet(1));
    }

    #[test]
    fn all_cu_mask_is_the_32_copper_bits() {
        let mask = LayerSet::all_cu_mask();
        assert!(mask.contains(PcbLayerId::F_CU) && mask.contains(PcbLayerId::IN30_CU));
        assert!(!mask.contains(PcbLayerId::F_MASK));
        assert_eq!(mask.0.count_ones(), 32);
    }
}
