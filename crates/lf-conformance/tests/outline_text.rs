// Ported from KiCad: none (Leadframe's own conformance gate for outline-font text layout)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Outline-font text laid out by Leadframe against KiCad's own layout of the same text.
//!
//! KiCad clears a text's glyph cache when it loads a board and lays the text out again in the
//! fonts installed when it saves, so its resave holds its layout of every outline-font text.
//! Each text is laid out here with the system's fonts and compared by the shape it fills.

use std::collections::BTreeMap;
use std::sync::Arc;

use lf_board::eda_text::is_stroke_font_name;
use lf_board::outline_text::footprint_owners;
use lf_board::{Board, BoardItem, DynOutlineFont, FontResolver, text_placement};
use lf_conformance::manifest::workspace_root;
use lf_conformance::resave_cache::{read_cache, render_cache_spans};
use lf_conformance::text_shape::{TEXT_SHAPE_TOLERANCE_NM, compare};
use lf_conformance::{Manifest, oracle};
use lf_font::SystemFonts;
use lf_geom::ShapePolySet;

/// The corpus boards with outline-font text: every board of the manifest whose file names a
/// font face. Leadframe's own fixture is one of them.
fn boards_with_outline_text(root: &std::path::Path, manifest: &Manifest) -> Vec<String> {
    manifest
        .boards
        .iter()
        .filter(|e| {
            std::fs::read_to_string(root.join(&e.path)).is_ok_and(|t| t.contains("(face \""))
        })
        .map(|e| e.path.clone())
        .collect()
}

/// One text's glyph cache, and what to call it in the report.
struct Cached {
    uuid: Option<String>,
    label: String,
    cache_text: String,
    glyphs: Vec<ShapePolySet>,
}

fn short(text: &str) -> String {
    let flat = text.replace('\n', "\\n").replace('\t', "\\t");
    if flat.chars().count() > 28 {
        format!("{}…", flat.chars().take(27).collect::<String>())
    } else {
        flat
    }
}

/// The caches KiCad wrote: every text item of its resave that has one.
fn kicads_caches(board: &Board) -> Vec<Cached> {
    let mut out = Vec::new();
    for (_, item) in board.items() {
        let (uuid, eda) = match item {
            BoardItem::Text(t) => (t.uuid, &t.text),
            BoardItem::Field(f) => (f.text.uuid, &f.text.text),
            BoardItem::TextBox(tb) => (tb.uuid, &tb.text),
            BoardItem::Dimension(d) => (d.text.uuid, &d.text.text),
            _ => continue,
        };
        if let Some(cache) = &eda.render_cache {
            out.push(Cached {
                uuid: uuid.map(|u| u.to_string()),
                label: short(&cache.text),
                cache_text: cache.text.clone(),
                glyphs: cache.glyphs.clone(),
            });
        }
    }
    out
}

/// Every outline-font text of `board` laid out with `fonts`, where `GetRenderCache` places
/// it, or why it couldn't be.
fn our_layouts(board: &Board, fonts: &dyn FontResolver) -> Vec<Result<Cached, String>> {
    let owners = footprint_owners(board);
    let variables = BTreeMap::new();
    let mut out = Vec::new();
    for (id, item) in board.items() {
        let Some(placement) = text_placement(item, owners.get(id).copied()) else {
            continue;
        };
        let eda = placement.text;
        if is_stroke_font_name(&eda.attributes.font_name) {
            continue;
        }
        let resolved = placement.resolved_text(board, &variables);
        let Some(font) = resolve(fonts, board, eda) else {
            out.push(Err(format!(
                "{}: no font for {:?}",
                short(&resolved),
                eda.attributes.font_name
            )));
            continue;
        };
        let shown = placement.shown_text(&resolved, font.as_ref());
        let cache = placement.layout(&shown, font.as_ref());
        out.push(Ok(Cached {
            uuid: placement.uuid.map(|u| u.to_string()),
            label: short(&shown),
            cache_text: shown,
            glyphs: cache.glyphs,
        }));
    }
    out
}

fn resolve(
    fonts: &dyn FontResolver,
    board: &Board,
    eda: &lf_board::EdaText,
) -> Option<Arc<DynOutlineFont>> {
    let a = &eda.attributes;
    fonts.resolve(&a.font_name, a.bold, a.italic, &board.embedded_files)
}

/// KiCad's resave of a board: of the file itself for a current-format board, as the oracle
/// runner caches it, and of Leadframe's current-format output for an older one, as the resave
/// test caches it. `None` when it hasn't been made and no kicad-cli is installed.
fn kicads_resave(
    root: &std::path::Path,
    current_format: bool,
    text: &str,
    board: &Board,
) -> Result<Option<String>, String> {
    let input = if current_format {
        text.to_string()
    } else {
        lf_pcb_io::write_board(board).map_err(|e| format!("cannot write: {e}"))?
    };
    if let Some(t) = oracle::expected_text(root, input.as_bytes())? {
        return Ok(Some(t));
    }
    match oracle::find_cli_from_env() {
        Some(cli) => oracle::upgrade_bytes(root, input.as_bytes(), &cli).map(Some),
        None => Ok(None),
    }
}

/// Every outline-font text in the corpus boards with some and in the fixture is laid out
/// with the system's fonts and fills the shape KiCad's resave gives it, to within
/// [`TEXT_SHAPE_TOLERANCE_NM`]. Texts are matched by UUID, or by shown text where the file
/// gave none. Each text's distance is printed, and the largest, so drift shows before it
/// fails. Fonts depend on the machine, so it runs only with `LEADFRAME_REQUIRE_FONTS` set.
#[test]
fn every_outline_text_matches_kicads_shape() {
    if std::env::var_os("LEADFRAME_REQUIRE_FONTS").is_none() {
        eprintln!("skipping: set LEADFRAME_REQUIRE_FONTS to run it with the fonts CI installs");
        return;
    }
    let root = workspace_root();
    let manifest = Manifest::load(&root).unwrap();
    let fonts = SystemFonts::new();
    let mut failures = Vec::new();
    let (mut skipped, mut compared, mut worst) = (0, 0, (0i64, String::new()));
    let boards = boards_with_outline_text(&root, &manifest);
    assert!(
        boards.contains(&"corpus/text/outline-fonts.kicad_pcb".to_string()),
        "the fixture names its faces"
    );
    println!("{:<14} {:<30} {:>16}", "board", "text", "max_distance_nm");
    for path in &boards {
        let entry = manifest
            .boards
            .iter()
            .find(|e| e.path == *path)
            .unwrap_or_else(|| panic!("{path} is not in the corpus manifest"));
        let name = std::path::Path::new(path)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .chars()
            .take(14)
            .collect::<String>();
        let text = std::fs::read_to_string(root.join(path)).unwrap();
        let board = lf_pcb_io::read_board(&text).unwrap();
        let resave = match kicads_resave(&root, entry.current_format, &text, &board) {
            Ok(Some(t)) => t,
            Ok(None) => {
                skipped += 1;
                continue;
            }
            Err(e) => {
                failures.push(format!("{path}: {e}"));
                continue;
            }
        };
        let theirs_board = lf_pcb_io::read_board(&resave).unwrap();
        let mut theirs: Vec<Option<Cached>> =
            kicads_caches(&theirs_board).into_iter().map(Some).collect();
        for ours in our_layouts(&board, &fonts) {
            let ours = match ours {
                Ok(o) => o,
                Err(e) => {
                    failures.push(format!("{name}: {e}"));
                    continue;
                }
            };
            let found = theirs.iter().position(|c| {
                c.as_ref().is_some_and(|c| match &ours.uuid {
                    Some(u) => c.uuid.as_deref() == Some(u.as_str()),
                    None => c.cache_text == ours.cache_text,
                })
            });
            let Some(kicad) = found.and_then(|i| theirs[i].take()) else {
                failures.push(format!(
                    "{name}: {}: KiCad wrote no glyphs for it",
                    ours.label
                ));
                continue;
            };
            if kicad.cache_text != ours.cache_text {
                failures.push(format!(
                    "{name}: shown text {:?}, KiCad's {:?}",
                    ours.cache_text, kicad.cache_text
                ));
            }
            let diff = compare(&ours.glyphs, &kicad.glyphs, TEXT_SHAPE_TOLERANCE_NM);
            compared += 1;
            println!("{name:<14} {:<30} {:>16}", ours.label, diff.max_distance_nm);
            if diff.max_distance_nm > worst.0 {
                worst = (diff.max_distance_nm, format!("{name}: {}", ours.label));
            }
            if !diff.within {
                failures.push(format!(
                    "{name}: {}: {} nm from KiCad's shape",
                    ours.label, diff.max_distance_nm
                ));
            }
        }
        for left in theirs.into_iter().flatten() {
            failures.push(format!(
                "{name}: KiCad laid out {} and Leadframe didn't",
                left.label
            ));
        }
    }
    println!("compared {compared}; largest {} nm ({})", worst.0, worst.1);
    oracle::check_skips(skipped, oracle::require_oracle_from_env()).unwrap();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Whether a glyph set is one horizontal bar `thickness` thick with round ends: a single
/// outline without holes, no taller than `thickness` and wider than it is tall.
fn is_bar(glyph: &ShapePolySet, thickness: i32) -> bool {
    if glyph.outline_count() != 1 || glyph.polys[0].len() != 1 {
        return false;
    }
    let points = &glyph.polys[0][0].points;
    let (min_y, max_y) = points.iter().fold((i32::MAX, i32::MIN), |(lo, hi), p| {
        (lo.min(p.y), hi.max(p.y))
    });
    let (min_x, max_x) = points.iter().fold((i32::MAX, i32::MIN), |(lo, hi), p| {
        (lo.min(p.x), hi.max(p.x))
    });
    max_y - min_y <= thickness && max_x - min_x > thickness
}

/// Whether two closed rings visit the same points in the same cyclic order, either way round
/// and from any start. KiCad's `TransformOvalToPolygon` clips the oval with Clipper even when
/// nothing is outside the width, and Clipper hands the ring back from another point, the other
/// way round.
fn same_ring(a: &[lf_geom::Vector2I], b: &[lf_geom::Vector2I]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let n = a.len();
    let reversed: Vec<_> = b.iter().rev().copied().collect();
    (0..n).any(|shift| {
        (0..n).all(|i| a[i] == b[(i + shift) % n])
            || (0..n).all(|i| a[i] == reversed[(i + shift) % n])
    })
}

/// An overbar is laid out as an oval outline (`OutlineFont::add_bar`, the
/// `TransformOvalToPolygon` that `CALLBACK_GAL` strokes it with as KiCad saves), so the
/// fixture's `~{RESET} and ~{CS}` is written with one more `polygon` per overbar than the same
/// text without them, and each of those ovals is written with the points KiCad's resave
/// writes for it.
#[test]
fn an_overbar_is_written_as_an_oval() {
    if std::env::var_os("LEADFRAME_REQUIRE_FONTS").is_none() {
        eprintln!("skipping: set LEADFRAME_REQUIRE_FONTS to run it with the fonts CI installs");
        return;
    }
    const RAW: &str = "~{RESET} and ~{CS}";
    let root = workspace_root();
    let text = std::fs::read_to_string(root.join("corpus/text/outline-fonts.kicad_pcb")).unwrap();
    let mut board = lf_pcb_io::read_board(&text).unwrap();
    let fonts = SystemFonts::new();
    let variables = BTreeMap::new();
    board.relayout_outline_text(&fonts, |b, p| p.resolved_text(b, &variables));

    let owners = footprint_owners(&board);
    let (barred, plain, thickness) = board
        .items()
        .find_map(|(id, item)| {
            let placement = text_placement(item, owners.get(id).copied())?;
            if placement.text.text != RAW {
                return None;
            }
            let font = resolve(&fonts, &board, placement.text).expect("Lato is installed");
            let barred = placement.text.render_cache.clone().unwrap();
            let plain = placement.layout("RESET and CS", font.as_ref());
            Some((barred, plain, placement.thickness))
        })
        .expect("the fixture has the overbarred text");
    assert_eq!(barred.glyphs.len(), plain.glyphs.len() + 2);
    let ovals: Vec<&ShapePolySet> = barred
        .glyphs
        .iter()
        .filter(|g| is_bar(g, thickness))
        .collect();
    assert_eq!(ovals.len(), 2, "one oval per overbar");

    // Written: each oval a polygon of its own, with the points KiCad's resave writes.
    let ours = lf_pcb_io::write_board(&board).unwrap();
    let cache_of = |file: &str| {
        render_cache_spans(file)
            .into_iter()
            .find_map(|s| read_cache(&file[s]).filter(|c| c.text == RAW))
            .expect("the text has a cache")
    };
    let written = cache_of(&ours);
    // A polygon per outline; a space has none.
    let outlines: usize = barred.glyphs.iter().map(ShapePolySet::outline_count).sum();
    assert_eq!(written.glyphs.len(), outlines);
    for oval in &ovals {
        assert!(
            written.glyphs.contains(oval),
            "the oval is written as a polygon"
        );
    }
    let Some(theirs) = oracle::expected_text(&root, text.as_bytes()).unwrap() else {
        oracle::check_skips(1, oracle::require_oracle_from_env()).unwrap();
        return;
    };
    let kicads = cache_of(&theirs);
    for oval in &ovals {
        assert!(
            kicads.glyphs.iter().any(|k| k.outline_count() == 1
                && same_ring(&k.polys[0][0].points, &oval.polys[0][0].points)),
            "KiCad wrote the same oval"
        );
    }
}
