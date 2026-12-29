// Ported from KiCad: common/eda_text.cpp (GetRenderCache), pcbnew/pcb_text.cpp (GetDrawPos, GetDrawRotation, GetShownText), pcbnew/pcb_field.cpp (GetShownText), pcbnew/pcb_dimension.cpp (GetDrawRotation of the dimension's text), pcbnew/pcb_textbox.cpp (GetShownText, GetDrawPos, GetDrawRotation), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parsePCB_TEXT, parseFOOTPRINT: the caches cleared as a board loads), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (formatRenderCache) @ e3efa3e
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

/// What [`Board::relayout_outline_text`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RelayoutReport {
    /// How many texts were laid out.
    pub laid_out: usize,
    /// Each face a text asked for, and the font it was laid out in.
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
        let mut report = RelayoutReport::default();
        let mut caches = Vec::new();
        {
            let owners = footprint_owners(self);
            for (id, item) in self.items() {
                let Some(placement) = text_placement(item, owners.get(id).copied()) else {
                    continue;
                };
                let a = &placement.text.attributes;
                if is_stroke_font_name(&a.font_name) {
                    continue;
                }
                let Some(font) =
                    fonts.resolve(&a.font_name, a.bold, a.italic, &self.embedded_files)
                else {
                    continue;
                };
                report
                    .fonts_used
                    .insert(a.font_name.clone(), font.name().to_string());
                let resolved = resolve_text(self, &placement);
                let shown = placement.shown_text(&resolved, font.as_ref());
                caches.push((*id, placement.layout(&shown, font.as_ref())));
            }
        }
        for (id, cache) in caches {
            let Some(item) = self.item_mut(&id) else {
                continue;
            };
            let eda = match item {
                BoardItem::Text(t) => &mut t.text,
                BoardItem::Field(f) => &mut f.text.text,
                BoardItem::Dimension(d) => &mut d.text.text,
                BoardItem::TextBox(tb) => &mut tb.text,
                _ => continue,
            };
            eda.render_cache = Some(cache);
            report.laid_out += 1;
            report.items.push(id);
        }
        report
    }
}
