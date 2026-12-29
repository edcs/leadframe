// Ported from KiCad: none (Leadframe's own conformance gate for outline-font text layout)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Outline-font text laid out by Leadframe against KiCad's own layout of the same text.
//!
//! KiCad clears a text's glyph cache when it loads a board and lays the text out again in the
//! fonts installed when it saves, so its resave holds its layout of every outline-font text.
//! Each text is laid out here with the system's fonts and compared by the shape it fills.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use lf_board::eda_text::is_stroke_font_name;
use lf_board::font::linebreak_text_in;
use lf_board::pcb_text::{scaled_size, scaled_thickness};
use lf_board::text_vars::{TextEnv, shown_text};
use lf_board::{Board, BoardItem, DynOutlineFont, FontResolver, Footprint, ItemId};
use lf_conformance::manifest::workspace_root;
use lf_conformance::text_shape::{TEXT_SHAPE_TOLERANCE_NM, compare};
use lf_conformance::{Manifest, oracle};
use lf_font::SystemFonts;
use lf_geom::{EdaAngle, ShapePolySet};

/// The corpus boards with outline-font text, and Leadframe's own fixture.
const BOARDS: [&str; 6] = [
    "vendor/kicad/demos/royalblue54L_feather/RoyalBlue54L-Feather.kicad_pcb",
    "vendor/kicad/demos/tiny_tapeout/tinytapeout-demo.kicad_pcb",
    "vendor/kicad/qa/data/pcbnew/issue22475/issue22475.kicad_pcb",
    "vendor/kicad/qa/data/pcbnew/issue14549.kicad_pcb",
    "vendor/kicad/demos/jetson-agx-thor-baseboard/jetson-agx-thor-baseboard.kicad_pcb",
    "corpus/text/outline-fonts.kicad_pcb",
];

/// One text's glyph cache, and what to call it in the report.
struct Cached {
    uuid: Option<String>,
    label: String,
    cache_text: String,
    glyphs: Vec<ShapePolySet>,
}

/// Which footprint owns each item.
fn owners(board: &Board) -> HashMap<ItemId, &Footprint> {
    let mut map = HashMap::new();
    for (_, fp) in board.footprints() {
        for child in fp.children() {
            map.insert(*child, fp);
        }
    }
    map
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

/// Every outline-font text of `board` laid out with `fonts`, or why it couldn't be.
fn our_layouts(board: &Board, fonts: &dyn FontResolver) -> Vec<Result<Cached, String>> {
    let owners = owners(board);
    let variables = BTreeMap::new();
    let env = TextEnv {
        board,
        variables: &variables,
    };
    let mut out = Vec::new();
    for (id, item) in board.items() {
        let fp = owners.get(id).copied();
        let t = fp.map(|f| &f.transform);
        // What `GetRenderCache` is given: the shown text, the draw position and rotation, the
        // text size and the thickness, all in the board frame.
        let (uuid, eda, shown, pos, angle, size, thickness) = match item {
            BoardItem::Text(text) => {
                let eda = &text.text;
                let shown = shown_text(&env, &eda.text, text.layer, fp);
                let (pos, angle) = match t {
                    Some(t) => (text.fp_text_pos(t), text.fp_draw_rotation(t)),
                    None => (eda.pos, text.draw_rotation(false)),
                };
                (
                    text.uuid,
                    eda,
                    shown,
                    pos,
                    angle,
                    scaled_size(eda.attributes.size, t),
                    scaled_thickness(eda.attributes.stroke_width, t),
                )
            }
            BoardItem::Field(field) => {
                let text = &field.text;
                let eda = &text.text;
                let shown = shown_text(&env, &eda.text, text.layer, fp);
                let (pos, angle) = match t {
                    Some(t) => (text.fp_text_pos(t), text.fp_draw_rotation(t)),
                    None => (eda.pos, text.draw_rotation(false)),
                };
                (
                    text.uuid,
                    eda,
                    shown,
                    pos,
                    angle,
                    scaled_size(eda.attributes.size, t),
                    scaled_thickness(eda.attributes.stroke_width, t),
                )
            }
            BoardItem::Dimension(dim) => {
                let eda = &dim.text.text;
                let shown = shown_text(&env, &eda.text, dim.text.layer, fp);
                // `PCB_TEXT::GetDrawRotation` on the dimension's own angle.
                let mut angle = dim.text_angle(t);
                if t.is_some() && eda.attributes.keep_upright {
                    while angle.0 > 90.0 {
                        angle = angle - EdaAngle::ANGLE_180;
                    }
                    while angle.0 <= -90.0 {
                        angle = angle + EdaAngle::ANGLE_180;
                    }
                } else {
                    angle.normalize();
                }
                (
                    dim.text.uuid,
                    eda,
                    shown,
                    dim.text_pos(t),
                    angle,
                    scaled_size(eda.attributes.size, t),
                    scaled_thickness(eda.attributes.stroke_width, t),
                )
            }
            BoardItem::TextBox(tb) => {
                let eda = &tb.text;
                if is_stroke_font_name(&eda.attributes.font_name) {
                    continue;
                }
                let angle = tb.text_angle(t);
                let corners = tb.corners_in_sequence(t, angle);
                if corners.len() != 4 {
                    continue;
                }
                let size = scaled_size(eda.attributes.size, t);
                let thickness = scaled_thickness(eda.attributes.stroke_width, t);
                let Some(font) = resolve(fonts, board, eda) else {
                    out.push(Err(format!("{}: no font", short(&eda.text))));
                    continue;
                };
                // `PCB_TEXTBOX::GetShownText` breaks the text to the box less its margins,
                // in the text's own font.
                let side = corners[1] - corners[0];
                let mut col_width = f64::from(side.x).hypot(f64::from(side.y)) as i32;
                let m = &tb.margins;
                col_width -= if angle.0 == 0.0 || angle.0 == 180.0 {
                    m[0] + m[2]
                } else {
                    m[1] + m[3]
                };
                let pen = eda.effective_pen_width(size, thickness);
                let raw = shown_text(&env, &eda.text, tb.shape.layer, fp);
                let shown = linebreak_text_in(
                    font.as_ref(),
                    &raw,
                    col_width,
                    size,
                    pen,
                    eda.attributes.italic,
                );
                let pos = tb.draw_pos_in(&corners, angle, false);
                let cache =
                    eda.layout_render_cache_at(&shown, pos, angle, size, thickness, font.as_ref());
                out.push(Ok(Cached {
                    uuid: tb.uuid.map(|u| u.to_string()),
                    label: short(&shown),
                    cache_text: shown,
                    glyphs: cache.glyphs,
                }));
                continue;
            }
            _ => continue,
        };
        if is_stroke_font_name(&eda.attributes.font_name) {
            continue;
        }
        let Some(font) = resolve(fonts, board, eda) else {
            out.push(Err(format!(
                "{}: no font for {:?}",
                short(&shown),
                eda.attributes.font_name
            )));
            continue;
        };
        let cache = eda.layout_render_cache_at(&shown, pos, angle, size, thickness, font.as_ref());
        out.push(Ok(Cached {
            uuid: uuid.map(|u| u.to_string()),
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
    println!("{:<14} {:<30} {:>16}", "board", "text", "max_distance_nm");
    for path in BOARDS {
        let entry = manifest
            .boards
            .iter()
            .find(|e| e.path == path)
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
