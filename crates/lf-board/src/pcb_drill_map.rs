// Ported from KiCad: pcbnew/pcb_drill_map.h, pcbnew/pcb_drill_map.cpp (PCB_DRILL_MAP, Move, Rotate, Flip), board_tables/generated_table_schema.cpp (DocumentationLayers) @ 2608f6001b
// Deliberate differences: a drill map keeps only what its file holds. The marks it draws, its outline cache and the board it measures them from are worked out when something renders it, which nothing here does. The symbol size a map starts from is the default drill symbol profile's, as KiCad has it for a map with no board yet.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;

use lf_geom::Vector2I;

use crate::padstack::DrillSpan;
use crate::{Kiid, LayerSet, PcbLayerId};

/// `DocumentationLayers`: the layers a generated table or a drill map may be on. Copper,
/// silkscreen, mask, paste, adhesive, `Edge.Cuts`, `Margin`, the courtyards and `Rescue` would
/// alter fabrication outputs or DRC constraints.
pub fn is_documentation_layer(layer: PcbLayerId) -> bool {
    if !(0..PcbLayerId::COUNT).contains(&layer.0) || LayerSet::all_cu_mask().contains(layer) {
        return false;
    }
    ![
        PcbLayerId::F_SILKS,
        PcbLayerId::B_SILKS,
        PcbLayerId::F_MASK,
        PcbLayerId::B_MASK,
        PcbLayerId::F_ADHES,
        PcbLayerId::B_ADHES,
        PcbLayerId::F_PASTE,
        PcbLayerId::B_PASTE,
        PcbLayerId::EDGE_CUTS,
        PcbLayerId::MARGIN,
        PcbLayerId::F_CRTYD,
        PcbLayerId::B_CRTYD,
        PcbLayerId::RESCUE,
    ]
    .contains(&layer)
}

/// `DEFAULT_SYMBOL_SIZE`: `DRILL_SYMBOL_PROFILE().GetSymbolSize()`, 1.5 mm.
const DEFAULT_SYMBOL_SIZE: i32 = 1_500_000;

/// `PCB_DRILL_MAP`: marks on every hole of a span, written as `(drill_map ...)`.
#[derive(Debug, Clone, PartialEq)]
pub struct DrillMap {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ.
    pub uuid: Option<Kiid>,
    pub locked: bool,
    pub layer: PcbLayerId,
    /// `m_offset`: a displacement of every mark from its hole.
    pub offset: Vector2I,
    pub symbol_size: i32,
    pub span: DrillSpan,
    pub all_spans: bool,
    pub outline_slots: bool,
    pub guide_cross: bool,
    pub custom_properties: BTreeMap<String, String>,
}

impl Default for DrillMap {
    /// `PCB_DRILL_MAP( nullptr )`.
    fn default() -> Self {
        DrillMap {
            uuid: None,
            locked: false,
            layer: PcbLayerId::F_CU,
            offset: Vector2I::default(),
            symbol_size: DEFAULT_SYMBOL_SIZE,
            span: DrillSpan::default(),
            all_spans: true,
            outline_slots: true,
            guide_cross: false,
            custom_properties: BTreeMap::new(),
        }
    }
}

impl DrillMap {
    /// `PCB_DRILL_MAP::Move`: the offset of every mark from its hole.
    pub(crate) fn move_by(&mut self, offset: Vector2I) {
        self.offset = self.offset + offset;
    }

    /// `SetSymbolSize`: never below one internal unit.
    pub fn set_symbol_size(&mut self, size: i32) {
        self.symbol_size = size.max(1);
    }

    /// `PCB_DRILL_MAP::Flip`: the offset is a displacement from each hole, so nothing mirrors;
    /// the map moves to the other side's layer.
    pub fn flip_layer(&mut self, flipped: PcbLayerId) {
        self.layer = flipped;
    }

    /// Raw sub-nodes held: none, every token is read or skipped as KiCad skips it.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn documentation_layers_exclude_fabrication_layers() {
        assert!(is_documentation_layer(PcbLayerId::DWGS_USER));
        assert!(is_documentation_layer(PcbLayerId::F_FAB));
        for l in [
            PcbLayerId::F_CU,
            PcbLayerId::F_SILKS,
            PcbLayerId::EDGE_CUTS,
            PcbLayerId::F_CRTYD,
            PcbLayerId::UNDEFINED,
        ] {
            assert!(!is_documentation_layer(l), "{l:?}");
        }
    }

    #[test]
    fn a_symbol_size_is_at_least_one() {
        let mut map = DrillMap::default();
        map.set_symbol_size(-5);
        assert_eq!(map.symbol_size, 1);
    }
}
