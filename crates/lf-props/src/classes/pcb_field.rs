// Ported from KiCad: pcbnew/pcb_field.cpp (PCB_FIELD_DESC) @ 2608f6001b
// Deliberate differences: a field's only property of its own, `Name`, is hidden from KiCad's panel and so waits with the other hidden ones (see desc_pending.toml); `Hyperlink` and `Color` are masked.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PCB_FIELD`'s properties: none of its own are shown, and it takes a text's.

use crate::classes::pcb_text;
use crate::desc::PropertyDesc;

/// What `PCB_FIELD_DESC` registers that is ported: nothing.
pub static PROPERTIES: &[&PropertyDesc] = &[];

/// A field's properties are a text's, with `Visible`, which only a field shows.
pub static TABLE: &[&PropertyDesc] = pcb_text::TABLE;
