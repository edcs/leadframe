// Ported from KiCad: none (Leadframe's own tests of the font lookup KiCad's fontconfig.cpp does)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

#![cfg(not(target_arch = "wasm32"))]

use std::path::Path;

use base64::Engine;
use lf_board::{EmbeddedFile, EmbeddedFileType, EmbeddedFiles, FontResolver, OutlineFont};
use lf_font::{SystemFonts, name_forces_bold};

/// Whether the tests that need the faces CI installs should run. Without
/// `LEADFRAME_REQUIRE_FONTS` they skip with a message, since fontconfig's answers depend on
/// the machine's fonts.
fn fonts_required(test: &str) -> bool {
    if std::env::var_os("LEADFRAME_REQUIRE_FONTS").is_some() {
        true
    } else {
        eprintln!("skipping {test}: set LEADFRAME_REQUIRE_FONTS to run it");
        false
    }
}

fn liberation_mono_bytes() -> Vec<u8> {
    std::fs::read(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fonts/LiberationMono-Regular.ttf"
    ))
    .expect("the test font is committed")
}

fn be16(b: &[u8], at: usize) -> usize {
    usize::from(u16::from_be_bytes([b[at], b[at + 1]]))
}

/// Renames the family of a font in place: every family and typographic-family record of its
/// `name` table gets `family`, written over the old string, which must be no shorter.
fn rename_family(mut font: Vec<u8>, family: &str) -> Vec<u8> {
    let tables = be16(&font, 4);
    let name = (0..tables)
        .map(|i| 12 + i * 16)
        .find(|&r| &font[r..r + 4] == b"name")
        .map(|r| u32::from_be_bytes(font[r + 8..r + 12].try_into().unwrap()) as usize)
        .expect("the font has a name table");
    let count = be16(&font, name + 2);
    let storage = name + be16(&font, name + 4);
    for i in 0..count {
        let rec = name + 6 + i * 12;
        let (platform, name_id) = (be16(&font, rec), be16(&font, rec + 6));
        if name_id != 1 && name_id != 16 {
            continue;
        }
        let encoded: Vec<u8> = if platform == 1 {
            family.bytes().collect()
        } else {
            family.encode_utf16().flat_map(u16::to_be_bytes).collect()
        };
        assert!(encoded.len() <= be16(&font, rec + 8), "the new name fits");
        let at = storage + be16(&font, rec + 10);
        font[at..at + encoded.len()].copy_from_slice(&encoded);
        font[rec + 8..rec + 10].copy_from_slice(&(encoded.len() as u16).to_be_bytes());
    }
    font
}

/// A board's embedded font file, compressed and encoded as a board file stores it.
fn embedded_font(name: &str, font: &[u8]) -> EmbeddedFiles {
    let compressed =
        ruzstd::encoding::compress_to_vec(font, ruzstd::encoding::CompressionLevel::Fastest);
    let file = EmbeddedFile {
        name: name.into(),
        file_type: EmbeddedFileType::Font,
        data: base64::engine::general_purpose::STANDARD.encode(compressed),
        checksum: String::new(),
    };
    EmbeddedFiles::from([(name.to_string(), file)])
}

#[test]
fn a_name_with_bold_in_it_asks_for_bold() {
    for name in [
        "Roboto Bold",
        "Inter ExtraBold",
        "Arial Black",
        "Font HEAVY",
        "Some Thick Face",
        "Darker Grotesque",
    ] {
        assert!(name_forces_bold(name), "{name}");
    }
    for name in ["Liberation Mono", "Noto Sans", "Lato", ""] {
        assert!(!name_forces_bold(name), "{name}");
    }
}

#[test]
fn an_installed_face_is_found() {
    if !fonts_required("an_installed_face_is_found") {
        return;
    }
    let fonts = SystemFonts::new();
    let font = fonts
        .resolve("Liberation Mono", false, false, &EmbeddedFiles::new())
        .expect("Liberation Mono is installed");
    assert_eq!(font.name(), "Liberation Mono");
    let found = fonts
        .find("Liberation Mono", false, false, &EmbeddedFiles::new())
        .unwrap();
    assert!(!found.style().fake_bold && !found.style().fake_italic);
}

#[test]
fn a_missing_face_takes_fontconfigs_substitute() {
    if !fonts_required("a_missing_face_takes_fontconfigs_substitute") {
        return;
    }
    let fonts = SystemFonts::new();
    let font = fonts
        .resolve("Ubuntu Sans", true, false, &EmbeddedFiles::new())
        .expect("fontconfig always matches something");
    assert_eq!(font.name(), "Noto Sans");
    let found = fonts
        .find("Ubuntu Sans", true, false, &EmbeddedFiles::new())
        .unwrap();
    // NotoSans[wght].ttf, named instance 4: Bold.
    assert_eq!(found.face().index(), 4 << 16);
    assert!(!found.style().fake_bold && !found.style().fake_italic);
}

#[test]
fn a_face_with_no_italic_is_faked() {
    if !fonts_required("a_face_with_no_italic_is_faked") {
        return;
    }
    let fonts = SystemFonts::new();
    let none = EmbeddedFiles::new();
    let mut checked = false;
    for face in ["Liberation Mono", "Noto Sans Mono"] {
        let found = fonts.find(face, false, true, &none).expect("installed");
        let style = found.face().style_name().to_lowercase();
        if style.contains("italic") || style.contains("oblique") {
            eprintln!("{face} has a real italic here ({style}); trying the next face");
            continue;
        }
        assert_eq!(found.name(), face);
        assert!(found.style().fake_italic, "{face}");
        assert!(!found.style().fake_bold, "{face}");
        checked = true;
    }
    if !checked {
        eprintln!("skipping: every candidate face has a real italic here");
    }
}

#[test]
fn an_embedded_font_wins() {
    let font = rename_family(liberation_mono_bytes(), "Test Face");
    let embedded = embedded_font("TestFace-Regular.ttf", &font);
    let fonts = SystemFonts::new();
    let found = fonts
        .find("Test Face", false, false, &embedded)
        .expect("the embedded font is found");
    assert_eq!(found.name(), "Test Face");
    assert_eq!(found.face().family_name(), "Test Face");
    assert!(!found.style().fake_bold && !found.style().fake_italic);
    // Asked for bold, the regular embedded face is used with fake bold, as fontconfig would
    // match it and the style string has no bold.
    let bold = fonts.find("Test Face", true, false, &embedded).unwrap();
    assert_eq!(bold.name(), "Test Face");
    assert!(bold.style().fake_bold);
    // The trait answers the same.
    let resolved = fonts
        .resolve("test face", false, false, &embedded)
        .expect("the family compares without case");
    assert_eq!(resolved.name(), "Test Face");
}

#[test]
fn no_fontconfig_means_the_stroke_font() {
    let fonts = SystemFonts::with_library_path(Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/no-such-libfontconfig.so"
    )));
    assert!(
        fonts
            .resolve("Liberation Mono", false, false, &EmbeddedFiles::new())
            .is_none()
    );
    // Asked again, it still finds nothing and doesn't retry the load in a way that panics.
    assert!(
        fonts
            .resolve("Noto Sans", true, true, &EmbeddedFiles::new())
            .is_none()
    );
}

#[cfg(target_os = "linux")]
#[test]
fn the_system_libfontconfig_is_loaded() {
    if !fonts_required("the_system_libfontconfig_is_loaded") {
        return;
    }
    let fonts = SystemFonts::new();
    fonts.resolve("Liberation Mono", false, false, &EmbeddedFiles::new());
    let maps = std::fs::read_to_string("/proc/self/maps").unwrap();
    let loaded: Vec<&str> = maps
        .lines()
        .filter_map(|l| l.split_whitespace().nth(5))
        .filter(|p| p.contains("libfontconfig"))
        .collect();
    assert!(!loaded.is_empty(), "libfontconfig is loaded");
    for path in loaded {
        assert!(!path.contains("linuxbrew"), "{path} isn't the system's");
    }
}

/// The test above, run again in a child process whose `LD_LIBRARY_PATH` puts Linuxbrew's lib
/// directory first: the lookup still loads the system's libfontconfig.
#[cfg(target_os = "linux")]
#[test]
fn linuxbrew_on_the_library_path_still_loads_the_systems() {
    if !fonts_required("linuxbrew_on_the_library_path_still_loads_the_systems") {
        return;
    }
    let brew = Path::new("/home/linuxbrew/.linuxbrew/lib");
    if !brew.join("libfontconfig.so.1").exists() {
        eprintln!("skipping: no Linuxbrew libfontconfig here");
        return;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "the_system_libfontconfig_is_loaded",
            "--test-threads=1",
            "--nocapture",
        ])
        .env("LD_LIBRARY_PATH", brew)
        .env("LEADFRAME_REQUIRE_FONTS", "1")
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{text}");
    assert!(text.contains("1 passed"), "{text}");
}
