// Ported from KiCad: common/font/stroke_font.cpp (STROKE_FONT::loadNewStrokeFont, GetInterline, GetTextAsGlyphs), common/font/glyph.cpp (STROKE_GLYPH::Transform), common/font/font.cpp (FONT::Draw, getLinePositions, drawMarkup, drawSingleLineText, boundingBoxSingleLine, StringBoundaryLimits), include/font/font.h (ITALIC_TILT), include/font/font_metrics.h (METRICS), include/font/stroke_font.h (the super and subscript constants), common/newstroke_font.cpp (the glyph table, through `cargo xtask gen-font`), pcbnew/pcb_painter.cpp (PCB_PAINTER::strokeText) @ e3efa3e
// Deliberate differences: the glyph table is the strings of newstroke_font.cpp in a binary file, decoded when a glyph is first used rather than all at once at start-up; glyphs below U+0100 are kept after decoding. A glyph's strokes are `(f64, f64)` polylines and a text's strokes come back as polylines, because the GAL draws them as doubles; `stroke_text` rounds them to the nearest nanometre. Underline and hover are left out, as a board file can't set them. The text's angle is an argument instead of the attributes' `angle`, so a caller can pass a footprint field's draw rotation. `stroke_polylines` includes the half-pen shift `PCB_PAINTER::strokeText` applies before it calls `FONT::Draw`; `draw_polylines` leaves it out, as the plotter and `TransformTextToPolySet` do. Outline fonts aren't loaded: a text in one with no stored glyph cache falls back to this font.
// SPDX-License-Identifier: GPL-3.0-or-later

//! KiCad's stroke font and the layout of text drawn with it.
//!
//! Text is drawn with the stroke font in two cases: its font is the default one, or it names
//! an outline font but the board has no cached glyph outlines for it (`render_cache`). KiCad
//! would draw the second kind with the named font from the system; Leadframe has no outline
//! fonts, so it uses the stroke font instead, and the lines come out at the stroke font's
//! widths.
//!
//! A glyph table entry is a run of two-character pairs (offsets from `R`): the glyph's left
//! and right edges, then its points, with `" R"` lifting the pen. Coordinates are 1/21 of the
//! text size, and the baseline is at `y = 0` with the glyph rising to negative `y`.

mod markup;

use std::borrow::Cow;
use std::sync::OnceLock;

use crate::TextAttributes;
use crate::eda_text::{HorizAlign, VertAlign};
use lf_geom::{EdaAngle, Vector2I, ki_round, rotate_point_f64};

use markup::{Kind, Node};

/// The glyph table, as `cargo xtask gen-font` wrote it.
static NEWSTROKE: &[u8] = include_bytes!("font/newstroke.bin");

/// `STROKE_FONT_SCALE`: a glyph coordinate unit is 1/21 of the text size.
const STROKE_FONT_SCALE: f64 = 1.0 / 21.0;
/// `FONT_OFFSET`: moves the origin to the baseline.
const FONT_OFFSET: i32 = -8;
/// `ITALIC_TILT`.
pub const ITALIC_TILT: f64 = 1.0 / 8.0;
/// `STROKE_FONT::m_superSubSize`, `m_subscriptBaselineOffset` and `m_superscriptBaselineOffset`.
const SUPER_SUB_SIZE: f64 = 0.8;
const SUBSCRIPT_BASELINE_OFFSET: f64 = 0.15;
const SUPERSCRIPT_BASELINE_OFFSET: f64 = -0.35;
/// `METRICS::m_InterlinePitch`, `m_OverbarHeight`.
const INTERLINE_PITCH: f64 = 1.68;
const OVERBAR_HEIGHT: f64 = 1.23;
/// `STROKE_FONT::GetInterline`'s `LEGACY_FACTOR`.
const LEGACY_INTERLINE_FACTOR: f64 = 0.9583;
/// `TAB_WIDTH` of `GetTextAsGlyphs`.
const TAB_WIDTH: i32 = 4;
/// The glyphs kept once decoded.
const CACHED_GLYPHS: usize = 256;

/// One decoded glyph of the stroke font (`STROKE_GLYPH`).
#[derive(Debug, Clone, PartialEq)]
pub struct Glyph {
    /// The pen-down runs, each a polyline, in units of the text size.
    pub strokes: Vec<Vec<(f64, f64)>>,
    /// The glyph's advance (`glyphWidth`).
    pub width: f64,
    /// `[x0, y0, x1, y1]` (`buildGlyphBoundingBox`): from the origin across the width, and
    /// the strokes' height, which always takes in the baseline.
    pub bbox: [f64; 4],
}

/// The table: the glyph count and the slices of the file that hold each glyph.
struct Table {
    count: usize,
    offsets: &'static [u8],
    data: &'static [u8],
}

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        let empty = Table {
            count: 0,
            offsets: &[],
            data: &[],
        };
        let b = NEWSTROKE;
        if b.len() < 8 || &b[..4] != b"LFNS" {
            return empty;
        }
        let count = u32::from_le_bytes([b[4], b[5], b[6], b[7]]) as usize;
        let offsets_end = 8 + 4 * (count + 1);
        if b.len() < offsets_end {
            return empty;
        }
        Table {
            count,
            offsets: &b[8..offsets_end],
            data: &b[offsets_end..],
        }
    })
}

impl Table {
    fn offset(&self, i: usize) -> Option<usize> {
        let o = self.offsets.get(4 * i..4 * i + 4)?;
        Some(u32::from_le_bytes([o[0], o[1], o[2], o[3]]) as usize)
    }

    fn raw(&self, index: usize) -> Option<&'static [u8]> {
        if index >= self.count {
            return None;
        }
        self.data.get(self.offset(index)?..self.offset(index + 1)?)
    }
}

/// `STROKE_FONT::loadNewStrokeFont`'s decoding of one table entry.
fn decode(raw: &[u8]) -> Glyph {
    let coord = |c: u8| i32::from(c) - i32::from(b'R');
    let mut strokes: Vec<Vec<(f64, f64)>> = Vec::new();
    let mut pen_down = false;
    let mut start_x = 0.0;
    let mut width = 0.0;
    let mut i = 0;
    while i + 1 < raw.len() {
        let (a, b) = (raw[i], raw[i + 1]);
        if i < 2 {
            // The first two values hold the glyph's edges.
            start_x = f64::from(coord(a)) * STROKE_FONT_SCALE;
            let end_x = f64::from(coord(b)) * STROKE_FONT_SCALE;
            width = end_x - start_x;
        } else if a == b' ' && b == b'R' {
            pen_down = false;
        } else {
            let x = f64::from(coord(a)) * STROKE_FONT_SCALE - start_x;
            let y = f64::from(coord(b) + FONT_OFFSET) * STROKE_FONT_SCALE;
            if !pen_down {
                strokes.push(Vec::new());
                pen_down = true;
            }
            if let Some(stroke) = strokes.last_mut() {
                stroke.push((x, y));
            }
        }
        i += 2;
    }
    // `buildGlyphBoundingBox`.
    let (mut min_y, mut max_y) = (0.0f64, 0.0f64);
    for &(_, y) in strokes.iter().flatten() {
        min_y = min_y.min(y);
        max_y = max_y.max(y);
    }
    Glyph {
        strokes,
        width,
        bbox: [0.0, min_y, width, max_y],
    }
}

/// The glyph at a table index (the character's code point less U+0020).
fn glyph_at(index: usize) -> Option<Cow<'static, Glyph>> {
    static CACHE: OnceLock<Vec<Glyph>> = OnceLock::new();
    let t = table();
    if index < CACHED_GLYPHS.min(t.count) {
        let cache = CACHE.get_or_init(|| {
            (0..CACHED_GLYPHS.min(t.count))
                .map(|i| decode(t.raw(i).unwrap_or(&[])))
                .collect()
        });
        return cache.get(index).map(Cow::Borrowed);
    }
    t.raw(index).map(|raw| Cow::Owned(decode(raw)))
}

/// The number of glyphs in the table: U+0020 up to the last the table covers.
pub fn glyph_count() -> usize {
    table().count
}

/// The glyph for a character, or `None` when the table doesn't cover it. (Drawing shows `?`
/// for those, as `GetTextAsGlyphs` does.)
pub fn glyph(c: char) -> Option<Glyph> {
    let index = (c as u32).checked_sub(0x20)? as usize;
    glyph_at(index).map(Cow::into_owned)
}

/// `STROKE_FONT::GetInterline`: the distance between baselines for a text of this height.
pub fn interline(glyph_height: f64) -> f64 {
    glyph_height * INTERLINE_PITCH * LEGACY_INTERLINE_FACTOR
}

// `TEXT_STYLE`, the flags a run's `style` holds, as far as layout uses them.
/// `TEXT_STYLE::ITALIC`.
pub const STYLE_ITALIC: u32 = 1 << 1;
/// `TEXT_STYLE::SUBSCRIPT`.
pub const STYLE_SUBSCRIPT: u32 = 1 << 2;
/// `TEXT_STYLE::SUPERSCRIPT`.
pub const STYLE_SUPERSCRIPT: u32 = 1 << 3;
/// `TEXT_STYLE::OVERBAR`.
pub const STYLE_OVERBAR: u32 = 1 << 4;

/// How `STROKE_GLYPH::Transform` places one glyph.
struct GlyphXform {
    /// The glyph's size in board units.
    size: (f64, f64),
    /// Where its origin goes.
    offset: Vector2I,
    tilt: f64,
}

/// The last step of `STROKE_GLYPH::Transform` for one point: mirrored in x about `origin`
/// when `mirror` is set, then turned by `angle` about it, in doubles. An overbar is placed
/// with this alone, as `drawMarkup` transforms its bar with no scale, offset or tilt.
pub fn place_point(p: (f64, f64), angle: EdaAngle, mirror: bool, origin: Vector2I) -> (f64, f64) {
    let (ox, oy) = (f64::from(origin.x), f64::from(origin.y));
    let (mut x, mut y) = p;
    if mirror {
        x = ox - (x - ox);
    }
    if angle.normalized() != EdaAngle::ANGLE_0 {
        let (rx, ry) = rotate_point_f64(x - ox, y - oy, angle);
        x = rx + ox;
        y = ry + oy;
    }
    (x, y)
}

/// `STROKE_GLYPH::Transform` for every stroke of a glyph, appended to `out`.
fn transform_glyph(glyph: &Glyph, xf: &GlyphXform, at: &Placement, out: &mut Vec<Vec<(f64, f64)>>) {
    for stroke in &glyph.strokes {
        let mut points = Vec::with_capacity(stroke.len());
        for &(px, py) in stroke {
            let (mut x, mut y) = (px * xf.size.0, py * xf.size.1);
            if xf.tilt != 0.0 {
                x -= y * xf.tilt;
            }
            x += f64::from(xf.offset.x);
            y += f64::from(xf.offset.y);
            points.push(place_point((x, y), at.angle, at.mirror, at.origin));
        }
        out.push(points);
    }
}

/// What a text is drawn as: its glyph strokes.
type Strokes = Vec<Vec<(f64, f64)>>;

/// Where and how a run of text is laid out.
#[derive(Clone, Copy)]
struct Placement {
    size: Vector2I,
    angle: EdaAngle,
    mirror: bool,
    origin: Vector2I,
}

/// A bounding box as `[x_min, y_min, x_max, y_max]`, or `None` before anything is in it, as
/// a `BOX2I` that hasn't been set.
pub type Bounds = Option<[i32; 4]>;

/// `BOX2I::Merge`: a box that hasn't been set takes the other box whole.
pub fn merge_bounds(bounds: &mut Bounds, other: [i32; 4]) {
    *bounds = Some(match *bounds {
        None => other,
        Some(b) => [
            b[0].min(other[0]),
            b[1].min(other[1]),
            b[2].max(other[2]),
            b[3].max(other[3]),
        ],
    });
}

/// `STROKE_FONT::GetTextAsGlyphs`: lays a run out from `position` and returns where the next
/// run starts. With `out` set, the glyph strokes are added to it; with `bbox` set, the run's
/// box is merged into it.
fn text_as_glyphs(
    text: &str,
    at: &Placement,
    position: Vector2I,
    style: u32,
    mut out: Option<&mut Strokes>,
    bbox: Option<&mut Bounds>,
) -> Vector2I {
    // `INTER_CHAR`: the gap after a glyph, which the run's box leaves out.
    const INTER_CHAR: f64 = 0.2;
    let size = at.size;
    let mut cursor = position;
    let mut glyph_size = (f64::from(size.x), f64::from(size.y));
    let tilt = if style & STYLE_ITALIC != 0 {
        ITALIC_TILT
    } else {
        0.0
    };
    // The first character is the space.
    let space_width = glyph_at(0).map_or(0.0, |g| g.bbox[2] - g.bbox[0]);
    let mut char_count: i32 = 0;

    if style & (STYLE_SUBSCRIPT | STYLE_SUPERSCRIPT) != 0 {
        glyph_size = (glyph_size.0 * SUPER_SUB_SIZE, glyph_size.1 * SUPER_SUB_SIZE);
        let offset = if style & STYLE_SUBSCRIPT != 0 {
            SUBSCRIPT_BASELINE_OFFSET
        } else {
            SUPERSCRIPT_BASELINE_OFFSET
        };
        // `cursor.y += double`: the sum is truncated back to an int.
        cursor.y = (f64::from(cursor.y) + glyph_size.1 * offset) as i32;
    }

    for c in text.chars() {
        if c == '\t' {
            // Tabs lock to the next fourth column, in base widths.
            char_count = (char_count / TAB_WIDTH + 1) * TAB_WIDTH - 1;
            let base = position.x.wrapping_add(size.x.wrapping_mul(char_count));
            let mut new_cursor = (f64::from(base) + f64::from(size.x) * space_width) as i32;
            // A tab never goes backwards: when the column is behind the cursor it moves on by
            // whole tab widths. KiCad steps one width at a time; this takes the count in one go,
            // so a huge cursor can't make it spin. A zero-width tab never advances.
            if size.x > 0 && new_cursor <= cursor.x {
                let step = i64::from(size.x) * i64::from(TAB_WIDTH);
                let gap = i64::from(cursor.x) - i64::from(new_cursor) + 1;
                let n = (gap + step - 1) / step;
                char_count = char_count.wrapping_add((n * i64::from(TAB_WIDTH)) as i32);
                new_cursor = (i64::from(new_cursor) + n * step)
                    .clamp(i64::from(i32::MIN), i64::from(i32::MAX))
                    as i32;
            }
            cursor.x = new_cursor;
        } else if c == ' ' {
            cursor.x = cursor.x.wrapping_add(ki_round(glyph_size.0 * space_width));
        } else {
            // A character the table doesn't hold, or a control character, draws as `?`.
            let index = (c as u32).checked_sub(0x20).map(|d| d as usize);
            let glyph = index
                .filter(|&i| i < glyph_count())
                .and_then(glyph_at)
                .or_else(|| glyph_at(usize::from(b'?' - b' ')));
            if let Some(glyph) = glyph {
                if let Some(out) = out.as_deref_mut() {
                    let xf = GlyphXform {
                        size: glyph_size,
                        offset: cursor,
                        tilt,
                    };
                    transform_glyph(&glyph, &xf, at, out);
                }
                // `glyphExtents = BoundingBox().GetEnd() * glyphSize`
                cursor.x = cursor
                    .x
                    .wrapping_add(ki_round(glyph.bbox[2] * glyph_size.0));
            }
        }
        char_count = char_count.wrapping_add(1);
    }

    if let Some(bbox) = bbox {
        // `SetOrigin( aPosition ); SetEnd( ... ); Normalize()`.
        let end_x = cursor.x.wrapping_sub(ki_round(glyph_size.0 * INTER_CHAR));
        let end_y = (f64::from(cursor.y) - glyph_size.1) as i32;
        merge_bounds(
            bbox,
            [
                position.x.min(end_x),
                position.y.min(end_y),
                position.x.max(end_x),
                position.y.max(end_y),
            ],
        );
    }

    Vector2I::new(cursor.x, position.y)
}

/// `drawMarkup` (the free function of `font.cpp`): draws a node and its children, returning
/// where the next text starts.
fn draw_markup(
    node: &Node,
    position: Vector2I,
    at: &Placement,
    style: u32,
    mut out: Option<&mut Strokes>,
    mut bbox: Option<&mut Bounds>,
) -> Vector2I {
    let mut next = position;
    let mut style = style;
    let mut overbar = false;
    if !node.is_root() {
        match node.kind {
            Kind::Subscript => style |= STYLE_SUBSCRIPT,
            Kind::Superscript => style |= STYLE_SUPERSCRIPT,
            _ => {}
        }
        overbar = node.kind == Kind::Overbar;
        if node.has_content() {
            next = text_as_glyphs(
                &node.text,
                at,
                next,
                style,
                out.as_deref_mut(),
                bbox.as_deref_mut(),
            );
        }
    }
    for child in &node.children {
        next = draw_markup(
            child,
            next,
            at,
            style,
            out.as_deref_mut(),
            bbox.as_deref_mut(),
        );
    }
    if overbar && let Some(out) = out {
        // The bar is shortened a little so its rounded ends don't make it over-long.
        let trim = f64::from(at.size.x) * 0.1;
        let offset = f64::from(at.size.y) * OVERBAR_HEIGHT;
        let start = (f64::from(position.x) + trim, f64::from(position.y) - offset);
        let end = (f64::from(next.x) - trim, f64::from(next.y) - offset);
        let bar = Glyph {
            strokes: vec![vec![start, end]],
            width: 0.0,
            bbox: [0.0; 4],
        };
        let xf = GlyphXform {
            size: (1.0, 1.0),
            offset: Vector2I::default(),
            tilt: 0.0,
        };
        transform_glyph(&bar, &xf, at, out);
    }
    next
}

/// `FONT::drawMarkup` for a line: parses it and draws it.
fn draw_line(
    line: &str,
    position: Vector2I,
    at: &Placement,
    style: u32,
    out: Option<&mut Strokes>,
) -> Vector2I {
    let root = markup::parse(line);
    draw_markup(&root, position, at, style, out, None)
}

/// `wxStringSplit( text, lines, '\n' )`: each `\n` ends a line, and a last line with nothing
/// in it isn't kept.
fn split_lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    if lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines
}

/// `FONT::getLinePositions`: where each line of a text starts, and what the lines measure.
fn line_positions(lines: &[&str], position: Vector2I, attrs: &TextAttributes) -> Vec<Vector2I> {
    let size = attrs.size;
    let at = Placement {
        size,
        angle: EdaAngle::ANGLE_0,
        mirror: false,
        origin: Vector2I::default(),
    };
    let style = if attrs.italic { STYLE_ITALIC } else { 0 };
    // `int interline = GetInterline( ... ) * lineSpacing`.
    let line_pitch = (interline(f64::from(size.y)) * attrs.line_spacing) as i32;
    let mut extents = Vec::with_capacity(lines.len());
    let mut height: i32 = 0;
    for (i, line) in lines.iter().enumerate() {
        let pos = Vector2I::new(
            position.x,
            position.y.wrapping_add((i as i32).wrapping_mul(line_pitch)),
        );
        let end = draw_line(line, pos, &at, style, None);
        extents.push(end - pos);
        height = if i == 0 {
            // 1.17 is a fudge to match 6.0 positioning.
            (f64::from(height) + f64::from(size.y) * 1.17) as i32
        } else {
            height.wrapping_add(line_pitch)
        };
    }

    let mut offset = Vector2I::new(0, size.y);
    // The stroke font's fudge factors to match 6.0 positioning.
    offset.x = (f64::from(offset.x) + f64::from(attrs.stroke_width) / 1.52) as i32;
    offset.y = (f64::from(offset.y) - f64::from(attrs.stroke_width) * 0.052) as i32;

    match attrs.v_align {
        VertAlign::Top => {}
        VertAlign::Center => offset.y = offset.y.wrapping_sub(height / 2),
        VertAlign::Bottom => offset.y = offset.y.wrapping_sub(height),
    }

    let mut positions = Vec::with_capacity(lines.len());
    for (i, extent) in extents.iter().enumerate() {
        let mut line_offset = offset;
        line_offset.y = line_offset
            .y
            .wrapping_add((i as i32).wrapping_mul(line_pitch));
        match attrs.h_align {
            HorizAlign::Left => {}
            HorizAlign::Center => line_offset.x = extent.x.wrapping_neg() / 2,
            HorizAlign::Right => line_offset.x = extent.x.wrapping_add(offset.x).wrapping_neg(),
        }
        positions.push(position + line_offset);
    }
    positions
}

/// `FONT::Draw` as `PCB_PAINTER::strokeText` calls it: the strokes of `text` anchored at `pos`
/// with the attributes' size, justification, line spacing, italic and mirroring, turned by
/// `angle`. `attrs.stroke_width` is the pen width the text will be drawn with (the layout
/// shifts by fractions of it), so pass the effective width, not 0 for "automatic". The
/// attributes' own `angle` isn't used.
///
/// A character the font has no glyph for draws as `?`. An empty text has no strokes.
pub fn stroke_polylines(
    text: &str,
    attrs: &TextAttributes,
    pos: Vector2I,
    angle: EdaAngle,
) -> Vec<Vec<(f64, f64)>> {
    // `PCB_PAINTER::strokeText`: the half-pen shift of the anchor.
    let mut fudge = Vector2I::new(ki_round(0.16 * f64::from(attrs.stroke_width)), 0);
    fudge = fudge.rotate(angle);
    let mut pos = pos;
    match (attrs.h_align, attrs.mirrored) {
        (HorizAlign::Left, false) | (HorizAlign::Right, true) => pos = pos - fudge,
        (HorizAlign::Right, false) | (HorizAlign::Left, true) => pos = pos + fudge,
        _ => {}
    }
    draw_polylines(text, attrs, pos, angle)
}

/// `FONT::Draw` itself, without [`stroke_polylines`]'s shift of the anchor: the strokes as
/// KiCad's plotter (`PLOTTER::Text`) and a text's polygons (`TransformTextToPolySet`) place
/// them.
pub fn draw_polylines(
    text: &str,
    attrs: &TextAttributes,
    pos: Vector2I,
    angle: EdaAngle,
) -> Vec<Vec<(f64, f64)>> {
    if text.is_empty() {
        return Vec::new();
    }
    let lines = split_lines(text);
    let positions = line_positions(&lines, pos, attrs);
    let at = Placement {
        size: attrs.size,
        angle,
        mirror: attrs.mirrored,
        origin: pos,
    };
    let style = if attrs.italic { STYLE_ITALIC } else { 0 };
    let mut out = Vec::new();
    for (line, line_pos) in lines.iter().zip(positions) {
        draw_line(line, line_pos, &at, style, Some(&mut out));
    }
    // A single point draws nothing in the GAL.
    out.retain(|s| s.len() >= 2);
    out
}

/// [`stroke_polylines`] as line segments in board units, each point rounded to the nearest
/// nanometre.
pub fn stroke_text(
    text: &str,
    attrs: &TextAttributes,
    pos: Vector2I,
    angle: EdaAngle,
) -> Vec<[Vector2I; 2]> {
    let round = |p: (f64, f64)| Vector2I::new(ki_round(p.0), ki_round(p.1));
    stroke_polylines(text, attrs, pos, angle)
        .iter()
        .flat_map(|s| s.windows(2).map(|w| [round(w[0]), round(w[1])]))
        .collect()
}

/// `FONT::StringBoundaryLimits` for the stroke font: the size of a line's box, laid out at
/// the origin and grown by one and a half pen widths to take in the pen and diacriticals.
pub fn string_boundary_limits(
    text: &str,
    size: Vector2I,
    thickness: i32,
    italic: bool,
) -> Vector2I {
    let at = Placement {
        size,
        angle: EdaAngle::ANGLE_0,
        mirror: false,
        origin: Vector2I::default(),
    };
    let style = if italic { STYLE_ITALIC } else { 0 };
    let mut bbox: Bounds = None;
    let root = markup::parse(text);
    draw_markup(
        &root,
        Vector2I::default(),
        &at,
        style,
        None,
        Some(&mut bbox),
    );
    let [x0, y0, x1, y1] = bbox.unwrap_or([0; 4]);
    // `BOX2I::Inflate( KiROUND( aThickness * 1.5 ) )` grows each side.
    let grow = ki_round(f64::from(thickness) * 1.5);
    Vector2I::new(
        x1.wrapping_sub(x0).wrapping_add(grow.wrapping_mul(2)),
        y1.wrapping_sub(y0).wrapping_add(grow.wrapping_mul(2)),
    )
}

/// `wxStringTokenizer( text, " ", wxTOKEN_RET_DELIMS )`: a token ends after each space, which
/// stays on it; what follows the last space is the last token.
fn tokens_keeping_spaces(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for c in text.chars() {
        current.push(c);
        if c == ' ' {
            tokens.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// The width a run draws to: `GetTextAsGlyphs( ... ).x` from the origin.
fn run_width(text: &str, size: Vector2I, style: u32) -> i32 {
    let at = Placement {
        size,
        angle: EdaAngle::ANGLE_0,
        mirror: false,
        origin: Vector2I::default(),
    };
    text_as_glyphs(text, &at, Vector2I::default(), style, None, None).x
}

/// `wordbreakMarkup` (the free function of `font.cpp`): breaks marked-up text into "words": a
/// run of markup (subscript, superscript or overbar) is one, and plain text splits after each
/// space.
fn wordbreak_markup(
    words: &mut Vec<(String, i32)>,
    node: &Node,
    size: Vector2I,
    style: u32,
    inside_markup: bool,
) {
    let mut style = style;
    if !node.is_root() {
        let mut escape = None;
        match node.kind {
            Kind::Subscript => {
                escape = Some('_');
                style = STYLE_SUBSCRIPT;
            }
            Kind::Superscript => {
                escape = Some('^');
                style = STYLE_SUPERSCRIPT;
            }
            _ => {}
        }
        if node.kind == Kind::Overbar {
            escape = Some('~');
            style |= STYLE_OVERBAR;
        }
        if let Some(escape) = escape {
            let mut word = format!("{escape}{{");
            let mut width = 0;
            if node.has_content() {
                width += run_width(&node.text, size, style);
                word.push_str(&node.text);
            }
            let mut child_words = Vec::new();
            for child in &node.children {
                wordbreak_markup(&mut child_words, child, size, style, true);
            }
            for (w, cw) in child_words {
                word.push_str(&w);
                width += cw;
            }
            word.push('}');
            words.push((word, width));
            return;
        } else if inside_markup {
            // Inside markup the content is kept as it is: the tokenizer would collapse the
            // spaces of something like `~{     }`.
            words.push((node.text.clone(), run_width(&node.text, size, style)));
        } else {
            for word in tokens_keeping_spaces(&node.text) {
                let trimmed = word.trim_end();
                let w = run_width(
                    if trimmed.is_empty() { &word } else { trimmed },
                    size,
                    style,
                );
                words.push((word, w));
            }
        }
    }
    for child in &node.children {
        wordbreak_markup(words, child, size, style, inside_markup);
    }
}

/// `FONT::LinebreakText`: puts line breaks into `text` so that each line fits `column_width`
/// (less the pen `thickness`), breaking after spaces.
pub fn linebreak_text(
    text: &str,
    column_width: i32,
    size: Vector2I,
    thickness: i32,
    italic: bool,
) -> String {
    let style = if italic { STYLE_ITALIC } else { 0 };
    let space_width = run_width(" ", size, style);
    let lines: Vec<&str> = {
        // `wxStringSplit` again: no line for what follows a last newline.
        split_lines(text)
    };
    let mut out = String::new();
    for (ii, line) in lines.iter().enumerate() {
        let mut markup_words: Vec<(String, i32)> = Vec::new();
        wordbreak_markup(&mut markup_words, &markup::parse(line), size, style, false);
        let mut words: Vec<(String, i32)> = Vec::new();
        for (run, run_w) in markup_words {
            match words.last_mut() {
                Some(last) if !last.0.ends_with(' ') => {
                    last.0.push_str(&run);
                    last.1 = last.1.wrapping_add(run_w);
                }
                _ => words.push((run, run_w)),
            }
        }

        let mut bury = false;
        let mut line_width: i32 = 0;
        let mut pending_spaces = String::new();
        for (word, word_width) in &words {
            let pending_width = (pending_spaces.chars().count() as i32).wrapping_mul(space_width);
            let overflow =
                i64::from(line_width) + i64::from(pending_width) + i64::from(*word_width)
                    > i64::from(column_width) - i64::from(thickness);
            let mut pending_width = pending_width;
            if overflow && !pending_spaces.is_empty() {
                out.push('\n');
                line_width = 0;
                pending_spaces.clear();
                pending_width = 0;
                bury = true;
            }
            if word == " " {
                pending_spaces.push_str(word);
            } else {
                if bury {
                    bury = false;
                } else {
                    out.push_str(&pending_spaces);
                    line_width = line_width.wrapping_add(pending_width);
                }
                if let Some(stripped) = word.strip_suffix(' ') {
                    out.push_str(stripped);
                    pending_spaces = " ".to_string();
                } else {
                    out.push_str(word);
                    pending_spaces.clear();
                }
                line_width = line_width.wrapping_add(*word_width);
            }
        }
        // The newlines go back on.
        if ii != lines.len() - 1 {
            out.push('\n');
        }
    }
    out
}
