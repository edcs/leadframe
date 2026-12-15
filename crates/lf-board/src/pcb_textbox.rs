// Ported from KiCad: pcbnew/pcb_textbox.h @ 2608f6001b
// Deliberate differences: a placeholder with no fields yet. Until this family is typed, the reader keeps these items as raw nodes and never builds one.
// SPDX-License-Identifier: GPL-3.0-or-later

/// `PCB_TEXTBOX`. A placeholder until its family is typed.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextBox {}

impl TextBox {
    /// Raw sub-nodes this item still holds: those of its file text that aren't typed yet.
    pub fn raw_node_count(&self) -> usize {
        0
    }
}
