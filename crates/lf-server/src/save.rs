// Ported from KiCad: none (Leadframe's design server)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The board's file against what the session last read or wrote.
//!
//! Saving itself is [`lf_api::Document::save`]: it writes a temp file beside the board and
//! renames it over the board (`lf_pcb_io::save_atomic`), so a save that fails partway leaves
//! the old file whole, and it sets `disk_hash` to the new file's hash before the rename. The
//! session runs saves and file checks one at a time, so a check that a save's rename set off
//! always runs after the save and finds the hash it expects.

use std::io;

use lf_api::Document;
use lf_api::document::sha256;

/// What is on disk now, compared with the document's `disk_hash`.
#[derive(Debug)]
pub enum DiskState {
    /// The file is the one the document last read or wrote.
    Unchanged,
    /// The file holds other bytes; their hash and the bytes themselves.
    Changed { hash: [u8; 32], bytes: Vec<u8> },
    /// The file is gone, perhaps for a moment while an editor replaces it.
    Missing,
    /// The file can't be read now.
    Unreadable(io::Error),
}

/// Reads the board's file and compares it with what the document knows.
pub fn disk_state(doc: &Document) -> DiskState {
    match std::fs::read(&doc.path) {
        Ok(bytes) => {
            let hash = sha256(&bytes);
            if hash == doc.disk_hash {
                DiskState::Unchanged
            } else {
                DiskState::Changed { hash, bytes }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => DiskState::Missing,
        Err(e) => DiskState::Unreadable(e),
    }
}
