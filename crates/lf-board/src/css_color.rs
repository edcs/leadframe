// Ported from KiCad: common/gal/color4d.cpp (COLOR4D::ToCSSString, SetFromWxString, to_json, from_json), wxWidgets src/common/colourcmn.cpp (wxColourBase::FromString) @ 717864d
// Deliberate differences: a colour is eight bits a channel, as its CSS form holds it, not four doubles. Only the forms KiCad writes are read: `rgb()`, `rgba()` and `#rrggbb`; a colour name, which wxWidgets looks up in its colour database, is unreadable.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Colours as KiCad's settings files write them: CSS text.

/// A colour as `(red, green, blue, alpha)`, each 0 to 255.
pub type Rgba = (i64, i64, i64, i64);

/// `COLOR4D::UNSPECIFIED`.
pub const UNSPECIFIED: Rgba = (0, 0, 0, 0);

/// A `COLOR4D` made with its default constructor: opaque black.
pub const BLACK: Rgba = (0, 0, 0, 255);

/// `( %d , %d , %d` read the way `sscanf` reads it: the integers and what follows.
fn scan_ints(mut s: &str, count: usize) -> Option<(Vec<i64>, &str)> {
    let mut out = Vec::new();
    s = s.trim_start().strip_prefix('(')?;
    for n in 0..count {
        s = s.trim_start();
        if n > 0 {
            s = s.strip_prefix(',')?.trim_start();
        }
        let end = s
            .char_indices()
            .find(|&(i, c)| !(c.is_ascii_digit() || (i == 0 && (c == '-' || c == '+'))))
            .map_or(s.len(), |(i, _)| i);
        out.push(s[..end].parse().ok()?);
        s = &s[end..];
    }
    Some((out, s))
}

/// `wxColour::Set( wxString )` for the forms KiCad writes.
pub fn parse_colour(s: &str) -> Option<Rgba> {
    let clip = |v: i64| v.clamp(0, 255);
    // Byte-wise, so a file's non-ASCII text can't split a character.
    if s.as_bytes()
        .get(..3)
        .is_some_and(|b| b.eq_ignore_ascii_case(b"rgb"))
    {
        if let Some(after) = s[3..].strip_prefix(['a', 'A']) {
            let (v, rest) = scan_ints(after, 3)?;
            let rest = rest.trim_start().strip_prefix(',')?;
            let rest = rest.strip_suffix(')')?.trim();
            let a: f64 = rest.trim_start().parse().ok()?;
            let alpha = (a * 255.0).round() as i64;
            return Some((clip(v[0]), clip(v[1]), clip(v[2]), clip(alpha)));
        }
        let (v, rest) = scan_ints(&s[3..], 3)?;
        rest.trim_start().strip_prefix(')')?;
        return Some((clip(v[0]), clip(v[1]), clip(v[2]), 255));
    }
    if let Some(hex) = s.strip_prefix('#')
        && s.chars().count() == 7
    {
        let end = hex
            .find(|c: char| !c.is_ascii_hexdigit())
            .unwrap_or(hex.len());
        let tmp = u64::from_str_radix(&hex[..end], 16).ok()?;
        return Some((
            ((tmp >> 16) & 0xff) as i64,
            ((tmp >> 8) & 0xff) as i64,
            (tmp & 0xff) as i64,
            255,
        ));
    }
    None
}

/// `COLOR4D::ToCSSString`.
pub fn css(c: Rgba) -> String {
    if c.3 == 255 {
        format!("rgb({}, {}, {})", c.0, c.1, c.2)
    } else {
        format!("rgba({}, {}, {}, {:.3})", c.0, c.1, c.2, c.3 as f64 / 255.0)
    }
}

/// `json.get<COLOR4D>()` of a string: a default (black) colour that `SetFromWxString` sets when
/// it can.
pub fn read_colour(s: &str) -> Rgba {
    parse_colour(s).unwrap_or(BLACK)
}
