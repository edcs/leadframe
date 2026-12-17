// Ported from KiCad: pcbnew/board_item.cpp (BOARD_ITEM::IsSideSpecific), common/lset.cpp (LSET::SideSpecificMask), pcbnew/pcb_painter.cpp (PCB_PAINTER::draw for PCB_TEXT, PCB_FIELD and the text of PCB_TEXTBOX, PCB_TABLE and PCB_DIMENSION_BASE), pcbnew/pcb_textbox.cpp (GetDrawPos, GetShownText, TransformTextToPolySet's text shape), pcbnew/pcb_tablecell.cpp (GetShownText, GetAddr), common/eda_text.cpp (GetEffectiveTextPenWidth, GetRenderCache), pcbnew/pcb_text.cpp (GetTextSize, GetTextThickness, GetDrawRotation) @ 2608f6001b
// Deliberate differences: a knockout text (not a text box) draws as ordinary strokes, not as the box with the text cut out of it; a knockout text box's text shape is an oval along each stroke, not simplified into one polygon. Underlined and hovered text isn't drawn, and neither is the umbilical line of a selected footprint text. A stored render cache is drawn only when its text is the text shown and its angle is the draw rotation; KiCad would regenerate it from the outline font, which Leadframe doesn't have, so the text is drawn in the stroke font. A text of zero pen width draws as one nanometre. Strokes are single strips with round end caps, joined by miters and cut in two at sharp turns, and cut at four times the board's maximum error. Text box borders, knockouts and table borders are the `table` module's. Text that isn't side-specific goes on a layer of its own with the line it reflects across on a flipped view, where KiCad strokes it again, mirrored at another anchor: the same strokes, but an outline-font text reflects its outline where KiCad strokes it in the stroke font, and a knockout text box's cut-out text stays as it is.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Drawing text on the scene: text items, footprint fields, dimension text, and the text of
//! text boxes and table cells.

use lf_board::eda_text::is_stroke_font_name as is_stroke_font;
use lf_board::{
    BoardItem, EdaText, Footprint, HorizAlign, LayerSet, LayerType, PcbLayerId, Table, TextBox,
    VertAlign,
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
                flip: Flip::Stay,
            };
            draw_placed(ctx, sink, &placed);
        }
        _ => {}
    }
}

/// `PCB_PAINTER::draw( const PCB_TEXT* )` after the text is resolved: the cached outline when
/// the text has one that still fits, else the stroke font. Text that isn't side-specific goes
/// on a layer of its own with the axis it reflects across on a flipped view (see
/// [`FlipAxis`]), where `draw` strokes it mirrored at another anchor.
fn draw_placed(ctx: &Context, sink: &mut Sink, p: &Placed) {
    if p.shown.is_empty() {
        return;
    }
    let attrs = &p.text.attributes;
    // The text is placed in the board frame, so the footprint's transform stays out of it.
    let previous = sink.transform.take();
    let pen = p.text.effective_pen_width(p.size, p.thickness).max(1);
    let layer = if side_specific(ctx, p.layer) {
        RenderLayer::Board(p.layer)
    } else {
        // `m_gal->IsFlippedX() && !IsSideSpecific()`: the anchor on a flipped view.
        let flipped = match p.flip {
            Flip::Shift => {
                let width = p.text.text_box(p.shown, p.pos, p.size, pen, true).size.x;
                let width = match attrs.h_align {
                    HorizAlign::Right => width.wrapping_neg(),
                    HorizAlign::Center => 0,
                    HorizAlign::Left => width,
                };
                let shift = Vector2I::new(width, 0).rotate(p.angle);
                if attrs.mirrored {
                    p.pos - shift
                } else {
                    p.pos + shift
                }
            }
            Flip::At(at) => at,
            Flip::Stay => p.pos,
        };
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
    };

    if !is_stroke_font(&attrs.font_name)
        && let Some(cache) = &p.text.render_cache
        && cache.text == p.shown
        && (cache.angle.normalized().0 - p.angle.normalized().0).abs() < 1e-6
    {
        sink.draw(layer, |m| {
            for glyph in &cache.glyphs {
                m.add_polygons(&poly_contours(glyph, ctx.max_error));
            }
        });
    } else {
        let mut laid = attrs.clone();
        laid.size = p.size;
        laid.stroke_width = pen;
        let lines = font::stroke_polylines(p.shown, &laid, p.pos, p.angle);
        if !lines.is_empty() {
            let width = f64::from(pen);
            // Text is cut finer than other items need: KiCad's GAL also draws stroke text at
            // a reduced fidelity, and a board has far more of it than of anything else.
            let text_error = ctx.max_error.saturating_mul(TEXT_ERROR_FACTOR);
            sink.draw(layer, |m| {
                for line in &lines {
                    m.add_stroke(line, width, text_error);
                }
            });
        }
    }
    sink.flip = None;
    sink.transform = previous;
}

fn mid(a: Vector2I, b: Vector2I) -> Vector2I {
    Vector2I::new(a.x.wrapping_add(b.x) / 2, a.y.wrapping_add(b.y) / 2)
}

/// `PCB_TEXTBOX::GetDrawPos( aIsFlipped )`: where the text is anchored in the box, on a view
/// flipped or not.
fn draw_pos(tb: &TextBox, corners: &[Vector2I], angle: EdaAngle, flipped: bool) -> Vector2I {
    let [c0, c1, c2, c3] = match corners {
        [a, b, c, d] => [*a, *b, *c, *d],
        _ => return Vector2I::default(),
    };
    let a = &tb.text.attributes;
    let mut h = a.h_align;
    if a.mirrored != flipped {
        h = match h {
            HorizAlign::Left => HorizAlign::Right,
            HorizAlign::Center => HorizAlign::Center,
            HorizAlign::Right => HorizAlign::Left,
        };
    }
    let v = a.v_align;
    let centre = Vector2I::new(
        c0.x.wrapping_add(c1.x)
            .wrapping_add(c2.x)
            .wrapping_add(c3.x)
            / 4,
        c0.y.wrapping_add(c1.y)
            .wrapping_add(c2.y)
            .wrapping_add(c3.y)
            / 4,
    );
    let anchor = match (h, v) {
        (HorizAlign::Left, VertAlign::Top) => c0,
        (HorizAlign::Center, VertAlign::Top) => mid(c0, c1),
        (HorizAlign::Right, VertAlign::Top) => c1,
        (HorizAlign::Left, VertAlign::Center) => mid(c0, c3),
        (HorizAlign::Center, VertAlign::Center) => centre,
        (HorizAlign::Right, VertAlign::Center) => mid(c1, c2),
        (HorizAlign::Left, VertAlign::Bottom) => c3,
        (HorizAlign::Center, VertAlign::Bottom) => mid(c3, c2),
        (HorizAlign::Right, VertAlign::Bottom) => c2,
    };
    // Margins are left, top, right, bottom.
    let m = &tb.margins;
    let mut offset = Vector2I::default();
    match h {
        HorizAlign::Left => offset.x = m[0],
        HorizAlign::Right => offset.x = m[2].wrapping_neg(),
        HorizAlign::Center => {}
    }
    match v {
        VertAlign::Top => offset.y = m[1],
        VertAlign::Bottom => offset.y = m[3].wrapping_neg(),
        VertAlign::Center => {}
    }
    anchor + offset.rotate(angle)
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
        flip: Flip::At(text.flipped_pos),
    };
    draw_placed(ctx, sink, &placed);
}

/// `TransformTextToPolySet`'s text shape, for a knockout: the rings the text covers, and the
/// holes inside them (an outline glyph's counters), in the board frame. Stroke text is an oval
/// along each stroke, at the text's pen width.
pub(super) fn knockout_cuts(
    ctx: &Context,
    tb: &TextBox,
    text: &BoxText,
) -> (Vec<Vec<Point>>, Vec<Vec<Point>>) {
    let attrs = &tb.text.attributes;
    let (mut cuts, mut keeps) = (Vec::new(), Vec::new());
    if !is_stroke_font(&attrs.font_name)
        && let Some(cache) = &tb.text.render_cache
        && cache.text == text.shown
        && (cache.angle.normalized().0 - text.angle.normalized().0).abs() < 1e-6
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
    let pen = tb
        .text
        .effective_pen_width(text.size, text.thickness)
        .max(1);
    let mut laid = attrs.clone();
    laid.size = text.size;
    laid.stroke_width = pen;
    for line in font::stroke_polylines(&text.shown, &laid, text.pos, text.angle) {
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
