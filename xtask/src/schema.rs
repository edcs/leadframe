// Ported from KiCad: none (Leadframe's own build tooling)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `cargo xtask schema`: writes the JSON Schemas of the public interface to `schemas/v0/`.
//!
//! The output depends only on the Rust types, so running it twice gives the same files. CI
//! runs it and fails if the committed schemas differ.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

pub fn run(root: &Path) -> Result<(), String> {
    let dir = root.join("schemas").join(lf_api::schema::VERSION);
    let files = lf_api::schema::files();
    let wanted: BTreeSet<PathBuf> = files.iter().map(|(name, _)| dir.join(name)).collect();
    // Schemas of commands or results that no longer exist go.
    for existing in json_files(&dir)? {
        if !wanted.contains(&existing) {
            fs::remove_file(&existing).map_err(|e| format!("{}: {e}", existing.display()))?;
        }
    }
    for (name, text) in &files {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        if fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
            fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        }
    }
    println!("wrote {} schemas to {}", files.len(), dir.display());
    Ok(())
}

/// The `.json` files under `dir`, at any depth; none if it doesn't exist.
fn json_files(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return Ok(out);
    };
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        if path.is_dir() {
            out.extend(json_files(&path)?);
        } else if path.extension().is_some_and(|e| e == "json") {
            out.push(path);
        }
    }
    Ok(out)
}
