// Ported from KiCad: common/font/outline_font.cpp (OUTLINE_FONT::GetEmbeddingPermission, loadFace, SelectCharmap, LoadGlyphContours, and the glyph loading of getTextAsGlyphsUnlocked), include/font/outline_font.h (faceSize, subscriptSize) @ e3efa3e
// Deliberate differences: FreeType's part is done in Rust on top of skrifa, following FreeType 2.14.3 (used under the GPL-2.0-or-later option of its dual licence). `FT_Set_Char_Size` becomes a ppem as FT_Request_Metrics works it out (src/base/ftobjs.c), rounded as tt_size_reset rounds it when head flag bit 3 is set (src/truetype/ttobjs.c). The hinting engine is chosen as FT_Load_Glyph chooses it (src/base/ftobjs.c:976-1016): the TrueType interpreter, unless the font has `glyf` outlines, no `fpgm` and a `prep` of at most 7 bytes, when it is the autohinter; skrifa's own choice uses an older rule. skrifa hints in the mode it documents as FT_LOAD_TARGET_NORMAL, and the path it draws is turned back into an FT_Outline (see `outline::OutlineBuilder`). A named instance's location is skrifa's, in F2Dot14, where FreeType keeps 16.16; the two agree at the ends of an axis (regular and bold) and differ by a fraction of a font unit between them. FT_Get_Char_Index maps only through the cmap subtable SelectCharmap picks, and the symbol-font remapping covers font page 0 only, not the legacy Arabic pages. A font with no outline glyphs (bitmap only) doesn't load (`FontError::NoOutlines`), so the lookup finds nothing for it and its text keeps the stroke font, where KiCad loads it and draws a tofu box for each glyph, as FreeType loads none of them as an outline. Glyph contours are not cached, and the tofu box takes the glyph's own advance rather than the shaped one (`tofu_contours` takes the shaped one).
// SPDX-License-Identifier: GPL-3.0-or-later

//! `OUTLINE_FONT`'s FreeType face: loading, the charmap, scaling and hinted outlines.

use std::sync::{Arc, Mutex};

use skrifa::instance::{LocationRef, NormalizedCoord, Size};
use skrifa::outline::{DrawSettings, Engine, HintingInstance, HintingOptions, Target};
use skrifa::raw::TableProvider;
use skrifa::raw::tables::cmap::PlatformId;
use skrifa::raw::tables::head::Flags;
use skrifa::string::StringId;
use skrifa::{FontRef, GlyphId, MetadataProvider};

use crate::decompose::{self, GlyphContours, assign_holes, outline_to_segments};
use crate::embolden::outline_embolden;
use crate::ftcalc::div_fix;
use crate::outline::{Outline, OutlineBuilder, PointTag};
use crate::{GLYPH_DEFAULT_DPI, GLYPH_RESOLUTION};

/// Why a face could not be loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FontError {
    /// The data holds no font at the index, as `FT_New_Face` fails with
    /// `Invalid_Argument` or `Unknown_File_Format`.
    NoFace,
    /// The index names a variable-font instance the font does not have.
    NoInstance,
    /// The font has no outlines to draw.
    NoOutlines,
}

impl std::fmt::Display for FontError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FontError::NoFace => write!(f, "no font face at that index"),
            FontError::NoInstance => write!(f, "no named instance at that index"),
            FontError::NoOutlines => write!(f, "the font has no outline glyphs"),
        }
    }
}

impl std::error::Error for FontError {}

/// The fake styles KiCad gives a face fontconfig had no real bold or italic for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FaceStyle {
    pub fake_bold: bool,
    pub fake_italic: bool,
}

/// The 16.16 matrix `LoadGlyphContours` hands `FT_Set_Transform` for fake italic, as
/// `(xx, xy, yx, yy)`: a 12 degree slant. `-M_PI * 12.0f` is a double made float, then
/// divided as one.
pub(crate) fn italic_matrix() -> (i64, i64, i64, i64) {
    let angle = f64::from(((-std::f64::consts::PI * 12.0) as f32) / 180.0f32);
    let xx = (angle.cos() * 65536.0) as i64;
    let xy = (-angle.sin() * 65536.0) as i64;
    (xx, xy, 0, 0x10000)
}

/// The charmap `SelectCharmap` leaves selected.
#[derive(Debug, Clone, Copy)]
struct SelectedCharmap {
    record: u16,
    symbol: bool,
}

/// An `FT_Face` set up as `OUTLINE_FONT::loadFace` sets it up.
pub struct Face {
    data: Arc<[u8]>,
    /// The index the face was loaded with, named-instance bits and all.
    index: u32,
    font_index: u32,
    coords: Vec<NormalizedCoord>,
    pub(crate) shaper: harfrust::Font,
    pub(crate) units_per_em: u16,
    pub(crate) num_glyphs: u32,
    pub(crate) named_instance: bool,
    force_integer_ppem: bool,
    use_interpreter: bool,
    charmap: Option<SelectedCharmap>,
    hinting: Mutex<Vec<(u32, Arc<HintingInstance>)>>,
}

impl std::fmt::Debug for Face {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Face")
            .field("font_index", &self.font_index)
            .field("coords", &self.coords)
            .field("units_per_em", &self.units_per_em)
            .finish_non_exhaustive()
    }
}

/// `FT_Select_Charmap( face, FT_ENCODING_UNICODE )`: a UCS-4 subtable first, then any
/// Unicode one, each searched from the last subtable back, as FreeType's
/// `find_unicode_charmap` searches.
fn find_unicode_charmap(font: &FontRef) -> Option<u16> {
    let cmap = font.cmap().ok()?;
    let records = cmap.encoding_records();
    let usable = |i: usize| {
        cmap.subtable(i as u16)
            .is_ok_and(|s| s.format() != 14 && s.format() != 8)
    };
    let unicode = |i: usize| {
        let r = &records[i];
        match r.platform_id() {
            PlatformId::Unicode => true,
            PlatformId::Windows => matches!(r.encoding_id(), 1 | 10),
            _ => false,
        }
    };
    let ucs4 = |i: usize| {
        let r = &records[i];
        (r.platform_id() == PlatformId::Windows && r.encoding_id() == 10)
            || (r.platform_id() == PlatformId::Unicode && r.encoding_id() == 4)
    };
    let n = records.len();
    (0..n)
        .rev()
        .find(|&i| usable(i) && unicode(i) && ucs4(i))
        .or_else(|| (0..n).rev().find(|&i| usable(i) && unicode(i)))
        .map(|i| i as u16)
}

/// `FT_Select_Charmap( face, FT_ENCODING_MS_SYMBOL )`: the first (3, 0) subtable.
fn find_symbol_charmap(font: &FontRef) -> Option<u16> {
    let cmap = font.cmap().ok()?;
    cmap.encoding_records()
        .iter()
        .position(|r| r.is_symbol())
        .filter(|&i| cmap.subtable(i as u16).is_ok())
        .map(|i| i as u16)
}

/// `FT_Get_Char_Index` through one cmap subtable: 0 when unmapped or out of range.
fn char_index(font: &FontRef, record: u16, num_glyphs: u32, c: u32) -> u32 {
    let Ok(cmap) = font.cmap() else { return 0 };
    let Ok(subtable) = cmap.subtable(record) else {
        return 0;
    };
    match subtable.map_codepoint(c) {
        Some(gid) if gid.to_u32() < num_glyphs => gid.to_u32(),
        _ => 0,
    }
}

/// `OUTLINE_FONT::SelectCharmap`.
fn select_charmap(font: &FontRef, num_glyphs: u32) -> Option<SelectedCharmap> {
    let unicode = find_unicode_charmap(font);
    if let Some(record) = unicode {
        let probes = ['A', 'a', '0', ' '];
        if probes
            .iter()
            .any(|&p| char_index(font, record, num_glyphs, u32::from(p)) != 0)
        {
            return Some(SelectedCharmap {
                record,
                symbol: false,
            });
        }
    }
    if let Some(record) = find_symbol_charmap(font) {
        return Some(SelectedCharmap {
            record,
            symbol: true,
        });
    }
    unicode.map(|record| SelectedCharmap {
        record,
        symbol: false,
    })
}

/// `FT_REQUEST_WIDTH` for `FT_Set_Char_Size( face, 0, char_size, 1152, 0 )`: the em in 26.6
/// pixels, truncated.
pub(crate) fn scaled_size(char_size: u32) -> i64 {
    (i64::from(char_size) * i64::from(GLYPH_RESOLUTION) + 36) / i64::from(GLYPH_DEFAULT_DPI)
}

impl Face {
    /// `FT_New_Face( library, path, index, &face )` on font data, then `SelectCharmap`. The
    /// low 16 bits of `index` pick the face in a collection, and the bits above them a named
    /// instance of a variable font, counted from 1, as fontconfig hands them out.
    pub fn from_bytes(data: Arc<[u8]>, index: u32) -> Result<Face, FontError> {
        let font_index = index & 0xFFFF;
        let instance = (index >> 16) & 0x7FFF;
        let font = FontRef::from_index(&data, font_index).map_err(|_| FontError::NoFace)?;
        let coords: Vec<NormalizedCoord> = if instance == 0 {
            Vec::new()
        } else {
            let named = font
                .named_instances()
                .get(instance as usize - 1)
                .ok_or(FontError::NoInstance)?;
            named.location().coords().to_vec()
        };
        let head = font.head().map_err(|_| FontError::NoFace)?;
        let units_per_em = head.units_per_em();
        let force_integer_ppem = head.flags().contains(Flags::FORCE_INTEGER_PPEM);
        let num_glyphs = font.maxp().map(|m| u32::from(m.num_glyphs())).unwrap_or(0);
        if font.outline_glyphs().format().is_none() {
            return Err(FontError::NoOutlines);
        }
        // FT_Load_Glyph's choice of the autohinter for a TrueType font: no font program and a
        // `prep` of at most 7 bytes (src/base/ftobjs.c:1008-1015).
        let has_glyf = font.loca(None).is_ok();
        let fpgm_len = font
            .data_for_tag(skrifa::Tag::new(b"fpgm"))
            .map_or(0, |d| d.len());
        let prep_len = font
            .data_for_tag(skrifa::Tag::new(b"prep"))
            .map_or(0, |d| d.len());
        let use_interpreter = !(has_glyf && fpgm_len == 0 && prep_len <= 7);
        let charmap = select_charmap(&font, num_glyphs);

        let blob: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(data.clone());
        let base = harfrust::Font::new(blob, font_index).ok_or(FontError::NoFace)?;
        let shaper = if coords.is_empty() {
            base
        } else {
            base.instance_builder()
                .normalized_coords(coords.iter().copied())
                .build()
        };

        Ok(Face {
            data,
            index,
            font_index,
            coords,
            shaper,
            units_per_em,
            num_glyphs,
            named_instance: instance != 0,
            force_integer_ppem,
            use_interpreter,
            charmap,
            hinting: Mutex::new(Vec::new()),
        })
    }

    pub(crate) fn font(&self) -> FontRef<'_> {
        FontRef::from_index(&self.data, self.font_index).expect("the face was checked on load")
    }

    pub(crate) fn location(&self) -> LocationRef<'_> {
        LocationRef::new(&self.coords)
    }

    /// The ppem FreeType hints at for a char size at 1152 dpi: the 26.6 size from
    /// FT_Request_Metrics, rounded to a whole number when head flag bit 3 is set.
    pub fn ppem(&self, char_size: u32) -> f32 {
        let scaled = scaled_size(char_size);
        if self.force_integer_ppem {
            ((scaled + 32) >> 6) as f32
        } else {
            scaled as f32 / 64.0
        }
    }

    /// `face->size->metrics.x_scale` in 16.16: font units to 26.6 pixels, before any
    /// rounding of the ppem.
    pub(crate) fn x_scale(&self, char_size: u32) -> i64 {
        div_fix(scaled_size(char_size), i64::from(self.units_per_em))
    }

    /// `face->size->metrics.ascender` and `descender` at a char size, in 26.6 units: the
    /// face's ascender and descender (`hhea`, or `OS/2` when `hhea` has neither) times the
    /// y scale. With head flag bit 3 FreeType scales them for the whole-number ppem and
    /// rounds them to whole pixels (`tt_size_reset`). Variation deltas (`MVAR`) aren't
    /// applied; KiCad uses these for a run's box alone.
    pub fn size_metrics(&self, char_size: u32) -> (i64, i64) {
        let font = self.font();
        let (mut asc, mut desc) = font.hhea().map_or((0, 0), |h| {
            (
                i64::from(h.ascender().to_i16()),
                i64::from(h.descender().to_i16()),
            )
        });
        if asc == 0
            && desc == 0
            && let Ok(os2) = font.os2()
        {
            (asc, desc) = (
                i64::from(os2.s_typo_ascender()),
                i64::from(os2.s_typo_descender()),
            );
            if asc == 0 && desc == 0 {
                (asc, desc) = (
                    i64::from(os2.us_win_ascent()),
                    -i64::from(os2.us_win_descent()),
                );
            }
        }
        let upem = i64::from(self.units_per_em);
        if self.force_integer_ppem {
            let y_scale = div_fix(((scaled_size(char_size) + 32) >> 6) << 6, upem);
            let round = |v: i64| (crate::ftcalc::mul_fix(v, y_scale) + 32) & !63;
            (round(asc), round(desc))
        } else {
            let y_scale = self.x_scale(char_size);
            (
                crate::ftcalc::mul_fix(asc, y_scale),
                crate::ftcalc::mul_fix(desc, y_scale),
            )
        }
    }

    /// The glyph HarfBuzz's FreeType font functions map a character to: `FT_Get_Char_Index`
    /// on the selected charmap, then for a symbol charmap the character moved to U+F000
    /// (`hb_ft_get_nominal_glyph`). 0 when the font has none.
    pub fn glyph_index(&self, c: char) -> u32 {
        self.nominal_glyph(u32::from(c))
    }

    pub(crate) fn nominal_glyph(&self, c: u32) -> u32 {
        let Some(cm) = self.charmap else { return 0 };
        let font = self.font();
        let g = char_index(&font, cm.record, self.num_glyphs, c);
        if g == 0 && cm.symbol && c <= 0xFF && self.font_page() == 0 {
            return char_index(&font, cm.record, self.num_glyphs, 0xF000 + c);
        }
        g
    }

    /// The OS/2 font page, the high byte of `fsSelection` in OS/2 version 0 fonts.
    fn font_page(&self) -> u16 {
        let font = self.font();
        match font.os2() {
            Ok(os2) if os2.version() == 0 => os2.fs_selection().bits() & 0xFF00,
            _ => 0,
        }
    }

    /// The family name FreeType reports: the typographic family (name 16), or the family
    /// (name 1) when there is none.
    pub fn family_name(&self) -> String {
        let font = self.font();
        [StringId::TYPOGRAPHIC_FAMILY_NAME, StringId::FAMILY_NAME]
            .into_iter()
            .find_map(|id| font.localized_strings(id).english_or_first())
            .map(|s| s.chars().collect())
            .unwrap_or_default()
    }

    /// The style name FreeType reports: the typographic subfamily (name 17), or the subfamily
    /// (name 2) when there is none.
    pub fn style_name(&self) -> String {
        let font = self.font();
        [
            StringId::TYPOGRAPHIC_SUBFAMILY_NAME,
            StringId::SUBFAMILY_NAME,
        ]
        .into_iter()
        .find_map(|id| font.localized_strings(id).english_or_first())
        .map(|s| s.chars().collect())
        .unwrap_or_default()
    }

    /// The index the face was loaded with: the face in a collection in the low 16 bits, and a
    /// named instance above them.
    pub fn index(&self) -> u32 {
        self.index
    }

    /// Whether KiCad would embed this font in a board: `GetEmbeddingPermission` is
    /// INSTALLABLE or EDITABLE.
    pub fn embeddable(&self) -> bool {
        let font = self.font();
        let Ok(os2) = font.os2() else { return false };
        let fs_type = os2.fs_type();
        // FT_FSTYPE_BITMAP_EMBEDDING_ONLY.
        if fs_type & 0x0200 != 0 {
            return false;
        }
        let bits = fs_type & 0x000F;
        // FT_FSTYPE_INSTALLABLE_EMBEDDING, then FT_FSTYPE_EDITABLE_EMBEDDING.
        bits == 0 || bits & 0x0008 != 0
    }

    fn hinting_instance(&self, char_size: u32) -> Option<Arc<HintingInstance>> {
        let mut cache = self.hinting.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, h)) = cache.iter().find(|(size, _)| *size == char_size) {
            return Some(h.clone());
        }
        let font = self.font();
        let outlines = font.outline_glyphs();
        let options = HintingOptions {
            engine: if self.use_interpreter {
                Engine::Interpreter
            } else {
                Engine::Auto(None)
            },
            target: Target::default(),
        };
        let instance = HintingInstance::new(
            &outlines,
            Size::new(self.ppem(char_size)),
            self.location(),
            options,
        )
        .ok()?;
        let instance = Arc::new(instance);
        cache.push((char_size, instance.clone()));
        Some(instance)
    }

    /// The outline `FT_Load_Glyph( face, gid, FT_LOAD_NO_BITMAP )` leaves in the glyph slot
    /// at a char size, hinted, then sheared for fake italic (`FT_Set_Transform`) and
    /// emboldened for fake bold, as `LoadGlyphContours` does. `None` where the load fails.
    pub fn outline(&self, glyph_id: u32, char_size: u32, style: FaceStyle) -> Option<Outline> {
        if glyph_id >= self.num_glyphs {
            return None;
        }
        let font = self.font();
        let glyph = font.outline_glyphs().get(GlyphId::new(glyph_id))?;
        let hinting = self.hinting_instance(char_size)?;
        let mut builder = OutlineBuilder::default();
        glyph
            .draw(DrawSettings::hinted(&hinting, false), &mut builder)
            .ok()?;
        // A `glyf` glyph's point tags and contour ends, which hinting does not change.
        let structure = glyph
            .with_scaled_glyf_outline(Size::unscaled(), self.location(), None, |o| {
                let tags: Vec<PointTag> = o
                    .flags
                    .iter()
                    .map(|f| {
                        if f.is_on_curve() {
                            PointTag::On
                        } else if f.is_off_curve_cubic() {
                            PointTag::Cubic
                        } else {
                            PointTag::Conic
                        }
                    })
                    .collect();
                let ends: Vec<usize> = o.contours.iter().map(|&e| usize::from(e)).collect();
                Ok((tags, ends))
            })
            .ok();
        let mut outline = structure
            .and_then(|(tags, ends)| builder.finish_with_structure(&tags, &ends))
            .unwrap_or_else(|| builder.finish());

        if style.fake_italic {
            let (xx, xy, yx, yy) = italic_matrix();
            outline.transform(xx, xy, yx, yy);
        }
        if style.fake_bold {
            // KiCad ignores FT_Outline_Embolden's error and decomposes the outline as it is.
            let _ = outline_embolden(&mut outline, 1 << 6);
        }
        Some(outline)
    }

    /// The contours of a glyph as `getTextAsGlyphsUnlocked` builds them, in font units:
    /// `LoadGlyphContours`, then outlines and holes. A glyph that fails to load gives KiCad's
    /// tofu box, sized by the glyph's own advance.
    pub fn glyph_contours(&self, glyph_id: u32, char_size: u32, style: FaceStyle) -> GlyphContours {
        let contours = self
            .outline(glyph_id, char_size, style)
            .and_then(|o| outline_to_segments(&o));
        match contours {
            Some(contours) => GlyphContours {
                outlines: assign_holes(contours),
                tofu: false,
            },
            None => decompose::tofu_contours(
                self.hb_advance(glyph_id, char_size, style.fake_italic),
                char_size,
            ),
        }
    }
}
