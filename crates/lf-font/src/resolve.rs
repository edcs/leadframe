// Ported from KiCad: common/font/fontconfig.cpp (FONTCONFIG::FindFont, the FcInit of FONTCONFIG), common/font/font.cpp (FONT::GetFont), common/font/outline_font.cpp (OUTLINE_FONT::LoadFont), common/embedded_files.cpp (EMBEDDED_FILES::UpdateFontFiles) @ 97647cd
// Deliberate differences: libfontconfig is opened at run time (`dlopen`), so nothing needs its headers to build, and on Linux by the system copy's full path before the soname, so a Homebrew library directory on `LD_LIBRARY_PATH` can't stand in for it; where it can't be opened or `FcInit` fails, every face is "not found" and text keeps the stroke font, as KiCad does when `FcInit` fails. A board's embedded fonts are not added to fontconfig with `FcConfigAppFontAddFile`: they are looked through first, by the family in their name table (compared as fontconfig compares families, without case or spaces), and fontconfig is asked only when none matches. The result is the same when the embedded font's family is the face asked for. Among several embedded faces of that family, the one whose style has the bold and italic asked for is taken first; only the first face of a collection and the default instance of a variable font are looked at. Embedded fonts don't stay in the lookup after the board that carries them, where KiCad's stay in the process's fontconfig configuration. The cache key is the face, bold and italic, as `FONT::GetFont`'s, but embedded fonts are matched on every call, so two boards embedding different fonts of one family each get their own. Fontconfig's family strings in other languages (`getAllFamilyStrings`) only steer KiCad's report of a substitution, which isn't ported; the font's name is the matched family. A match with a file but no family is "not found", where KiCad takes the file at face index 0 as a substitute (`FF_SUBSTITUTE`, `fontconfig.cpp:263-279`); fontconfig gives every font it lists a family, so this only matters for a broken configuration.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Finding a text's font as KiCad does: the board's embedded fonts, then fontconfig's match,
//! with whatever bold or italic the matched face lacks faked.

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use fontconfig_sys::constants::{
    FC_FAMILY, FC_FILE, FC_INDEX, FC_SLANT, FC_SLANT_ITALIC, FC_STYLE, FC_WEIGHT, FC_WEIGHT_BOLD,
};
use fontconfig_sys::{Fc, FcChar8, FcMatchPattern, FcPattern, FcResultMatch};
use lf_board::{DynOutlineFont, EmbeddedFileType, EmbeddedFiles, FontFile, FontResolver};

use crate::{Face, FaceStyle, ResolvedFont};

/// Where to look for libfontconfig, in turn. On Linux the system's copy comes first by its full
/// path, since a bare soname goes through `LD_LIBRARY_PATH` before `ld.so.cache`, and a
/// Homebrew lib directory there would load Homebrew's fontconfig, which reads another
/// configuration and sees other fonts than KiCad's. The soname comes last, for systems that
/// keep the library elsewhere. On macOS the soname is used: KiCad's bundled copy needs the
/// configuration KiCad points it at when it starts.
const DEFAULT_LIBRARIES: &[&str] = if cfg!(target_vendor = "apple") {
    &["libfontconfig.1.dylib"]
} else if cfg!(windows) {
    &["libfontconfig-1.dll"]
} else {
    &[
        "/usr/lib64/libfontconfig.so.1",
        "/usr/lib/x86_64-linux-gnu/libfontconfig.so.1",
        "/usr/lib/aarch64-linux-gnu/libfontconfig.so.1",
        "libfontconfig.so.1",
    ]
};

/// Whether a face name says bold whatever was asked: it contains bold (and so ultrabold),
/// heavy, black (and so extrablack), thick or dark, in any case.
pub fn name_forces_bold(name: &str) -> bool {
    let lower = name.to_lowercase();
    ["bold", "heavy", "black", "thick", "dark"]
        .iter()
        .any(|w| lower.contains(w))
}

/// `has_bold` and `has_ital` as `FindFont` reads them from a face's style string. A medium or
/// semibold face counts as bold only when bold was asked for.
fn style_has(style: &str, bold: bool) -> (bool, bool) {
    let lower = style.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    let has_bold = if any(&["thin", "light", "regular", "roman", "book"]) {
        false
    } else if any(&["medium", "semibold", "demibold"]) {
        bold
    } else {
        any(&["bold", "heavy", "black", "thick", "dark"])
    };
    let has_ital = any(&["italic", "oblique", "slant"]);
    (has_bold, has_ital)
}

/// The styles `LoadFont` fakes: `FF_MISSING_BOLD`, `FF_MISSING_ITAL` or both.
fn fake_style(bold: bool, italic: bool, style: &str) -> FaceStyle {
    let (has_bold, has_ital) = style_has(style, bold);
    FaceStyle {
        fake_bold: bold && !has_bold,
        fake_italic: italic && !has_ital,
    }
}

/// Families compared as fontconfig compares them (`FcStrCmpIgnoreBlanksAndCase`).
fn same_family(a: &str, b: &str) -> bool {
    let squash = |s: &str| -> String {
        s.chars()
            .filter(|c| *c != ' ')
            .flat_map(char::to_lowercase)
            .collect()
    };
    squash(a) == squash(b)
}

/// What fontconfig matched for a pattern.
struct Matched {
    file: PathBuf,
    index: u32,
    family: String,
    style: String,
}

/// An opened libfontconfig, initialised.
struct Fontconfig {
    lib: Fc,
    /// Fontconfig's configuration isn't safe to substitute into from two threads at once in
    /// every version, so lookups take turns.
    turn: Mutex<()>,
}

impl Fontconfig {
    /// Opens the first of `paths` that loads and runs `FcInit`; `None` if none loads or
    /// `FcInit` fails.
    fn open(paths: &[String]) -> Option<Fontconfig> {
        // SAFETY: loading libfontconfig runs only its own initialisers.
        let lib = paths.iter().find_map(|p| unsafe { Fc::open(p) }.ok())?;
        // SAFETY: FcInit takes no arguments and may be called more than once.
        if unsafe { (lib.FcInit)() } == 0 {
            return None;
        }
        Some(Fontconfig {
            lib,
            turn: Mutex::new(()),
        })
    }

    /// `FindFont`'s pattern, substitutions and match.
    fn find(&self, face: &str, bold: bool, italic: bool) -> Option<Matched> {
        let family = CString::new(face).ok()?;
        let _turn = self.turn.lock().unwrap_or_else(|e| e.into_inner());
        let fc = &self.lib;
        // SAFETY: every pattern made here is destroyed before returning, and the strings read
        // from the match are copied out before it is.
        unsafe {
            let config = (fc.FcConfigGetCurrent)();
            let pat = (fc.FcPatternCreate)();
            if pat.is_null() {
                return None;
            }
            if bold {
                (fc.FcPatternAddInteger)(pat, FC_WEIGHT.as_ptr(), FC_WEIGHT_BOLD);
            }
            if italic {
                (fc.FcPatternAddInteger)(pat, FC_SLANT.as_ptr(), FC_SLANT_ITALIC);
            }
            (fc.FcPatternAddString)(pat, FC_FAMILY.as_ptr(), family.as_ptr().cast::<FcChar8>());
            (fc.FcConfigSubstitute)(config, pat, FcMatchPattern);
            (fc.FcDefaultSubstitute)(pat);
            let mut result = 0;
            let font = (fc.FcFontMatch)(config, pat, &mut result);
            let matched = if font.is_null() {
                None
            } else {
                let found = self.read_match(font);
                (fc.FcPatternDestroy)(font);
                found
            };
            (fc.FcPatternDestroy)(pat);
            matched
        }
    }

    /// `FC_FILE`, `FC_INDEX`, `FC_FAMILY` and `FC_STYLE` of a match. A match with no file is
    /// `FF_ERROR`. One with a file and no family is `None` too, where KiCad uses the file at
    /// index 0 (see the file's deliberate differences).
    ///
    /// # Safety
    /// `font` is a live pattern.
    unsafe fn read_match(&self, font: *mut FcPattern) -> Option<Matched> {
        let fc = &self.lib;
        let string = |key: &CStr| -> Option<String> {
            let mut value: *mut FcChar8 = std::ptr::null_mut();
            // SAFETY: the caller keeps `font` alive; the value is copied before it is freed.
            let r = unsafe { (fc.FcPatternGetString)(font, key.as_ptr(), 0, &mut value) };
            (r == FcResultMatch && !value.is_null()).then(|| {
                // SAFETY: fontconfig's strings are NUL-terminated UTF-8.
                unsafe { CStr::from_ptr(value as *const c_char) }
                    .to_string_lossy()
                    .into_owned()
            })
        };
        let file = string(FC_FILE)?;
        let family = string(FC_FAMILY)?;
        let mut index: c_int = 0;
        // SAFETY: as above.
        unsafe { (fc.FcPatternGetInteger)(font, FC_INDEX.as_ptr(), 0, &mut index) };
        let style = string(FC_STYLE).unwrap_or_default();
        Some(Matched {
            file: PathBuf::from(file),
            index: index as u32,
            family,
            style,
        })
    }
}

/// Fonts by face asked for, bold and italic: `FONT::GetFont`'s cache.
type FontCache = HashMap<(String, bool, bool), Option<Arc<ResolvedFont>>>;
/// Loaded faces by file and index.
type FaceCache = HashMap<(PathBuf, u32), Option<Arc<Face>>>;

/// The system's fonts as KiCad finds them through fontconfig, plus a board's embedded fonts.
/// libfontconfig is opened on the first lookup; fonts are cached by face, bold and italic, and
/// loaded faces by file and index.
pub struct SystemFonts {
    libraries: Vec<String>,
    fontconfig: OnceLock<Option<Fontconfig>>,
    fonts: Mutex<FontCache>,
    faces: Mutex<FaceCache>,
    /// Embedded font files by checksum: the face loaded from each, if it loads.
    embedded: Mutex<HashMap<String, Option<Arc<Face>>>>,
}

impl Default for SystemFonts {
    fn default() -> Self {
        SystemFonts::new()
    }
}

impl std::fmt::Debug for SystemFonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SystemFonts")
            .field("libraries", &self.libraries)
            .finish_non_exhaustive()
    }
}

impl SystemFonts {
    /// The system's libfontconfig: by its full path on Linux, else by the soname KiCad links.
    pub fn new() -> SystemFonts {
        SystemFonts::from_libraries(DEFAULT_LIBRARIES.iter().map(|p| p.to_string()).collect())
    }

    /// The libfontconfig at `path`. One that can't be opened finds no fonts.
    pub fn with_library_path(path: &Path) -> SystemFonts {
        SystemFonts::from_libraries(vec![path.to_string_lossy().into_owned()])
    }

    fn from_libraries(libraries: Vec<String>) -> SystemFonts {
        SystemFonts {
            libraries,
            fontconfig: OnceLock::new(),
            fonts: Mutex::new(HashMap::new()),
            faces: Mutex::new(HashMap::new()),
            embedded: Mutex::new(HashMap::new()),
        }
    }

    /// `FONT::GetFont` for an outline face: the font for `face`, bold and italic as asked, from
    /// the embedded fonts or the system. `None` when nothing can be found or loaded.
    pub fn find(
        &self,
        face: &str,
        bold: bool,
        italic: bool,
        embedded: &EmbeddedFiles,
    ) -> Option<Arc<ResolvedFont>> {
        // `GetFont` hands an empty name, or one naming the KiCad font, to the stroke font.
        if face.is_empty() || face.starts_with("KiCad Font") {
            return None;
        }
        let bold_asked = bold || name_forces_bold(face);
        if let Some(font) = self.find_embedded(face, bold_asked, italic, embedded) {
            return Some(font);
        }
        let key = (face.to_string(), bold, italic);
        if let Some(cached) = lock(&self.fonts).get(&key) {
            return cached.clone();
        }
        let font = self.find_system(face, bold_asked, italic);
        lock(&self.fonts).insert(key, font.clone());
        font
    }

    fn find_system(&self, face: &str, bold: bool, italic: bool) -> Option<Arc<ResolvedFont>> {
        let fontconfig = self
            .fontconfig
            .get_or_init(|| Fontconfig::open(&self.libraries))
            .as_ref()?;
        let matched = fontconfig.find(face, bold, italic)?;
        let loaded = self.load(&matched.file, matched.index)?;
        Some(Arc::new(ResolvedFont::new(
            loaded,
            fake_style(bold, italic, &matched.style),
            matched.family,
        )))
    }

    /// `loadFace`, shared between the fonts that land on one face.
    fn load(&self, file: &Path, index: u32) -> Option<Arc<Face>> {
        let key = (file.to_path_buf(), index);
        if let Some(face) = lock(&self.faces).get(&key) {
            return face.clone();
        }
        let face = std::fs::read(file)
            .ok()
            .and_then(|bytes| Face::from_bytes(Arc::from(bytes), index).ok())
            .map(Arc::new);
        lock(&self.faces).insert(key, face.clone());
        face
    }

    /// The board's embedded font whose family is `face`, preferring one whose style has the
    /// bold and italic asked for.
    fn find_embedded(
        &self,
        face: &str,
        bold: bool,
        italic: bool,
        embedded: &EmbeddedFiles,
    ) -> Option<Arc<ResolvedFont>> {
        let (_, loaded, family) = self.embedded_match(face, bold, italic, embedded)?;
        let style = fake_style(bold, italic, &loaded.style_name());
        Some(Arc::new(ResolvedFont::new(loaded, style, family)))
    }

    /// The embedded file [`Self::find_embedded`] takes, by name, with its face and family.
    fn embedded_match<'a>(
        &self,
        face: &str,
        bold: bool,
        italic: bool,
        embedded: &'a EmbeddedFiles,
    ) -> Option<(&'a str, Arc<Face>, String)> {
        let mut best: Option<(u8, &str, Arc<Face>, String)> = None;
        for (name, file) in embedded {
            if file.file_type != EmbeddedFileType::Font {
                continue;
            }
            let Some(loaded) = self.embedded_face(file) else {
                continue;
            };
            let family = loaded.family_name();
            if !same_family(&family, face) {
                continue;
            }
            let (has_bold, has_ital) = style_has(&loaded.style_name(), bold);
            let score = u8::from(has_bold == bold) * 2 + u8::from(has_ital == italic);
            if best.as_ref().is_none_or(|(s, ..)| score > *s) {
                best = Some((score, name, loaded, family));
            }
        }
        best.map(|(_, name, loaded, family)| (name, loaded, family))
    }

    /// The face in an embedded font file, decoded once per checksum.
    fn embedded_face(&self, file: &lf_board::EmbeddedFile) -> Option<Arc<Face>> {
        let key = if file.checksum.is_empty() {
            format!("{}:{}", file.name, file.data.len())
        } else {
            file.checksum.clone()
        };
        if let Some(face) = lock(&self.embedded).get(&key) {
            return face.clone();
        }
        let face = lf_pcb_io::embedded_file_content(file)
            .and_then(|bytes| Face::from_bytes(Arc::from(bytes), 0).ok())
            .map(Arc::new);
        lock(&self.embedded).insert(key, face.clone());
        face
    }
}

impl FontResolver for SystemFonts {
    fn resolve(
        &self,
        face: &str,
        bold: bool,
        italic: bool,
        embedded: &EmbeddedFiles,
    ) -> Option<Arc<DynOutlineFont>> {
        self.find(face, bold, italic, embedded)
            .map(|font| font as Arc<DynOutlineFont>)
    }

    fn embeddable_file(
        &self,
        face: &str,
        bold: bool,
        italic: bool,
        embedded: &EmbeddedFiles,
    ) -> Option<FontFile> {
        if face.is_empty() || face.starts_with("KiCad Font") {
            return None;
        }
        let bold = bold || name_forces_bold(face);
        if let Some((name, loaded, _)) = self.embedded_match(face, bold, italic, embedded) {
            return loaded
                .embeddable()
                .then(|| FontFile::Embedded(name.to_string()));
        }
        let fontconfig = self
            .fontconfig
            .get_or_init(|| Fontconfig::open(&self.libraries))
            .as_ref()?;
        let matched = fontconfig.find(face, bold, italic)?;
        if !self.load(&matched.file, matched.index)?.embeddable() {
            return None;
        }
        Some(FontFile::System {
            name: matched.file.file_name()?.to_str()?.to_string(),
            data: std::fs::read(&matched.file).ok()?,
        })
    }
}

/// A cache's lock: a lookup that panicked part way left nothing half-written.
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_style_string_says_what_the_face_has() {
        assert_eq!(style_has("Regular", true), (false, false));
        assert_eq!(style_has("Bold", false), (true, false));
        assert_eq!(style_has("Bold Italic", true), (true, true));
        assert_eq!(style_has("SemiBold", true), (true, false));
        assert_eq!(style_has("SemiBold", false), (false, false));
        assert_eq!(style_has("Light Oblique", true), (false, true));
        assert_eq!(style_has("ExtraBlack", false), (true, false));
        assert_eq!(style_has("", true), (false, false));
    }

    #[test]
    fn only_what_is_missing_is_faked() {
        let fake = |bold, italic, style| {
            let s = fake_style(bold, italic, style);
            (s.fake_bold, s.fake_italic)
        };
        assert_eq!(fake(true, true, "Regular"), (true, true));
        assert_eq!(fake(true, false, "Bold"), (false, false));
        assert_eq!(fake(false, true, "Bold"), (false, true));
        assert_eq!(fake(false, false, "Italic"), (false, false));
    }

    #[test]
    fn families_compare_without_case_or_spaces() {
        assert!(same_family("Liberation Mono", "liberationmono"));
        assert!(!same_family("Liberation Mono", "Liberation Sans"));
    }
}
