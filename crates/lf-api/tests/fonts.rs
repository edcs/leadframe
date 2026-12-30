// Ported from KiCad: none (Leadframe's own tests)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `Workspace::set_fonts`: every board, open now or opened later, gets the font lookup.

#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;
use std::sync::Arc;

use lf_api::{Command, Document, Envelope, Workspace};
use lf_board::{DynOutlineFont, EmbeddedFiles, FontResolver};
use lf_commit::Origin;
use serde_json::json;

/// A lookup that finds nothing.
struct NoFonts;

impl FontResolver for NoFonts {
    fn resolve(&self, _: &str, _: bool, _: bool, _: &EmbeddedFiles) -> Option<Arc<DynOutlineFont>> {
        None
    }
}

fn open(ws: &mut Workspace, path: &str) {
    let command: Command =
        serde_json::from_value(json!({"command": "open_board", "path": path})).unwrap();
    ws.execute(
        Envelope::new(command),
        Origin::Agent {
            client: "test".into(),
        },
    )
    .unwrap();
}

#[test]
fn every_board_gets_the_workspaces_fonts() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut ws = Workspace::new(&fixtures);
    open(&mut ws, "nets.kicad_pcb");
    assert!(ws.documents()[0].fonts().is_none(), "no lookup unless set");

    let fonts: Arc<dyn FontResolver> = Arc::new(NoFonts);
    ws.set_fonts(fonts.clone());
    open(&mut ws, "loose_track.kicad_pcb");
    for document in ws.documents() {
        let given = document.fonts().expect("the board has the lookup");
        assert!(Arc::ptr_eq(given, &fonts), "{}", document.key);
    }
}

#[test]
fn a_reload_keeps_the_fonts() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/nets.kicad_pcb")
        .canonicalize()
        .unwrap();
    let mut document = Document::open(&path, "nets.kicad_pcb".into()).unwrap();
    document.set_fonts(Arc::new(NoFonts));
    document.reload().unwrap();
    assert!(document.fonts().is_some());
}
