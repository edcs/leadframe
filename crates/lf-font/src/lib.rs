// Ported from KiCad: include/font/outline_font.h (faceSize, subscriptSize), include/font/outline_decomposer.h (GLYPH_DEFAULT_DPI, GLYPH_RESOLUTION) @ e3efa3e
// Deliberate differences: the sizes are constants worked out from KiCad's: `faceSize()` is `16 * 64 * 1.4` truncated, and `subscriptSize()` is `KiROUND( faceSize() * 0.64 )`.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Glyphs as KiCad's outline fonts get them from FreeType and HarfBuzz: a face loaded and
//! scaled as `OUTLINE_FONT` sets it up, runs shaped as `getHarfbuzzShape` shapes them, and
//! glyph outlines hinted, styled and flattened as `LoadGlyphContours` and
//! `OUTLINE_DECOMPOSER` leave them.
//!
//! Units: shaping gives 26.6 values at 1152 dpi. Contours are in font units, 26.6 values
//! times `1/16`, so that [`FACE_SIZE`] units make one em.

mod decompose;
mod embolden;
mod face;
mod ftcalc;
mod layout;
mod outline;
#[cfg(not(target_arch = "wasm32"))]
mod resolve;
mod resolved;
mod shape;

pub use decompose::{Contour, FONT_ERROR_SIZE, GLYPH_SIZE_SCALER, GlyphContours, tofu_contours};
pub use face::{Face, FaceStyle, FontError};
pub use outline::{Orientation, Outline, PointTag, Quadratic};
#[cfg(not(target_arch = "wasm32"))]
pub use resolve::{SystemFonts, name_forces_bold};
pub use resolved::ResolvedFont;
pub use shape::ShapedGlyph;

/// `OUTLINE_FONT::faceSize()`: the char size KiCad sets, in 1/64 pt.
pub const FACE_SIZE: u32 = 1433;

/// `OUTLINE_FONT::subscriptSize()`: the char size for superscript and subscript.
pub const SUBSCRIPT_SIZE: u32 = 917;

/// `GLYPH_RESOLUTION`: the dpi KiCad sets the char size at.
pub const GLYPH_RESOLUTION: u32 = 1152;

/// `GLYPH_DEFAULT_DPI`: FreeType's default resolution.
pub(crate) const GLYPH_DEFAULT_DPI: u32 = 72;
