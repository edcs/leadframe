// Ported from KiCad: none (a module of KiCad's board-wide tools)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! KiCad's board-wide tools, which work on the whole board rather than on a selection, staged
//! as changes for one commit.

pub mod cleanup;
pub mod exchange;
pub mod global_edit;
pub mod models;
pub mod nets;
pub mod padstack;
pub mod track_changes;
pub mod unused_pads;
pub mod zone_settings;

pub use cleanup::{StagedCleanup, stage_cleanup_tracks_and_vias};
pub use global_edit::{
    StagedGraphicEdit, StagedTrackEdit, stage_edit_text_and_graphics, stage_edit_tracks_and_vias,
};
pub use models::stage_set_footprint_models;
pub use nets::{StagedNetEdit, is_net_command, stage_net_command};
pub use padstack::{pad_stack, preview_pad, stage_set_padstack, via_stack};
pub use track_changes::{StagedTrackChange, stage_change_track_layer, stage_change_track_width};
pub use unused_pads::{StagedUnusedPads, stage_remove_unused_pads};
pub use zone_settings::{stage_set_zone_settings, zone_settings};
