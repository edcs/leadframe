// Ported from KiCad: common/font/outline_font.cpp (OUTLINE_FONT::LoadFont, GetInterline, the glyph cache of getTextAsGlyphsUnlocked), include/font/font_metrics.h (METRICS::GetInterline), common/callback_gal.cpp (CALLBACK_GAL::DrawGlyph, the stroke case) @ e3efa3e
// Deliberate differences: the font's name is the family of the face actually loaded, where `OUTLINE_FONT::LoadFont` keeps the name asked for, so a caller can tell which font stood in for a missing one. An overbar is added as the oval polygon `CALLBACK_GAL` makes of KiCad's stroke bar when a text's glyphs become its render cache, so the glyph list stays polygon sets.
// SPDX-License-Identifier: GPL-3.0-or-later

//! An outline font as the font lookup hands it out: a loaded face and the styles to fake.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use lf_board::OutlineFont;
use lf_board::font::{Bounds, place_point};
use lf_geom::shape_polygon::transform_oval_to_polygon;
use lf_geom::{EdaAngle, ShapeLineChain, ShapePolySet, Vector2I};

use crate::layout::{RunPlacement, text_as_glyphs};
use crate::{Face, FaceStyle, GlyphContours};

/// `METRICS::m_InterlinePitch`.
const INTERLINE_PITCH: f64 = 1.68;

/// `OUTLINE_FONT` as `LoadFont` leaves it: the face fontconfig matched, loaded at the index it
/// gave, with fake bold and italic where the face has no real ones.
#[derive(Debug)]
pub struct ResolvedFont {
    face: Arc<Face>,
    style: FaceStyle,
    name: String,
    /// `s_glyphCache`: each glyph's contours by glyph id and char size, as loaded.
    glyphs: Mutex<HashMap<(u32, u32), Arc<GlyphContours>>>,
}

impl ResolvedFont {
    /// The font `name`, drawn from `face` with the fake styles in `style`.
    pub fn new(face: Arc<Face>, style: FaceStyle, name: String) -> ResolvedFont {
        ResolvedFont {
            face,
            style,
            name,
            glyphs: Mutex::new(HashMap::new()),
        }
    }

    /// The loaded face.
    pub fn face(&self) -> &Face {
        &self.face
    }

    /// The styles faked on the face: `SetFakeBold` and `SetFakeItal`.
    pub fn style(&self) -> FaceStyle {
        self.style
    }

    /// A glyph's contours at a char size, with the font's fake styles, loaded once.
    pub(crate) fn contours(&self, glyph_id: u32, char_size: u32) -> Arc<GlyphContours> {
        let key = (glyph_id, char_size);
        if let Some(found) = self.glyphs.lock().ok().and_then(|g| g.get(&key).cloned()) {
            return found;
        }
        let loaded = Arc::new(self.face.glyph_contours(glyph_id, char_size, self.style));
        if let Ok(mut glyphs) = self.glyphs.lock() {
            glyphs.insert(key, loaded.clone());
        }
        loaded
    }
}

impl OutlineFont for ResolvedFont {
    type Glyphs = Vec<ShapePolySet>;

    /// `OUTLINE_FONT::GetTextAsGlyphs`: see `layout.rs`. The italic style flag is ignored, as
    /// KiCad ignores it: an italic text resolves to an italic face or fakes it.
    fn text_as_glyphs(
        &self,
        run: &str,
        size: Vector2I,
        position: Vector2I,
        angle: EdaAngle,
        mirror: bool,
        origin: Vector2I,
        style: u32,
        out: Option<&mut Vec<ShapePolySet>>,
        bbox: Option<&mut Bounds>,
    ) -> Vector2I {
        let at = RunPlacement {
            size,
            angle,
            mirror,
            origin,
            style,
        };
        text_as_glyphs(self, run, position, &at, out, bbox)
    }

    /// The bar as `CALLBACK_GAL::DrawGlyph` turns a stroke into an outline:
    /// `TransformOvalToPolygon` with the error 1/180 of the width, inside. Its ends are made
    /// `VECTOR2I`s, which truncates them.
    fn add_bar(
        &self,
        start: (f64, f64),
        end: (f64, f64),
        thickness: i32,
        angle: EdaAngle,
        mirror: bool,
        origin: Vector2I,
        out: &mut Vec<ShapePolySet>,
    ) {
        let point = |p| {
            let (x, y) = place_point(p, angle, mirror, origin);
            Vector2I::new(x as i32, y as i32)
        };
        let oval =
            transform_oval_to_polygon(point(start), point(end), thickness, thickness / 180, 0);
        let mut poly = ShapePolySet::new();
        poly.add_outline(ShapeLineChain::from_points(oval, true));
        out.push(poly);
    }

    fn is_stroke(&self) -> bool {
        false
    }

    /// `OUTLINE_FONT::GetInterline`: the em-relative pitch alone, with no stroke-font factor.
    fn interline(&self, glyph_height: f64, line_spacing: f64) -> i32 {
        (glyph_height * INTERLINE_PITCH * line_spacing) as i32
    }

    fn name(&self) -> &str {
        &self.name
    }
}
