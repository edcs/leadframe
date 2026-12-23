// Ported from KiCad: none (a module of KiCad's board-wide tools)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! KiCad's board-wide tools, which work on the whole board rather than on a selection, staged
//! as changes for one commit.

pub mod cleanup;
pub mod global_edit;

pub use cleanup::{StagedCleanup, stage_cleanup_tracks_and_vias};
pub use global_edit::{
    StagedGraphicEdit, StagedTrackEdit, stage_edit_text_and_graphics, stage_edit_tracks_and_vias,
};
