// Ported from KiCad: none (Leadframe's own tests of glyphs as KiCad gets them from FreeType and HarfBuzz)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

use std::sync::Arc;

use lf_font::{
    Contour, FACE_SIZE, Face, FaceStyle, GLYPH_RESOLUTION, GlyphContours, SUBSCRIPT_SIZE,
    tofu_contours,
};

const PLAIN: FaceStyle = FaceStyle {
    fake_bold: false,
    fake_italic: false,
};

fn liberation_mono() -> Face {
    let bytes = std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fonts/LiberationMono-Regular.ttf"
    ))
    .expect("the test font is committed");
    Face::from_bytes(Arc::from(bytes), 0).expect("Liberation Mono loads")
}

fn glyph(face: &Face, c: char) -> u32 {
    let gid = face.glyph_index(c);
    assert_ne!(gid, 0, "{c:?} is in the font");
    gid
}

fn bbox(contours: &GlyphContours) -> (f64, f64, f64, f64) {
    let mut b = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
    for c in &contours.outlines {
        for &(x, y) in c.points.iter().chain(c.holes.iter().flatten()) {
            b = (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y));
        }
    }
    b
}

/// Even-odd ray cast, independent of the crate's own.
fn inside(poly: &[(f64, f64)], p: (f64, f64)) -> bool {
    let mut odd = false;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
        if (a.1 > p.1) != (b.1 > p.1) && p.0 < a.0 + (p.1 - a.1) * (b.0 - a.0) / (b.1 - a.1) {
            odd = !odd;
        }
    }
    odd
}

fn segment_distance(p: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    };
    let (qx, qy) = (a.0 + t * dx, a.1 + t * dy);
    ((p.0 - qx).powi(2) + (p.1 - qy).powi(2)).sqrt()
}

#[test]
fn the_constants_are_kicads() {
    assert_eq!(FACE_SIZE, 1433);
    assert_eq!(SUBSCRIPT_SIZE, 917);
    assert_eq!(GLYPH_RESOLUTION, 1152);
}

#[test]
fn char_size_gives_kicads_ppem() {
    let face = liberation_mono();
    // 1433 at 1152 dpi is 358.25 ppem; head flag bit 3 rounds it to a whole number.
    assert_eq!(face.ppem(FACE_SIZE), 358.0);
    assert_eq!(face.ppem(SUBSCRIPT_SIZE), 229.0);
}

#[test]
fn a_monospace_advance_is_the_same_for_every_glyph() {
    let face = liberation_mono();
    let a = face.shape("iiWW", FACE_SIZE);
    let b = face.shape("WWii", FACE_SIZE);
    assert_eq!(a.len(), 4);
    assert!(
        a.iter()
            .all(|g| g.x_advance == a[0].x_advance && g.y_advance == 0)
    );
    // Liberation Mono's advance is 1229 of 2048 units: 1229 * 358.25 * 64 / 2048, unhinted.
    assert_eq!(a[0].x_advance, 13759);
    let sum = |v: &[lf_font::ShapedGlyph]| v.iter().map(|g| g.x_advance).sum::<i32>();
    assert_eq!(sum(&a), sum(&b));
    assert_eq!(a[0].glyph_id, glyph(&face, 'i'));
    assert_eq!(a[2].glyph_id, glyph(&face, 'W'));
}

#[test]
fn the_letter_o_has_one_outline_and_one_hole() {
    let face = liberation_mono();
    let o = face.glyph_contours(glyph(&face, 'o'), FACE_SIZE, PLAIN);
    assert!(!o.tofu);
    assert_eq!(o.outlines.len(), 1);
    let Contour { points, holes } = &o.outlines[0];
    assert_eq!(holes.len(), 1);
    assert!(holes[0].iter().all(|&p| inside(points, p)));
}

#[test]
fn a_missing_character_draws_the_fonts_notdef() {
    // HarfBuzz maps a missing character to glyph 0, and FreeType loads it like any other
    // glyph, so KiCad draws the font's own .notdef. Liberation Mono's is a box with a hole.
    let face = liberation_mono();
    let shaped = face.shape("\u{1F600}", FACE_SIZE);
    assert_eq!(shaped.len(), 1);
    assert_eq!(shaped[0].glyph_id, 0);
    let notdef = face.glyph_contours(0, FACE_SIZE, PLAIN);
    assert!(!notdef.tofu);
    assert_eq!(notdef.outlines.len(), 1);
    assert_eq!(notdef.outlines[0].holes.len(), 1);
    // FreeType 2.14.3 puts the outer box at x 1421..10035 and y 0..8384 in 26.6.
    let (x0, y0, x1, y1) = bbox(&notdef);
    assert_eq!(
        (x0, y0, x1, y1),
        (1421.0 / 16.0, 0.0, 10035.0 / 16.0, 8384.0 / 16.0)
    );
}

#[test]
fn a_glyph_that_fails_to_load_is_tofu() {
    // A glyph past the font's last has no advance (hb-ft asks FreeType, which fails), so the
    // box is KiCad's tofu for an advance of 0: its outer corners run from x 0.03 to -0.02 of
    // the char size and y 0 to 0.72.
    let face = liberation_mono();
    let tofu = face.glyph_contours(u32::from(u16::MAX), FACE_SIZE, PLAIN);
    assert_eq!(tofu, tofu_contours(0, FACE_SIZE));
    let s = f64::from(FACE_SIZE);
    assert_eq!(
        tofu.outlines[0].points,
        vec![
            (s * 0.03, 0.0),
            (-s * 0.02, 0.0),
            (-s * 0.02, s * 0.72),
            (s * 0.03, s * 0.72),
        ]
    );
}

#[test]
fn tofu_is_sized_as_kicad_sizes_it() {
    let s = f64::from(FACE_SIZE);
    let adv = 13759.0 / 16.0;
    let tofu = tofu_contours(13759, FACE_SIZE);
    assert!(tofu.tofu);
    assert_eq!(tofu.outlines.len(), 1);
    let outline = &tofu.outlines[0];
    assert_eq!(
        outline.points,
        vec![
            (s * 0.03, 0.0),
            (adv - s * 0.02, 0.0),
            (adv - s * 0.02, s * 0.72),
            (s * 0.03, s * 0.72),
        ]
    );
    assert_eq!(outline.holes.len(), 1);
    let (hx0, hy0) = (s * 0.03 + s * 0.06, s * 0.06);
    let (hx1, hy1) = (adv - s * 0.02 - s * 0.06, s * 0.72 - s * 0.06);
    assert_eq!(
        outline.holes[0],
        vec![(hx0, hy0), (hx1, hy0), (hx1, hy1), (hx0, hy1)]
    );
}

#[test]
fn fake_italic_shears_by_twelve_degrees() {
    // KiCad's matrix is xx = cos 12°, xy = sin 12° (outline_font.cpp:448-459), so x becomes
    // x cos 12° + y sin 12°: a slant that also narrows the glyph a little.
    let face = liberation_mono();
    let gid = glyph(&face, 'H');
    let italic = FaceStyle {
        fake_italic: true,
        ..PLAIN
    };
    let plain = face.outline(gid, FACE_SIZE, PLAIN).expect("H loads");
    let slanted = face.outline(gid, FACE_SIZE, italic).expect("H loads");
    assert_eq!(plain.points.len(), slanted.points.len());
    let (s, c) = 12f64.to_radians().sin_cos();
    for (&(x, y), &(xi, yi)) in plain.points.iter().zip(&slanted.points) {
        let (x, y, xi, yi) = (
            f64::from(x) / 16.0,
            f64::from(y) / 16.0,
            f64::from(xi) / 16.0,
            f64::from(yi) / 16.0,
        );
        assert!((xi - (x * c + y * s)).abs() <= 1.0, "{x},{y} -> {xi}");
        assert_eq!(yi, y);
    }
}

#[test]
fn fake_bold_widens_the_outline() {
    // FT_Outline_Embolden with strength 1 << 6 (outline_font.cpp:471-472) pushes each edge out
    // by half the strength and then moves the whole outline by the other half, so the box
    // keeps its left and bottom edges and grows by 4 units to the right and the top.
    let face = liberation_mono();
    let gid = glyph(&face, 'o');
    let bold = FaceStyle {
        fake_bold: true,
        ..PLAIN
    };
    let (x0, y0, x1, y1) = bbox(&face.glyph_contours(gid, FACE_SIZE, PLAIN));
    let (bx0, by0, bx1, by1) = bbox(&face.glyph_contours(gid, FACE_SIZE, bold));
    assert!((bx0 - x0).abs() <= 1.0, "{x0} -> {bx0}");
    assert!((by0 - y0).abs() <= 1.0, "{y0} -> {by0}");
    assert!((bx1 - x1 - 4.0).abs() <= 1.0, "{x1} -> {bx1}");
    assert!((by1 - y1 - 4.0).abs() <= 1.0, "{y1} -> {by1}");
}

#[test]
fn flattening_uses_kicads_error() {
    // m_FontErrorSize is 2 font units (common/advanced_config.cpp:308).
    let face = liberation_mono();
    let gid = glyph(&face, 'o');
    let outline = face.outline(gid, FACE_SIZE, PLAIN).expect("o loads");
    let contours = face.glyph_contours(gid, FACE_SIZE, PLAIN);
    let polylines: Vec<&Vec<(f64, f64)>> = contours
        .outlines
        .iter()
        .flat_map(|c| std::iter::once(&c.points).chain(c.holes.iter()))
        .collect();
    let curves = outline.quadratics();
    assert!(!curves.is_empty());
    for (p0, c, p1) in curves {
        for k in 0..=64 {
            let t = f64::from(k) / 64.0;
            let u = 1.0 - t;
            let p = (
                u * u * p0.0 + 2.0 * u * t * c.0 + t * t * p1.0,
                u * u * p0.1 + 2.0 * u * t * c.1 + t * t * p1.1,
            );
            let d = polylines
                .iter()
                .flat_map(|pl| (0..pl.len()).map(move |i| (pl[i], pl[(i + 1) % pl.len()])))
                .map(|(a, b)| segment_distance(p, a, b))
                .fold(f64::MAX, f64::min);
            assert!(d <= 2.0, "curve point {p:?} is {d} units from the polyline");
        }
    }
}

#[test]
fn the_family_name_and_embedding_come_from_the_font() {
    let face = liberation_mono();
    assert_eq!(face.family_name(), "Liberation Mono");
    // Liberation's fsType is 0, installable embedding.
    assert!(face.embeddable());
}

/// `(x, y, on_curve)` in 26.6, then the contour ends.
type Reference = (&'static [(i32, i32, bool)], &'static [usize]);

/// FreeType 2.14.3's `FT_Load_Glyph( face, 82, FT_LOAD_NO_BITMAP )` for `o` at char size 1433
/// and 1152 dpi.
const O_PLAIN: Reference = (
    &[
        (12273, 6059, true),
        (12273, 2992, false),
        (9465, -256, false),
        (6813, -256, true),
        (4217, -256, false),
        (1454, 3025, false),
        (1454, 6059, true),
        (1454, 9194, false),
        (4285, 12352, false),
        (6880, 12352, true),
        (9610, 12352, false),
        (12273, 9228, false),
        (10158, 6059, true),
        (10158, 8479, false),
        (8625, 10864, false),
        (6914, 10864, true),
        (5180, 10864, false),
        (3569, 8433, false),
        (3569, 6059, true),
        (3569, 3696, false),
        (5180, 1232, false),
        (6791, 1232, true),
        (8569, 1232, false),
        (10158, 3640, false),
    ],
    &[11, 23],
);

/// The same with KiCad's fake-italic transform and `FT_Outline_Embolden( outline, 64 )`.
const O_BOLD_ITALIC: Reference = (
    &[
        (13328, 6084, true),
        (12688, 3008, false),
        (9250, -256, false),
        (6643, -256, true),
        (4086, -256, false),
        (2049, 3051, false),
        (2683, 6098, true),
        (3336, 9243, false),
        (6779, 12416, false),
        (9330, 12416, true),
        (12018, 12416, false),
        (13990, 9266, false),
        (11197, 6098, true),
        (11698, 8508, false),
        (10706, 10864, false),
        (9054, 10864, true),
        (7373, 10864, false),
        (5306, 8450, false),
        (4814, 6084, true),
        (4324, 3731, false),
        (5376, 1296, false),
        (6931, 1296, true),
        (8655, 1296, false),
        (10695, 3687, false),
    ],
    &[11, 23],
);

#[test]
fn hinted_outlines_match_freetype() {
    let face = liberation_mono();
    let gid = glyph(&face, 'o');
    assert_eq!(gid, 82);
    let bold_italic = FaceStyle {
        fake_bold: true,
        fake_italic: true,
    };
    for (style, (points, ends)) in [(PLAIN, O_PLAIN), (bold_italic, O_BOLD_ITALIC)] {
        let o = face.outline(gid, FACE_SIZE, style).expect("o loads");
        let got: Vec<(i32, i32, bool)> = o
            .points
            .iter()
            .zip(&o.tags)
            .map(|(&(x, y), &t)| (x, y, t == lf_font::PointTag::On))
            .collect();
        assert_eq!(got, points, "{style:?}");
        assert_eq!(o.contour_ends, ends, "{style:?}");
    }
}

#[test]
fn a_face_can_be_shared_between_threads() {
    fn shared<T: Send + Sync>() {}
    shared::<Face>();
}

/// A system face that CI installs, or `None` (with a message) when it is missing and
/// `LEADFRAME_REQUIRE_FONTS` isn't set.
fn system_face(path: &str, index: u32) -> Option<Face> {
    match std::fs::read(path) {
        Ok(bytes) => Some(Face::from_bytes(Arc::from(bytes), index).expect("the face loads")),
        Err(e) if std::env::var_os("LEADFRAME_REQUIRE_FONTS").is_some() => {
            panic!("{path}: {e}, and LEADFRAME_REQUIRE_FONTS is set")
        }
        Err(e) => {
            eprintln!("skipping: {path}: {e}");
            None
        }
    }
}

#[test]
fn fake_italic_narrows_a_named_instances_advances() {
    // FreeType 2.14.3 and HarfBuzz 15 on NotoSansMono[wght].ttf at index 262144 (Bold),
    // char size 1433: "Hello" advances 13757 a glyph plain, and 13456 once KiCad's italic
    // transform is on the face, since FT_Get_Advance loads the glyph and turns its advance.
    let Some(face) = system_face(
        "/usr/share/fonts/google-noto-vf/NotoSansMono[wght].ttf",
        4 << 16,
    ) else {
        return;
    };
    let italic = FaceStyle {
        fake_italic: true,
        ..PLAIN
    };
    let plain: Vec<i32> = face
        .shape("Hello", FACE_SIZE)
        .iter()
        .map(|g| g.x_advance)
        .collect();
    let slanted: Vec<i32> = face
        .shape_styled("Hello", FACE_SIZE, italic)
        .iter()
        .map(|g| g.x_advance)
        .collect();
    assert_eq!(plain, vec![13757; 5]);
    assert_eq!(slanted, vec![13456; 5]);
    let bold = FaceStyle {
        fake_bold: true,
        ..PLAIN
    };
    assert_eq!(
        face.shape_styled("Hello", FACE_SIZE, bold)[0].x_advance,
        13757
    );
}

#[test]
fn fake_italic_leaves_a_plain_faces_advances_alone() {
    // A face that isn't a named instance takes FreeType's fast path, which no transform
    // touches.
    let face = liberation_mono();
    let italic = FaceStyle {
        fake_italic: true,
        ..PLAIN
    };
    assert!(
        face.shape_styled("iiWW", FACE_SIZE, italic)
            .iter()
            .all(|g| g.x_advance == 13759)
    );
}
