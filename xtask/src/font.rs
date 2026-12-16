// Ported from KiCad: none (Leadframe's own build tooling; reads common/newstroke_font.cpp)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! `cargo xtask gen-font`: turns the glyph table of KiCad's stroke font into
//! `crates/lf-render/src/font/newstroke.bin`, which the renderer includes at build time so it
//! never needs `vendor/` at run time.
//!
//! The table in `common/newstroke_font.cpp` is a C array of strings, one per character from
//! U+0020 up. Each string is a run of two-letter pairs: the glyph's left and right edge, then
//! its points as `<x><y>` (each a character offset from `R`), with `" R"` lifting the pen. The
//! file keeps those strings as they are: the decoding is in `lf-render`'s `font` module, a port
//! of `STROKE_FONT::loadNewStrokeFont`.
//!
//! File layout, all integers little-endian:
//!
//! - the four bytes `LFNS`
//! - `u32` glyph count `N`
//! - `N + 1` `u32` offsets into the string data, so glyph `i` is `data[off[i]..off[i + 1]]`
//! - the string data

use std::fs;
use std::path::Path;

const SOURCE: &str = "vendor/kicad/common/newstroke_font.cpp";
const OUTPUT: &str = "crates/lf-render/src/font/newstroke.bin";

pub fn generate(root: &Path) -> Result<(), String> {
    let source = fs::read_to_string(root.join(SOURCE)).map_err(|e| format!("{SOURCE}: {e}"))?;
    let glyphs = parse_table(&source)?;
    let bin = encode(&glyphs)?;
    let out = root.join(OUTPUT);
    if let Some(dir) = out.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    fs::write(&out, bin).map_err(|e| format!("{}: {e}", out.display()))?;
    println!("gen-font: {} glyphs into {OUTPUT}", glyphs.len());
    Ok(())
}

/// The strings of `newstroke_font[]`, with their C escapes undone.
fn parse_table(source: &str) -> Result<Vec<Vec<u8>>, String> {
    let marker = "newstroke_font[]";
    let start = source
        .find(marker)
        .ok_or("no `newstroke_font[]` in the source")?;
    let body = &source.as_bytes()[start + marker.len()..];
    let open = body
        .iter()
        .position(|&b| b == b'{')
        .ok_or("the table has no opening brace")?;
    let mut i = open + 1;
    let mut glyphs = Vec::new();
    loop {
        let Some(&b) = body.get(i) else {
            return Err("the table never closes".into());
        };
        match b {
            b'}' => break,
            b' ' | b'\t' | b'\r' | b'\n' | b',' => i += 1,
            b'/' if body.get(i + 1) == Some(&b'*') => {
                let end = find(&body[i + 2..], b"*/").ok_or("an unterminated comment")?;
                i += 2 + end + 2;
            }
            b'/' if body.get(i + 1) == Some(&b'/') => {
                while body.get(i).is_some_and(|&c| c != b'\n') {
                    i += 1;
                }
            }
            b'"' => {
                i += 1;
                let mut glyph = Vec::new();
                loop {
                    match body.get(i) {
                        None => return Err("an unterminated string".into()),
                        Some(b'"') => {
                            i += 1;
                            break;
                        }
                        Some(b'\\') => {
                            let c = *body.get(i + 1).ok_or("a string ends in a backslash")?;
                            glyph.push(match c {
                                b'\\' | b'"' | b'\'' => c,
                                other => {
                                    return Err(format!(
                                        "an escape `\\{}` this tool doesn't know",
                                        other as char
                                    ));
                                }
                            });
                            i += 2;
                        }
                        Some(&c) => {
                            glyph.push(c);
                            i += 1;
                        }
                    }
                }
                glyphs.push(glyph);
            }
            other => {
                return Err(format!(
                    "unexpected `{}` in the glyph table",
                    char::from(other)
                ));
            }
        }
    }
    Ok(glyphs)
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn encode(glyphs: &[Vec<u8>]) -> Result<Vec<u8>, String> {
    if glyphs.is_empty() {
        return Err("the glyph table is empty".into());
    }
    let mut data = Vec::new();
    let mut offsets = Vec::with_capacity(glyphs.len() + 1);
    for (n, glyph) in glyphs.iter().enumerate() {
        // The decoder reads two characters at a time, so an odd length is a bad table.
        if glyph.len() < 2 || glyph.len() % 2 != 0 || !glyph.is_ascii() {
            return Err(format!("glyph {n} isn't a run of ASCII pairs"));
        }
        offsets.push(u32::try_from(data.len()).map_err(|_| "the data is too big")?);
        data.extend_from_slice(glyph);
    }
    offsets.push(u32::try_from(data.len()).map_err(|_| "the data is too big")?);
    let mut out = Vec::with_capacity(8 + 4 * offsets.len() + data.len());
    out.extend_from_slice(b"LFNS");
    out.extend_from_slice(&(glyphs.len() as u32).to_le_bytes());
    for o in offsets {
        out.extend_from_slice(&o.to_le_bytes());
    }
    out.extend_from_slice(&data);
    Ok(out)
}
