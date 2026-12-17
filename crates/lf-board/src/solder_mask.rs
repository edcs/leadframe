// Ported from KiCad: pcbnew/pcb_track.cpp (PCB_TRACK::GetSolderMaskExpansion, PCB_VIA::GetSolderMaskExpansion, PCB_VIA::IsTented, PCB_VIA::GetLayerSet), pcbnew/pcb_shape.cpp (PCB_SHAPE::GetSolderMaskExpansion), include/layer_ids.h (IsSolderMaskLayer) @ 2608f6001b
// Deliberate differences: no DRC rules are evaluated, which a board file alone doesn't carry, so a rule that sets the expansion isn't seen. An item is taken to be on a board. A pad's expansion is `pad_shape::solder_mask_expansion`.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The solder mask openings of tracks, vias and shapes.

use crate::padstack::is_front_layer;
use crate::pcb_shape::FillMode;
use crate::{Board, LayerSet, PcbLayerId, Shape, Track, Via};

/// `IsSolderMaskLayer`.
pub fn is_solder_mask_layer(layer: PcbLayerId) -> bool {
    layer == PcbLayerId::F_MASK || layer == PcbLayerId::B_MASK
}

impl Track {
    /// `PCB_TRACK::GetSolderMaskExpansion`, which an arc's track answers for the arc.
    pub fn solder_mask_expansion(&self, board: &Board) -> i32 {
        self.solder_mask_margin
            .unwrap_or(board.design_settings.solder_mask_expansion)
            .max(-self.width / 2)
    }
}

impl Shape {
    /// `PCB_SHAPE::GetSolderMaskExpansion`.
    pub fn solder_mask_expansion(&self, board: &Board) -> i32 {
        let margin = self
            .solder_mask_margin
            .unwrap_or(board.design_settings.solder_mask_expansion);
        if self.fill == FillMode::FilledShape {
            return margin;
        }
        margin.max(-self.width(None) / 2)
    }
}

impl Via {
    /// `PCB_VIA::GetSolderMaskExpansion`.
    pub fn solder_mask_expansion(&self, board: &Board) -> i32 {
        let margin = board.design_settings.solder_mask_expansion;
        margin.max(-self.width(self.layer()) / 2)
    }

    /// `PCB_VIA::IsTented` for the side `layer` is on.
    pub fn is_tented(&self, board: &Board, layer: PcbLayerId) -> bool {
        let settings = &board.design_settings;
        let (side, default) = if is_front_layer(layer) {
            (&self.padstack.front_outer, settings.tent_vias_front)
        } else {
            (&self.padstack.back_outer, settings.tent_vias_back)
        };
        side.has_solder_mask.unwrap_or(default)
    }

    /// `PCB_VIA::GetLayerSet`: its copper layers, and the mask of each outer one it reaches
    /// and isn't tented on.
    pub fn layer_set(&self, board: &Board) -> LayerSet {
        let mut set = LayerSet::from_layers(&self.copper_layers(board.layers.copper_layer_count()));
        for (copper, mask) in [
            (PcbLayerId::F_CU, PcbLayerId::F_MASK),
            (PcbLayerId::B_CU, PcbLayerId::B_MASK),
        ] {
            if set.contains(copper) && !self.is_tented(board, mask) {
                set.set(mask);
            }
        }
        set
    }
}
