// Ported from KiCad: none (the crate's module list)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Reading and writing KiCad's `.kicad_pro` project file.
//!
//! [`ProjectFile`] reads a project as KiCad's `PROJECT_FILE` reads it (migrating older schemas,
//! loading every registered setting and storing it back) and writes it as KiCad's save does: the
//! file as read, with the settings merged over it, in nlohmann's JSON layout
//! ([`to_kicad_json`]). [`ProjectFile::needs_write`] says whether KiCad's save would write it.
//! A KiCad 5 `.pro` is read as a [`LegacyConfig`] and migrated with
//! [`ProjectFile::migrate_from_legacy`].

mod defaults;
mod drc;
mod file;
mod json;
mod lambdas;
mod legacy;
mod migrate;
mod params;

pub use file::{ProjectError, ProjectFile};
pub use json::to_kicad_json;
pub use lambdas::{CONDITION_NAMES, save_component_class_assignment};
pub use legacy::LegacyConfig;
