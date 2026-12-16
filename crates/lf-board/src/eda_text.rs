// Ported from KiCad: common/eda_text.cpp (EDA_TEXT, Compare), include/eda_text.h, include/font/text_attributes.h, common/font/text_attributes.cpp (TEXT_ATTRIBUTES, Compare), libs/kimath/include/geometry/eda_angle.h (EDA_ORIENTATION) @ 2608f6001b
// Deliberate differences: a text's font is its face name as the file wrote it; KiCad resolves the name to a font object after loading, which Leadframe doesn't do. Colour, underline, hyperlink, hover and the multiline flag are left out because a board file can't set them. Cached glyph shapes are kept as the file wrote them and never regenerated. The bounding-box and shown-text caches are not ported.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Text attributes shared by board text, text boxes and footprint text.

use std::cmp::Ordering;

use lf_geom::{EdaAngle, ShapePolySet, Vector2I, ki_round};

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

    /// `MigrateLegacyBoldStrokeWidth`.
    pub fn migrate_legacy_bold_stroke_width(&mut self) {
        let thickness = self.attributes.stroke_width;
        if !self.attributes.bold || thickness <= 1 || !self.is_stroke_font() {
            return;
        }
        self.attributes.stroke_width =
            std::cmp::max(2, ki_round(f64::from(thickness) / BOLD_STROKE_MULTIPLIER));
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
}
