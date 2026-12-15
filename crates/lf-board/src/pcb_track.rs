// Ported from KiCad: pcbnew/pcb_track.h @ 2608f6001b
// Deliberate differences: placeholders with no fields yet. Until this family is typed, the reader keeps these items as raw nodes and never builds one.
// SPDX-License-Identifier: GPL-3.0-or-later

/// `PCB_TRACK`. A placeholder until its family is typed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Track {}

/// `PCB_ARC`. A placeholder until its family is typed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Arc {}

/// `PCB_VIA`. A placeholder until its family is typed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Via {}

impl Track {
    /// Raw sub-nodes this item still holds: those of its file text that aren't typed yet.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}

impl Arc {
    /// Raw sub-nodes this item still holds: those of its file text that aren't typed yet.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}

impl Via {
    /// Raw sub-nodes this item still holds: those of its file text that aren't typed yet.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}
