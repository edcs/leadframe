// Ported from KiCad: common/eda_text.cpp (EDA_TEXT, Offset, Compare, GetTextBox), include/eda_text.h, include/font/text_attributes.h, common/font/text_attributes.cpp (TEXT_ATTRIBUTES, Compare), libs/kimath/include/geometry/eda_angle.h (EDA_ORIENTATION), include/font/font.h (FONT::GetTextAsGlyphs, GetInterline, GetName), common/font/font.cpp (FONT::GetFont), common/eda_text.cpp (GetRenderCache) @ 97647cd
// Deliberate differences: a text's font is its face name as the file wrote it, and `FONT::GetFont` is a `FontResolver` the caller supplies, which finds nothing where there is no font lookup (wasm32), so the text keeps the stroke font. Colour, underline, hyperlink, hover and the multiline flag are left out because a board file can't set them. Cached glyph shapes are kept as the file wrote them; `layout_render_cache_at` lays them out again in a resolved font as `GetRenderCache` does, from where `outline_text::text_placement` puts the text, but the caller decides when (as a board is read with a font lookup, and in the commit of an edit that clears the cache), where KiCad lays out whenever the cache is stale. The glyphs have KiCad's shape but not its bytes: KiCad unions and fractures each glyph with Clipper2 before caching it, and Leadframe keeps a glyph's holes as further outlines of its polygon. Embedded fonts are looked up by family name before the system's. The cache's key (font, offset and mirroring) isn't stored: a cache is laid out from scratch or kept whole. The bounding-box and shown-text caches are not ported. GetTextBox measures with the stroke font whatever the text's font: outline-font measuring isn't wired into it yet.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Text attributes shared by board text, text boxes and footprint text.

use std::cmp::Ordering;
use std::sync::Arc;

use lf_geom::{Box2I, EdaAngle, ShapePolySet, Vector2I, ki_round};

use crate::font::Bounds;
use crate::footprint::EmbeddedFiles;

/// `DEFAULT_SIZE_TEXT`: the default text height in mils.
pub const DEFAULT_SIZE_TEXT: i32 = 50;
/// `TEXT_MIN_SIZE_MM` and `TEXT_MAX_SIZE_MM`.
pub const TEXT_MIN_SIZE_MM: f64 = 0.001;
pub const TEXT_MAX_SIZE_MM: f64 = 250.0;
/// `BOLD_STROKE_MULTIPLIER`.
pub const BOLD_STROKE_MULTIPLIER: f64 = 1.6;

/// `GR_TEXT_H_ALIGN_T`; the discriminants are KiCad's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HorizAlign {
    Left = -1,
    #[default]
    Center = 0,
    Right = 1,
}

/// `GR_TEXT_V_ALIGN_T`; the discriminants are KiCad's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VertAlign {
    Top = -1,
    #[default]
    Center = 0,
    Bottom = 1,
}

/// `EDA_ORIENTATION::SetAngle`: into `[0, 360)`, with a negative zero turned into zero.
pub fn orientation(angle: EdaAngle) -> EdaAngle {
    let a = angle.normalized();
    if a.0 == 0.0 { EdaAngle::ANGLE_0 } else { a }
}

/// Whether a font face name is KiCad's stroke font: no name, the legacy `Default Font`, or
/// `KiCad Font` (`FONT::GetFont` takes any name that starts with it). Every other name is an
/// outline font.
pub fn is_stroke_font_name(name: &str) -> bool {
    name.is_empty() || name == "Default Font" || name.starts_with("KiCad Font")
}

/// `TEXT_ATTRIBUTES`, less what a board file can't set.
#[derive(Debug, Clone, PartialEq)]
pub struct TextAttributes {
    /// The font face as the file named it; empty for KiCad's default font.
    pub font_name: String,
    /// Width in `x`, height in `y`.
    pub size: Vector2I,
    /// The stroke width; 0 means automatic.
    pub stroke_width: i32,
    /// An `EDA_ORIENTATION`: always in `[0, 360)`. Set it through [`orientation`].
    pub angle: EdaAngle,
    pub line_spacing: f64,
    pub h_align: HorizAlign,
    pub v_align: VertAlign,
    pub italic: bool,
    pub bold: bool,
    pub mirrored: bool,
    /// Footprint text only: keep the rotation between -90 and 90 degrees.
    pub keep_upright: bool,
}

/// `Mils2IU( DEFAULT_SIZE_TEXT )`, which is also the default text size.
pub fn default_text_size() -> i32 {
    let x = f64::from(DEFAULT_SIZE_TEXT) * 25_400.0;
    (if x < 0.0 { x - 0.5 } else { x + 0.5 }) as i32
}

impl Default for TextAttributes {
    /// `TEXT_ATTRIBUTES()` with the size `EDA_TEXT( pcbIUScale )` gives it.
    fn default() -> Self {
        TextAttributes {
            font_name: String::new(),
            size: Vector2I::new(default_text_size(), default_text_size()),
            stroke_width: 0,
            angle: EdaAngle::ANGLE_0,
            line_spacing: 1.0,
            h_align: HorizAlign::Center,
            v_align: VertAlign::Center,
            italic: false,
            bold: false,
            mirrored: false,
            keep_upright: false,
        }
    }
}

fn cmp_i(a: i32, b: i32) -> Ordering {
    a.cmp(&b)
}

impl TextAttributes {
    /// `TEXT_ATTRIBUTES::Compare`, as an ordering.
    pub fn compare(&self, other: &TextAttributes) -> Ordering {
        self.font_name
            .cmp(&other.font_name)
            .then(cmp_i(self.size.x, other.size.x))
            .then(cmp_i(self.size.y, other.size.y))
            .then(cmp_i(self.stroke_width, other.stroke_width))
            .then_with(|| {
                if self.angle != other.angle {
                    if self.angle.0 < other.angle.0 {
                        Ordering::Less
                    } else {
                        Ordering::Greater
                    }
                } else {
                    Ordering::Equal
                }
            })
            .then_with(|| {
                if self.line_spacing != other.line_spacing {
                    if self.line_spacing < other.line_spacing {
                        Ordering::Less
                    } else {
                        Ordering::Greater
                    }
                } else {
                    Ordering::Equal
                }
            })
            .then(cmp_i(self.h_align as i32, other.h_align as i32))
            .then(cmp_i(self.v_align as i32, other.v_align as i32))
            .then(self.italic.cmp(&other.italic))
            .then(self.bold.cmp(&other.bold))
            // The colour compares equal here, and the underline and multiline flags never
            // differ in a board file.
            .then(self.mirrored.cmp(&other.mirrored))
            .then(self.keep_upright.cmp(&other.keep_upright))
    }
}

/// The glyph outlines of a text in an outline font, as a board file stores them in
/// `(render_cache ...)`.
#[derive(Debug, Clone, PartialEq)]
pub struct RenderCache {
    /// The text the glyphs were made from.
    pub text: String,
    /// The angle the glyphs were made at.
    pub angle: EdaAngle,
    /// One polygon set per `(polygon ...)`: an outline, then any holes.
    pub glyphs: Vec<ShapePolySet>,
}

/// A font text is laid out in, as `FONT::drawMarkup` and `EDA_TEXT` use a `KIFONT::FONT`.
/// The outline fonts a [`FontResolver`] finds implement it, and so can the stroke font: each
/// says what a run of its glyphs comes out as.
pub trait OutlineFont: Send + Sync {
    /// What laying a run out adds glyphs to: one polygon set per glyph for an outline font,
    /// as `OUTLINE_GLYPH`s, or the stroke font's polylines.
    type Glyphs: ?Sized;

    /// `FONT::GetTextAsGlyphs`: lays `run` out in one style from `position` and returns where
    /// the next run starts. Glyphs are `size` big, mirrored about `origin` when `mirror` is
    /// set, and turned by `angle` about it. `style` holds the `TEXT_STYLE` flags. With `out`
    /// set, the glyphs are added to it; with `bbox` set, the run's box is merged into it.
    #[allow(clippy::too_many_arguments)]
    fn text_as_glyphs(
        &self,
        run: &str,
        size: Vector2I,
        position: Vector2I,
        angle: EdaAngle,
        mirror: bool,
        origin: Vector2I,
        style: u32,
        out: Option<&mut Self::Glyphs>,
        bbox: Option<&mut Bounds>,
    ) -> Vector2I;

    /// `drawMarkup`'s overbar: a bar from `start` to `end` (`barStart` and `barEnd`, before
    /// any mirroring or rotation), `thickness` wide, mirrored about `origin` when `mirror` is
    /// set and turned by `angle` about it, added to `out`. KiCad adds a `STROKE_GLYPH`; the
    /// stroke font keeps it a stroke, and an outline font adds the oval polygon
    /// `CALLBACK_GAL::DrawGlyph` makes of it, so its glyphs stay polygon sets.
    #[allow(clippy::too_many_arguments)]
    fn add_bar(
        &self,
        start: (f64, f64),
        end: (f64, f64),
        thickness: i32,
        angle: EdaAngle,
        mirror: bool,
        origin: Vector2I,
        out: &mut Self::Glyphs,
    );

    /// `FONT::IsStroke`: whether layout applies the stroke font's own adjustments, the
    /// line-position fudge of `getLinePositions` and the thickness margin of
    /// `StringBoundaryLimits`.
    fn is_stroke(&self) -> bool;

    /// `GetInterline( glyph_height ) * line_spacing`, truncated to an `int` as
    /// `getLinePositions` stores it.
    fn interline(&self, glyph_height: f64, line_spacing: f64) -> i32;

    /// The font actually used: a substitute's own family when the face asked for is missing.
    fn name(&self) -> &str;
}

/// An outline font as a [`FontResolver`] gives it: its glyphs are polygon sets.
pub type DynOutlineFont = dyn OutlineFont<Glyphs = Vec<ShapePolySet>>;

/// Finds the outline font a text names, as `FONT::GetFont` does.
pub trait FontResolver: Send + Sync {
    /// The font for face `face`, bold and italic as asked, looked for among the board's own
    /// font files in `embedded` and then the system's. `None` means "use the stroke font": the
    /// face can't be found or loaded, or there is no font lookup here.
    fn resolve(
        &self,
        face: &str,
        bold: bool,
        italic: bool,
        embedded: &EmbeddedFiles,
    ) -> Option<Arc<DynOutlineFont>>;

    /// The font file [`Self::resolve`] would take `face` from, for a board that embeds the
    /// fonts its text uses (`BOARD::GetFonts`). `None` when nothing is found, when the font's
    /// licence bits don't let it be embedded, or when there is no font lookup here.
    fn embeddable_file(
        &self,
        _face: &str,
        _bold: bool,
        _italic: bool,
        _embedded: &EmbeddedFiles,
    ) -> Option<FontFile> {
        None
    }
}

/// Where a font that can be embedded comes from.
#[derive(Debug, Clone)]
pub enum FontFile {
    /// The board's own embedded file of this name.
    Embedded(String),
    /// A font file of the system's: its file name and its content.
    System { name: String, data: Vec<u8> },
}

/// `EDA_TEXT`.
#[derive(Debug, Clone, PartialEq)]
pub struct EdaText {
    pub text: String,
    pub attributes: TextAttributes,
    /// `GetTextPos` as stored: relative to the footprint inside one.
    pub pos: Vector2I,
    pub visible: bool,
    pub render_cache: Option<RenderCache>,
}

impl Default for EdaText {
    fn default() -> Self {
        EdaText {
            text: String::new(),
            attributes: TextAttributes::default(),
            pos: Vector2I::default(),
            visible: true,
            render_cache: None,
        }
    }
}

impl EdaText {
    /// The points `Offset` shifts: the position, then every point of the cached glyph
    /// outlines.
    pub(crate) fn moved_points(&mut self, f: &mut impl FnMut(&mut Vector2I)) {
        f(&mut self.pos);
        if let Some(cache) = &mut self.render_cache {
            for glyph in &mut cache.glyphs {
                glyph.for_each_point_mut(f);
            }
        }
    }

    /// `EDA_TEXT::Offset`: the position moves, and so do the cached glyph outlines.
    pub(crate) fn offset(&mut self, offset: Vector2I) {
        if offset == Vector2I::default() {
            return;
        }
        self.moved_points(&mut |p| *p = *p + offset);
    }

    /// `SetTextSize( size )` with the minimum and maximum enforced.
    pub fn set_text_size(&mut self, size: Vector2I) {
        let min = ki_round(TEXT_MIN_SIZE_MM * lf_geom::IU_PER_MM);
        let max = ki_round(TEXT_MAX_SIZE_MM * lf_geom::IU_PER_MM);
        self.attributes.size = Vector2I::new(size.x.clamp(min, max), size.y.clamp(min, max));
    }

    /// `GetAutoThickness`.
    pub fn auto_thickness(&self) -> bool {
        self.attributes.stroke_width == 0
    }

    /// `isStrokeFont` for a font that isn't resolved: see [`is_stroke_font_name`].
    fn is_stroke_font(&self) -> bool {
        is_stroke_font_name(&self.attributes.font_name)
    }

    /// `GetEffectiveTextPenWidth( 0 )`: the pen width the text is drawn with. `size` and
    /// `thickness` are the text's size and thickness as its owner reports them.
    pub fn effective_pen_width(&self, size: Vector2I, thickness: i32) -> i32 {
        let mut pen = thickness;
        if pen <= 1 {
            pen = 0;
            if self.attributes.bold {
                pen = ki_round(f64::from(size.x) / 5.0);
            } else if pen <= 1 {
                pen = ki_round(f64::from(size.x) / 8.0);
            }
        } else if self.attributes.bold && self.is_stroke_font() {
            pen = ki_round(f64::from(pen) * BOLD_STROKE_MULTIPLIER);
        }
        // Clip pen size for small texts.
        let max = ki_round(f64::from(size.x.abs().min(size.y.abs())) * 0.25);
        pen.min(max)
    }

    /// `GetTextBox( nullptr, -1 )` in the stroke font: the box of every line, before the
    /// text's rotation, for a text drawn at `draw_pos` with `size` and pen width `pen` (see
    /// [`EdaText::effective_pen_width`]). `shown` is the text with its variables resolved, and
    /// `multiline` is `IsMultilineAllowed`, which a board text and field have.
    pub fn text_box(
        &self,
        shown: &str,
        draw_pos: Vector2I,
        size: Vector2I,
        pen: i32,
        multiline: bool,
    ) -> Box2I {
        let attrs = &self.attributes;
        // `wxStringSplit( text, strings, '\n' )`: a last line with nothing in it isn't kept.
        let mut strings: Vec<&str> = shown.split('\n').collect();
        if strings.last().is_some_and(|l| l.is_empty()) {
            strings.pop();
        }
        let text = if multiline {
            strings.first().copied().unwrap_or(shown)
        } else {
            shown
        };
        let extents = crate::font::string_boundary_limits(text, size, pen, attrs.italic);
        let mut textsize = extents;
        let fudge = ki_round(f64::from(extents.y) * 0.17);
        textsize.y = textsize.y.wrapping_add(fudge);
        let interline = ki_round(crate::font::interline(f64::from(size.y)) * attrs.line_spacing);
        let overbar_offset = if text.contains("~{") {
            extents.y / 6
        } else {
            0
        };
        if multiline && strings.len() > 1 {
            for line in &strings[1..] {
                let e = crate::font::string_boundary_limits(line, size, pen, attrs.italic);
                textsize.x = textsize.x.max(e.x);
            }
            // Interline spacing is only between lines.
            let between = i32::try_from(strings.len() - 1).unwrap_or(i32::MAX);
            textsize.y = textsize.y.wrapping_add(between.wrapping_mul(interline));
        }
        textsize.y = textsize.y.wrapping_add(overbar_offset);

        let mut bbox = Box2I {
            origin: draw_pos,
            size: textsize,
        };
        let italic_offset = if attrs.italic {
            ki_round(f64::from(size.y) * crate::font::ITALIC_TILT)
        } else {
            0
        };
        let width = bbox.size.x.wrapping_sub(italic_offset);
        match attrs.h_align {
            HorizAlign::Left if attrs.mirrored => bbox.origin.x = bbox.origin.x.wrapping_sub(width),
            HorizAlign::Left => {}
            HorizAlign::Center => bbox.origin.x = bbox.origin.x.wrapping_sub(width / 2),
            HorizAlign::Right if !attrs.mirrored => {
                bbox.origin.x = bbox.origin.x.wrapping_sub(width)
            }
            HorizAlign::Right => {}
        }
        match attrs.v_align {
            VertAlign::Top => bbox.origin.y = bbox.origin.y.wrapping_sub(fudge),
            VertAlign::Center => bbox.origin.y = bbox.origin.y.wrapping_sub(bbox.size.y / 2),
            VertAlign::Bottom => {
                bbox.origin.y = bbox.origin.y.wrapping_sub(bbox.size.y).wrapping_add(fudge)
            }
        }
        bbox.normalize();
        bbox
    }

    /// `MigrateLegacyBoldStrokeWidth`.
    pub fn migrate_legacy_bold_stroke_width(&mut self) {
        let thickness = self.attributes.stroke_width;
        if !self.attributes.bold || thickness <= 1 || !self.is_stroke_font() {
            return;
        }
        self.attributes.stroke_width =
            std::cmp::max(2, ki_round(f64::from(thickness) / BOLD_STROKE_MULTIPLIER));
    }

    /// `EDA_TEXT::GetRenderCache` laying the glyphs out again: `GetLinesAsGlyphs` over
    /// `shown_text` in `font` from `draw_pos` (`GetDrawPos`), with the text's attributes but
    /// `size` (`GetTextSize`) and turned by `draw_angle` (`GetDrawRotation`). An overbar is
    /// `thickness` (`GetTextThickness`) wide, as `CALLBACK_GAL` strokes it when the cache is
    /// saved. The cache's text is the shown text and its angle the draw rotation.
    pub fn layout_render_cache_at(
        &self,
        shown_text: &str,
        draw_pos: Vector2I,
        draw_angle: EdaAngle,
        size: Vector2I,
        thickness: i32,
        font: &DynOutlineFont,
    ) -> RenderCache {
        let mut attrs = self.attributes.clone();
        attrs.angle = draw_angle;
        attrs.size = size;
        attrs.stroke_width = thickness;
        let mut glyphs = Vec::new();
        crate::font::lines_as_glyphs(font, shown_text, &attrs, draw_pos, draw_angle, &mut glyphs);
        RenderCache {
            text: shown_text.to_string(),
            angle: draw_angle,
            glyphs,
        }
    }

    /// `EDA_TEXT::Compare`, as an ordering.
    pub fn compare(&self, other: &EdaText) -> Ordering {
        self.attributes
            .compare(&other.attributes)
            .then(cmp_i(self.pos.x, other.pos.x))
            .then(cmp_i(self.pos.y, other.pos.y))
            .then_with(|| self.attributes.font_name.cmp(&other.attributes.font_name))
            .then_with(|| self.text.cmp(&other.text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_200() -> EdaText {
        let mut t = EdaText::default();
        t.set_text_size(Vector2I::new(200, 200));
        t
    }

    /// `EdaText.MigrateLegacyBoldStrokeWidthRecoversBase` of `qa/tests/common/test_eda_text.cpp`.
    #[test]
    fn migrating_a_legacy_bold_width_recovers_the_base() {
        let mut bold = text_200();
        bold.attributes.stroke_width = 32;
        bold.attributes.bold = true;
        bold.migrate_legacy_bold_stroke_width();
        assert_eq!(bold.attributes.stroke_width, 20);

        let mut normal = text_200();
        normal.attributes.stroke_width = 32;
        normal.migrate_legacy_bold_stroke_width();
        assert_eq!(normal.attributes.stroke_width, 32);

        let mut auto = text_200();
        auto.attributes.bold = true;
        auto.migrate_legacy_bold_stroke_width();
        assert_eq!(auto.attributes.stroke_width, 0);

        // A width that divides to 1 or less is held at 2.
        let mut tiny = text_200();
        tiny.attributes.stroke_width = 2;
        tiny.attributes.bold = true;
        tiny.migrate_legacy_bold_stroke_width();
        assert_eq!(tiny.attributes.stroke_width, 2);
    }

    /// `EdaText.Compare` of `qa/tests/common/test_eda_text.cpp`.
    #[test]
    fn texts_compare_by_text_then_position() {
        let mut a = EdaText::default();
        let mut b = EdaText::default();
        assert_eq!(a.compare(&b), Ordering::Equal);
        a.text = "A".into();
        assert_eq!(a.compare(&b), Ordering::Greater);
        b.text = "B".into();
        assert_eq!(a.compare(&b), Ordering::Less);
        a.text = "B".into();
        a.pos = Vector2I::new(1, 0);
        assert_eq!(a.compare(&b), Ordering::Greater);
        a.pos = Vector2I::new(-1, 0);
        assert_eq!(a.compare(&b), Ordering::Less);
        a.pos = Vector2I::new(0, 0);
        b.pos = Vector2I::new(0, 1);
        assert_eq!(a.compare(&b), Ordering::Less);
        b.pos = Vector2I::new(0, -1);
        assert_eq!(a.compare(&b), Ordering::Greater);
    }

    /// `TextAttributes.Compare` of `qa/tests/common/test_text_attributes.cpp`: each field
    /// orders the attributes, and the order is the same both ways round.
    #[test]
    fn attributes_compare_field_by_field() {
        fn check(change: impl Fn(&mut TextAttributes)) {
            let base = TextAttributes::default();
            let mut changed = base.clone();
            change(&mut changed);
            assert_eq!(changed.compare(&base), Ordering::Greater);
            assert_eq!(base.compare(&changed), Ordering::Less);
        }
        assert_eq!(
            TextAttributes::default().compare(&TextAttributes::default()),
            Ordering::Equal
        );
        check(|a| a.h_align = HorizAlign::Right);
        check(|a| a.v_align = VertAlign::Bottom);
        check(|a| a.angle = EdaAngle(90.0));
        check(|a| a.stroke_width = 1);
        check(|a| a.italic = true);
        check(|a| a.bold = true);
        check(|a| a.mirrored = true);
        check(|a| a.size.x += 1);
        check(|a| a.keep_upright = !a.keep_upright);
    }

    /// A font that draws each character as a stroke from its cell's corner to corner, as the
    /// generic layout will call it.
    struct DiagonalFont;

    impl OutlineFont for DiagonalFont {
        type Glyphs = Vec<Vec<(f64, f64)>>;

        fn text_as_glyphs(
            &self,
            run: &str,
            size: Vector2I,
            position: Vector2I,
            angle: EdaAngle,
            mirror: bool,
            origin: Vector2I,
            _style: u32,
            mut out: Option<&mut Self::Glyphs>,
            bbox: Option<&mut Bounds>,
        ) -> Vector2I {
            let mut cursor = position;
            for _ in run.chars() {
                let (x, y) = (f64::from(cursor.x), f64::from(cursor.y));
                if let Some(out) = out.as_deref_mut() {
                    let place = |p| crate::font::place_point(p, angle, mirror, origin);
                    out.push(vec![
                        place((x, y)),
                        place((x + f64::from(size.x), y - f64::from(size.y))),
                    ]);
                }
                cursor.x += size.x;
            }
            if let Some(bbox) = bbox {
                crate::font::merge_bounds(
                    bbox,
                    [position.x, position.y - size.y, cursor.x, position.y],
                );
            }
            cursor
        }

        fn add_bar(
            &self,
            start: (f64, f64),
            end: (f64, f64),
            _thickness: i32,
            angle: EdaAngle,
            mirror: bool,
            origin: Vector2I,
            out: &mut Self::Glyphs,
        ) {
            let place = |p| crate::font::place_point(p, angle, mirror, origin);
            out.push(vec![place(start), place(end)]);
        }

        fn is_stroke(&self) -> bool {
            true
        }

        fn interline(&self, glyph_height: f64, line_spacing: f64) -> i32 {
            (glyph_height * line_spacing) as i32
        }

        fn name(&self) -> &str {
            "Diagonal"
        }
    }

    /// Lays a run out and bars it through the trait alone, as generic layout code does.
    fn barred<F: OutlineFont + ?Sized>(font: &F, run: &str, out: &mut F::Glyphs) -> Bounds {
        let size = Vector2I::new(100, 200);
        let mut bbox: Bounds = None;
        let end = font.text_as_glyphs(
            run,
            size,
            Vector2I::default(),
            EdaAngle::ANGLE_0,
            true,
            Vector2I::default(),
            crate::font::STYLE_OVERBAR,
            Some(&mut *out),
            Some(&mut bbox),
        );
        font.add_bar(
            (0.0, -246.0),
            (f64::from(end.x), -246.0),
            20,
            EdaAngle::ANGLE_0,
            true,
            Vector2I::default(),
            out,
        );
        bbox
    }

    #[test]
    fn a_font_implementing_the_whole_trait_lays_out_and_bars_a_run() {
        let mut strokes = Vec::new();
        let bbox = barred(&DiagonalFont, "ab", &mut strokes);
        assert_eq!(bbox, Some([0, -200, 200, 0]));
        assert_eq!(strokes.len(), 3);
        // The bar is mirrored about the origin like the glyphs.
        assert_eq!(strokes[2], vec![(0.0, -246.0), (-200.0, -246.0)]);
        assert!(DiagonalFont.is_stroke());
    }
}
