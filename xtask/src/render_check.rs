// Ported from KiCad: none (Leadframe's own build tooling)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `cargo xtask render-check`: each layer of each board, drawn by Leadframe, against
//! `kicad-cli pcb export svg`'s plot of it.
//!
//! - KiCad plots every enabled layer of a board, one SVG per layer, on the full page without
//!   the drawing sheet and with no drill marks, so a page millimetre is a board millimetre. The
//!   SVGs are cached under the oracle cache (`target/oracle/svg/`), keyed by the board's bytes
//!   and its project's, the kicad-cli version and the fonts installed, so a plot is only reused
//!   by a machine that would make it again.
//! - Each SVG is rasterised with `resvg` at [`MM_PER_PX`] over what either side draws on the
//!   layer, in [`tiles`] of at most [`TILE_PX`] pixels a side, and Leadframe draws the same
//!   tiles offscreen, only what KiCad plots (`LayerMask::plotted`), in a theme of white on
//!   black.
//! - A pixel is covered at [`COVERED`] ink: alpha in KiCad's picture, brightness in
//!   Leadframe's. Colours aren't compared: KiCad's plot colours aren't its editor's. A pixel
//!   differs when one side covers it and the other has no ink within a pixel of it (see
//!   [`compare`]), and a plot's lines thinner than a pixel are drawn a pixel wide.
//! - Barcodes (drawn as stand-ins), outline-font text without a matching cache (drawn
//!   approximately), text in a font the machine lacks, drill charts off their own layer and via
//!   holes are masked out by their bounding boxes (see [`masks`]).
//! - A layer fails when the pixels covered on one side only, over the pixels KiCad covers, are
//!   more than [`TOLERANCE`]. `corpus/allowlist.toml`'s `[render_exceptions]` lists the layers
//!   allowed to because KiCad's plot and view differ, and `[render_gaps]` those allowed to
//!   because of a known gap in Leadframe, each with why; one that passes is reported, so the
//!   lists stay honest. Its `[font_cap]` raises the cap on the missing-font mask
//!   ([`FONT_MASK_CAP`]) for a layer, with why, and the rest of the layer is still compared.
//! - Each failing layer's pictures, one a tile with differences, go to
//!   `target/tmp/render-check/`: grey where both cover, bright red or cyan where a pixel differs
//!   (only KiCad or only Leadframe covers it), dull red or cyan where one side covers it but the
//!   other has ink within a pixel, dark blue where masked.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use lf_board::{Board, KicadT, PcbLayerId};
use lf_conformance::oracle;
use lf_conformance::{Allowlist, Manifest};
use lf_render::LayerMask;
use lf_render::offscreen::{self, Options, RgbaImage, View};

/// The most pixels that may differ in coverage, over the pixels KiCad covers (exit criterion 2).
pub const TOLERANCE: f64 = 0.005;
/// The scale every layer is drawn at, in millimetres a pixel, whatever the page: fine enough
/// that a line drawn a pixel too wide on each side (0.05 mm), a dash drawn solid or a gap
/// filled shows, coarse enough that both sides' arc approximations (5 µm) don't.
pub const MM_PER_PX: f64 = 0.05;
/// The most pixels along a picture's side. A layer whose drawing is larger is drawn in tiles,
/// one at a time, so a run holds one tile's pictures at once: Leadframe's RGBA, KiCad's RGBA
/// and four maps of a byte a pixel, about 200 MB at this size.
pub const TILE_PX: u32 = 4096;
/// The margin round what either side draws that a layer's pictures take in, in millimetres.
pub const REGION_MARGIN_MM: f64 = 1.0;
/// The margin round a masked item's box, in millimetres, for an approximate outline-font text
/// whose stand-in is smaller or larger than KiCad's glyphs.
const MASK_MARGIN_MM: f64 = 0.5;
/// The share of a masked box's larger side added round it as well.
const MASK_MARGIN_SHARE: f64 = 0.1;
/// The share for a barcode, whose stand-in is its symbol's box where KiCad adds the text and
/// the knockout margins round it.
const BARCODE_MARGIN_SHARE: f64 = 0.25;
/// For text in a font the oracle's machine lacks, set in a substitute: the margin across the
/// lines, in text heights (another font's ascenders and descenders), ...
const FONT_MARGIN_ACROSS: f64 = 0.5;
/// ... and along them, in text heights or as a share of the run, whichever is more. Another
/// font's advances make a run longer or shorter, and a text anchored at one end grows all to
/// the other: a substitute for a narrow face (Calibri set in a wide sans) runs a sixth longer.
const FONT_MARGIN_ALONG: f64 = 1.0;
const FONT_MARGIN_ALONG_SHARE: f64 = 0.25;
/// The most of what a layer draws (either side) that the missing-font mask may hide before the
/// layer fails: past it the check no longer says much about the layer, or fontconfig failed
/// and every outline-font text was masked.
pub const FONT_MASK_CAP: f64 = 0.10;
/// The most a `[font_cap]` entry may raise a layer's cap to: past it the layer is hardly
/// compared at all, which is a gap to list in `[render_gaps]` with its reason, not a cap.
pub const FONT_CAP_CEILING: f64 = 0.90;

/// What `kicad-cli pcb export svg` is asked for; part of the cache key. Black and white plots
/// every layer opaque, where the theme's colours carry the layer's alpha.
const EXPORT_ARGS: [&str; 7] = [
    "--black-and-white",
    "--mode-multi",
    "--exclude-drawing-sheet",
    "--page-size-mode",
    "0",
    "--drill-shape-opt",
    "0",
];

/// The item types a board holds (`BoardItem::type_`), each of which the CI set must hold.
pub const ITEM_TYPES: [KicadT; 25] = [
    KicadT::PcbFootprintT,
    KicadT::PcbPadT,
    KicadT::PcbTraceT,
    KicadT::PcbArcT,
    KicadT::PcbViaT,
    KicadT::PcbShapeT,
    KicadT::PcbTextT,
    KicadT::PcbFieldT,
    KicadT::PcbTextboxT,
    KicadT::PcbZoneT,
    KicadT::PcbPointT,
    KicadT::PcbTargetT,
    KicadT::PcbGroupT,
    KicadT::PcbGeneratorT,
    KicadT::PcbConstraintT,
    KicadT::PcbDrillChartT,
    KicadT::PcbDrillMapT,
    KicadT::PcbBarcodeT,
    KicadT::PcbReferenceImageT,
    KicadT::PcbTableT,
    KicadT::PcbDimAlignedT,
    KicadT::PcbDimOrthogonalT,
    KicadT::PcbDimLeaderT,
    KicadT::PcbDimCenterT,
    KicadT::PcbDimRadialT,
];

/// The item types in [`ITEM_TYPES`] that `held` lacks.
pub fn missing_types(held: &BTreeSet<KicadT>) -> Vec<KicadT> {
    ITEM_TYPES
        .iter()
        .filter(|t| !held.contains(t))
        .copied()
        .collect()
}

/// Which boards to check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Set {
    /// `corpus/render.toml`: the CI set.
    Ci,
    Tier1,
    Tier2,
    /// Tiers 1 and 2.
    All,
    /// One board, by its path.
    Board(String),
}

/// The arguments: `[--set ci|tier1|tier2|all] [--board <path>]`.
pub fn parse_args(args: &[String]) -> Result<Set, String> {
    let mut set = Set::Ci;
    let mut it = args.iter();
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--set" => {
                set = match it.next().map(String::as_str) {
                    Some("ci") => Set::Ci,
                    Some("tier1") => Set::Tier1,
                    Some("tier2") => Set::Tier2,
                    Some("all") => Set::All,
                    other => {
                        return Err(format!(
                            "--set takes ci, tier1, tier2 or all, not {other:?}"
                        ));
                    }
                }
            }
            "--board" => {
                let path = it.next().ok_or("--board takes a board's path")?;
                set = Set::Board(path.clone());
            }
            other => return Err(format!("unknown argument {other:?}")),
        }
    }
    Ok(set)
}

/// The boards a set holds, as paths from the workspace root.
fn boards(root: &Path, set: &Set) -> Result<Vec<String>, String> {
    let tier = |n: u8| -> Result<Vec<String>, String> {
        let manifest = match n {
            1 => Manifest::load(root)?,
            _ => Manifest::load_tier2(root)?,
        };
        Ok(manifest
            .boards
            .into_iter()
            .filter(|b| b.tier == n)
            .map(|b| b.path)
            .collect())
    };
    Ok(match set {
        Set::Ci => ci_set(root)?,
        Set::Tier1 => tier(1)?,
        Set::Tier2 => tier(2)?,
        Set::All => {
            let mut all = tier(1)?;
            all.extend(tier(2)?);
            all
        }
        Set::Board(path) => vec![path.clone()],
    })
}

/// Where `cargo xtask corpus` builds the tier-2 boards, as a prefix of their paths.
const TIER2_DIR: &str = "target/corpus/";

/// The allowlist entries, as `(table, board)`, for a board that no set names. Entries for a
/// board outside the set being checked are otherwise left alone: [`check_board`] finds the
/// stale ones of the boards it checks. Without the tier-2 list (kicad-yaml not built here)
/// a tier-2 board can't be told from one that was dropped, so it passes.
fn unknown_boards<'a>(
    listed: impl IntoIterator<Item = (&'a str, &'a str)>,
    known: &BTreeSet<String>,
    tier2_built: bool,
) -> Vec<String> {
    listed
        .into_iter()
        .filter(|(_, board)| !known.contains(*board))
        .filter(|(_, board)| tier2_built || !board.starts_with(TIER2_DIR))
        .map(|(table, board)| format!("{board}: [{table}] lists a board no set holds"))
        .collect()
}

/// `corpus/render.toml`'s boards.
pub fn ci_set(root: &Path) -> Result<Vec<String>, String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct RenderSet {
        boards: Vec<String>,
    }
    let path = root.join("corpus/render.toml");
    let text = fs::read_to_string(&path).map_err(|e| format!("reading {path:?}: {e}"))?;
    let set: RenderSet = toml::from_str(&text).map_err(|e| format!("parsing {path:?}: {e}"))?;
    Ok(set.boards)
}

/// How one layer compares: the pixels each side covers, and those covered on one side only,
/// all over the pixels not masked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Coverage {
    pub kicad: u64,
    pub leadframe: u64,
    pub differ: u64,
}

impl Coverage {
    /// The pixels covered on one side only, over those KiCad covers (at least one).
    pub fn ratio(&self) -> f64 {
        self.differ as f64 / self.kicad.max(1) as f64
    }

    pub fn passes(&self) -> bool {
        self.ratio() <= TOLERANCE
    }

    /// Neither side covers anything.
    pub fn empty(&self) -> bool {
        self.kicad == 0 && self.leadframe == 0
    }
}

/// Compares two maps of ink, 0 to 255 a pixel and `width` pixels across, leaving the masked
/// pixels out. A pixel is covered at [`COVERED`], and differs when one side covers it and the
/// other has no ink at all ([`TOUCHED`]) within a pixel of it: an edge a pixel out
/// (antialiasing) or a hairline one side draws fainter than the other (the view's one-pixel
/// minimum line width) isn't a difference, a missing or extra shape is.
pub fn compare(kicad: &[u8], leadframe: &[u8], masked: &[bool], width: usize) -> Coverage {
    let mut c = Coverage::default();
    let differ = differing(kicad, leadframe, masked, width);
    for (((k, l), m), d) in kicad.iter().zip(leadframe).zip(masked).zip(&differ) {
        if *m {
            continue;
        }
        c.kicad += u64::from(*k >= COVERED);
        c.leadframe += u64::from(*l >= COVERED);
        c.differ += u64::from(*d);
    }
    c
}

/// The pixels [`compare`] counts as differing.
fn differing(kicad: &[u8], leadframe: &[u8], masked: &[bool], width: usize) -> Vec<bool> {
    let height = kicad.len() / width.max(1);
    let near = |map: &[u8], i: usize| {
        let (x, y) = (i % width, i / width);
        (y.saturating_sub(1)..=(y + 1).min(height - 1)).any(|yy| {
            (x.saturating_sub(1)..=(x + 1).min(width - 1)).any(|xx| map[yy * width + xx] >= TOUCHED)
        })
    };
    kicad
        .iter()
        .zip(leadframe)
        .zip(masked)
        .enumerate()
        .map(|(i, ((k, l), m))| {
            !*m && match (*k >= COVERED, *l >= COVERED) {
                (true, false) => !near(leadframe, i),
                (false, true) => !near(kicad, i),
                _ => false,
            }
        })
        .collect()
}

/// The page an SVG plot covers, in millimetres, from its `viewBox`.
pub fn page_mm(svg: &str) -> Result<(f64, f64), String> {
    let start = svg.find("viewBox=\"").ok_or("the SVG has no viewBox")? + "viewBox=\"".len();
    let end = svg[start..]
        .find('"')
        .ok_or("the SVG's viewBox isn't closed")?
        + start;
    let v: Vec<f64> = svg[start..end]
        .split_whitespace()
        .map(|n| {
            n.parse::<f64>()
                .map_err(|e| format!("the SVG's viewBox: {e}"))
        })
        .collect::<Result<_, _>>()?;
    match v[..] {
        [_, _, w, h] if w > 0.0 && h > 0.0 => Ok((w, h)),
        _ => Err(format!(
            "the SVG's viewBox {:?} isn't a page",
            &svg[start..end]
        )),
    }
}

/// The least share of a pixel a shape must cover to count: enough to leave rounding noise out
/// and keep a plot's hairline, which a pixel's width antialiases to a faint line.
const COVERED: u8 = 16;

/// The least ink that answers for the other side's covered pixel nearby: a hairline thinner
/// than a pixel, which the plot antialiases below [`COVERED`].
const TOUCHED: u8 = 2;

/// A KiCad SVG plot, read with each line thinner than a pixel at `mm_per_px` drawn a pixel
/// wide, as the view draws it (`GAL`'s minimum line width), rather than as an antialiased
/// trace too faint to see.
pub struct KicadPlot {
    tree: resvg::usvg::Tree,
    /// Page millimetres in a unit of the tree.
    mm_per_unit: f64,
}

impl KicadPlot {
    pub fn read(svg: &[u8], mm_per_px: f64) -> Result<KicadPlot, String> {
        let text = String::from_utf8_lossy(svg);
        let (page_width, _) = page_mm(&text)?;
        // The viewBox is in millimetres, so the least width is too.
        let svg = widen_hairlines(&text, mm_per_px);
        let tree = resvg::usvg::Tree::from_data(
            svg.as_bytes(),
            &resvg::usvg::Options::default(),
            &resvg::usvg::Resolvers::default(),
        )
        .map_err(|e| format!("reading the SVG: {e}"))?;
        let mm_per_unit = page_width / f64::from(tree.size().width());
        Ok(KicadPlot { tree, mm_per_unit })
    }

    /// The box the plot draws in, in page millimetres, or `None` when it draws nothing.
    pub fn extent(&self) -> Option<[f64; 4]> {
        let b = self.tree.root().abs_stroke_bounding_box()?;
        let k = self.mm_per_unit;
        Some([
            f64::from(b.left()) * k,
            f64::from(b.top()) * k,
            f64::from(b.right()) * k,
            f64::from(b.bottom()) * k,
        ])
    }

    /// The ink of the plot, `width` by `height` pixels of `mm_per_px` with the top-left
    /// corner at `left`, `top` (page millimetres): each pixel's alpha.
    pub fn ink(
        &self,
        left: f64,
        top: f64,
        mm_per_px: f64,
        width: u32,
        height: u32,
    ) -> Result<Vec<u8>, String> {
        let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height).ok_or("an empty picture")?;
        let scale = self.mm_per_unit / mm_per_px;
        resvg::render(
            &self.tree,
            resvg::tiny_skia::Transform::from_row(
                scale as f32,
                0.0,
                0.0,
                scale as f32,
                (-left / mm_per_px) as f32,
                (-top / mm_per_px) as f32,
            ),
            &mut pixmap.as_mut(),
        );
        Ok(pixmap
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[3])
            .collect())
    }
}

/// A part of a layer drawn as one picture: its top-left corner in page millimetres and its
/// size in pixels of [`MM_PER_PX`]. The picture takes a pixel more on each side, which only
/// answers for its neighbours in [`compare`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tile {
    pub left: f64,
    pub top: f64,
    pub width: u32,
    pub height: u32,
}

/// The tiles that cover `region` (page millimetres) on a grid of [`MM_PER_PX`] from its corner,
/// none with a picture more than [`TILE_PX`] pixels along a side.
pub fn tiles(region: [f64; 4]) -> Vec<Tile> {
    let [x0, y0, x1, y1] = region;
    let px = |mm: f64| (mm / MM_PER_PX).ceil().max(1.0) as u32;
    let (w, h) = (px(x1 - x0), px(y1 - y0));
    let most = TILE_PX - 2;
    let (cols, rows) = (w.div_ceil(most), h.div_ceil(most));
    // Even splits: the first `n % parts` parts take a pixel more.
    let split = |n: u32, parts: u32| -> Vec<(u32, u32)> {
        let mut at = 0;
        (0..parts)
            .map(|k| {
                let len = n / parts + u32::from(k < n % parts);
                let part = (at, len);
                at += len;
                part
            })
            .collect()
    };
    let mut out = Vec::new();
    for (y, height) in split(h, rows) {
        for (x, width) in split(w, cols) {
            out.push(Tile {
                left: x0 + f64::from(x) * MM_PER_PX,
                top: y0 + f64::from(y) * MM_PER_PX,
                width,
                height,
            });
        }
    }
    out
}

/// The SVG with each `stroke-width:` below `least` raised to it.
fn widen_hairlines(svg: &str, least: f64) -> String {
    const KEY: &str = "stroke-width:";
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(at) = rest.find(KEY) {
        let (head, tail) = rest.split_at(at + KEY.len());
        out.push_str(head);
        let end = tail
            .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
            .unwrap_or(tail.len());
        match tail[..end].parse::<f64>() {
            Ok(w) if w < least => out.push_str(&format!("{least:.6}")),
            _ => out.push_str(&tail[..end]),
        }
        rest = &tail[end..];
    }
    out.push_str(rest);
    out
}

/// The ink of Leadframe's picture, drawn white on black: each pixel's brightest channel.
pub fn leadframe_coverage(rgba: &[u8]) -> Vec<u8> {
    rgba.as_chunks::<4>()
        .0
        .iter()
        .map(|p| p[0].max(p[1]).max(p[2]))
        .collect()
}

/// The difference picture, cut to what either side covers or masks with a margin: grey where
/// both cover, red where only KiCad does, cyan where only Leadframe does, dark blue where
/// masked, black elsewhere.
fn diff_png(kicad: &[u8], leadframe: &[u8], masked: &[bool], width: u32, height: u32) -> Vec<u8> {
    let (w, h) = (width as usize, height as usize);
    let differ = differing(kicad, leadframe, masked, w);
    let kicad: Vec<bool> = kicad.iter().map(|v| *v >= COVERED).collect();
    let leadframe: Vec<bool> = leadframe.iter().map(|v| *v >= COVERED).collect();
    let mut bbox: Option<[usize; 4]> = None;
    for i in 0..kicad.len() {
        if kicad[i] || leadframe[i] {
            let (x, y) = (i % w, i / w);
            let b = bbox.get_or_insert([x, y, x, y]);
            *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
        }
    }
    let margin = 16;
    let [x0, y0, x1, y1] = bbox.map_or([0, 0, w - 1, h - 1], |[x0, y0, x1, y1]| {
        [
            x0.saturating_sub(margin),
            y0.saturating_sub(margin),
            (x1 + margin).min(w - 1),
            (y1 + margin).min(h - 1),
        ]
    });
    let mut rgb = Vec::with_capacity((x1 - x0 + 1) * (y1 - y0 + 1) * 3);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let i = y * w + x;
            rgb.extend_from_slice(match (masked[i], kicad[i], leadframe[i], differ[i]) {
                (true, _, _, _) => &[0, 0, 96],
                (false, true, true, _) => &[128, 128, 128],
                (false, true, false, true) => &[255, 40, 40],
                (false, false, true, true) => &[0, 230, 230],
                // Covered on one side, with the other's ink within a pixel: not a difference.
                (false, true, false, false) => &[110, 60, 60],
                (false, false, true, false) => &[50, 100, 100],
                (false, false, false, _) => &[0, 0, 0],
            });
        }
    }
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, (x1 - x0 + 1) as u32, (y1 - y0 + 1) as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("a PNG header");
    writer.write_image_data(&rgb).expect("the PNG's pixels");
    writer.finish().expect("the PNG's end");
    out
}

/// The installed oracle and how it is known: the package when `rpm` knows it, else the CLI's
/// version. `None` without a kicad-cli. Its plots depend on the CLI's version and, for outline
/// fonts, on the fonts installed, so both are part of a plot's cache key ([`cache_key`]).
struct Oracle {
    cli: PathBuf,
    identity: String,
    /// What `kicad-cli version` prints.
    version: String,
    /// A hash of the installed font families, as `fc-list` names them.
    fonts: String,
}

impl Oracle {
    fn find() -> Option<Oracle> {
        let cli = oracle::find_cli_from_env()?;
        let version = oracle::cli_version(&cli).unwrap_or_else(|_| "unknown".to_string());
        let identity = oracle::installed_package().unwrap_or_else(|_| version.clone());
        let fonts = fonts_hash(&installed_fonts());
        Some(Oracle {
            cli,
            identity,
            version,
            fonts,
        })
    }
}

/// A hash of the installed font families.
fn fonts_hash(installed: &BTreeSet<String>) -> String {
    let list: Vec<&str> = installed.iter().map(String::as_str).collect();
    oracle::sha256_hex(list.join("\n").as_bytes())
}

/// The key a board's cached plots are kept under: what is plotted (the board, its project and
/// the arguments), with the kicad-cli version and the fonts installed, as either changes a plot
/// without changing the board.
fn cache_key(plotted: &[u8], version: &str, fonts: &str) -> String {
    let mut key = plotted.to_vec();
    for part in [version, fonts] {
        key.push(0);
        key.extend(part.bytes());
    }
    oracle::sha256_hex(&key)
}

/// A layer's display name as KiCad gives it (`BOARD::GetLayerName`): the user's name, or the
/// standard one.
fn display_name(board: &Board, layer: PcbLayerId) -> String {
    board
        .layers
        .get(layer)
        .filter(|d| !d.user_name.is_empty())
        .map_or_else(|| layer.standard_name(), |d| d.user_name.clone())
}

/// `PCB_PLOTTER::BuildPlotFileName`'s suffix: the name trimmed, with the characters a DOS path
/// forbids and `%` and `.` made underscores.
fn file_suffix(name: &str) -> String {
    name.trim()
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | '%' | '.' => '_',
            c => c,
        })
        .collect()
}

/// The directory of a board's cached SVGs, one per layer by standard name, made with kicad-cli
/// when it isn't there (or was made by another oracle) and kicad-cli is installed. `None` when
/// it isn't cached and there's no kicad-cli.
fn plots(
    root: &Path,
    path: &Path,
    board: &Board,
    key_bytes: &[u8],
    oracle: Option<&Oracle>,
) -> Result<Option<PathBuf>, String> {
    // A plot made by another version, or with other fonts, is another plot; with no kicad-cli
    // there is no telling which this machine would make.
    let Some(o) = oracle else {
        return Ok(None);
    };
    let key = cache_key(key_bytes, &o.version, &o.fonts);
    let svg_root = oracle::oracle_dir(root).join("svg");
    let dir = svg_root.join(&key);
    let done = dir.join("oracle.txt");
    let cached = fs::read_to_string(&done).ok();
    match (oracle, &cached) {
        (Some(o), Some(made_by)) if made_by.trim() == o.identity => return Ok(Some(dir)),
        _ => {}
    }
    let oracle = oracle.expect("an oracle");
    let layers: Vec<PcbLayerId> = board.layers.iter().map(|(id, _)| id).collect();
    let work = svg_root.join(format!("{key}.work"));
    for d in [&work, &dir] {
        fs::remove_dir_all(d).ok();
    }
    fs::create_dir_all(&work).map_err(|e| format!("creating {work:?}: {e}"))?;
    // Layers whose plots would share a file name are plotted one at a time.
    let mut by_file: BTreeMap<String, Vec<PcbLayerId>> = BTreeMap::new();
    for l in &layers {
        by_file
            .entry(file_suffix(&display_name(board, *l)))
            .or_default()
            .push(*l);
    }
    let (alone, together): (Vec<_>, Vec<_>) = by_file.values().partition(|ls| ls.len() > 1);
    let together: Vec<PcbLayerId> = together.into_iter().flatten().copied().collect();
    let alone: Vec<PcbLayerId> = alone.into_iter().flatten().copied().collect();
    let stem = path
        .file_stem()
        .ok_or_else(|| format!("{path:?} has no file name"))?
        .to_string_lossy()
        .to_string();
    let export = |layers: &[PcbLayerId], out: &Path| -> Result<(), String> {
        let names: Vec<String> = layers.iter().map(|l| l.standard_name()).collect();
        let out_arg = format!("{}/", out.display());
        let output = Command::new(&oracle.cli)
            .args(["pcb", "export", "svg"])
            .args(EXPORT_ARGS)
            .args(["--layers", &names.join(","), "--output", &out_arg])
            .arg(path)
            .output()
            .map_err(|e| format!("running {:?}: {e}", oracle.cli))?;
        if !output.status.success() {
            return Err(format!(
                "kicad-cli pcb export svg failed ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(())
    };
    fs::create_dir_all(&dir).map_err(|e| format!("creating {dir:?}: {e}"))?;
    let take = |from: &Path, layer: PcbLayerId| -> Result<(), String> {
        let to = dir.join(format!("{}.svg", layer.standard_name()));
        fs::rename(from, &to).map_err(|e| format!("moving {from:?} to {to:?}: {e}"))
    };
    if !together.is_empty() {
        export(&together, &work)?;
        for l in &together {
            let file = work.join(format!(
                "{stem}-{}.svg",
                file_suffix(&display_name(board, *l))
            ));
            take(&file, *l)?;
        }
    }
    for l in &alone {
        let one = work.join(l.standard_name());
        fs::create_dir_all(&one).map_err(|e| format!("creating {one:?}: {e}"))?;
        export(&[*l], &one)?;
        let file = one.join(format!(
            "{stem}-{}.svg",
            file_suffix(&display_name(board, *l))
        ));
        take(&file, *l)?;
    }
    fs::remove_dir_all(&work).ok();
    fs::write(&done, format!("{}\n", oracle.identity))
        .map_err(|e| format!("writing {done:?}: {e}"))?;
    Ok(Some(dir))
}

/// The boxes to mask, by layer, in board units: the items drawn as stand-ins or approximately,
/// on their layers, each drill chart on every layer but its own, as KiCad's plotter draws
/// a chart's symbols on every layer it plots (`PlotChartSymbols` doesn't check the layer)
/// where its view draws them on the chart's, and each via's hole (see [`via_holes`]).
fn masks(board: &Board, scene: &mut lf_render::Scene) -> Masks {
    let ids: Vec<_> = {
        let inspector = scene.inspector(board);
        board
            .items()
            .map(|(id, _)| *id)
            .filter(|id| inspector.is_approximate(board, id))
            .collect()
    };
    let mut out: BTreeMap<PcbLayerId, Vec<[f64; 4]>> = BTreeMap::new();
    for id in ids {
        let Some([x0, y0, x1, y1]) = scene.items_bounds(&[id]) else {
            continue;
        };
        let share = match board.item(&id) {
            Some(lf_board::BoardItem::Barcode(_)) => BARCODE_MARGIN_SHARE,
            _ => MASK_MARGIN_SHARE,
        };
        let margin = (MASK_MARGIN_MM * 1e6).max(share * (x1 - x0).max(y1 - y0));
        let rect = [x0 - margin, y0 - margin, x1 + margin, y1 + margin];
        for layer in board.item_layer_set(&id).seq() {
            out.entry(layer).or_default().push(rect);
        }
    }
    // Text in an outline font the oracle's machine lacks: kicad-cli lays it out again in the
    // font fontconfig substitutes, where Leadframe draws the render cache the file holds.
    let installed = installed_fonts();
    let embedded: BTreeSet<String> = board
        .embedded_files
        .keys()
        .map(|name| font_key(name))
        .collect();
    let missing = |face: &str| {
        !lf_board::eda_text::is_stroke_font_name(face)
            && !installed.contains(&font_key(face))
            && !embedded
                .iter()
                .any(|file| file.starts_with(&font_key(face)))
    };
    let mut fonts: BTreeMap<PcbLayerId, Vec<[f64; 4]>> = BTreeMap::new();
    for (id, item) in board.items() {
        let texts = item_texts(item);
        if !texts.iter().any(|t| missing(&t.font_name)) {
            continue;
        }
        let Some(rect) = scene.items_bounds(&[*id]) else {
            continue;
        };
        let rect = font_mask(&texts, rect);
        for layer in board.item_layer_set(id).seq() {
            out.entry(layer).or_default().push(rect);
            fonts.entry(layer).or_default().push(rect);
        }
    }
    for (id, item) in board.items() {
        let lf_board::BoardItem::DrillChart(chart) = item else {
            continue;
        };
        let Some(rect) = scene.items_bounds(&[*id]) else {
            continue;
        };
        for (layer, _) in board.layers.iter() {
            if layer != chart.table.layer {
                out.entry(layer).or_default().push(rect);
            }
        }
    }
    for (layer, holes) in via_holes(board) {
        out.entry(layer).or_default().extend(holes);
    }
    for (layer, rects) in thick_circles(board, scene) {
        out.entry(layer).or_default().extend(rects);
    }
    Masks { all: out, fonts }
}

/// Whether a layer whose missing-font mask hides `share` of what either side draws may pass,
/// with `listed` the cap `[font_cap]` raises for it; the error says why not. Past
/// [`FONT_MASK_CAP`] the layer is barely checked, or `fc-list` failed; an entry that raises it
/// has to be needed and stay below everything.
fn font_cap_check(share: f64, listed: Option<f64>) -> Result<(), String> {
    let pct = |v: f64| format!("{:.0}%", 100.0 * v);
    match listed {
        None if share > FONT_MASK_CAP => Err(format!("more than {}", pct(FONT_MASK_CAP))),
        None => Ok(()),
        Some(cap) if !(cap > FONT_MASK_CAP && cap <= FONT_CAP_CEILING) => Err(format!(
            "its [font_cap] of {} must be above {} and at most {}",
            pct(cap),
            pct(FONT_MASK_CAP),
            pct(FONT_CAP_CEILING)
        )),
        Some(_) if share <= FONT_MASK_CAP => Err(format!(
            "within {}, so its [font_cap] entry should go",
            pct(FONT_MASK_CAP)
        )),
        Some(cap) if share > cap => Err(format!("more than its [font_cap] of {}", pct(cap))),
        Some(_) => Ok(()),
    }
}

/// The boxes [`masks`] leaves out, by layer, in board units: all of them, and those for text
/// in a font the machine lacks, whose share of a layer is capped ([`FONT_MASK_CAP`]).
struct Masks {
    all: BTreeMap<PcbLayerId, Vec<[f64; 4]>>,
    fonts: BTreeMap<PcbLayerId, Vec<[f64; 4]>>,
}

/// The box to mask round text set in a substitute font, from the box Leadframe draws it in
/// (board units): a margin across the lines of [`FONT_MARGIN_ACROSS`] text heights, and along
/// them of [`FONT_MARGIN_ALONG`] text heights or [`FONT_MARGIN_ALONG_SHARE`] of the run. The
/// lines run along x unless the first text is turned nearer upright than flat.
fn font_mask(texts: &[&lf_board::eda_text::TextAttributes], rect: [f64; 4]) -> [f64; 4] {
    let height = texts
        .iter()
        .map(|t| f64::from(t.size.y.abs()))
        .fold(0.0, f64::max);
    let degrees = texts
        .first()
        .map_or(0.0, |t| t.angle.as_degrees().rem_euclid(180.0));
    let upright = (45.0..135.0).contains(&degrees);
    let (w, h) = (rect[2] - rect[0], rect[3] - rect[1]);
    let along = |run: f64| (FONT_MARGIN_ALONG * height).max(FONT_MARGIN_ALONG_SHARE * run);
    let across = FONT_MARGIN_ACROSS * height;
    let (mx, my) = if upright {
        (across, along(h))
    } else {
        (along(w), across)
    };
    [rect[0] - mx, rect[1] - my, rect[2] + mx, rect[3] + my]
}

/// Of the pixels either side covers, how many `masked` leaves out, and how many there are.
fn masked_share(kicad: &[u8], leadframe: &[u8], masked: &[bool]) -> (u64, u64) {
    let mut out = (0, 0);
    for ((k, l), m) in kicad.iter().zip(leadframe).zip(masked) {
        if *k >= COVERED || *l >= COVERED {
            out.1 += 1;
            out.0 += u64::from(*m);
        }
    }
    out
}

/// The box of each via's hole, on each copper layer the via spans. The view draws a via's
/// copper as its ring and the hole on a layer of its own; the plot, with no drill marks asked
/// for, fills the whole disc.
fn via_holes(board: &Board) -> BTreeMap<PcbLayerId, Vec<[f64; 4]>> {
    let netclass = &board.design_settings.net_settings.default_netclass;
    let copper_count = board.layers.copper_layer_count().max(2);
    let mut out: BTreeMap<PcbLayerId, Vec<[f64; 4]>> = BTreeMap::new();
    for (_, item) in board.items() {
        let lf_board::BoardItem::Via(via) = item else {
            continue;
        };
        let r = f64::from(via.drill_value((netclass.via_drill, netclass.microvia_drill))) / 2.0;
        let (x, y) = (f64::from(via.position.x), f64::from(via.position.y));
        for layer in via.copper_layers(copper_count) {
            out.entry(layer)
                .or_default()
                .push([x - r, y - r, x + r, y + r]);
        }
    }
    out
}

/// The boxes round each unfilled circle narrower than its line, by layer, in board units: the
/// whole dot, as all of it lies inside the difference.
/// `SVG_PLOTTER::Circle` fills such a circle out to its radius and half its line, after it has
/// written a style that strokes it a line wide too, so the plot draws it half a line wider all
/// round than KiCad means (and the view and Leadframe draw it). The box is what Leadframe draws
/// grown by half the line and a pixel.
fn thick_circles(
    board: &Board,
    scene: &mut lf_render::Scene,
) -> BTreeMap<PcbLayerId, Vec<[f64; 4]>> {
    let mut out: BTreeMap<PcbLayerId, Vec<[f64; 4]>> = BTreeMap::new();
    for (id, item) in board.items() {
        let lf_board::BoardItem::Shape(shape) = item else {
            continue;
        };
        let r =
            f64::from(shape.end.x - shape.start.x).hypot(f64::from(shape.end.y - shape.start.y));
        let w = f64::from(shape.stroke.width);
        if shape.kind != lf_board::ShapeKind::Circle
            || shape.fill == lf_board::FillMode::FilledShape
            || 2.0 * r >= w
        {
            continue;
        }
        let Some([x0, y0, x1, y1]) = scene.items_bounds(&[*id]) else {
            continue;
        };
        let m = w / 2.0 + MM_PER_PX * 1e6;
        for layer in board.item_layer_set(id).seq() {
            out.entry(layer)
                .or_default()
                .push([x0 - m, y0 - m, x1 + m, y1 + m]);
        }
    }
    out
}

/// The text attributes of an item's text: its font, size and angle.
fn item_texts(item: &lf_board::BoardItem) -> Vec<&lf_board::eda_text::TextAttributes> {
    use lf_board::BoardItem;
    match item {
        BoardItem::Text(t) => vec![&t.text.attributes],
        BoardItem::Field(f) => vec![&f.text.text.attributes],
        BoardItem::TextBox(tb) => vec![&tb.text.attributes],
        BoardItem::Dimension(d) => vec![&d.text.text.attributes],
        BoardItem::Table(t) => t
            .cells
            .iter()
            .map(|c| &c.text_box.text.attributes)
            .collect(),
        BoardItem::DrillChart(c) => c
            .table
            .cells
            .iter()
            .map(|c| &c.text_box.text.attributes)
            .collect(),
        _ => Vec::new(),
    }
}

/// A font family's name as compared: lower case, with no spaces.
fn font_key(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// The font families fontconfig knows, by [`font_key`]; none when `fc-list` can't run, so
/// that all outline-font text is masked.
fn installed_fonts() -> BTreeSet<String> {
    let Ok(out) = Command::new("fc-list").args([":", "family"]).output() else {
        return BTreeSet::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .flat_map(|line| line.split(','))
        .map(font_key)
        .filter(|key| !key.is_empty())
        .collect()
}

/// The pixels the boxes cover.
fn mask_pixels(image: &RgbaImage, rects: &[[f64; 4]]) -> Vec<bool> {
    let (w, h) = (image.width as usize, image.height as usize);
    let mut masked = vec![false; w * h];
    for [x0, y0, x1, y1] in rects {
        let (px0, py0) = image.pixel_of((*x0, *y0));
        let (px1, py1) = image.pixel_of((*x1, *y1));
        let cols = px0.floor().max(0.0) as usize..(px1.ceil().max(0.0) as usize).min(w);
        for y in py0.floor().max(0.0) as usize..(py1.ceil().max(0.0) as usize).min(h) {
            masked[y * w + cols.start..y * w + cols.end.max(cols.start)].fill(true);
        }
    }
    masked
}

/// What a run found.
#[derive(Debug, Default)]
struct Tally {
    boards: usize,
    layers: usize,
    passed: usize,
    excepted: usize,
    /// For each layer with text in a font this machine lacks, the share of it masked.
    font_masked: Vec<String>,
    /// Layers that differ by a known gap `[render_gaps]` lists.
    gaps: usize,
    empty: usize,
    /// Boards with no cached plot and no kicad-cli to make one.
    skipped: usize,
    /// The item types the boards checked hold.
    types: BTreeSet<KicadT>,
    /// Layers whose plot is past what resvg reads (a million elements), by board and layer.
    too_big: Vec<String>,
    failures: Vec<String>,
}

pub fn run(root: &Path, args: &[String]) -> Result<(), String> {
    let set = parse_args(args)?;
    let allow = Allowlist::load(root)?;
    let oracle = Oracle::find();
    let out_dir = root.join("target/tmp/render-check");
    fs::remove_dir_all(&out_dir).ok();
    let mut tally = Tally::default();
    for rel in &boards(root, &set)? {
        if let Err(e) = check_board(root, rel, &allow, oracle.as_ref(), &out_dir, &mut tally) {
            tally.failures.push(format!("{rel}: {e}"));
        }
    }
    // `check_board` reports the exceptions of the boards it checks that are no longer needed;
    // one for a board no set names is stale too.
    let mut known: BTreeSet<String> = boards(root, &Set::All)?.into_iter().collect();
    known.extend(ci_set(root)?);
    let tier2_built = Manifest::tier2_path(root).exists();
    let mut listed: Vec<(&str, &str)> = Vec::new();
    listed.extend(
        allow
            .render_exceptions
            .keys()
            .map(|b| ("render_exceptions", b.as_str())),
    );
    listed.extend(
        allow
            .render_gaps
            .keys()
            .map(|b| ("render_gaps", b.as_str())),
    );
    listed.extend(allow.font_cap.keys().map(|b| ("font_cap", b.as_str())));
    tally
        .failures
        .extend(unknown_boards(listed, &known, tier2_built));
    // The CI set stands in for the corpus in the Oracle workflow: it must hold every type.
    let missing = missing_types(&tally.types);
    if set == Set::Ci && tally.skipped == 0 && !missing.is_empty() {
        tally.failures.push(format!(
            "corpus/render.toml holds no board with {missing:?}; add one that does"
        ));
    }
    println!(
        "render-check: {} board(s), {} layer(s) compared: {} passed, {} excepted, {} known \
         gap(s), {} failed; {} empty layer(s), {} too big to read, {} board(s) skipped with no \
         oracle output",
        tally.boards,
        tally.layers,
        tally.passed,
        tally.excepted,
        tally.gaps,
        tally.failures.len(),
        tally.empty,
        tally.too_big.len(),
        tally.skipped
    );
    for layer in &tally.too_big {
        println!("render-check: {layer}: the plot has more elements than resvg reads");
    }
    for line in &tally.font_masked {
        println!("render-check: {line}");
    }
    oracle::check_skips(tally.skipped, oracle::require_oracle_from_env())?;
    if tally.failures.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{} failure(s); pictures of the differences are in {}:\n{}",
            tally.failures.len(),
            out_dir.display(),
            tally.failures.join("\n")
        ))
    }
}

/// Checks one board's layers, adding to `tally`.
fn check_board(
    root: &Path,
    rel: &str,
    allow: &Allowlist,
    oracle: Option<&Oracle>,
    out_dir: &Path,
    tally: &mut Tally,
) -> Result<(), String> {
    let path = root.join(rel);
    let bytes = fs::read(&path).map_err(|e| format!("reading it: {e}"))?;
    let text = String::from_utf8(bytes.clone()).map_err(|e| format!("not UTF-8: {e}"))?;
    let mut board = lf_pcb_io::read_board(&text).map_err(|e| format!("reading it: {e}"))?;
    // As `PCB_PLOTTER` does before it plots: KiCad's picture shows generated tables rebuilt.
    board.refresh_generated_tables();
    tally
        .types
        .extend(board.items().map(|(_, item)| item.type_()));
    let project_path = path.with_extension("kicad_pro");
    let project = fs::read(&project_path)
        .or_else(|_| fs::read(path.with_extension("pro")))
        .ok();
    let text_variables = lf_pcb_io::read_board_project(&path)
        .map_err(|e| format!("reading its project: {e}"))?
        .map(|p| p.text_variables)
        .unwrap_or_default();
    // The cache key: the board, its project and what is asked of kicad-cli.
    let mut key = bytes;
    key.push(0);
    key.extend(project.as_deref().unwrap_or_default());
    key.push(0);
    key.extend(EXPORT_ARGS.join(" ").bytes());
    let Some(dir) = plots(root, &path, &board, &key, oracle)? else {
        tally.skipped += 1;
        return Ok(());
    };
    tally.boards += 1;
    let exceptions = allow.render_exceptions.get(rel);
    let gaps = allow.render_gaps.get(rel);
    let caps = allow.font_cap.get(rel);
    let mut caps_seen = BTreeSet::new();
    // The plot opens the mask over a pad by its margin, where the view doesn't.
    let opts = Options {
        text_variables,
        theme: offscreen::coverage_theme(),
        as_plotted: true,
        ..Options::default()
    };
    let mut scene = offscreen::scene(&board, &opts);
    let masks = masks(&board, &mut scene);
    let mut excepted_seen = BTreeSet::new();
    for (layer, _) in board.layers.iter() {
        let name = layer.standard_name();
        let svg_path = dir.join(format!("{name}.svg"));
        let svg = fs::read(&svg_path).map_err(|e| format!("reading {svg_path:?}: {e}"))?;
        let plot = match KicadPlot::read(&svg, MM_PER_PX) {
            Ok(plot) => plot,
            Err(e) if e.contains("nodes limit") => {
                tally.too_big.push(format!("{rel} {name}"));
                continue;
            }
            Err(e) => return Err(format!("{name}: {e}")),
        };
        let mask = LayerMask::plotted(layer);
        let ours_extent = scene
            .draw_order()
            .iter()
            .filter(|rl| mask.shows(**rl))
            .filter_map(|rl| scene.mesh(*rl).and_then(|m| m.bounds()))
            .map(|b| b.map(|v| v / 1e6))
            .reduce(union);
        let Some(region) = [plot.extent(), ours_extent]
            .into_iter()
            .flatten()
            .reduce(union)
        else {
            tally.empty += 1;
            continue;
        };
        let m = REGION_MARGIN_MM;
        let region = [region[0] - m, region[1] - m, region[2] + m, region[3] + m];
        let mut c = Coverage::default();
        let mut font_share = None::<(u64, u64)>;
        let mut pictures = Vec::new();
        for (n, tile) in tiles(region).into_iter().enumerate() {
            let t = compare_tile(&board, &mut scene, &opts, &plot, &masks, layer, &tile)
                .map_err(|e| format!("{name}: {e}"))?;
            c.kicad += t.coverage.kicad;
            c.leadframe += t.coverage.leadframe;
            c.differ += t.coverage.differ;
            if let Some((hidden, drawn)) = t.fonts {
                let f = font_share.get_or_insert((0, 0));
                f.0 += hidden;
                f.1 += drawn;
            }
            if let Some(png) = t.picture {
                pictures.push((n, png));
            }
        }
        if c.empty() {
            tally.empty += 1;
            continue;
        }
        tally.layers += 1;
        let mut summary = format!(
            "{rel} {name}: {:.3}% differ ({} of {} KiCad pixels; Leadframe covers {})",
            100.0 * c.ratio(),
            c.differ,
            c.kicad,
            c.leadframe
        );
        let mut passes = c.passes();
        if let Some((hidden, drawn)) = font_share {
            let share = hidden as f64 / drawn.max(1) as f64;
            let line = format!(
                "{rel} {name}: {:.1}% of what is drawn masked for fonts this machine lacks",
                100.0 * share
            );
            let listed = caps.and_then(|c| c.get(&name));
            if listed.is_some() {
                caps_seen.insert(name.clone());
            }
            match font_cap_check(share, listed.map(|c| c.cap)) {
                Ok(()) => tally.font_masked.push(line),
                Err(why) => {
                    summary = format!("{line}, {why}");
                    passes = false;
                }
            }
        }
        let listed = match (
            exceptions.and_then(|e| e.get(&name)),
            gaps.and_then(|g| g.get(&name)),
        ) {
            (Some(_), Some(_)) => {
                tally.failures.push(format!(
                    "{summary}: listed in both [render_exceptions] and [render_gaps]"
                ));
                continue;
            }
            (Some(_), None) => Some("render_exceptions"),
            (None, Some(_)) => Some("render_gaps"),
            (None, None) => None,
        };
        if listed.is_some() {
            excepted_seen.insert(name.clone());
        }
        match (passes, listed) {
            (true, None) => tally.passed += 1,
            (false, Some("render_gaps")) => tally.gaps += 1,
            (false, Some(_)) => tally.excepted += 1,
            (true, Some(table)) => tally.failures.push(format!(
                "{summary}: passes, so its [{table}] entry should go"
            )),
            (false, None) => {
                fs::create_dir_all(out_dir).map_err(|e| format!("creating {out_dir:?}: {e}"))?;
                for (n, png) in pictures {
                    let file = out_dir.join(format!("{}--{name}--{n}.png", file_suffix(rel)));
                    fs::write(&file, png).map_err(|e| format!("writing {file:?}: {e}"))?;
                }
                tally.failures.push(summary);
            }
        }
    }
    for (table, listed) in [("render_exceptions", exceptions), ("render_gaps", gaps)] {
        for name in listed.into_iter().flat_map(|e| e.keys()) {
            if !excepted_seen.contains(name) {
                tally.failures.push(format!(
                    "{rel} {name}: [{table}] lists a layer with nothing to compare"
                ));
            }
        }
    }
    for name in caps.into_iter().flat_map(|c| c.keys()) {
        if !caps_seen.contains(name) {
            tally.failures.push(format!(
                "{rel} {name}: [font_cap] lists a layer with no text in a font this machine lacks"
            ));
        }
    }
    Ok(())
}

/// The box round two boxes.
fn union(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// What one tile of a layer found: its coverage, the missing-font mask's share of it (pixels
/// hidden, pixels drawn) when the layer has one, and a picture of it when pixels differ.
struct TileResult {
    coverage: Coverage,
    fonts: Option<(u64, u64)>,
    picture: Option<Vec<u8>>,
}

/// Draws one tile of `layer` on both sides, with its pixel of apron, and compares it.
#[allow(clippy::too_many_arguments)]
fn compare_tile(
    board: &Board,
    scene: &mut lf_render::Scene,
    opts: &Options,
    plot: &KicadPlot,
    masks: &Masks,
    layer: PcbLayerId,
    tile: &Tile,
) -> Result<TileResult, String> {
    let (w, h) = (tile.width + 2, tile.height + 2);
    let view = View {
        center_mm: Some((
            tile.left - MM_PER_PX + f64::from(w) * MM_PER_PX / 2.0,
            tile.top - MM_PER_PX + f64::from(h) * MM_PER_PX / 2.0,
        )),
        width_mm: Some(f64::from(w) * MM_PER_PX),
        aspect: Some(f64::from(h) / f64::from(w)),
        ..View::default()
    };
    let image = offscreen::render_scene(
        board,
        scene,
        &view,
        &LayerMask::plotted(layer),
        w.max(h),
        opts,
    )
    .map_err(|e| e.to_string())?;
    // The picture may be taller or wider than asked (`picture_size`); KiCad's is drawn over
    // the same page box.
    let mm_per_px = image.width_mm / f64::from(image.width);
    let left = image.center_mm[0] - image.width_mm / 2.0;
    let top = image.center_mm[1] - f64::from(image.height) * mm_per_px / 2.0;
    let kicad = plot.ink(left, top, mm_per_px, image.width, image.height)?;
    let ours = leadframe_coverage(&image.pixels);
    // The tile's own pixels: not the apron, nor any the picture adds.
    let (ix, iy) = image.pixel_of((tile.left * 1e6, tile.top * 1e6));
    let (ix, iy) = (ix.round() as i64, iy.round() as i64);
    let iw = image.width as usize;
    let inside: Vec<bool> = (0..ours.len())
        .map(|i| {
            let (x, y) = ((i % iw) as i64, (i / iw) as i64);
            x >= ix && y >= iy && x < ix + i64::from(tile.width) && y < iy + i64::from(tile.height)
        })
        .collect();
    let mut masked = mask_pixels(&image, masks.all.get(&layer).map_or(&[][..], |m| &m[..]));
    for (m, inside) in masked.iter_mut().zip(&inside) {
        *m |= !inside;
    }
    let coverage = compare(&kicad, &ours, &masked, iw);
    let fonts = masks.fonts.get(&layer).map(|rects| {
        let mut fonts = mask_pixels(&image, rects);
        for (f, inside) in fonts.iter_mut().zip(&inside) {
            *f &= inside;
        }
        let (hidden, _) = masked_share(&kicad, &ours, &fonts);
        let (drawn, _) = masked_share(&kicad, &ours, &inside);
        (hidden, drawn)
    });
    let picture =
        (coverage.differ > 0).then(|| diff_png(&kicad, &ours, &masked, image.width, image.height));
    Ok(TileResult {
        coverage,
        fonts,
        picture,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQUARE: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="10mm" height="10mm" viewBox="0 0 10 10"><rect x="2" y="2" width="6" height="6" fill="#C83434"/></svg>"##;

    /// A layer KiCad plots that Leadframe leaves blank fails the check, and the same picture
    /// passes.
    #[test]
    fn render_check_detects_missing_layer() {
        let (w, h) = page_mm(SQUARE).unwrap();
        assert_eq!((w, h), (10.0, 10.0));
        let kicad = KicadPlot::read(SQUARE.as_bytes(), 0.1)
            .unwrap()
            .ink(0.0, 0.0, 0.1, 100, 100)
            .unwrap();
        // The square is 6 mm across: 60 pixels each way.
        assert_eq!(kicad.iter().filter(|c| **c >= COVERED).count(), 3600);
        let blank = leadframe_coverage(&[0u8, 0, 0, 255].repeat(100 * 100));
        let nothing_masked = vec![false; 100 * 100];
        let missing = compare(&kicad, &blank, &nothing_masked, 100);
        assert!(!missing.empty());
        assert!(!missing.passes(), "{missing:?}");
        assert_eq!(missing.ratio(), 1.0);
        let same = compare(&kicad, &kicad, &nothing_masked, 100);
        assert!(same.passes() && same.differ == 0, "{same:?}");
        // Masked, the missing square no longer counts.
        let all_masked = vec![true; 100 * 100];
        assert!(compare(&kicad, &blank, &all_masked, 100).empty());
        // An edge a pixel out isn't a difference; two pixels out is.
        let shifted = |dx: usize| -> Vec<u8> {
            (0..100 * 100)
                .map(|i| if i % 100 >= dx { kicad[i - dx] } else { 0 })
                .collect()
        };
        assert_eq!(compare(&kicad, &shifted(1), &nothing_masked, 100).differ, 0);
        assert_eq!(
            compare(&kicad, &shifted(2), &nothing_masked, 100).differ,
            120
        );
        // A hairline the plot antialiases faint answers for the view's one-pixel line.
        let faint: Vec<u8> = kicad.iter().map(|v| v / 32).collect();
        assert_eq!(compare(&faint, &kicad, &nothing_masked, 100).differ, 0);
        assert_eq!(compare(&blank, &kicad, &nothing_masked, 100).differ, 3600);
    }

    #[test]
    fn a_hairline_is_drawn_a_pixel_wide() {
        let svg = "<g style=\"stroke-width:0.0010; fill:none\"><g style=\"stroke-width:0.5000;\">";
        assert_eq!(
            widen_hairlines(svg, 0.1),
            "<g style=\"stroke-width:0.100000; fill:none\"><g style=\"stroke-width:0.5000;\">"
        );
    }

    #[test]
    fn white_on_black_is_covered_when_lit() {
        let rgba = [
            255, 255, 255, 255, 15, 15, 15, 255, 16, 16, 16, 255, 0, 0, 0, 255,
        ];
        assert_eq!(leadframe_coverage(&rgba), vec![255, 15, 16, 0]);
    }

    /// A via's hole is masked on each copper layer its copper is drawn on, and nowhere else.
    #[test]
    fn a_via_hole_is_masked_on_its_copper_layers() {
        let board = lf_pcb_io::read_board(
            r#"(kicad_pcb (version 20240108) (generator "pcbnew")
  (layers (0 "F.Cu" signal) (1 "In1.Cu" signal) (2 "In2.Cu" signal) (31 "B.Cu" signal))
  (via blind (at 10 10) (size 4) (drill 2) (layers "F.Cu" "In1.Cu") (net 0))
)"#,
        )
        .unwrap();
        let holes = via_holes(&board);
        let hole = [9e6, 9e6, 11e6, 11e6];
        assert_eq!(holes.get(&PcbLayerId::F_CU), Some(&vec![hole]));
        assert_eq!(holes.get(&PcbLayerId::IN1_CU), Some(&vec![hole]));
        assert_eq!(holes.get(&PcbLayerId(6)), None);
        assert_eq!(holes.get(&PcbLayerId::B_CU), None);
    }

    /// A layer's font mask is capped at 10%, unless `[font_cap]` raises the cap for it, which
    /// it must need.
    #[test]
    fn a_font_cap_raises_the_mask_share_only_where_needed() {
        assert!(font_cap_check(0.05, None).is_ok());
        assert!(font_cap_check(0.2, None).is_err());
        assert!(font_cap_check(0.2, Some(0.3)).is_ok());
        assert!(font_cap_check(0.4, Some(0.3)).is_err());
        // An entry that isn't needed, or that lifts the cap to nothing, fails.
        assert!(font_cap_check(0.05, Some(0.3)).is_err());
        assert!(font_cap_check(0.2, Some(0.05)).is_err());
        assert!(font_cap_check(0.2, Some(1.0)).is_err());
        // An entry is at most 90%: past it the layer says too little to pass with a cap.
        assert!(font_cap_check(0.89, Some(0.9)).is_ok());
        assert!(font_cap_check(0.89, Some(0.95)).is_err());
    }

    /// An entry for a board outside the set checked is left alone, even a tier-2 board that
    /// isn't built here; one for a board no set names fails.
    #[test]
    fn only_entries_for_boards_no_set_names_are_stale() {
        let tier2 = "target/corpus/kicad-yaml/neopixel_grid/neopixel_grid.kicad_pcb";
        let tier1 = "vendor/kicad/demos/flat_hierarchy/flat_hierarchy.kicad_pcb";
        let gone = "vendor/kicad/demos/gone/gone.kicad_pcb";
        // `--set ci` on a machine without kicad-yaml: the corpus is tier 1 and render.toml.
        let known: BTreeSet<String> = [tier1.to_string()].into();
        assert!(unknown_boards([("render_gaps", tier2)], &known, false).is_empty());
        assert!(unknown_boards([("render_gaps", tier1)], &known, false).is_empty());
        assert_eq!(
            unknown_boards([("render_exceptions", gone)], &known, false),
            [format!(
                "{gone}: [render_exceptions] lists a board no set holds"
            )]
        );
        // With the tier-2 list built, a tier-2 board it doesn't hold is stale too.
        assert_eq!(unknown_boards([("font_cap", tier2)], &known, true).len(), 1);
    }

    /// A circle narrower than its line is masked half a line beyond what Leadframe draws; a
    /// wider one isn't.
    #[test]
    fn a_circle_narrower_than_its_line_is_masked() {
        let board = lf_pcb_io::read_board(
            r#"(kicad_pcb (version 20240108) (generator "pcbnew")
  (layers (0 "F.Cu" signal) (31 "B.Cu" signal) (37 "F.SilkS" user))
  (gr_circle (center 10 10) (end 10.1 10) (stroke (width 0.4) (type solid)) (fill none) (layer "F.SilkS"))
  (gr_circle (center 20 10) (end 21 10) (stroke (width 0.4) (type solid)) (fill none) (layer "F.SilkS"))
)"#,
        )
        .unwrap();
        let mut scene = lf_render::Scene::build(&board);
        let masks = thick_circles(&board, &mut scene);
        let rects = masks
            .get(&PcbLayerId::F_SILKS)
            .expect("a mask on the silkscreen");
        assert_eq!(rects.len(), 1);
        // Leadframe draws it 0.3 mm round its centre; the plot 0.5 mm. The mask takes 0.55.
        let [x0, y0, x1, y1] = rects[0];
        for (got, want) in [(x0, 9.45e6), (y0, 9.45e6), (x1, 10.55e6), (y1, 10.55e6)] {
            assert!((got - want).abs() < 2e3, "{:?}", rects[0]);
        }
    }

    /// Text in a substitute font is masked by its height across the lines, and along them by
    /// its height or a share of the run, whichever is more.
    #[test]
    fn a_missing_font_is_masked_by_its_text_height() {
        let mut attrs = lf_board::eda_text::TextAttributes {
            size: lf_geom::Vector2I::new(1_000_000, 1_000_000),
            ..Default::default()
        };
        // A 20 mm run of 1 mm text: 5 mm along (25%), 0.5 mm across.
        assert_eq!(
            font_mask(&[&attrs], [0.0, 0.0, 20e6, 1e6]),
            [-5e6, -0.5e6, 25e6, 1.5e6]
        );
        // A short run takes a text height along it.
        assert_eq!(
            font_mask(&[&attrs], [0.0, 0.0, 2e6, 1e6]),
            [-1e6, -0.5e6, 3e6, 1.5e6]
        );
        // Turned upright, the run is along y.
        attrs.angle = lf_geom::EdaAngle::from_degrees(90.0);
        assert_eq!(
            font_mask(&[&attrs], [0.0, 0.0, 1e6, 20e6]),
            [-0.5e6, -5e6, 1.5e6, 25e6]
        );
        // The margin is the same on both sides of the text line, whichever way it is turned and
        // wherever the box sits: it grows about the centre.
        for degrees in [0.0, 90.0, 180.0, 270.0, 30.0, 120.0] {
            attrs.angle = lf_geom::EdaAngle::from_degrees(degrees);
            let rect = [3e6, -7e6, 13e6, -5e6];
            let [x0, y0, x1, y1] = font_mask(&[&attrs], rect);
            let (left, right) = (rect[0] - x0, x1 - rect[2]);
            let (top, bottom) = (rect[1] - y0, y1 - rect[3]);
            assert!((left - right).abs() < 1.0, "{degrees}: {left} {right}");
            assert!((top - bottom).abs() < 1.0, "{degrees}: {top} {bottom}");
        }
        // The share counts only pixels either side covers.
        let (k, l) = ([255u8, 255, 0, 0], [0u8, 255, 255, 0]);
        assert_eq!(masked_share(&k, &l, &[true, false, false, true]), (1, 3));
    }

    /// A plot's cache key changes with the kicad-cli version and with the fonts installed.
    #[test]
    fn the_cache_key_holds_the_version_and_the_fonts() {
        let fonts = |names: &[&str]| fonts_hash(&names.iter().map(|n| n.to_string()).collect());
        let (a, b) = (fonts(&["lato"]), fonts(&["lato", "noto sans"]));
        assert_ne!(a, b);
        assert_eq!(a, fonts(&["lato"]));
        let key = cache_key(b"board", "10.99.0", &a);
        assert_eq!(key, cache_key(b"board", "10.99.0", &a));
        assert_ne!(key, cache_key(b"board", "10.99.1", &a));
        assert_ne!(key, cache_key(b"board", "10.99.0", &b));
        assert_ne!(key, cache_key(b"boards", "10.99.0", &a));
        // The parts can't run into one another.
        assert_ne!(cache_key(b"b", "1", "23"), cache_key(b"b", "12", "3"));
    }

    /// A layer's drawing is cut into tiles on one pixel grid, none too big to hold.
    #[test]
    fn a_large_drawing_is_drawn_in_tiles() {
        let plot = KicadPlot::read(SQUARE.as_bytes(), MM_PER_PX).unwrap();
        assert_eq!(plot.extent(), Some([2.0, 2.0, 8.0, 8.0]));
        assert_eq!(
            tiles([0.0, 0.0, 10.0, 5.0]),
            vec![Tile {
                left: 0.0,
                top: 0.0,
                width: 200,
                height: 100
            }]
        );
        // 400 mm across is 8000 pixels: two tiles side by side, splitting it evenly.
        let t = tiles([0.0, 0.0, 400.0, 10.0]);
        assert_eq!(t.len(), 2);
        assert_eq!((t[0].width, t[1].width), (4000, 4000));
        assert!((t[1].left - 200.0).abs() < 1e-9);
        assert!(
            t.iter()
                .all(|t| t.width + 2 <= TILE_PX && t.height + 2 <= TILE_PX)
        );
    }

    /// At the check's scale, a dashed line drawn solid fails: KiCad's default dashes of a
    /// 0.15 mm line (11 widths on, 4 off) leave gaps a dozen pixels long.
    #[test]
    fn a_dashed_line_drawn_solid_fails() {
        let line = |dashes: &str| {
            format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="4mm" viewBox="0 0 20 4"><path d="M1 2 L19 2" style="stroke:#000; stroke-width:0.15; stroke-linecap:round; {dashes}"/></svg>"##
            )
        };
        let ink = |svg: String| {
            KicadPlot::read(svg.as_bytes(), MM_PER_PX)
                .unwrap()
                .ink(0.0, 0.0, MM_PER_PX, 400, 80)
                .unwrap()
        };
        let dashed = ink(line("stroke-dasharray:1.65 0.6;"));
        let solid = ink(line(""));
        let c = compare(&dashed, &solid, &vec![false; 400 * 80], 400);
        assert!(!c.passes(), "{c:?}");
        assert!(compare(&solid, &solid, &vec![false; 400 * 80], 400).passes());
    }

    #[test]
    fn the_ci_set_must_hold_every_type() {
        let all: BTreeSet<KicadT> = ITEM_TYPES.into_iter().collect();
        assert!(missing_types(&all).is_empty());
        let mut some = all.clone();
        some.remove(&KicadT::PcbBarcodeT);
        assert_eq!(missing_types(&some), vec![KicadT::PcbBarcodeT]);
    }

    #[test]
    fn plot_file_names_follow_kicad() {
        assert_eq!(file_suffix(" F.Silkscreen "), "F_Silkscreen");
        assert_eq!(file_suffix("top/layer: 50%"), "top_layer_ 50_");
    }

    #[test]
    fn args_pick_a_set() {
        let args = |a: &[&str]| parse_args(&a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(args(&[]).unwrap(), Set::Ci);
        assert_eq!(args(&["--set", "all"]).unwrap(), Set::All);
        assert_eq!(
            args(&["--board", "a.kicad_pcb"]).unwrap(),
            Set::Board("a.kicad_pcb".into())
        );
        assert!(args(&["--set", "every"]).is_err());
    }
}
