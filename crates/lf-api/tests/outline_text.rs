// Ported from KiCad: none (Leadframe's own tests)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Outline-font text laid out again when a board is read with a font lookup, as KiCad lays it
//! out again after clearing the caches as it loads a board.

#![cfg(not(target_arch = "wasm32"))]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use lf_api::Document;
use lf_board::eda_text::is_stroke_font_name;
use lf_board::outline_text::footprint_owners;
use lf_board::{Board, BoardItem, FontResolver, RenderCache, text_placement};
use lf_font::SystemFonts;

fn issue14549() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../vendor/kicad/qa/data/pcbnew/issue14549.kicad_pcb")
        .canonicalize()
        .unwrap()
}

fn fonts_installed() -> bool {
    if std::env::var_os("LEADFRAME_REQUIRE_FONTS").is_none() {
        eprintln!("skipping: set LEADFRAME_REQUIRE_FONTS to run it with the fonts CI installs");
        return false;
    }
    true
}

/// Every outline-font text's cache, by item, with its raw text.
fn caches(board: &Board) -> Vec<(String, Option<RenderCache>)> {
    let mut out = Vec::new();
    for (_, item) in board.items() {
        let eda = match item {
            BoardItem::Text(t) => &t.text,
            BoardItem::Field(f) => &f.text.text,
            BoardItem::Dimension(d) => &d.text.text,
            BoardItem::TextBox(tb) => &tb.text,
            _ => continue,
        };
        if !is_stroke_font_name(&eda.attributes.font_name) {
            out.push((eda.text.clone(), eda.render_cache.clone()));
        }
    }
    out
}

fn opened_with_fonts() -> Document {
    let mut doc = Document::open(&issue14549(), "issue14549.kicad_pcb".into()).unwrap();
    doc.set_fonts(Arc::new(SystemFonts::new()));
    doc
}

#[test]
fn reading_a_board_lays_its_outline_text_out_again() {
    if !fonts_installed() {
        return;
    }
    let doc = opened_with_fonts();
    let fonts = SystemFonts::new();
    let board = &doc.board;
    let owners = footprint_owners(board);
    let variables: BTreeMap<String, String> = doc
        .project_settings()
        .map(|p| p.text_variables.clone())
        .unwrap_or_default();
    let mut checked = 0;
    for (id, item) in board.items() {
        let Some(placement) = text_placement(item, owners.get(id).copied()) else {
            continue;
        };
        let a = &placement.text.attributes;
        if is_stroke_font_name(&a.font_name) {
            continue;
        }
        let font = fonts
            .resolve(&a.font_name, a.bold, a.italic, &board.embedded_files)
            .expect("fontconfig finds a substitute");
        let resolved = placement.resolved_text(board, &variables);
        let shown = placement.shown_text(&resolved, font.as_ref());
        let want = placement.layout(&shown, font.as_ref());
        assert_eq!(
            placement.text.render_cache.as_ref(),
            Some(&want),
            "{:?}",
            placement.text.text
        );
        checked += 1;
    }
    assert!(checked > 0, "the board has outline-font text");
    assert!(
        !doc.dirty,
        "laying text out doesn't mark the board modified"
    );
    assert!(doc.history.latest().is_none(), "nothing to undo");
    assert_eq!(doc.revision(), 0);
}

#[test]
fn without_fonts_the_files_cache_is_kept() {
    let path = issue14549();
    let doc = Document::open(&path, "issue14549.kicad_pcb".into()).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    let read = lf_pcb_io::read_board(&text).unwrap();
    assert_eq!(caches(&doc.board), caches(&read));
}

#[test]
fn a_text_variable_is_laid_out_resolved() {
    if !fonts_installed() {
        return;
    }
    let doc = opened_with_fonts();
    let (_, cache) = caches(&doc.board)
        .into_iter()
        .find(|(raw, _)| raw == "${COMMENT1}")
        .expect("issue14549 has a ${COMMENT1} text");
    let cache = cache.expect("it is laid out");
    // The title block's first comment is `${ProjectNumber}`, a board property.
    assert_eq!(cache.text, "W220921.01");
    assert!(!cache.glyphs.is_empty());
    let read = lf_pcb_io::read_board(&std::fs::read_to_string(issue14549()).unwrap()).unwrap();
    let (_, files) = caches(&read)
        .into_iter()
        .find(|(raw, _)| raw == "${COMMENT1}")
        .unwrap();
    assert_ne!(Some(&cache), files.as_ref(), "the cache was laid out again");
}

#[test]
fn a_reload_lays_the_text_out_again() {
    if !fonts_installed() {
        return;
    }
    let mut doc = opened_with_fonts();
    let laid_out = caches(&doc.board);
    doc.reload().unwrap();
    assert_eq!(caches(&doc.board), laid_out);
    assert!(!doc.dirty);
}
