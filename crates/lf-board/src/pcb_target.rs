// Ported from KiCad: pcbnew/pcb_target.h (PCB_TARGET::Move), pcbnew/pcb_target.cpp (PCB_TARGET) @ 2608f6001b
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;

use lf_geom::Vector2I;

use crate::{Kiid, PcbLayerId};

/// `PCB_TARGET`: a registration mark, written as `(target ...)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Target {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ: the reader gives a duplicate or missing UUID a
    /// free key of its own.
    pub uuid: Option<Kiid>,
    /// `m_shape`: 0 is a plus, 1 is an X.
    pub shape: i32,
    pub pos: Vector2I,
    pub size: i32,
    /// `m_lineWidth`.
    pub width: i32,
    pub layer: PcbLayerId,
    pub custom_properties: BTreeMap<String, String>,
}

impl Default for Target {
    /// `PCB_TARGET( nullptr )`: a 5 mm plus on Edge.Cuts, with a 0.2 mm line.
    fn default() -> Self {
        Target {
            uuid: None,
            shape: 0,
            pos: Vector2I::default(),
            size: 5_000_000,
            width: 200_000,
            layer: PcbLayerId::EDGE_CUTS,
            custom_properties: BTreeMap::new(),
        }
    }
}

impl Target {
    /// `PCB_TARGET::Move`.
    pub(crate) fn move_by(&mut self, offset: Vector2I) {
        self.pos = self.pos + offset;
    }

    /// Raw sub-nodes held: none, every token is read.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}
