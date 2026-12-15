// Ported from KiCad: pcbnew/pcb_track.h @ 2608f6001b
// Deliberate differences: placeholders holding only their file UUID. Until this family is typed, the reader keeps these items as raw nodes and never builds one.
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::Kiid;

/// `PCB_TRACK`. A placeholder until its family is typed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Track {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ: the reader gives a duplicate or missing UUID a
    /// free key of its own.
    pub uuid: Option<Kiid>,
}

/// `PCB_ARC`. A placeholder until its family is typed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Arc {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ: the reader gives a duplicate or missing UUID a
    /// free key of its own.
    pub uuid: Option<Kiid>,
}

/// `PCB_VIA`. A placeholder until its family is typed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Via {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ: the reader gives a duplicate or missing UUID a
    /// free key of its own.
    pub uuid: Option<Kiid>,
}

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
