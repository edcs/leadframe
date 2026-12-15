// Ported from KiCad: pcbnew/footprint.h @ 2608f6001b
// Deliberate differences: a placeholder holding only its file UUID. Until this family is typed, the reader keeps these items as raw nodes and never builds one.
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::{ItemId, Kiid};

/// `FOOTPRINT`. A placeholder until its family is typed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Footprint {
    /// The UUID exactly as the file gave it, written back unchanged; `None` when the file had
    /// none. The item's arena key can differ: the reader gives a duplicate or missing UUID a
    /// free key of its own.
    pub uuid: Option<Kiid>,
    /// The footprint's pads, by arena key.
    pub pads: Vec<ItemId>,
}

impl Footprint {
    /// Raw sub-nodes this item still holds: those of its file text that aren't typed yet.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}
