// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Conformance harness that checks the port against kicad-cli.

pub mod compare;
pub mod drc;
pub mod edits;
pub mod footprints;
pub mod manifest;
pub mod oracle;
pub mod pending;
pub mod project;
pub mod resave_cache;
pub mod scratch;
pub mod setup_checks;
pub mod text_shape;

pub use compare::{
    Outcome, check_board, check_board_in, check_oracle_idempotent, check_oracle_idempotent_in,
    check_oracle_idempotent_with, check_oracle_idempotent_with_in, check_self_roundtrip, diff,
    format_failure, head_path, is_invented_uuid, raw_writer,
};
pub use manifest::{Allowlist, Class, Entry, Manifest, Pending, workspace_root};
