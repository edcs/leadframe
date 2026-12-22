// Ported from KiCad: pcbnew/pcb_drill_map.h, pcbnew/pcb_drill_map.cpp (PCB_DRILL_MAP, Move, Rotate, Flip, GetSymbolExtent, HitTest's marks, GetEffectiveShape's marks, GetSpanChoice, SetSpanChoice), pcbnew/board.cpp (RefreshDrillSymbolLayers's placements, ExpandBoundingBoxForDrillSymbols), board_tables/generated_table_schema.cpp (DocumentationLayers) @ 717864d
// Deliberate differences: a drill map keeps what its file holds; the board it measures its marks from is passed in, where KiCad's map holds a pointer to it, and no cache is kept. A map is hit on its marks here; the outline it draws, which it is hit on too, is the inspector's (`lf-inspect`), as is the board outline that needs. The symbol size a map starts from is the default drill symbol profile's, as KiCad has it for a map with no board yet.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;

use lf_geom::{EdaAngle, Vector2I};

use crate::drill_enumerator::enumerate_drill_spans;
use crate::drill_symbol_assigner::{drill_maps, drill_symbol_cache};
use crate::padstack::DrillSpan;
use crate::{Board, Kiid, LayerSet, PcbLayerId};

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

    /// `PCB_DRILL_MAP::Flip` with the layer `GetFlippedLayer` gives: the board's opposite, or
    /// without a board the global one. The direction doesn't matter.
    pub fn flip(&mut self, board: Option<&Board>) {
        let flipped = match board {
            Some(board) => board.layers.flip_layer(self.layer),
            None => self.layer.flipped(0),
        };
        self.flip_layer(flipped);
    }

    /// `PCB_DRILL_MAP::Rotate`: the marks sit at their own holes and the offset is a
    /// displacement from each one, so there is no geometry here to turn.
    pub fn rotate(&mut self, _centre: Vector2I, _angle: EdaAngle) {}

    /// `GetSymbolExtent`: numeric marks can reach three character sizes either side of their
    /// hole.
    pub fn symbol_extent(&self, board: Option<&Board>) -> i32 {
        let width = board.map_or(0, |b| b.design_settings.drill_symbol_profile.symbol_width);
        3 * self.symbol_size + 2 * width
    }

    /// `GetSpanChoice`: the index of the map's span among the board's, or -1 for every span,
    /// as a span the stackup no longer has reads.
    pub fn span_choice(&self, board: Option<&Board>) -> i32 {
        let Some(board) = board else {
            return -1;
        };
        if self.all_spans {
            return -1;
        }
        enumerate_drill_spans(board)
            .iter()
            .position(|s| *s == self.span)
            .map_or(-1, |i| i as i32)
    }

    /// `SetSpanChoice`: the board's span at `index`; a choice the board can't honour means
    /// every span, not a map with nothing on it.
    pub fn set_span_choice(&mut self, board: Option<&Board>, index: i32) {
        let Some(board) = board else {
            self.all_spans = true;
            return;
        };
        let spans = enumerate_drill_spans(board);
        match usize::try_from(index).ok().and_then(|i| spans.get(i)) {
            Some(span) => {
                self.all_spans = false;
                self.span = *span;
            }
            None => self.all_spans = true,
        }
    }

    /// The marks half of `PCB_DRILL_MAP::HitTest`: whether `p` is on one of the map's marks,
    /// displaced by its offset. Only the marks are clickable: the box spans the whole board.
    pub fn hit_test_marks(&self, board: &Board, p: Vector2I, accuracy: i32) -> bool {
        let where_ = p - self.offset;
        let reach = i64::from(self.symbol_extent(Some(board)) / 2) + i64::from(accuracy);
        drill_symbol_cache(board)
            .by_item
            .values()
            .flatten()
            .filter(|entry| self.all_spans || entry.span == self.span)
            .any(|entry| {
                (i64::from(entry.position.x) - i64::from(where_.x)).abs() <= reach
                    && (i64::from(entry.position.y) - i64::from(where_.y)).abs() <= reach
            })
    }

    /// Where the map's marks sit, displaced by its offset: the mark squares of
    /// `PCB_DRILL_MAP::GetEffectiveShape`, each `symbol_extent / 2` either side of these.
    pub fn mark_positions(&self, board: &Board) -> Vec<Vector2I> {
        drill_symbol_cache(board)
            .by_item
            .values()
            .flatten()
            .filter(|entry| self.all_spans || entry.span == self.span)
            .map(|entry| entry.position + self.offset)
            .collect()
    }

    /// Raw sub-nodes held: none, every token is read or skipped as KiCad skips it.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}

impl Board {
    /// `m_drillSymbolPlacements` as `RefreshDrillSymbolLayers` sets it: each map's offset and
    /// symbol extent.
    pub fn drill_symbol_placements(&self) -> Vec<(Vector2I, i32)> {
        drill_maps(self)
            .map(|(_, map)| (map.offset, map.symbol_extent(Some(self))))
            .collect()
    }

    /// `ExpandBoundingBoxForDrillSymbols`: a hole's box `[x_min, y_min, x_max, y_max]` grown
    /// to take in the marks every map draws for it, displaced and at their extent, so they
    /// aren't culled where they are drawn.
    pub fn expand_bounding_box_for_drill_symbols(&self, bbox: [i32; 4]) -> [i32; 4] {
        let mut result = bbox;
        for (offset, extent) in self.drill_symbol_placements() {
            let moved = [
                bbox[0] + offset.x - extent,
                bbox[1] + offset.y - extent,
                bbox[2] + offset.x + extent,
                bbox[3] + offset.y + extent,
            ];
            result = [
                result[0].min(moved[0]),
                result[1].min(moved[1]),
                result[2].max(moved[2]),
                result[3].max(moved[3]),
            ];
        }
        result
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
