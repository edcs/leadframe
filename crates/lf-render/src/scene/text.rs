// Ported from KiCad: pcbnew/board_item.cpp (BOARD_ITEM::IsSideSpecific), common/lset.cpp (LSET::SideSpecificMask), pcbnew/pcb_painter.cpp (PCB_PAINTER::draw for PCB_TEXT, PCB_FIELD and the text of PCB_TEXTBOX, PCB_TABLE and PCB_DIMENSION_BASE, and strokeText: lines 3294-3320, 3377-3489, 3586-3626 and 4078-4103), common/font/font.cpp (FONT::GetFont's fallback to the stroke font), pcbnew/pcb_textbox.cpp (GetDrawPos, GetShownText, TransformTextToPolySet's text shape), pcbnew/pcb_tablecell.cpp (GetShownText, GetAddr), common/eda_text.cpp (GetEffectiveTextPenWidth, GetRenderCache), pcbnew/pcb_text.cpp (GetTextSize, GetTextThickness, GetDrawRotation) @ 2608f6001b
// Deliberate differences: a knockout's text shape, a text's or a text box's, is an oval along each stroke, not simplified into one polygon, and a knockout text's box is worked out on each draw rather than cached. Underlined and hovered text isn't drawn, and neither is the umbilical line of a selected footprint text. A stored render cache is drawn only when its text is the text shown and its angle is the draw rotation; KiCad would regenerate it from the outline font, which Leadframe doesn't have, so the text is drawn in the stroke font. A text of zero pen width draws as one nanometre. Strokes are single strips with round end caps, joined by miters and cut in two at sharp turns, and cut at four times the board's maximum error. Text box borders, knockouts and table borders are the `table` module's. Stroke-font text that isn't side-specific goes on a layer of its own with the line it reflects across on a flipped view, where KiCad strokes it again, mirrored at another anchor: the same strokes. Outline-font text that isn't side-specific is drawn twice, its glyphs for the front view and its restroke for the back one; KiCad's restroke is in the text's own font and its anchor is moved by the width in that font, which Leadframe doesn't have, so both are the stroke font's, as KiCad's are when it can't load the font.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Drawing text on the scene: text items, footprint fields, dimension text, and the text of
//! text boxes and table cells.

use lf_board::eda_text::is_stroke_font_name as is_stroke_font;
use lf_board::{
    BoardItem, EdaText, Footprint, HorizAlign, LayerSet, LayerType, PcbLayerId, Table, TextBox,
};
use lf_geom::flatten::chain_points;
use lf_geom::shape_polygon::transform_oval_to_polygon;
use lf_geom::{EdaAngle, Vector2I, ki_round};

use super::{Context, FlipAxis, Sink, point, poly_contours};
use crate::layers::RenderLayer;
use crate::tessellate::Point;
use lf_board::font;
use lf_board::pcb_text::{scaled_size, scaled_thickness};
use lf_board::text_vars::{TextEnv, shown_cell_text, shown_text};

fn env<'a>(ctx: &'a Context) -> TextEnv<'a> {
    TextEnv {
        board: ctx.board,
        variables: ctx.variables,
    }
}

/// The multiple of the board's maximum error that text caps are cut to.
const TEXT_ERROR_FACTOR: i32 = 4;

/// A text ready to draw: where it is on the board, and how big.
struct Placed<'a> {
    layer: PcbLayerId,
    text: &'a EdaText,
    /// The text as shown: variables resolved.
    shown: &'a str,
    pos: Vector2I,
    angle: EdaAngle,
    size: Vector2I,
    thickness: i32,
    /// `IsKnockout`: drawn as the box round the text with the text cut out.
    knockout: bool,
    /// Where it goes when drawn to read on a flipped view.
    flip: Flip,
}

/// Where `draw` puts text that isn't side-specific when the view is flipped, and it toggles
/// the text's mirroring to keep it readable.
#[derive(Clone, Copy)]
enum Flip {
    /// `draw( const PCB_TEXT* )`: moved along the text by its width, so it covers the same
    /// place.
    Shift,
    /// `draw( const PCB_TEXTBOX* )`: at `GetDrawPos( true )`.
    At(Vector2I),
    /// `draw( const PCB_DIMENSION_BASE* )`: where it is.
    Stay,
}

/// `BOARD_ITEM::IsSideSpecific` for an item on `layer` alone: on a copper or technical layer
/// of either side, or on a user layer given a side.
fn side_specific(ctx: &Context, layer: PcbLayerId) -> bool {
    LayerSet::side_specific_mask().contains(layer)
        || matches!(
            ctx.board.layers.layer_type(layer),
            LayerType::Front | LayerType::Back
        )
}

/// Records on the sink what a text's source reads outside its owner, so the scene redraws it
/// when that changes.
pub(super) fn note_variables(sink: &mut Sink, source: &str) {
    if source.contains("${") {
        sink.reads.note(source);
    }
}

/// The hook for text: text items, footprint fields and dimension text.
pub(super) fn draw_text(ctx: &Context, sink: &mut Sink, item: &BoardItem, fp: Option<&Footprint>) {
    let t = fp.map(|f| &f.transform);
    match item {
        BoardItem::Text(text) => {
            // A hidden field is not drawn; a text follows the same flag.
            if !text.text.visible {
                return;
            }
            note_variables(sink, &text.text.text);
            let shown = shown_text(&env(ctx), &text.text.text, text.layer, fp);
            let angle = match t {
                Some(t) => text.fp_draw_rotation(t),
                None => text.draw_rotation(false),
            };
            let placed = Placed {
                layer: text.layer,
                text: &text.text,
                shown: &shown,
                pos: t.map_or(text.text.pos, |t| text.fp_text_pos(t)),
                angle,
                size: scaled_size(text.text.attributes.size, t),
                thickness: scaled_thickness(text.text.attributes.stroke_width, t),
                knockout: text.knockout,
                flip: Flip::Shift,
            };
            draw_placed(ctx, sink, &placed);
        }
        BoardItem::Field(field) => {
            let text = &field.text;
            if !text.text.visible {
                return;
            }
            note_variables(sink, &text.text.text);
            let shown = shown_text(&env(ctx), &text.text.text, text.layer, fp);
            let angle = match t {
                Some(t) => text.fp_draw_rotation(t),
                None => text.draw_rotation(false),
            };
            let placed = Placed {
                layer: text.layer,
                text: &text.text,
                shown: &shown,
                pos: t.map_or(text.text.pos, |t| text.fp_text_pos(t)),
                angle,
                size: scaled_size(text.text.attributes.size, t),
                thickness: scaled_thickness(text.text.attributes.stroke_width, t),
                knockout: text.knockout,
                flip: Flip::Shift,
            };
            draw_placed(ctx, sink, &placed);
        }
        BoardItem::Dimension(dim) => {
            if !dim.text.text.visible {
                return;
            }
            note_variables(sink, &dim.text.text.text);
            let shown = shown_text(&env(ctx), &dim.text.text.text, dim.text.layer, fp);
            // `PCB_TEXT::GetDrawRotation` on the dimension's own angle.
            let mut angle = dim.text_angle(t);
            if t.is_some() && dim.text.text.attributes.keep_upright {
                while angle.0 > 90.0 {
                    angle = angle - EdaAngle::ANGLE_180;
                }
                while angle.0 <= -90.0 {
                    angle = angle + EdaAngle::ANGLE_180;
                }
            } else {
                angle.normalize();
            }
            let placed = Placed {
                layer: dim.text.layer,
                text: &dim.text.text,
                shown: &shown,
                pos: dim.text_pos(t),
                angle,
                size: scaled_size(dim.text.text.attributes.size, t),
                thickness: scaled_thickness(dim.text.text.attributes.stroke_width, t),
                knockout: false,
                flip: Flip::Stay,
            };
            draw_placed(ctx, sink, &placed);
        }
        _ => {}
    }
}

/// `PCB_PAINTER::draw( const PCB_TEXT* )` after the text is resolved (pcb_painter.cpp
/// 3384-3489).
///
/// - A knockout is its polygon on its board layer (3422-3429), whatever the view.
/// - Text drawn from its cached outline stays on its board layer when it is side-specific or
///   dimension text (4092-4099). Otherwise it goes on [`RenderLayer::FrontViewText`], and
///   its restroke for a flipped view (3437-3462) on [`RenderLayer::BackViewText`].
/// - Text in the stroke font that isn't side-specific goes on
///   [`RenderLayer::SidelessText`] with the axis it reflects across on a flipped view (see
///   [`FlipAxis`]): the stroke font mirrors a text about its anchor, so the restroke is the
///   text reflected.
fn draw_placed(ctx: &Context, sink: &mut Sink, p: &Placed) {
    if p.shown.is_empty() {
        return;
    }
    let attrs = &p.text.attributes;
    // The text is placed in the board frame, so the footprint's transform stays out of it.
    let previous = sink.transform.take();
    let pen = p.text.effective_pen_width(p.size, p.thickness).max(1);
    let board = RenderLayer::Board(p.layer);
    let sideless = !side_specific(ctx, p.layer);

    if p.knockout {
        // `GetKnockoutCache`: `TransformTextToPolySet` with the text cut out of its hull.
        let (cuts, keeps) = text_shape(ctx, p.text, p.shown, (p.pos, p.angle, p.size, p.thickness));
        let margin = knockout_margin(p.size, pen);
        if let Some(hull) = bounding_hull(&cuts, p.pos, p.angle, margin) {
            sink.draw(board, |m| m.add_knockout(&hull, &cuts, &keeps));
        }
    } else if let Some(cache) = drawn_cache(p) {
        let glyphs = |m: &mut crate::tessellate::Mesh| {
            for glyph in &cache.glyphs {
                m.add_polygons(&poly_contours(glyph, ctx.max_error));
            }
        };
        match p.flip {
            Flip::Shift | Flip::At(_) if sideless => {
                sink.draw(RenderLayer::FrontViewText(p.layer), glyphs);
                // `strokeText` in the text's font, which Leadframe doesn't have: the stroke
                // font, as `FONT::GetFont` falls back to when it can't load one.
                let at = flipped_anchor(p, pen);
                let layer = RenderLayer::BackViewText(p.layer);
                stroke(ctx, sink, layer, p, pen, (at, !attrs.mirrored));
            }
            // `DrawGlyph`s, whatever the view.
            _ => sink.draw(board, glyphs),
        }
    } else {
        let layer = if sideless {
            // `m_gal->IsFlippedX() && !IsSideSpecific()`: the anchor on a flipped view.
            let flipped = flipped_anchor(p, pen);
            let dir = Vector2I::new(1_000_000, 0).rotate(p.angle);
            let len = f64::from(dir.x).hypot(f64::from(dir.y));
            sink.flip = Some(FlipAxis {
                at: (
                    (f64::from(p.pos.x) + f64::from(flipped.x)) / 2.0,
                    (f64::from(p.pos.y) + f64::from(flipped.y)) / 2.0,
                ),
                dir: (f64::from(dir.x) / len, f64::from(dir.y) / len),
            });
            RenderLayer::SidelessText(p.layer)
        } else {
            board
        };
        stroke(ctx, sink, layer, p, pen, (p.pos, attrs.mirrored));
    }
    sink.flip = None;
    sink.transform = previous;
}

/// The text's render cache when it is drawn: it is in an outline font, and its text and angle
/// are the ones shown. KiCad would regenerate a stale cache from the outline font, which
/// Leadframe doesn't have, so such a text is drawn in the stroke font.
fn drawn_cache<'a>(p: &Placed<'a>) -> Option<&'a lf_board::RenderCache> {
    let cache = p.text.render_cache.as_ref()?;
    (!is_stroke_font(&p.text.attributes.font_name)
        && cache.text == p.shown
        && (cache.angle.normalized().0 - p.angle.normalized().0).abs() < 1e-6)
        .then_some(cache)
}

/// Where `draw` anchors a text that isn't side-specific on a flipped view (pcb_painter.cpp
/// 3437-3462 for a text, 3607-3611 for a text box's text, 4082-4083 for dimension text).
fn flipped_anchor(p: &Placed, pen: i32) -> Vector2I {
    match p.flip {
        Flip::Shift => {
            // `GetTextBox( ... ).GetWidth()`, measured in the stroke font.
            let width = p.text.text_box(p.shown, p.pos, p.size, pen, true).size.x;
            let width = match p.text.attributes.h_align {
                HorizAlign::Right => width.wrapping_neg(),
                HorizAlign::Center => 0,
                HorizAlign::Left => width,
            };
            let shift = Vector2I::new(width, 0).rotate(p.angle);
            if p.text.attributes.mirrored {
                p.pos - shift
            } else {
                p.pos + shift
            }
        }
        Flip::At(at) => at,
        Flip::Stay => p.pos,
    }
}

/// `strokeText`: the text in the stroke font at `at`, mirrored or not, with pen width `pen`,
/// on `layer`.
fn stroke(
    ctx: &Context,
    sink: &mut Sink,
    layer: RenderLayer,
    p: &Placed,
    pen: i32,
    (at, mirrored): (Vector2I, bool),
) {
    let mut laid = p.text.attributes.clone();
    laid.size = p.size;
    laid.stroke_width = pen;
    laid.mirrored = mirrored;
    let lines = if ctx.options.as_plotted {
        font::draw_polylines(p.shown, &laid, at, p.angle)
    } else {
        font::stroke_polylines(p.shown, &laid, at, p.angle)
    };
    if lines.is_empty() {
        return;
    }
    let width = f64::from(pen);
    // Text is cut finer than other items need: KiCad's GAL also draws stroke text at a reduced
    // fidelity, and a board has far more of it than of anything else.
    let text_error = ctx.max_error.saturating_mul(TEXT_ERROR_FACTOR);
    sink.draw(layer, |m| {
        for line in &lines {
            m.add_stroke(line, width, text_error);
        }
    });
}

/// `PCB_TEXTBOX::GetDrawPos( aIsFlipped )`: where the text is anchored in the box, on a view
/// flipped or not.
fn draw_pos(tb: &TextBox, corners: &[Vector2I], angle: EdaAngle, flipped: bool) -> Vector2I {
    tb.draw_pos_in(corners, angle, flipped)
}

/// What the cell is: its place in its table, for `ROW`, `COL` and `ADDR`.
pub(super) struct CellAt {
    pub(super) row: i32,
    pub(super) col: i32,
}

/// A text box's text as `GetShownText` gives it, wrapped to the box and placed there.
pub(super) struct BoxText {
    shown: String,
    pos: Vector2I,
    /// `GetDrawPos( true )`: where it goes on a flipped view.
    flipped_pos: Vector2I,
    angle: EdaAngle,
    size: Vector2I,
    thickness: i32,
}

/// The text of a text box or table cell, resolved, wrapped and placed; `None` when it is
/// hidden or shows nothing.
pub(super) fn box_text(
    ctx: &Context,
    sink: &mut Sink,
    tb: &TextBox,
    fp: Option<&Footprint>,
    cell: Option<&CellAt>,
) -> Option<BoxText> {
    let t = fp.map(|f| &f.transform);
    let angle = tb.text_angle(t);
    let corners = tb.corners_in_sequence(t, angle);
    if !tb.text.visible || corners.len() != 4 {
        return None;
    }
    let layer = tb.shape.layer;
    let raw = &tb.text.text;
    note_variables(sink, raw);
    let shown = match cell {
        Some(c) => {
            let (row, col) = (c.row, c.col);
            let extra = move |token: &mut String| -> bool {
                match token.as_str() {
                    "ROW" => *token = (row + 1).to_string(),
                    "COL" => *token = (col + 1).to_string(),
                    "ADDR" => *token = Table::cell_addr(row, col),
                    _ => return false,
                }
                true
            };
            shown_cell_text(&env(ctx), raw, layer, fp, &extra)
        }
        None => shown_text(&env(ctx), raw, layer, fp),
    };
    if shown.is_empty() {
        return None;
    }

    let size = scaled_size(tb.text.attributes.size, t);
    let thickness = scaled_thickness(tb.text.attributes.stroke_width, t);

    // `GetShownText` breaks the text to the width of the box less its margins.
    let side = corners[1] - corners[0];
    let mut col_width = f64::from(side.x).hypot(f64::from(side.y)) as i32;
    let horizontal = angle.0 == 0.0 || angle.0 == 180.0;
    let m = &tb.margins;
    col_width = col_width.wrapping_sub(if horizontal {
        m[0].wrapping_add(m[2])
    } else {
        m[1].wrapping_add(m[3])
    });
    let pen = tb.text.effective_pen_width(size, thickness);
    let wrapped = font::linebreak_text(&shown, col_width, size, pen, tb.text.attributes.italic);
    Some(BoxText {
        shown: wrapped,
        pos: draw_pos(tb, &corners, angle, false),
        flipped_pos: draw_pos(tb, &corners, angle, true),
        angle,
        size,
        thickness,
    })
}

/// Draws a text box's text, placed by [`box_text`].
pub(super) fn draw_box_text(ctx: &Context, sink: &mut Sink, tb: &TextBox, text: &BoxText) {
    let placed = Placed {
        layer: tb.shape.layer,
        text: &tb.text,
        shown: &text.shown,
        pos: text.pos,
        angle: text.angle,
        size: text.size,
        thickness: text.thickness,
        knockout: false,
        flip: Flip::At(text.flipped_pos),
    };
    draw_placed(ctx, sink, &placed);
}

/// `TransformTextToPolySet`'s text shape, for a knockout text box: see [`text_shape`].
pub(super) fn knockout_cuts(
    ctx: &Context,
    tb: &TextBox,
    text: &BoxText,
) -> (Vec<Vec<Point>>, Vec<Vec<Point>>) {
    text_shape(
        ctx,
        &tb.text,
        &text.shown,
        (text.pos, text.angle, text.size, text.thickness),
    )
}

/// `TransformTextToPolySet`'s text shape, for a knockout: the rings the text covers, and the
/// holes inside them (an outline glyph's counters), in the board frame. Stroke text is an oval
/// along each stroke, at the text's pen width. `at` is the text's position, angle, size and
/// thickness.
fn text_shape(
    ctx: &Context,
    text: &EdaText,
    shown: &str,
    (pos, angle, size, thickness): (Vector2I, EdaAngle, Vector2I, i32),
) -> (Vec<Vec<Point>>, Vec<Vec<Point>>) {
    let attrs = &text.attributes;
    let (mut cuts, mut keeps) = (Vec::new(), Vec::new());
    if !is_stroke_font(&attrs.font_name)
        && let Some(cache) = &text.render_cache
        && cache.text == shown
        && (cache.angle.normalized().0 - angle.normalized().0).abs() < 1e-6
    {
        for glyph in &cache.glyphs {
            for poly in &glyph.polys {
                for (i, chain) in poly.iter().enumerate() {
                    let ring = chain_points(chain, ctx.max_error);
                    if i == 0 {
                        cuts.push(ring);
                    } else {
                        keeps.push(ring);
                    }
                }
            }
        }
        return (cuts, keeps);
    }
    let pen = text.effective_pen_width(size, thickness).max(1);
    let mut laid = attrs.clone();
    laid.size = size;
    // `TransformTextToPolySet` calls `FONT::Draw` itself, without the view's anchor shift,
    // and with the text's own attributes: its layout takes the stored thickness, not the pen.
    laid.stroke_width = thickness;
    for line in font::draw_polylines(shown, &laid, pos, angle) {
        let at = |p: &Point| Vector2I::new(ki_round(p.0), ki_round(p.1));
        let ovals: Vec<(Vector2I, Vector2I)> = match line.as_slice() {
            [p] => vec![(at(p), at(p))],
            _ => line.windows(2).map(|w| (at(&w[0]), at(&w[1]))).collect(),
        };
        for (a, b) in ovals {
            let ring = transform_oval_to_polygon(a, b, pen, ctx.max_error, 0);
            cuts.push(ring.into_iter().map(point).collect());
        }
    }
    (cuts, keeps)
}

/// `GetKnockoutTextMargin`.
fn knockout_margin(size: Vector2I, thickness: i32) -> f64 {
    f64::from(ki_round(f64::from(thickness) / 2.0).max(ki_round(f64::from(size.y) / 9.0)))
}

/// `PCB_TEXT::buildBoundingHull`: the box round the text's shape, turned back by the text's
/// angle about its position, grown by `margin`, and turned again: its corners. `None` when the
/// text has no shape.
fn bounding_hull(
    rings: &[Vec<Point>],
    pos: Vector2I,
    angle: EdaAngle,
    margin: f64,
) -> Option<Vec<Point>> {
    let (cx, cy) = (f64::from(pos.x), f64::from(pos.y));
    let turn = |(x, y): Point, a: EdaAngle| -> Point {
        // `VECTOR2I::Rotate`, about the text's position.
        let (s, c) = (a.sin(), a.cos());
        let (dx, dy) = (x - cx, y - cy);
        (cx + dy * s + dx * c, cy + dy * c - dx * s)
    };
    let back = EdaAngle(-angle.0);
    let mut bbox: Option<[f64; 4]> = None;
    for p in rings.iter().flatten() {
        let (x, y) = turn(*p, back);
        let b = bbox.get_or_insert([x, y, x, y]);
        *b = [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)];
    }
    let [x0, y0, x1, y1] = bbox?;
    let (x0, y0, x1, y1) = (x0 - margin, y0 - margin, x1 + margin, y1 + margin);
    Some(
        [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
            .into_iter()
            .map(|p| turn(p, angle))
            .collect(),
    )
}
