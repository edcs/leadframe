// Ported from KiCad: pcbnew/pcb_target.h (PCB_TARGET::Move), pcbnew/pcb_target.cpp (PCB_TARGET, Rotate, Flip) @ 717864d
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;

use lf_geom::{EdaAngle, FlipDirection, Vector2I, mirror_point};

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

    /// `PCB_TARGET::Rotate`: the position turns about `centre`.
    pub fn rotate(&mut self, centre: Vector2I, angle: EdaAngle) {
        self.pos = self.pos.rotate_about(centre, angle);
    }

    /// `PCB_TARGET::Flip`: the position mirrors about `centre` and the target goes to the
    /// other side's layer. A target has no `Mirror`.
    pub fn flip(
        &mut self,
        centre: Vector2I,
        direction: FlipDirection,
        flip_layer: &impl Fn(PcbLayerId) -> PcbLayerId,
    ) {
        self.pos = mirror_point(self.pos, centre, direction);
        self.layer = flip_layer(self.layer);
    }

    /// Raw sub-nodes held: none, every token is read.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}
