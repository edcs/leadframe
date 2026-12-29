// Ported from KiCad: common/font/outline_font.cpp (OUTLINE_FONT::LoadFont, GetInterline), include/font/font_metrics.h (METRICS::GetInterline) @ e3efa3e
// Deliberate differences: the font's name is the family of the face actually loaded, where `OUTLINE_FONT::LoadFont` keeps the name asked for, so a caller can tell which font stood in for a missing one. Laying text out (`GetTextAsGlyphs`) isn't ported yet.
// SPDX-License-Identifier: GPL-3.0-or-later

//! An outline font as the font lookup hands it out: a loaded face and the styles to fake.

use std::sync::Arc;

use lf_board::OutlineFont;
use lf_board::font::Bounds;
use lf_geom::{EdaAngle, ShapePolySet, Vector2I};

use crate::{Face, FaceStyle};

/// `METRICS::m_InterlinePitch`.
const INTERLINE_PITCH: f64 = 1.68;

/// `OUTLINE_FONT` as `LoadFont` leaves it: the face fontconfig matched, loaded at the index it
/// gave, with fake bold and italic where the face has no real ones.
#[derive(Debug)]
pub struct ResolvedFont {
    face: Arc<Face>,
    style: FaceStyle,
    name: String,
}

impl ResolvedFont {
    /// The font `name`, drawn from `face` with the fake styles in `style`.
    pub fn new(face: Arc<Face>, style: FaceStyle, name: String) -> ResolvedFont {
        ResolvedFont { face, style, name }
    }

    /// The loaded face.
    pub fn face(&self) -> &Face {
        &self.face
    }

    /// The styles faked on the face: `SetFakeBold` and `SetFakeItal`.
    pub fn style(&self) -> FaceStyle {
        self.style
    }
}

impl OutlineFont for ResolvedFont {
    type Glyphs = Vec<ShapePolySet>;

    fn text_as_glyphs(
        &self,
        _run: &str,
        _size: Vector2I,
        _position: Vector2I,
        _angle: EdaAngle,
        _mirror: bool,
        _origin: Vector2I,
        _style: u32,
        _out: Option<&mut Vec<ShapePolySet>>,
        _bbox: Option<&mut Bounds>,
    ) -> Vector2I {
        unimplemented!("outline-font layout isn't ported yet; nothing lays text out in one")
    }

    /// `OUTLINE_FONT::GetInterline`: the em-relative pitch alone, with no stroke-font factor.
    fn interline(&self, glyph_height: f64, line_spacing: f64) -> i32 {
        (glyph_height * INTERLINE_PITCH * line_spacing) as i32
    }

    fn name(&self) -> &str {
        &self.name
    }
}
