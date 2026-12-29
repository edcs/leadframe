// Ported from KiCad: none (Leadframe's own tests of outline-font layout as OUTLINE_FONT::GetTextAsGlyphs does it)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

use std::sync::Arc;

use lf_board::OutlineFont;
use lf_board::font::{Bounds, STYLE_SUBSCRIPT, STYLE_SUPERSCRIPT};
use lf_font::{FACE_SIZE, Face, FaceStyle, ResolvedFont, SUBSCRIPT_SIZE};
use lf_geom::{EdaAngle, ShapePolySet, Vector2I, ki_round};

fn liberation_mono() -> ResolvedFont {
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fonts/LiberationMono-Regular.ttf"
    ))
    .expect("the test font is committed");
    let face = Face::from_bytes(Arc::from(bytes), 0).expect("Liberation Mono loads");
    ResolvedFont::new(
        Arc::new(face),
        FaceStyle::default(),
        "Liberation Mono".into(),
    )
}

/// Lays a run out upright, unmirrored, and returns where the next run starts.
fn run_end(
    font: &ResolvedFont,
    run: &str,
    size: Vector2I,
    position: Vector2I,
    origin: Vector2I,
    style: u32,
    out: Option<&mut Vec<ShapePolySet>>,
) -> Vector2I {
    let mut bbox: Bounds = None;
    font.text_as_glyphs(
        run,
        size,
        position,
        EdaAngle::ANGLE_0,
        false,
        origin,
        style,
        out,
        Some(&mut bbox),
    )
}

/// The scale `getTextAsGlyphsUnlocked` puts font units through.
fn scale_x(size: i32) -> f64 {
    f64::from(size) / f64::from(FACE_SIZE) * 1.4
}

#[test]
fn the_cursor_truncates_after_each_glyph() {
    let font = liberation_mono();
    let advance = font.face().shape("A", FACE_SIZE)[0].x_advance;
    // An advance that isn't a whole font unit, so truncating it matters.
    assert_ne!(advance % 16, 0, "advance {advance}");
    let size = Vector2I::new(1_000_000, 1_000_000);
    let start = Vector2I::new(3, -7);
    let end = run_end(&font, "AAAAAAAAAA", size, start, start, 0, None);
    let whole_units = 10 * (advance / 16);
    let expected = (f64::from(start.x) + f64::from(whole_units) * scale_x(size.x)) as i32;
    assert_eq!(end, Vector2I::new(expected, start.y));
    let untruncated =
        (f64::from(start.x) + 10.0 * f64::from(advance) / 16.0 * scale_x(size.x)) as i32;
    assert!(untruncated - end.x > 1000, "{untruncated} vs {}", end.x);
}

#[test]
fn a_tab_moves_to_the_next_multiple_of_2_4_widths() {
    let font = liberation_mono();
    let size = Vector2I::new(1_000_000, 1_200_000);
    let tab = ki_round(f64::from(size.x) * 2.4);
    for (origin, start) in [
        (Vector2I::new(0, 0), Vector2I::new(0, 0)),
        (Vector2I::new(-1_234_567, 0), Vector2I::new(250_000, 0)),
        // A line that starts left of the text's origin: C++'s remainder is negative there.
        (Vector2I::new(9_000_000, 0), Vector2I::new(100, 0)),
    ] {
        let after_a = run_end(&font, "A", size, start, origin, 0, None);
        let intrusion = (after_a.x - origin.x) % tab;
        let tabbed = Vector2I::new(after_a.x + tab - intrusion, start.y);
        assert_eq!(run_end(&font, "A\t", size, start, origin, 0, None), tabbed);
        assert_eq!((tabbed.x - origin.x) % tab, 0);
        // The text after the tab is a new run from there.
        assert_eq!(
            run_end(&font, "A\tA", size, start, origin, 0, None),
            run_end(&font, "A", size, tabbed, origin, 0, None),
        );
        // A tab at a tab stop still moves on a whole tab.
        let at_stop = run_end(&font, "\t", size, origin, origin, 0, None);
        assert_eq!(at_stop.x, origin.x + tab);
    }
}

#[test]
fn a_glyph_is_scaled_flipped_and_truncated_into_place() {
    let font = liberation_mono();
    let face = font.face();
    let gid = face.glyph_index('L');
    let contours = face.glyph_contours(gid, FACE_SIZE, FaceStyle::default());
    let size = Vector2I::new(1_000_000, 2_000_000);
    let start = Vector2I::new(10_000, 20_000);
    let mut out = Vec::new();
    run_end(&font, "L", size, start, start, 0, Some(&mut out));
    assert_eq!(out.len(), 1);
    let placed = out[0].outline(0);
    let (sx, sy) = (
        scale_x(size.x),
        -f64::from(size.y) / f64::from(FACE_SIZE) * 1.4,
    );
    let (vx, vy) = contours.outlines[0].points[0];
    let first = Vector2I::new(
        (vx * sx + f64::from(start.x)) as i32,
        (vy * sy + f64::from(start.y)) as i32,
    );
    assert_eq!(placed.points[0], first);
    // Font units are y up and the board is y down: the glyph rises above the baseline.
    assert!(placed.points.iter().all(|p| p.y <= start.y + 1));
    assert!(placed.points.iter().any(|p| p.y < start.y - 1_000_000));
    // No point repeats the one before it, and the chain isn't closed by a repeated point.
    assert!(placed.points.windows(2).all(|w| w[0] != w[1]));
    assert_ne!(placed.points.first(), placed.points.last());
}

#[test]
fn superscript_and_subscript_shrink_and_shift() {
    let font = liberation_mono();
    let size = Vector2I::new(1_000_000, 1_000_000);
    let start = Vector2I::new(0, 0);
    let plain = run_end(&font, "AA", size, start, start, 0, None);
    let sup = run_end(&font, "AA", size, start, start, STYLE_SUPERSCRIPT, None);
    let advance = font.face().shape("A", SUBSCRIPT_SIZE)[0].x_advance;
    let expected = (f64::from(2 * (advance / 16)) * scale_x(size.x)) as i32;
    assert_eq!(sup.x, expected);
    assert!(sup.x < plain.x);

    // The baseline moves by `size.y * 0.64 * -offset * 1.4`: up 0.45 em for superscript,
    // down 0.25 em for subscript.
    let lowest = |style| {
        let mut out = Vec::new();
        run_end(&font, "L", size, start, start, style, Some(&mut out));
        out[0].outline(0).points.iter().map(|p| p.y).max().unwrap()
    };
    let shift = |offset: f64| 1_000_000.0 * 0.64 * (-offset * 1.4);
    assert!((f64::from(lowest(STYLE_SUPERSCRIPT)) - shift(0.45)).abs() < 2_000.0);
    assert!((f64::from(lowest(STYLE_SUBSCRIPT)) - shift(-0.25)).abs() < 2_000.0);
}

#[test]
fn the_interline_is_the_em_pitch_truncated() {
    let font = liberation_mono();
    assert_eq!(
        font.interline(1_000_001.0, 1.3),
        (1_000_001.0 * 1.68 * 1.3) as i32
    );
    assert!(!font.is_stroke());
}
