// Ported from KiCad: pcbnew/board_design_settings.cpp (constructor defaults, GetLayerClass), include/board_design_settings.h, include/board_design_settings_defaults.h, pcbnew/drill/drill_symbol_profile.cpp, pcbnew/drill/drill_symbol_profile.h, common/project/net_settings.cpp @ 717864d
// Deliberate differences: BOARD_DESIGN_SETTINGS is a settings object tied to the project file; this is plain data with the same constructor defaults, for the fields a board file reads or writes. DRC severities, meander and BOM settings, and the other project-only fields aren't modelled. Values the legacy `setup` tokens fed into the default net class or the project file are kept in `LegacyDesignSettings` and `NetSettings`, as read.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::{BTreeMap, BTreeSet};

use crate::project::NetClass;
use crate::{BoardStackup, PcbLayerId, PcbPlotParams};
use lf_geom::mm_to_iu;

/// `LAYER_CLASS_*`: how defaults are grouped by layer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerClass {
    Silk = 0,
    Copper = 1,
    Edges = 2,
    Courtyard = 3,
    Fab = 4,
    Others = 5,
}

impl LayerClass {
    /// `BOARD_DESIGN_SETTINGS::GetLayerClass`.
    pub fn of(layer: PcbLayerId) -> LayerClass {
        if layer == PcbLayerId::F_SILKS || layer == PcbLayerId::B_SILKS {
            LayerClass::Silk
        } else if layer.is_copper() {
            LayerClass::Copper
        } else if layer == PcbLayerId::EDGE_CUTS {
            LayerClass::Edges
        } else if layer == PcbLayerId::F_CRTYD || layer == PcbLayerId::B_CRTYD {
            LayerClass::Courtyard
        } else if layer == PcbLayerId::F_FAB || layer == PcbLayerId::B_FAB {
            LayerClass::Fab
        } else {
            LayerClass::Others
        }
    }
}

/// `LAYER_CLASS_COUNT`.
pub const LAYER_CLASS_COUNT: usize = 6;

/// `ZONE_LAYER_PROPERTIES`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ZoneLayerProperties {
    /// `hatching_offset`, as x and y in internal units.
    pub hatching_offset: Option<(i32, i32)>,
}

/// `DRILL_GROUP_KEY`, in the enum's order (the order `std::set` iterates).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum DrillGroupKey {
    Size,
    Slot,
    Plating,
    Span,
    Operation,
    HoleFunction,
    Protection,
    PostMachining,
}

impl DrillGroupKey {
    pub const ALL: [DrillGroupKey; 8] = [
        DrillGroupKey::Size,
        DrillGroupKey::Slot,
        DrillGroupKey::Plating,
        DrillGroupKey::Span,
        DrillGroupKey::Operation,
        DrillGroupKey::HoleFunction,
        DrillGroupKey::Protection,
        DrillGroupKey::PostMachining,
    ];

    /// `DrillGroupKeyToken`.
    pub fn token(self) -> &'static str {
        match self {
            DrillGroupKey::Size => "size",
            DrillGroupKey::Slot => "slot",
            DrillGroupKey::Plating => "plating",
            DrillGroupKey::Span => "span",
            DrillGroupKey::Operation => "operation",
            DrillGroupKey::HoleFunction => "hole_function",
            DrillGroupKey::Protection => "protection",
            DrillGroupKey::PostMachining => "post_machining",
        }
    }

    /// `DrillGroupKeyFromToken`.
    pub fn from_token(token: &str) -> Option<DrillGroupKey> {
        Self::ALL.into_iter().find(|k| k.token() == token)
    }
}

/// `DRILL_MARK_POLICY`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrillMarkPolicy {
    Shapes,
    Letters,
    ShapesThenLetters,
    SizeText,
}

impl DrillMarkPolicy {
    /// `DrillMarkPolicyToken`.
    pub fn token(self) -> &'static str {
        match self {
            DrillMarkPolicy::Shapes => "shapes",
            DrillMarkPolicy::Letters => "letters",
            DrillMarkPolicy::ShapesThenLetters => "shapes_then_letters",
            DrillMarkPolicy::SizeText => "size_text",
        }
    }

    /// `DrillMarkPolicyFromToken`.
    pub fn from_token(token: &str) -> Option<DrillMarkPolicy> {
        [
            DrillMarkPolicy::Shapes,
            DrillMarkPolicy::Letters,
            DrillMarkPolicy::ShapesThenLetters,
            DrillMarkPolicy::SizeText,
        ]
        .into_iter()
        .find(|p| p.token() == token)
    }
}

/// `DRILL_MARK_MODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrillMarkMode {
    Shape,
    Letter,
    SizeText,
}

impl DrillMarkMode {
    /// `DrillMarkModeToken`.
    pub fn token(self) -> &'static str {
        match self {
            DrillMarkMode::Shape => "shape",
            DrillMarkMode::Letter => "letter",
            DrillMarkMode::SizeText => "size_text",
        }
    }

    /// `DrillMarkModeFromToken`.
    pub fn from_token(token: &str) -> Option<DrillMarkMode> {
        [
            DrillMarkMode::Shape,
            DrillMarkMode::Letter,
            DrillMarkMode::SizeText,
        ]
        .into_iter()
        .find(|m| m.token() == token)
    }
}

/// `DRILL_SYMBOL_ASSIGNMENT`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrillSymbolAssignment {
    pub mark_mode: DrillMarkMode,
    pub shape_index: i32,
    pub letter: String,
    pub description: String,
}

impl Default for DrillSymbolAssignment {
    fn default() -> Self {
        DrillSymbolAssignment {
            mark_mode: DrillMarkMode::Shape,
            shape_index: 0,
            letter: String::new(),
            description: String::new(),
        }
    }
}

/// `DRILL_TOLERANCE`: the allowed deviation of a drilled diameter, both as positive magnitudes
/// in internal units.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DrillTolerance {
    pub plus: i32,
    pub minus: i32,
}

impl DrillTolerance {
    /// `FromEntry`: entered values may carry a sign. Zero both ways states nothing, so there is
    /// no tolerance.
    pub fn from_entry(plus: i32, minus: i32) -> Option<DrillTolerance> {
        // The clamp keeps abs defined for a field that saturated at i32::MIN.
        let tol = DrillTolerance {
            plus: plus.max(-i32::MAX).abs(),
            minus: minus.max(-i32::MAX).abs(),
        };
        (tol != DrillTolerance::default()).then_some(tol)
    }
}

/// `DRILL_SYMBOL_PROFILE`. `operator==` ignores the profile's UUID, which a board file doesn't
/// carry, so this struct has none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrillSymbolProfile {
    pub name: String,
    pub group_by: BTreeSet<DrillGroupKey>,
    pub mark_policy: DrillMarkPolicy,
    pub symbol_size: i32,
    pub symbol_width: i32,
    pub freeze_assignments: bool,
    /// `GetPlatedTolerance`: the board-wide tolerance of plated holes, unset until the user
    /// states one.
    pub plated_tolerance: Option<DrillTolerance>,
    /// `GetNonPlatedTolerance`.
    pub non_plated_tolerance: Option<DrillTolerance>,
    /// `ToleranceOverrides`: a tolerance stated for one drilled diameter of one hole class,
    /// keyed by (not plated, diameter) and ordered as `std::map<std::pair<bool, int>, ...>` is.
    pub tolerance_overrides: BTreeMap<(bool, i32), DrillTolerance>,
    /// `Assignments`, ordered by key as `std::map<std::string, ...>` is.
    pub assignments: BTreeMap<String, DrillSymbolAssignment>,
}

impl Default for DrillSymbolProfile {
    /// `DRILL_SYMBOL_PROFILE::DRILL_SYMBOL_PROFILE`.
    fn default() -> Self {
        DrillSymbolProfile {
            name: String::new(),
            group_by: BTreeSet::from([
                DrillGroupKey::Size,
                DrillGroupKey::Slot,
                DrillGroupKey::Plating,
                DrillGroupKey::Span,
                DrillGroupKey::Operation,
                DrillGroupKey::PostMachining,
            ]),
            mark_policy: DrillMarkPolicy::ShapesThenLetters,
            symbol_size: mm_to_iu(1.5),
            symbol_width: mm_to_iu(0.15),
            freeze_assignments: true,
            plated_tolerance: None,
            non_plated_tolerance: None,
            tolerance_overrides: BTreeMap::new(),
            assignments: BTreeMap::new(),
        }
    }
}

impl DrillSymbolProfile {
    /// `IsGroupedBy`.
    pub fn is_grouped_by(&self, key: DrillGroupKey) -> bool {
        self.group_by.contains(&key)
    }

    /// `GetToleranceOverride`.
    pub fn tolerance_override(&self, not_plated: bool, diameter: i32) -> Option<DrillTolerance> {
        self.tolerance_overrides
            .get(&(not_plated, diameter))
            .copied()
    }

    /// `SetToleranceOverride`: `None` falls back to the class default again.
    pub fn set_tolerance_override(
        &mut self,
        not_plated: bool,
        diameter: i32,
        tol: Option<DrillTolerance>,
    ) {
        match tol {
            Some(tol) => {
                self.tolerance_overrides.insert((not_plated, diameter), tol);
            }
            None => {
                self.tolerance_overrides.remove(&(not_plated, diameter));
            }
        }
    }

    /// `ToleranceFor( bool, int )`: the size override if there is one, else the class default.
    pub fn tolerance_for(&self, not_plated: bool, diameter: i32) -> Option<DrillTolerance> {
        self.tolerance_override(not_plated, diameter)
            .or(if not_plated {
                self.non_plated_tolerance
            } else {
                self.plated_tolerance
            })
    }

    /// `ToleranceFor( const DRILL_OPERATION& )`: the tolerance a hole reports to the chart. A
    /// backdrill is never covered, as the plated and non-plated values describe finished holes.
    pub fn tolerance_for_operation(
        &self,
        op: &crate::drill_operation::DrillOperation,
    ) -> Option<DrillTolerance> {
        if op.is_backdrill() {
            return None;
        }
        self.tolerance_for(op.not_plated, op.diameter)
    }

    /// `ApplyIpc6012Class2`: +/-0.076 mm plated and +/-0.050 mm non-plated.
    pub fn apply_ipc6012_class2(&mut self) {
        let plated = mm_to_iu(0.076);
        let non_plated = mm_to_iu(0.050);
        self.plated_tolerance = Some(DrillTolerance {
            plus: plated,
            minus: plated,
        });
        self.non_plated_tolerance = Some(DrillTolerance {
            plus: non_plated,
            minus: non_plated,
        });
    }

    /// `GetAssignment`.
    pub fn assignment(&self, key: &str) -> Option<&DrillSymbolAssignment> {
        self.assignments.get(key)
    }

    /// `GroupKeyString`: the identity of the group an operation falls in, under this profile's
    /// grouping. Copper ordinals stand for the layers, so a stackup rename keeps the key.
    pub fn group_key_string(&self, op: &crate::drill_operation::DrillOperation) -> String {
        let mut key = String::from("v1");
        if self.is_grouped_by(DrillGroupKey::Size) {
            key += &format!("|d{}", op.diameter);
        }
        if self.is_grouped_by(DrillGroupKey::Slot) {
            if op.is_slot {
                key += &format!("|s{}x{}", op.size_xy.x, op.size_xy.y);
            } else {
                key += "|s-";
            }
        }
        if self.is_grouped_by(DrillGroupKey::Plating) {
            key += if op.not_plated { "|p0" } else { "|p1" };
        }
        if self.is_grouped_by(DrillGroupKey::Span) {
            key += &format!(
                "|L{}-{}",
                copper_layer_to_ordinal(op.top_layer),
                copper_layer_to_ordinal(op.bottom_layer)
            );
        }
        if self.is_grouped_by(DrillGroupKey::Operation) {
            key += &format!("|k{}", op.kind as i32);
        }
        if self.is_grouped_by(DrillGroupKey::HoleFunction) {
            key += &format!("|a{}", op.attribute as i32);
        }
        if self.is_grouped_by(DrillGroupKey::Protection) {
            let b = |v: bool| u8::from(v);
            key += &format!(
                "|r{}{}{}{}{}{}{}{}",
                b(op.filled),
                b(op.capped),
                b(op.top_covered),
                b(op.bottom_covered),
                b(op.top_plugged),
                b(op.bottom_plugged),
                b(op.top_tented),
                b(op.bottom_tented)
            );
        }
        if self.is_grouped_by(DrillGroupKey::PostMachining) {
            let (f, k) = (&op.front_post_machining, &op.back_post_machining);
            key += &format!(
                "|m{}:{}:{}:{}/{}:{}:{}:{}",
                f.mode_value(),
                f.size,
                f.depth,
                f.angle,
                k.mode_value(),
                k.size,
                k.depth,
                k.angle
            );
        }
        key
    }
}

/// `CopperLayerToOrdinal`: F.Cu is 0, B.Cu is `MAX_CU_LAYERS - 1` and an inner layer its
/// number. A layer that isn't copper is 0.
fn copper_layer_to_ordinal(layer: PcbLayerId) -> i32 {
    match layer {
        PcbLayerId::F_CU => 0,
        PcbLayerId::B_CU => 31,
        l if l.is_copper() => (l.0 - PcbLayerId::B_CU.0) / 2,
        _ => 0,
    }
}

/// `NET_SETTINGS`: the net classes a legacy board file carries. Current files keep these in
/// the project file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetSettings {
    /// `GetDefaultNetclass`.
    pub default_netclass: NetClass,
    /// `m_netClasses`, in the order the file listed them.
    pub netclasses: Vec<NetClass>,
    /// `SetNetclassPatternAssignment`: a net name pattern and the class it assigns, in the
    /// order the file listed them.
    pub netclass_patterns: Vec<(String, String)>,
    /// `BOARD::m_LegacyNetclassesLoaded`: the file held a `net_class` section, so these
    /// classes replace the project's when the board is loaded with it.
    pub legacy_loaded: bool,
}

impl Default for NetSettings {
    /// `NET_SETTINGS::NET_SETTINGS`: a default class that outranks nothing.
    fn default() -> Self {
        NetSettings {
            default_netclass: NetClass {
                name: NetClass::DEFAULT_NAME.to_string(),
                description: "This is the default net class.".to_string(),
                priority: Some(i32::MAX),
                ..NetClass::default()
            },
            netclasses: Vec::new(),
            netclass_patterns: Vec::new(),
            legacy_loaded: false,
        }
    }
}

impl NetSettings {
    /// `HasNetclass`.
    pub fn has_netclass(&self, name: &str) -> bool {
        self.netclasses.iter().any(|c| c.name == name)
    }
}

/// Values that legacy `setup` tokens set and that current files keep in the project file. A
/// board file written today carries none of them, so none are written back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegacyDesignSettings {
    /// `m_TrackWidthList`: the first entry stands in for the net class width.
    pub track_width_list: Vec<i32>,
    /// `m_ViasDimensionsList`: diameter and drill; the first stands in for the net class.
    pub vias_dimensions_list: Vec<(i32, i32)>,
    /// `m_DiffPairDimensionsList`: width, gap and via gap.
    pub diff_pair_dimensions_list: Vec<(i32, i32, i32)>,
    pub min_clearance: i32,
    pub track_min_width: i32,
    pub vias_min_annular_width: i32,
    pub vias_min_size: i32,
    pub min_through_drill: i32,
    pub micro_vias_min_size: i32,
    pub micro_vias_min_drill: i32,
    pub copper_edge_clearance: i32,
    pub hole_to_hole_min: i32,
    pub max_error: i32,
    /// `ZONE_SETTINGS::m_ZoneClearance`, only when the file set it.
    pub zone_clearance: Option<i32>,
    /// `m_LineThickness`, by [`LayerClass`].
    pub line_thickness: [i32; LAYER_CLASS_COUNT],
    /// `m_TextSize`, by [`LayerClass`]: width and height.
    pub text_size: [(i32, i32); LAYER_CLASS_COUNT],
    /// `m_TextThickness`.
    pub text_thickness: [i32; LAYER_CLASS_COUNT],
    /// `m_TextItalic`.
    pub text_italic: [bool; LAYER_CLASS_COUNT],
    /// `m_TextUpright`.
    pub text_upright: [bool; LAYER_CLASS_COUNT],
    /// `m_DimensionUnitsMode` (`DIM_UNITS_MODE`): inch, mils, mm, automatic.
    pub dimension_units_mode: i32,
    /// `m_DimensionPrecision` (`DIM_PRECISION`).
    pub dimension_precision: i32,
    /// `BOARD::m_LegacyDesignSettingsLoaded`: the file's setup held one of the tokens that set
    /// these, so a project the board is loaded with takes them, rather than the board taking
    /// the project's. Only opening a board reads it. Text for a replica doesn't carry it, and
    /// its `(max_error ...)` token sets it when read back.
    pub loaded: bool,
}

impl Default for LegacyDesignSettings {
    /// The `BOARD_DESIGN_SETTINGS` constructor's values.
    fn default() -> Self {
        let class = |line: f64, size: f64, width: f64| {
            (
                mm_to_iu(line),
                (mm_to_iu(size), mm_to_iu(size)),
                mm_to_iu(width),
            )
        };
        // Silk, copper, edges, courtyard, fab, others.
        let by_class = [
            class(0.1, 1.0, 0.1),
            class(0.2, 1.5, 0.3),
            class(0.05, 1.0, 0.15),
            class(0.05, 1.0, 0.15),
            class(0.1, 1.0, 0.15),
            class(0.1, 1.0, 0.15),
        ];
        LegacyDesignSettings {
            track_width_list: Vec::new(),
            vias_dimensions_list: Vec::new(),
            diff_pair_dimensions_list: Vec::new(),
            min_clearance: mm_to_iu(0.0),
            track_min_width: mm_to_iu(0.2),
            vias_min_annular_width: mm_to_iu(0.5 - 0.3) / 2,
            vias_min_size: mm_to_iu(0.5),
            min_through_drill: mm_to_iu(0.3),
            micro_vias_min_size: mm_to_iu(0.2),
            micro_vias_min_drill: mm_to_iu(0.1),
            copper_edge_clearance: mm_to_iu(0.5),
            hole_to_hole_min: mm_to_iu(0.25),
            max_error: mm_to_iu(0.005),
            zone_clearance: None,
            line_thickness: by_class.map(|c| c.0),
            text_size: by_class.map(|c| c.1),
            text_thickness: by_class.map(|c| c.2),
            text_italic: [false; LAYER_CLASS_COUNT],
            text_upright: [false; LAYER_CLASS_COUNT],
            dimension_units_mode: 3,
            dimension_precision: 4,
            loaded: false,
        }
    }
}

/// `BOARD_DESIGN_SETTINGS`, for the fields a board file reads and writes.
#[derive(Debug, Clone, PartialEq)]
pub struct BoardDesignSettings {
    /// `GetBoardThickness`: `(general (thickness ...))`.
    pub board_thickness: i32,
    /// `m_SolderMaskExpansion`.
    pub solder_mask_expansion: i32,
    /// `m_SolderMaskMinWidth`.
    pub solder_mask_min_width: i32,
    /// `m_SolderPasteMargin`.
    pub solder_paste_margin: i32,
    /// `m_SolderPasteMarginRatio`.
    pub solder_paste_margin_ratio: f64,
    /// `m_AllowSoldermaskBridgesInFPs`.
    pub allow_soldermask_bridges_in_fps: bool,
    pub tent_vias_front: bool,
    pub tent_vias_back: bool,
    pub cover_vias_front: bool,
    pub cover_vias_back: bool,
    pub plug_vias_front: bool,
    pub plug_vias_back: bool,
    /// `m_CapVias`.
    pub cap_vias: bool,
    /// `m_FillVias`.
    pub fill_vias: bool,
    /// `m_ZoneLayerProperties`.
    pub zone_layer_properties: BTreeMap<PcbLayerId, ZoneLayerProperties>,
    /// `GetAuxOrigin`, in internal units.
    pub aux_origin: (i32, i32),
    /// `GetGridOrigin`.
    pub grid_origin: (i32, i32),
    /// `GetDrillSymbolProfile`.
    pub drill_symbol_profile: DrillSymbolProfile,
    /// `GetStackupDescriptor`.
    pub stackup: BoardStackup,
    /// `m_HasStackup`: whether the stackup is written to the board file.
    pub has_stackup: bool,
    /// `BOARD::GetPlotOptions`. KiCad keeps these on the board; the design settings hold
    /// them here, next to the other `setup` values.
    pub plot_params: PcbPlotParams,
    /// The net classes a legacy board file carries.
    pub net_settings: NetSettings,
    /// Values only legacy `setup` tokens set.
    pub legacy: LegacyDesignSettings,
}

impl Default for BoardDesignSettings {
    /// The `BOARD_DESIGN_SETTINGS` constructor's values.
    fn default() -> Self {
        BoardDesignSettings {
            board_thickness: mm_to_iu(1.6),
            solder_mask_expansion: 0,
            solder_mask_min_width: 0,
            solder_paste_margin: 0,
            solder_paste_margin_ratio: 0.0,
            allow_soldermask_bridges_in_fps: false,
            tent_vias_front: true,
            tent_vias_back: true,
            cover_vias_front: false,
            cover_vias_back: false,
            plug_vias_front: false,
            plug_vias_back: false,
            cap_vias: false,
            fill_vias: false,
            zone_layer_properties: BTreeMap::new(),
            aux_origin: (0, 0),
            grid_origin: (0, 0),
            drill_symbol_profile: DrillSymbolProfile::default(),
            stackup: BoardStackup::default(),
            has_stackup: false,
            plot_params: PcbPlotParams::default(),
            net_settings: NetSettings::default(),
            legacy: LegacyDesignSettings::default(),
        }
    }
}
