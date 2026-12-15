// Ported from KiCad: none (Leadframe's design server)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `GET /boards.json`: the board files in the project directory, so the web app can offer a
//! choice. Opening one still goes through `open_board`. KiCad's autosave files
//! (`_autosave-*`) and backup folders are left out.

use std::path::Path;

use axum::Json;
use axum::extract::State;
use serde_json::{Value, json};

use crate::AppState;

/// How deep below the project directory the listing looks.
const MAX_DEPTH: usize = 4;

/// The `.kicad_pcb` files under `dir`, as `/`-separated paths relative to it, sorted.
pub fn list(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    walk(root, "", 0, &mut out);
    out.sort();
    out
}

fn walk(dir: &Path, prefix: &str, depth: usize, out: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        // Dot directories hold backups and tool state; KiCad's own backups end in `-backups`.
        if name.starts_with('.') {
            continue;
        }
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let rel = format!("{prefix}{name}");
        if kind.is_dir() {
            if depth < MAX_DEPTH && !name.ends_with("-backups") {
                walk(&entry.path(), &format!("{rel}/"), depth + 1, out);
            }
        } else if kind.is_file() && name.ends_with(".kicad_pcb") && !name.starts_with("_autosave-")
        {
            out.push(rel);
        }
    }
}

pub async fn handler(State(state): State<AppState>) -> Json<Value> {
    let root = state.project.root().to_path_buf();
    let boards = tokio::task::spawn_blocking(move || list(&root))
        .await
        .unwrap_or_default();
    Json(json!({ "boards": boards }))
}
