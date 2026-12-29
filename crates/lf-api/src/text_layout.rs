// Ported from KiCad: common/eda_text.cpp (ClearRenderCache in the setters, GetRenderCache) @ e3efa3e
// Deliberate differences: KiCad clears a text's render cache when a setter changes it and lays the text out again the next time it draws or saves it; Leadframe lays it out again in the commit that changed it, so the change set carries the new glyphs and one undo puts the old ones back. Where it can't find the font, a command that would clear an outline-font text's cache is refused, naming the font, where KiCad would draw and save the text in the stroke font.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Outline-font text laid out again as an edit changes it.

use lf_board::eda_text::EdaText;
use lf_board::outline_text::{needs_layout, text_of, text_of_mut};
use lf_board::{Board, BoardItem, EmbeddedFiles, FontResolver};
use lf_commit::Change;

use crate::error::ApiError;

/// Why the text `after` gives can't be laid out, if the change from `before` (`None` for a new
/// item) would need it to be: it clears an outline-font text's cache, or gives one without a
/// cache, and `fonts` (`None` without a font lookup) finds no font for it. The reason names
/// the font.
pub(crate) fn layout_refusal(
    before: Option<&BoardItem>,
    after: &BoardItem,
    fonts: Option<&dyn FontResolver>,
    embedded: &EmbeddedFiles,
) -> Option<String> {
    let text = text_of(after).filter(|t| needs_layout(t))?;
    // A text that had no cache and whose change leaves its text and attributes as they were,
    // such as one locked, needs nothing laid out.
    if let Some(old) = before.and_then(text_of)
        && old.render_cache.is_none()
        && same_but_cache(old, text)
    {
        return None;
    }
    let a = &text.attributes;
    let face = &a.font_name;
    match fonts {
        None => Some(format!(
            "outline-font text in {face:?} can't be laid out: the server has no fonts"
        )),
        Some(fonts) if fonts.resolve(face, a.bold, a.italic, embedded).is_none() => Some(format!(
            "outline-font text in {face:?} can't be laid out: no font was found for it"
        )),
        Some(_) => None,
    }
}

/// [`layout_refusal`] for every change: the first refusal, as an `unsupported` error naming the
/// item.
pub(crate) fn check_layout(
    board: &Board,
    changes: &[Change],
    fonts: Option<&dyn FontResolver>,
) -> Result<(), ApiError> {
    for change in changes {
        let Some(after) = &change.after else {
            continue;
        };
        if let Some(reason) =
            layout_refusal(change.before.as_ref(), after, fonts, &board.embedded_files)
        {
            return Err(ApiError::unsupported(format!("{}: {reason}", change.id)));
        }
    }
    Ok(())
}

/// Whether two texts differ only in their render caches.
fn same_but_cache(a: &EdaText, b: &EdaText) -> bool {
    a.text == b.text && a.attributes == b.attributes && a.pos == b.pos && a.visible == b.visible
}

/// Whether two items differ at most in their texts' render caches.
pub(crate) fn same_but_caches(a: &BoardItem, b: &BoardItem) -> bool {
    if a == b {
        return true;
    }
    match (text_of(a), text_of(b)) {
        (Some(x), Some(y)) if same_but_cache(x, y) => {
            let mut b = b.clone();
            if let Some(t) = text_of_mut(&mut b) {
                t.render_cache = x.render_cache.clone();
            }
            *a == b
        }
        _ => false,
    }
}
