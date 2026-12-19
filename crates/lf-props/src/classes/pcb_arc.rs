// Ported from KiCad: pcbnew/pcb_track.cpp (TRACK_VIA_DESC: the PCB_ARC part) @ 2608f6001b
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `PCB_ARC` registers no properties of its own: it inherits `PCB_TRACK`'s, so an arc's table
//! is a track's.

use crate::classes::pcb_track;
use crate::desc::PropertyDesc;

/// An arc's properties.
pub static TABLE: &[&PropertyDesc] = pcb_track::TABLE;
