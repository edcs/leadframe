// Ported from KiCad: none (Leadframe's own test harness)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The resave comparison of glyph caches by shape.
//!
//! KiCad unions and fractures each glyph before it writes it (`CALLBACK_GAL::DrawGlyph`), and
//! Leadframe writes each outline with its holes, so the same text can be saved as different
//! polygons. Before a resave is compared byte for byte, each `render_cache` of Leadframe's
//! output that says the same text at the same angle as KiCad's, and fills the same shape to
//! within [`TEXT_SHAPE_TOLERANCE_NM`], is replaced by KiCad's, so only caches that differ in
//! shape, text or angle are left to differ.

use std::ops::Range;

use lf_geom::{ShapeLineChain, ShapePolySet, Vector2I};
use lf_sexpr::Node;

use crate::text_shape::{TEXT_SHAPE_TOLERANCE_NM, compare};

/// How far ahead in KiCad's output a cache is looked for, past caches it has and Leadframe's
/// output hasn't.
const LOOKAHEAD: usize = 8;

/// The byte ranges of each `(render_cache ...)` list in `text`, in order.
pub fn render_cache_spans(text: &str) -> Vec<Range<usize>> {
    const HEAD: &str = "(render_cache";
    let bytes = text.as_bytes();
    let mut spans = Vec::new();
    let mut from = 0;
    while let Some(found) = text[from..].find(HEAD) {
        let start = from + found;
        let (mut depth, mut i, mut in_str) = (0usize, start, false);
        let mut end = None;
        while i < bytes.len() {
            let b = bytes[i];
            if in_str {
                if b == b'\\' {
                    i += 1;
                } else if b == b'"' {
                    in_str = false;
                }
            } else if b == b'"' {
                in_str = true;
            } else if b == b'(' {
                depth += 1;
            } else if b == b')' {
                depth -= 1;
                if depth == 0 {
                    end = Some(i + 1);
                    break;
                }
            }
            i += 1;
        }
        let Some(end) = end else { break };
        spans.push(start..end);
        from = end;
    }
    spans
}

/// A `render_cache` read back: its text and angle as written, and its glyphs, each
/// `polygon` an outline and then its holes.
#[derive(Debug, Clone, PartialEq)]
pub struct WrittenCache {
    pub text: String,
    pub angle: String,
    pub glyphs: Vec<ShapePolySet>,
}

/// Reads one `(render_cache ...)` list, or `None` if it isn't one.
pub fn read_cache(subtree: &str) -> Option<WrittenCache> {
    let node = lf_sexpr::parse(subtree).ok()?;
    if node.head() != Some("render_cache") {
        return None;
    }
    let args = node.children();
    let text = match args.first()? {
        Node::Str(s) | Node::Symbol(s) => s.clone(),
        _ => return None,
    };
    let angle = match args.get(1)? {
        Node::Number(n) => n.clone(),
        _ => return None,
    };
    let mut glyphs = Vec::new();
    for polygon in &args[2..] {
        if polygon.head() != Some("polygon") {
            return None;
        }
        let mut set = ShapePolySet::new();
        let mut outline = None;
        for pts in polygon.children() {
            if pts.head() != Some("pts") {
                return None;
            }
            let mut points = Vec::new();
            for xy in pts.children() {
                match (xy.head(), xy.children()) {
                    (Some("xy"), [Node::Number(x), Node::Number(y)]) => {
                        points.push(Vector2I::new(mm_to_nm(x)?, mm_to_nm(y)?));
                    }
                    _ => return None,
                }
            }
            let chain = ShapeLineChain::from_points(points, true);
            match outline {
                None => outline = Some(set.add_outline(chain)),
                Some(o) => {
                    set.add_hole(chain, o);
                }
            }
        }
        glyphs.push(set);
    }
    Some(WrittenCache {
        text,
        angle,
        glyphs,
    })
}

fn mm_to_nm(text: &str) -> Option<i32> {
    let mm: f64 = text.parse().ok()?;
    Some((mm * 1e6).round() as i32)
}

/// `ours` with each `render_cache` that matches one of KiCad's in `theirs` (the same text and
/// angle, and shapes within [`TEXT_SHAPE_TOLERANCE_NM`]) replaced by KiCad's bytes. Caches
/// are paired in order; one KiCad wrote and Leadframe didn't is skipped over. A cache that
/// doesn't match is left as Leadframe wrote it, to show up as a difference.
pub fn adopt_matching_caches(theirs: &str, ours: &str) -> String {
    let their_spans = render_cache_spans(theirs);
    let theirs_read: Vec<Option<WrittenCache>> = their_spans
        .iter()
        .map(|s| read_cache(&theirs[s.clone()]))
        .collect();
    let mut out = String::with_capacity(ours.len());
    let (mut copied, mut next) = (0, 0);
    for span in render_cache_spans(ours) {
        let Some(mine) = read_cache(&ours[span.clone()]) else {
            continue;
        };
        let window = next..(next + LOOKAHEAD).min(their_spans.len());
        let found = window.into_iter().find(|&j| {
            theirs_read[j]
                .as_ref()
                .is_some_and(|c| c.text == mine.text && c.angle == mine.angle)
        });
        let Some(j) = found else { continue };
        next = j + 1;
        let kicad = theirs_read[j].as_ref().unwrap();
        if compare(&mine.glyphs, &kicad.glyphs, TEXT_SHAPE_TOLERANCE_NM).within {
            out.push_str(&ours[copied..span.start]);
            out.push_str(&theirs[their_spans[j].clone()]);
            copied = span.end;
        }
    }
    out.push_str(&ours[copied..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn board(cache: &str) -> String {
        format!("(kicad_pcb\n\t(gr_text \"A\"\n\t\t(at 1 2 0)\n\t\t{cache}\n\t)\n)\n")
    }

    /// A square with a square hole, as Leadframe writes it: the outline, then the hole.
    const OURS: &str = "(render_cache \"A\" 0\n\t\t\t(polygon\n\t\t\t\t(pts\n\t\t\t\t\t(xy 0 0) (xy 1 0) (xy 1 1) (xy 0 1)\n\t\t\t\t)\n\t\t\t\t(pts\n\t\t\t\t\t(xy 0.25 0.25) (xy 0.75 0.25) (xy 0.75 0.75) (xy 0.25 0.75)\n\t\t\t\t)\n\t\t\t)\n\t\t)";

    /// The same shape as KiCad writes it: the hole fractured into the outline by a bridge.
    const FRACTURED: &str = "(render_cache \"A\" 0\n\t\t\t(polygon\n\t\t\t\t(pts\n\t\t\t\t\t(xy 0 0) (xy 1 0) (xy 1 1) (xy 0.25 1) (xy 0.25 0.75) (xy 0.75 0.75) (xy 0.75 0.25) (xy 0.25 0.25) (xy 0.25 1) (xy 0 1)\n\t\t\t\t)\n\t\t\t)\n\t\t)";

    #[test]
    fn spans_skip_parentheses_in_strings() {
        let text = board("(render_cache \"a)b(\" 0 (polygon (pts (xy 0 0))))");
        let spans = render_cache_spans(&text);
        assert_eq!(spans.len(), 1);
        assert!(text[spans[0].clone()].ends_with("(xy 0 0))))"));
        assert_eq!(read_cache(&text[spans[0].clone()]).unwrap().text, "a)b(");
    }

    #[test]
    fn a_cache_of_the_same_shape_takes_kicads_bytes() {
        let theirs = board(FRACTURED);
        let ours = board(OURS);
        assert_ne!(theirs, ours);
        assert_eq!(adopt_matching_caches(&theirs, &ours), theirs);
    }

    #[test]
    fn a_cache_of_another_shape_stays_a_difference() {
        let theirs = board(FRACTURED);
        // Shifted 0.1 mm, twice the tolerance.
        let moved = OURS.replace("(xy 1 0) (xy 1 1)", "(xy 1.1 0) (xy 1.1 1)");
        let ours = board(&moved);
        assert_eq!(adopt_matching_caches(&theirs, &ours), ours);
    }

    #[test]
    fn a_cache_of_other_text_stays_a_difference() {
        let theirs = board(FRACTURED);
        let ours = board(&OURS.replace("\"A\"", "\"B\""));
        assert_eq!(adopt_matching_caches(&theirs, &ours), ours);
    }

    #[test]
    fn a_cache_only_kicad_wrote_is_skipped_over() {
        let extra = FRACTURED.replace("\"A\"", "\"Z\"");
        let theirs = format!(
            "(kicad_pcb\n\t(gr_text \"Z\"\n\t\t{extra}\n\t)\n\t(gr_text \"A\"\n\t\t{FRACTURED}\n\t)\n)\n"
        );
        let ours =
            format!("(kicad_pcb\n\t(gr_text \"Z\"\n\t)\n\t(gr_text \"A\"\n\t\t{OURS}\n\t)\n)\n");
        let adopted = adopt_matching_caches(&theirs, &ours);
        assert!(adopted.contains(FRACTURED), "{adopted}");
        assert!(!adopted.contains(OURS));
    }
}
