// Ported from KiCad: common/font/outline_font.cpp (getHarfbuzzShape) @ e3efa3e
// Deliberate differences: harfrust stands in for HarfBuzz, with font functions that answer as hb-ft 15.0.0 answers for an FT_Face (src/hb-ft.cc: `hb_ft_font_create_referenced`'s scale, `hb_ft_get_nominal_glyph` and `hb_ft_get_glyph_h_advances` over FreeType 2.14.3's unhinted `FT_Get_Advance`), so glyph ids and advances come out as KiCad gets them. The language a buffer guesses is harfrust's default rather than the process locale's. With fake italic, a named instance's advances are always the narrowed ones KiCad gets once a glyph has loaded and left the italic transform on the face; KiCad's very first run on a font object, shaped before any glyph load, gets plain advances. Shaped runs are not cached.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Shaping a run of text with HarfBuzz's rules, as `getHarfbuzzShape` does.

use harfrust::{Buffer, FontFuncs, GlyphId, ShapeOptions, ShaperFont};
use skrifa::MetadataProvider;
use skrifa::instance::Size;

use crate::face::{Face, FaceStyle};
use crate::ftcalc::mul_fix;

/// One shaped glyph: its id and its advance in 26.6 units at 1152 dpi. HarfBuzz's offsets
/// are dropped, as KiCad drops them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShapedGlyph {
    pub glyph_id: u32,
    pub x_advance: i32,
    pub y_advance: i32,
}

/// hb-ft's font functions for one face at one char size.
struct HbFt<'a> {
    face: &'a Face,
    char_size: u32,
    fake_italic: bool,
}

impl FontFuncs for HbFt<'_> {
    fn nominal_glyph(&self, _: &ShaperFont, c: u32) -> Option<GlyphId> {
        match self.face.nominal_glyph(c) {
            0 => None,
            g => Some(GlyphId::new(g)),
        }
    }

    fn glyph_h_advance(&self, _: &ShaperFont, glyph: GlyphId) -> i32 {
        self.face
            .hb_advance(glyph.to_u32(), self.char_size, self.fake_italic)
    }
}

impl Face {
    /// The horizontal advance hb-ft gives a glyph, in 26.6 units: `FT_Get_Advance` with
    /// `FT_LOAD_NO_HINTING`, then rounded from 16.16 to 26.6. A glyph FreeType cannot find
    /// has no advance.
    ///
    /// For a plain face this is the `hmtx` advance times the unrounded `x_scale`. A named
    /// instance of a variable font takes FreeType's slow path: on KiCad's path FreeType has
    /// not loaded `HVAR` when it is asked, so `tt_get_advances` declines and the glyph is
    /// loaded unhinted, and the advance is the distance between its phantom points, moved
    /// by `gvar` (with a composite's `USE_MY_METRICS` component deciding them). That load
    /// goes through `FT_Load_Glyph`, which turns the advance by the face's transform, so with
    /// `fake_italic` the advance is the one KiCad's italic matrix leaves: KiCad sets the
    /// transform in `LoadGlyphContours` and nothing clears it.
    pub(crate) fn hb_advance(&self, glyph_id: u32, char_size: u32, fake_italic: bool) -> i32 {
        if glyph_id >= self.num_glyphs {
            return 0;
        }
        let font = self.font();
        let gid = skrifa::GlyphId::new(glyph_id);
        if self.named_instance
            && let Some(glyph) = font.outline_glyphs().get(gid)
        {
            let size = Size::new(crate::face::scaled_size(char_size) as f32 / 64.0);
            let phantom = glyph.with_scaled_glyf_outline(size, self.location(), None, |o| {
                Ok(o.phantom_points[1].x.to_bits() - o.phantom_points[0].x.to_bits())
            });
            if let Ok(mut advance) = phantom {
                if fake_italic {
                    // FT_Vector_Transform( &slot->advance, matrix ) on ( advance, 0 ).
                    let (xx, _, _, _) = crate::face::italic_matrix();
                    advance = mul_fix(i64::from(advance), xx) as i32;
                }
                // ft_get_advances shifts the 26.6 advance to 16.16; hb-ft shifts it back.
                return advance.abs();
            }
        }
        let units = font
            .glyph_metrics(Size::unscaled(), skrifa::instance::LocationRef::default())
            .advance_width(gid)
            .unwrap_or(0.0);
        let units = f64::from(units).round() as i64;
        // ft_face_scale_advances_: 16.16 pixels.
        let v = mul_fix(1024 * units, self.x_scale(char_size));
        // hb_ft_get_glyph_h_advances: trunc( |v| + 512 ) / 1024, floored.
        ((v.abs() + 512) >> 10) as i32
    }

    /// `getHarfbuzzShape`: the run in a buffer that guesses its direction, script and
    /// language, shaped with the font's default features at a char size, for a face with no
    /// fake italic. Same as [`Face::shape_styled`] with the default style.
    pub fn shape(&self, run: &str, char_size: u32) -> Vec<ShapedGlyph> {
        self.shape_styled(run, char_size, FaceStyle::default())
    }

    /// `getHarfbuzzShape` for a face with fake styles. Fake italic narrows the advances of a
    /// variable font's named instance, as the transform KiCad leaves on the FT_Face narrows
    /// them once any glyph has loaded; fake bold changes no advance.
    pub fn shape_styled(&self, run: &str, char_size: u32, style: FaceStyle) -> Vec<ShapedGlyph> {
        let funcs = HbFt {
            face: self,
            char_size,
            fake_italic: style.fake_italic,
        };
        let x_scale = self.x_scale(char_size) as u64;
        // hb_ft_font_changed: the hb scale is x_scale times the em, in 16.16, rounded.
        let hb_scale = ((x_scale * u64::from(self.units_per_em) + (1 << 15)) >> 16) as i32;
        let font = ShaperFont::new(&self.shaper)
            .with_scale(hb_scale)
            .with_font_funcs(Some(&funcs));
        let mut buffer = Buffer::new();
        buffer.push_str(run);
        buffer.guess_segment_properties();
        if harfrust::shape(&font, &mut buffer, ShapeOptions::new()).is_err() {
            return Vec::new();
        }
        buffer
            .glyph_infos()
            .iter()
            .zip(buffer.glyph_positions())
            .map(|(info, pos)| ShapedGlyph {
                glyph_id: info.glyph_id,
                x_advance: pos.x_advance,
                y_advance: pos.y_advance,
            })
            .collect()
    }
}
