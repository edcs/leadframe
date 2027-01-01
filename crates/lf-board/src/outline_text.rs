// Ported from KiCad: common/eda_text.cpp (GetRenderCache), pcbnew/pcb_text.cpp (GetDrawPos, GetDrawRotation, GetShownText), pcbnew/pcb_field.cpp (GetShownText), pcbnew/pcb_dimension.cpp (GetDrawRotation of the dimension's text), pcbnew/pcb_textbox.cpp (GetShownText, GetDrawPos, GetDrawRotation), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parsePCB_TEXT, parseFOOTPRINT: the caches cleared as a board loads), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (formatRenderCache) @ 97647cd
// Deliberate differences: KiCad drops nearly every cache as it loads a board and lays the text out again whenever it draws or saves it; Leadframe lays every outline-font text out once, when it is asked to (a board read with a font lookup), and keeps the file's cache where it has no lookup. A text whose face the lookup can't find keeps the file's cache, where KiCad would fall back to the stroke font and write none. Table cells keep the file's cache: no corpus board has a table in an outline font, and a cell's shown text needs its row and column.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Outline-font text laid out again from the board: where each text sits, as
//! `EDA_TEXT::GetRenderCache` is given it, and the glyph cache a font gives it there.

use std::collections::{BTreeMap, HashMap};

use lf_geom::{EdaAngle, Vector2I};

use crate::eda_text::{DynOutlineFont, EdaText, FontResolver, RenderCache, is_stroke_font_name};
use crate::font::linebreak_text_in;
use crate::pcb_text::{scaled_size, scaled_thickness};
use crate::text_vars::{TextEnv, shown_text};
use crate::{Board, BoardItem, Footprint, ItemId, Kiid, PcbLayerId};

/// What `EDA_TEXT::GetRenderCache` is given for one item's text, all in the board frame.
#[derive(Debug, Clone, Copy)]
pub struct TextPlacement<'a> {
    /// The item's text.
    pub text: &'a EdaText,
    /// The item's file UUID, if it has one.
    pub uuid: Option<Kiid>,
    /// The item's layer, for `${LAYER}`.
    pub layer: PcbLayerId,
    /// The footprint that owns the item, if any.
    pub footprint: Option<&'a Footprint>,
    /// `GetDrawPos`.
    pub pos: Vector2I,
    /// `GetDrawRotation`.
    pub angle: EdaAngle,
    /// `GetTextSize`, scaled by the footprint.
    pub size: Vector2I,
    /// `GetTextThickness`, scaled by the footprint.
    pub thickness: i32,
    /// For a text box, the width its text is broken to: the box less its margins
    /// (`PCB_TEXTBOX::GetShownText`).
    pub column_width: Option<i32>,
}

impl TextPlacement<'_> {
    /// `GetShownText( FOR_CANVAS )` without the text box's line breaks: the text with its
    /// variables resolved against `board` and the project's `variables`.
    pub fn resolved_text(&self, board: &Board, variables: &BTreeMap<String, String>) -> String {
        let env = TextEnv { board, variables };
        shown_text(&env, &self.text.text, self.layer, self.footprint)
    }

    /// The text as laid out: `resolved`, broken to a text box's column in `font`.
    pub fn shown_text(&self, resolved: &str, font: &DynOutlineFont) -> String {
        match self.column_width {
            Some(width) => {
                let pen = self.text.effective_pen_width(self.size, self.thickness);
                linebreak_text_in(
                    font,
                    resolved,
                    width,
                    self.size,
                    pen,
                    self.text.attributes.italic,
                )
            }
            None => resolved.to_string(),
        }
    }

    /// `GetRenderCache` for `shown` (from [`TextPlacement::shown_text`]) in `font`.
    pub fn layout(&self, shown: &str, font: &DynOutlineFont) -> RenderCache {
        self.text.layout_render_cache_at(
            shown,
            self.pos,
            self.angle,
            self.size,
            self.thickness,
            font,
        )
    }
}

/// Which footprint lists each item.
pub fn footprint_owners(board: &Board) -> HashMap<ItemId, &Footprint> {
    let mut map = HashMap::new();
    for (_, fp) in board.footprints() {
        for child in fp.children() {
            map.insert(*child, fp);
        }
    }
    map
}

/// Where `item`'s text sits, owned by `footprint` if that is given: board text, footprint
/// text and fields, a dimension's text and a text box. `None` for an item without text of
/// its own, and for a text box whose corners can't be worked out.
pub fn text_placement<'a>(
    item: &'a BoardItem,
    footprint: Option<&'a Footprint>,
) -> Option<TextPlacement<'a>> {
    let t = footprint.map(|f| &f.transform);
    let of_text = |text: &'a crate::Text| {
        let eda = &text.text;
        let (pos, angle) = match t {
            Some(t) => (text.fp_text_pos(t), text.fp_draw_rotation(t)),
            None => (eda.pos, text.draw_rotation(false)),
        };
        TextPlacement {
            text: eda,
            uuid: text.uuid,
            layer: text.layer,
            footprint,
            pos,
            angle,
            size: scaled_size(eda.attributes.size, t),
            thickness: scaled_thickness(eda.attributes.stroke_width, t),
            column_width: None,
        }
    };
    match item {
        BoardItem::Text(text) => Some(of_text(text)),
        BoardItem::Field(field) => Some(of_text(&field.text)),
        BoardItem::Dimension(dim) => {
            let eda = &dim.text.text;
            // `PCB_TEXT::GetDrawRotation` on the dimension's own angle.
            let mut angle = dim.text_angle(t);
            if t.is_some() && eda.attributes.keep_upright {
                while angle.0 > 90.0 {
                    angle = angle - EdaAngle::ANGLE_180;
                }
                while angle.0 <= -90.0 {
                    angle = angle + EdaAngle::ANGLE_180;
                }
            } else {
                angle.normalize();
            }
            Some(TextPlacement {
                text: eda,
                uuid: dim.text.uuid,
                layer: dim.text.layer,
                footprint,
                pos: dim.text_pos(t),
                angle,
                size: scaled_size(eda.attributes.size, t),
                thickness: scaled_thickness(eda.attributes.stroke_width, t),
                column_width: None,
            })
        }
        BoardItem::TextBox(tb) => {
            let eda = &tb.text;
            let angle = tb.text_angle(t);
            let corners = tb.corners_in_sequence(t, angle);
            if corners.len() != 4 {
                return None;
            }
            // `PCB_TEXTBOX::GetShownText` breaks the text to the box less its margins.
            let side = corners[1] - corners[0];
            let mut column_width =
                lf_geom::maths::hypot(f64::from(side.x), f64::from(side.y)) as i32;
            let m = &tb.margins;
            column_width -= if angle.0 == 0.0 || angle.0 == 180.0 {
                m[0] + m[2]
            } else {
                m[1] + m[3]
            };
            Some(TextPlacement {
                text: eda,
                uuid: tb.uuid,
                layer: tb.shape.layer,
                footprint,
                pos: tb.draw_pos_in(&corners, angle, false),
                angle,
                size: scaled_size(eda.attributes.size, t),
                thickness: scaled_thickness(eda.attributes.stroke_width, t),
                column_width: Some(column_width),
            })
        }
        _ => None,
    }
}

/// Each face texts asked for and the font one of them was laid out in. Bold and italic texts in
/// one face can be laid out in different fonts, so the font named for a face is that of its
/// regular style when a regular text asked for it, and otherwise of the first style asked for
/// in the order bold, italic, bold italic.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FontsUsed {
    /// By face: the rank of the style the font was found for, and the font.
    by_face: BTreeMap<String, (u8, String)>,
}

impl FontsUsed {
    /// Notes that a text in `face`, bold and italic as given, was laid out in `font`.
    pub fn note(&mut self, face: &str, bold: bool, italic: bool, font: &str) {
        let rank = u8::from(bold) + 2 * u8::from(italic);
        match self.by_face.get_mut(face) {
            Some(held) if held.0 <= rank => {}
            Some(held) => *held = (rank, font.to_string()),
            None => {
                self.by_face
                    .insert(face.to_string(), (rank, font.to_string()));
            }
        }
    }

    /// Whether no text was laid out.
    pub fn is_empty(&self) -> bool {
        self.by_face.is_empty()
    }

    /// Each face and the font named for it.
    pub fn into_map(self) -> BTreeMap<String, String> {
        self.by_face
            .into_iter()
            .map(|(face, (_, font))| (face, font))
            .collect()
    }
}

/// What [`Board::relayout_outline_text`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RelayoutReport {
    /// How many texts were laid out.
    pub laid_out: usize,
    /// Each face a text asked for, and the font it was laid out in, as [`FontsUsed`] names it.
    pub fonts_used: BTreeMap<String, String>,
    /// The items whose caches were laid out, in board order.
    pub items: Vec<ItemId>,
}

impl Board {
    /// Lays every outline-font text out again in the fonts `fonts` finds, as KiCad does after
    /// it clears the caches while loading a board, and puts the result in each text's cache.
    /// `resolve_text` gives a text's shown text before a text box breaks it into lines,
    /// usually [`TextPlacement::resolved_text`]. Nothing is committed: the caches are derived
    /// from what the board holds. A text whose face `fonts` can't find keeps its cache.
    pub fn relayout_outline_text(
        &mut self,
        fonts: &dyn FontResolver,
        resolve_text: impl Fn(&Board, &TextPlacement) -> String,
    ) -> RelayoutReport {
        let mut used = FontsUsed::default();
        let mut caches = Vec::new();
        {
            let owners = footprint_owners(self);
            for (id, item) in self.items() {
                let Some(placement) = text_placement(item, owners.get(id).copied()) else {
                    continue;
                };
                if let Some(cache) = self.cache_for(&placement, fonts, &resolve_text, &mut used) {
                    caches.push((*id, cache));
                }
            }
        }
        self.put_caches(caches, used)
    }

    /// Lays out the outline-font text of the items `ids` that has no render cache, as KiCad
    /// lays out a text whose cache a change cleared the next time it draws or saves it. A text
    /// with a cache, in the stroke font, in a table, or whose face `fonts` can't find is left
    /// as it is.
    pub fn lay_out_cleared_text(
        &mut self,
        ids: &[ItemId],
        fonts: &dyn FontResolver,
        resolve_text: impl Fn(&Board, &TextPlacement) -> String,
    ) -> RelayoutReport {
        let mut used = FontsUsed::default();
        let mut caches = Vec::new();
        for id in ids {
            let Some(item) = self.item(id) else {
                continue;
            };
            if !text_of(item).is_some_and(needs_layout) {
                continue;
            }
            let owner =
                self.index()
                    .listed_by(id)
                    .iter()
                    .find_map(|owner| match self.item(owner) {
                        Some(BoardItem::Footprint(fp)) => Some(&**fp),
                        _ => None,
                    });
            let Some(placement) = text_placement(item, owner) else {
                continue;
            };
            if let Some(cache) = self.cache_for(&placement, fonts, &resolve_text, &mut used) {
                caches.push((*id, cache));
            }
        }
        self.put_caches(caches, used)
    }

    /// The cache `placement`'s text gets in the font `fonts` finds for it, noted in `used`;
    /// `None` for stroke-font text and a face that can't be found.
    fn cache_for(
        &self,
        placement: &TextPlacement,
        fonts: &dyn FontResolver,
        resolve_text: &impl Fn(&Board, &TextPlacement) -> String,
        used: &mut FontsUsed,
    ) -> Option<RenderCache> {
        let a = &placement.text.attributes;
        if is_stroke_font_name(&a.font_name) {
            return None;
        }
        let font = fonts.resolve(&a.font_name, a.bold, a.italic, &self.embedded_files)?;
        used.note(&a.font_name, a.bold, a.italic, font.name());
        let resolved = resolve_text(self, placement);
        let shown = placement.shown_text(&resolved, font.as_ref());
        Some(placement.layout(&shown, font.as_ref()))
    }

    /// Puts each cache in its item's text.
    fn put_caches(
        &mut self,
        caches: Vec<(ItemId, RenderCache)>,
        used: FontsUsed,
    ) -> RelayoutReport {
        let mut report = RelayoutReport::default();
        for (id, cache) in caches {
            let Some(eda) = self.item_mut(&id).and_then(text_of_mut) else {
                continue;
            };
            eda.render_cache = Some(cache);
            report.laid_out += 1;
            report.items.push(id);
        }
        report.fonts_used = used.into_map();
        report
    }
}

/// The text of a board text, a field, a dimension or a text box: the items whose text a
/// [`TextPlacement`] places.
pub fn text_of(item: &BoardItem) -> Option<&EdaText> {
    match item {
        BoardItem::Text(t) => Some(&t.text),
        BoardItem::Field(f) => Some(&f.text.text),
        BoardItem::Dimension(d) => Some(&d.text.text),
        BoardItem::TextBox(tb) => Some(&tb.text),
        _ => None,
    }
}

/// [`text_of`], to change.
pub fn text_of_mut(item: &mut BoardItem) -> Option<&mut EdaText> {
    match item {
        BoardItem::Text(t) => Some(&mut t.text),
        BoardItem::Field(f) => Some(&mut f.text.text),
        BoardItem::Dimension(d) => Some(&mut d.text.text),
        BoardItem::TextBox(tb) => Some(&mut tb.text),
        _ => None,
    }
}

/// Whether `text` is in an outline font and has no render cache: a change cleared it, as
/// KiCad's setters do, or the text is new.
pub fn needs_layout(text: &EdaText) -> bool {
    !is_stroke_font_name(&text.attributes.font_name) && text.render_cache.is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The font named for a face is the regular style's, whatever order the texts come in, and
    /// otherwise the first of bold, italic and bold italic.
    #[test]
    fn fonts_used_names_the_regular_styles_font() {
        let named = |notes: &[(bool, bool, &str)]| {
            let mut used = FontsUsed::default();
            for (bold, italic, font) in notes {
                used.note("Calibri", *bold, *italic, font);
            }
            used.into_map()["Calibri"].clone()
        };
        let regular = (false, false, "Noto Sans");
        let bold = (true, false, "Noto Sans Bold");
        let italic = (false, true, "Noto Sans Italic");
        let both = (true, true, "Noto Sans Bold Italic");
        assert_eq!(named(&[bold, italic, regular]), "Noto Sans");
        assert_eq!(named(&[regular, bold]), "Noto Sans");
        assert_eq!(named(&[both, italic, bold]), "Noto Sans Bold");
        assert_eq!(named(&[both, italic]), "Noto Sans Italic");
    }
}
