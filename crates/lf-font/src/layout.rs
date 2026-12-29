// Ported from KiCad: common/font/outline_font.cpp (OUTLINE_FONT::GetTextAsGlyphs, getTextAsGlyphsUnlocked, lines 274-319 and 486-650), include/font/outline_font.h (GetSuperSubBaselineOffset, GetSuperSubSizeMultiplier, m_subscriptVerticalOffset, m_superscriptVerticalOffset, m_outlineFontSizeCompensation), libs/kimath/include/geometry/shape_line_chain.h (SHAPE_LINE_CHAIN::Append( int, int )) @ e3efa3e
// Deliberate differences: a zero tab width (a text less than a nanometre wide) leaves the cursor where it is, where KiCad divides by zero. Glyph contours are cached per font object by glyph and char size, where KiCad keys its cache on the placement too; the placement is applied afresh each time either way. No triangulation is cached, as nothing here draws.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Laying a run of text out in an outline font, as `OUTLINE_FONT::GetTextAsGlyphs` does: runs
//! split at tabs, shaped, and each glyph's contours scaled, mirrored and turned into place and
//! truncated to nanometres.

use lf_board::font::{Bounds, STYLE_SUBSCRIPT, STYLE_SUPERSCRIPT, merge_bounds, place_point};
use lf_geom::{EdaAngle, ShapeLineChain, ShapePolySet, Vector2I, ki_round};

use crate::decompose::{GLYPH_SIZE_SCALER, GlyphContours, tofu_contours};
use crate::resolved::ResolvedFont;
use crate::{FACE_SIZE, SUBSCRIPT_SIZE};

/// `m_outlineFontSizeCompensation`.
const SIZE_COMPENSATION: f64 = 1.4;
/// `m_subscriptSuperscriptSize`, `GetSuperSubSizeMultiplier`.
const SUPER_SUB_SIZE: f64 = 0.64;
/// `m_subscriptVerticalOffset` and `m_superscriptVerticalOffset`: y-up face units.
const SUBSCRIPT_OFFSET: f64 = -0.25;
const SUPERSCRIPT_OFFSET: f64 = 0.45;
/// `TAB_WIDTH` of `GetTextAsGlyphs`: four columns of 0.6 widths.
const TAB_WIDTH: f64 = 4.0 * 0.6;

/// Where and how a run's glyphs go.
#[derive(Clone, Copy)]
pub(crate) struct RunPlacement {
    pub size: Vector2I,
    pub angle: EdaAngle,
    pub mirror: bool,
    pub origin: Vector2I,
    pub style: u32,
}

/// `OUTLINE_FONT::GetTextAsGlyphs`: lays `text` out from `position`, a run at a time, with a
/// tab ending a run and moving the cursor on to the next multiple of `KiROUND( 2.4 widths )`
/// from the origin. Returns where the next text starts.
pub(crate) fn text_as_glyphs(
    font: &ResolvedFont,
    text: &str,
    position: Vector2I,
    at: &RunPlacement,
    mut out: Option<&mut Vec<ShapePolySet>>,
    mut bbox: Option<&mut Bounds>,
) -> Vector2I {
    let mut position = position;
    if let Some(bbox) = bbox.as_deref_mut() {
        // `SetOrigin( aPosition ); SetEnd( aPosition )` on the run's own box, which
        // `drawMarkup` then merges.
        merge_bounds(bbox, [position.x, position.y, position.x, position.y]);
    }
    let mut run = String::new();
    for c in text.chars() {
        if c == '\t' {
            if !run.is_empty() {
                position = run_as_glyphs(
                    font,
                    &run,
                    position,
                    at,
                    out.as_deref_mut(),
                    bbox.as_deref_mut(),
                );
                run.clear();
            }
            let tab_width = ki_round(f64::from(at.size.x) * TAB_WIDTH);
            if tab_width != 0 {
                // C++'s `%` keeps the dividend's sign, as Rust's does.
                let intrusion = position.x.wrapping_sub(at.origin.x) % tab_width;
                position.x = position.x.wrapping_add(tab_width - intrusion);
            }
        } else {
            run.push(c);
        }
    }
    if !run.is_empty() {
        position = run_as_glyphs(font, &run, position, at, out, bbox);
    }
    position
}

/// `getTextAsGlyphsUnlocked`: one run with no tab in it.
fn run_as_glyphs(
    font: &ResolvedFont,
    text: &str,
    position: Vector2I,
    at: &RunPlacement,
    mut out: Option<&mut Vec<ShapePolySet>>,
    bbox: Option<&mut Bounds>,
) -> Vector2I {
    let face = font.face();
    let style = font.style();
    let subscript = at.style & STYLE_SUBSCRIPT != 0;
    let superscript = at.style & STYLE_SUPERSCRIPT != 0;
    let supersub = subscript || superscript;
    let char_size = if supersub { SUBSCRIPT_SIZE } else { FACE_SIZE };
    let shaped = face.shape_styled(text, char_size, style);

    let face_size = f64::from(FACE_SIZE);
    let scale = (
        f64::from(at.size.x) / face_size * SIZE_COMPENSATION,
        -f64::from(at.size.y) / face_size * SIZE_COMPENSATION,
    );
    let mut origin = (f64::from(position.x), f64::from(position.y));
    if supersub {
        let offset = if subscript {
            SUBSCRIPT_OFFSET
        } else {
            SUPERSCRIPT_OFFSET
        };
        origin.1 += f64::from(at.size.y) * SUPER_SUB_SIZE * (-offset * SIZE_COMPENSATION);
    }

    // `VECTOR2I cursor`: each advance is added in doubles and truncated back to an int.
    let mut cursor = (0i32, 0i32);
    for glyph in &shaped {
        if let Some(out) = out.as_deref_mut() {
            let contours = font.contours(glyph.glyph_id, char_size);
            let contours = if contours.tofu {
                std::sync::Arc::new(tofu_contours(glyph.x_advance, char_size))
            } else {
                contours
            };
            out.push(place_glyph(&contours, cursor, scale, origin, at));
        }
        cursor.0 = (f64::from(cursor.0) + f64::from(glyph.x_advance) * GLYPH_SIZE_SCALER) as i32;
        cursor.1 = (f64::from(cursor.1) + f64::from(glyph.y_advance) * GLYPH_SIZE_SCALER) as i32;
    }

    if let Some(bbox) = bbox {
        let (ascender, descender) = face.size_metrics(char_size);
        let ascender = (ascender as f64 * GLYPH_SIZE_SCALER).abs() as i32;
        let descender = (descender as f64 * GLYPH_SIZE_SCALER).abs() as i32;
        let up = (f64::from(ascender) * scale.1.abs()) as i32;
        let top = Vector2I::new(position.x, position.y.wrapping_sub(up));
        let across = (f64::from(cursor.0) * scale.0) as i32;
        let down = (f64::from(descender) * scale.1.abs()) as i32;
        let bottom = Vector2I::new(
            position.x.wrapping_add(across),
            position.y.wrapping_add(down),
        );
        for p in [top, bottom] {
            merge_bounds(bbox, [p.x, p.y, p.x, p.y]);
        }
    }

    Vector2I::new(
        (f64::from(position.x) + f64::from(cursor.0) * scale.0) as i32,
        (f64::from(position.y) - f64::from(cursor.1) * scale.1) as i32,
    )
}

/// One glyph's contours placed as `getTextAsGlyphsUnlocked` places them: moved by the cursor,
/// scaled, moved to the run's origin, mirrored about the text's origin, turned about it, and
/// appended as `int`s (truncated), with a point equal to the one before it dropped.
fn place_glyph(
    contours: &GlyphContours,
    cursor: (i32, i32),
    scale: (f64, f64),
    origin: (f64, f64),
    at: &RunPlacement,
) -> ShapePolySet {
    let chain = |points: &[(f64, f64)]| {
        let mut chain = ShapeLineChain::new();
        for &(vx, vy) in points {
            let x = (vx + f64::from(cursor.0)) * scale.0 + origin.0;
            let y = (vy + f64::from(cursor.1)) * scale.1 + origin.1;
            let (x, y) = place_point((x, y), at.angle, at.mirror, at.origin);
            chain.append(Vector2I::new(x as i32, y as i32));
        }
        // `SetClosed( true )` merges a last point equal to the first.
        chain.set_closed(true);
        chain
    };
    let mut glyph = ShapePolySet::new();
    for contour in &contours.outlines {
        let outline = glyph.add_outline(chain(&contour.points));
        for hole in contour.holes.iter().filter(|h| !h.is_empty()) {
            glyph.add_hole(chain(hole), outline);
        }
    }
    glyph
}
