// Ported from KiCad: pcbnew/pcb_painter.cpp (PCB_PAINTER::draw for PCB_TEXT, PCB_FIELD, PCB_TEXTBOX, PCB_TABLE and the text of PCB_DIMENSION_BASE), pcbnew/pcb_textbox.cpp (GetDrawPos, GetCornersInSequence, GetShownText), pcbnew/pcb_tablecell.cpp (GetShownText, GetAddr), pcbnew/pcb_table.cpp (DrawBorders), common/eda_shape.cpp (EDA_SHAPE::GetCornersInSequence), common/eda_text.cpp (GetEffectiveTextPenWidth, GetRenderCache), pcbnew/pcb_text.cpp (GetTextSize, GetTextThickness, GetDrawRotation) @ 2608f6001b
// Deliberate differences: knockout text draws as ordinary strokes, not as the box with the text cut out of it. Underlined and hovered text isn't drawn, and neither is the umbilical line of a selected footprint text. A stored render cache is drawn only when its text is the text shown and its angle is the draw rotation; KiCad would regenerate it from the outline font, which Leadframe doesn't have, so the text is drawn in the stroke font. A polygonal text box draws its outline as a shape and anchors its text at the corners of its bounding box. A text of zero pen width draws as one nanometre. Strokes are single strips with round end caps, joined by miters and cut in two at sharp turns, and cut at four times the board's maximum error. Table borders draw solid.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Drawing text on the scene: text items, footprint fields, text boxes, table cells and
//! dimension text.

use lf_board::eda_text::is_stroke_font_name as is_stroke_font;
use lf_board::{
    BoardItem, EdaText, FillMode, Footprint, HorizAlign, PcbLayerId, ShapeKind, Table, TextBox,
    VertAlign,
};
use lf_geom::{EdaAngle, TransformTrs, Vector2I, ki_round};

use super::{Context, Sink, point, poly_contours};
use crate::layers::RenderLayer;
use lf_board::font;
use lf_board::text_vars::{TextEnv, shown_cell_text, shown_text};

fn env<'a>(ctx: &'a Context) -> TextEnv<'a> {
    TextEnv {
        board: ctx.board,
        variables: ctx.variables,
    }
}

/// `PCB_TEXT::GetTextSize`: the library size scaled by the footprint's scale.
fn scaled_size(lib: Vector2I, t: Option<&TransformTrs>) -> Vector2I {
    match t {
        Some(t) => Vector2I::new(
            ki_round(f64::from(lib.x) * t.scale_x.abs()),
            ki_round(f64::from(lib.y) * t.scale_y.abs()),
        ),
        None => lib,
    }
}

/// `PCB_TEXT::GetTextThickness`.
fn scaled_thickness(lib: i32, t: Option<&TransformTrs>) -> i32 {
    match t {
        Some(t) => ki_round(f64::from(lib) * (t.scale_x.abs() + t.scale_y.abs()) * 0.5),
        None => lib,
    }
}

/// `EDA_ANGLE::IsCardinal`.
fn is_cardinal(angle: EdaAngle) -> bool {
    angle.normalized().0 % 90.0 == 0.0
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
}

/// Records on the sink what a text's source reads outside its owner, so the scene redraws it
/// when that changes.
fn note_variables(sink: &mut Sink, source: &str) {
    if source.contains("${") {
        sink.reads.note(source);
    }
}

/// The hook for text: text items, footprint fields, text boxes and dimension text.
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
            };
            draw_placed(ctx, sink, &placed);
        }
        BoardItem::TextBox(tb) => draw_text_box(ctx, sink, tb, fp, None),
        BoardItem::Table(table) => draw_table(ctx, sink, table, fp),
        _ => {}
    }
}

/// `PCB_PAINTER::draw( const PCB_TEXT* )` after the text is resolved: the cached outline when
/// the text has one that still fits, else the stroke font.
fn draw_placed(ctx: &Context, sink: &mut Sink, p: &Placed) {
    if p.shown.is_empty() {
        return;
    }
    let attrs = &p.text.attributes;
    // The text is placed in the board frame, so the footprint's transform stays out of it.
    let previous = sink.transform.take();

    if !is_stroke_font(&attrs.font_name)
        && let Some(cache) = &p.text.render_cache
        && cache.text == p.shown
        && (cache.angle.normalized().0 - p.angle.normalized().0).abs() < 1e-6
    {
        let layer = RenderLayer::Board(p.layer);
        sink.draw(layer, |m| {
            for glyph in &cache.glyphs {
                m.add_polygons(&poly_contours(glyph, ctx.max_error));
            }
        });
        sink.transform = previous;
        return;
    }

    let pen = p.text.effective_pen_width(p.size, p.thickness).max(1);
    let mut laid = attrs.clone();
    laid.size = p.size;
    laid.stroke_width = pen;
    let lines = font::stroke_polylines(p.shown, &laid, p.pos, p.angle);
    if !lines.is_empty() {
        let width = f64::from(pen);
        // Text is cut finer than other items need: KiCad's GAL also draws stroke text at a
        // reduced fidelity, and a board has far more of it than of anything else.
        let text_error = ctx.max_error.saturating_mul(TEXT_ERROR_FACTOR);
        sink.draw(RenderLayer::Board(p.layer), |m| {
            for line in &lines {
                m.add_stroke(line, width, text_error);
            }
        });
    }
    sink.transform = previous;
}

/// A text box's layout in the board frame.
struct BoxFrame {
    /// `GetCornersInSequence( drawAngle )`.
    corners: Vec<Vector2I>,
    angle: EdaAngle,
}

/// The corners of the box's bounding box, in the sequence `EDA_SHAPE::GetCornersInSequence`
/// gives for the draw angle.
fn corners_in_sequence(tb: &TextBox, t: Option<&TransformTrs>, angle: EdaAngle) -> Vec<Vector2I> {
    let map = |p: Vector2I| t.map_or(p, |t| t.apply(p));
    let pts: Vec<Vector2I> = match tb.shape.kind {
        ShapeKind::Poly => (0..tb.shape.poly.outline_count())
            .flat_map(|i| tb.shape.poly.outline(i).points.iter().copied())
            .map(map)
            .collect(),
        _ => vec![map(tb.shape.start), map(tb.shape.end)],
    };
    let Some(first) = pts.first() else {
        return Vec::new();
    };
    let (mut left, mut right, mut top, mut bottom) = (first.x, first.x, first.y, first.y);
    for p in &pts {
        left = left.min(p.x);
        right = right.max(p.x);
        top = top.min(p.y);
        bottom = bottom.max(p.y);
    }
    let v = Vector2I::new;
    let angle = angle.normalized();
    if is_cardinal(angle) {
        if angle == EdaAngle::ANGLE_90 {
            vec![
                v(left, bottom),
                v(left, top),
                v(right, top),
                v(right, bottom),
            ]
        } else if angle == EdaAngle::ANGLE_180 {
            vec![
                v(right, bottom),
                v(left, bottom),
                v(left, top),
                v(right, top),
            ]
        } else if angle == EdaAngle::ANGLE_270 {
            vec![
                v(right, top),
                v(right, bottom),
                v(left, bottom),
                v(left, top),
            ]
        } else {
            vec![
                v(left, top),
                v(right, top),
                v(right, bottom),
                v(left, bottom),
            ]
        }
    } else {
        // An axis-aligned box turned about its centre.
        let centre = v(
            left.wrapping_add(right.wrapping_sub(left) / 2),
            top.wrapping_add(bottom.wrapping_sub(top) / 2),
        );
        [
            v(left, top),
            v(right, top),
            v(right, bottom),
            v(left, bottom),
        ]
        .map(|p| p.rotate_about(centre, angle))
        .to_vec()
    }
}

fn mid(a: Vector2I, b: Vector2I) -> Vector2I {
    Vector2I::new(a.x.wrapping_add(b.x) / 2, a.y.wrapping_add(b.y) / 2)
}

/// `PCB_TEXTBOX::GetDrawPos`: where the text is anchored in the box.
fn draw_pos(tb: &TextBox, corners: &[Vector2I], angle: EdaAngle) -> Vector2I {
    let [c0, c1, c2, c3] = match corners {
        [a, b, c, d] => [*a, *b, *c, *d],
        _ => return Vector2I::default(),
    };
    let a = &tb.text.attributes;
    let mut h = a.h_align;
    if a.mirrored {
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
struct CellAt {
    row: i32,
    col: i32,
}

fn draw_text_box(
    ctx: &Context,
    sink: &mut Sink,
    tb: &TextBox,
    fp: Option<&Footprint>,
    cell: Option<CellAt>,
) {
    let t = fp.map(|f| &f.transform);
    // `GetTextAngle`: the library angle turned with the footprint.
    let angle = match t {
        Some(t) => (tb.text.attributes.angle + t.rotate).normalized(),
        None => tb.text.attributes.angle,
    };
    let frame = BoxFrame {
        corners: corners_in_sequence(tb, t, angle),
        angle,
    };

    // The border: a text box has one when its stroke says so, a table cell never does.
    if cell.is_none() && tb.border {
        let thickness = tb.shape.stroke.width;
        if tb.shape.kind == ShapeKind::Poly {
            let mut outline = tb.shape.clone();
            outline.fill = FillMode::NoFill;
            super::draw_shape(ctx, sink, &outline, t.copied());
        } else if thickness > 0 && frame.corners.len() == 4 {
            let previous = sink.transform.take();
            let layer = RenderLayer::Board(tb.shape.layer);
            let w = f64::from(thickness);
            sink.draw(layer, |m| {
                for i in 0..4 {
                    let (a, b) = (frame.corners[i], frame.corners[(i + 1) % 4]);
                    m.add_segment(point(a), point(b), w, ctx.max_error);
                }
            });
            sink.transform = previous;
        }
    }

    if !tb.text.visible || frame.corners.len() != 4 {
        return;
    }
    let layer = tb.shape.layer;
    let raw = &tb.text.text;
    note_variables(sink, raw);
    let shown = match &cell {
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
        return;
    }

    let size = scaled_size(tb.text.attributes.size, t);
    let thickness = scaled_thickness(tb.text.attributes.stroke_width, t);

    // `GetShownText` breaks the text to the width of the box less its margins.
    let side = frame.corners[1] - frame.corners[0];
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

    let placed = Placed {
        layer,
        text: &tb.text,
        shown: &wrapped,
        pos: draw_pos(tb, &frame.corners, frame.angle),
        angle: frame.angle,
        size,
        thickness,
    };
    draw_placed(ctx, sink, &placed);
}

/// `PCB_PAINTER::draw( const PCB_TABLE* )`: each cell's text, then the borders.
fn draw_table(ctx: &Context, sink: &mut Sink, table: &Table, fp: Option<&Footprint>) {
    let cols = table.col_count;
    if cols <= 0 {
        return;
    }
    for (i, cell) in table.cells.iter().enumerate() {
        if cell.col_span <= 0 || cell.row_span <= 0 {
            continue;
        }
        let i = i as i32;
        let at = CellAt {
            row: i / cols,
            col: i % cols,
        };
        draw_text_box(ctx, sink, &cell.text_box, fp, Some(at));
    }
    draw_table_borders(ctx, sink, table, fp);
}

/// `PCB_TABLE::DrawBorders`, drawn with each stroke's width.
fn draw_table_borders(ctx: &Context, sink: &mut Sink, table: &Table, fp: Option<&Footprint>) {
    let cols = table.col_count;
    let rows = table.row_count();
    if cols <= 0 || rows <= 0 {
        return;
    }
    let t = fp.map(|f| &f.transform);
    let cell_at = |row: i32, col: i32| table.cells.get((row * cols + col) as usize);
    let Some(first) = cell_at(0, 0) else {
        return;
    };
    let draw_angle = match t {
        Some(t) => (first.text_box.text.attributes.angle + t.rotate).normalized(),
        None => first.text_box.text.attributes.angle,
    };
    let corners = |row: i32, col: i32| {
        cell_at(row, col).map(|c| corners_in_sequence(&c.text_box, t, draw_angle))
    };
    let mut lines: Vec<(Vector2I, Vector2I, i32)> = Vec::new();

    for col in 0..cols - 1 {
        for row in 0..rows {
            let stroke = if row == 0 && table.stroke_header_separator {
                &table.border_stroke
            } else if table.stroke_columns {
                &table.separators_stroke
            } else {
                continue;
            };
            let Some(cell) = cell_at(row, col) else {
                continue;
            };
            if cell.col_span == 0 || col + cell.col_span == cols {
                continue;
            }
            if let Some(c) = corners(row, col).filter(|c| c.len() == 4) {
                lines.push((c[1], c[2], stroke.width));
            }
        }
    }
    for row in 0..rows - 1 {
        let stroke = if row == 0 && table.stroke_header_separator {
            &table.border_stroke
        } else if table.stroke_rows {
            &table.separators_stroke
        } else {
            continue;
        };
        for col in 0..cols {
            let Some(cell) = cell_at(row, col) else {
                continue;
            };
            if cell.row_span == 0 || row + cell.row_span == rows {
                continue;
            }
            if let Some(c) = corners(row, col).filter(|c| c.len() == 4) {
                lines.push((c[2], c[3], stroke.width));
            }
        }
    }
    if table.stroke_external && table.border_stroke.width >= 0 {
        let w = table.border_stroke.width;
        let corner = |row, col, i: usize| corners(row, col).and_then(|c| c.get(i).copied());
        if let (Some(tl), Some(tr), Some(br), Some(bl)) = (
            corner(0, 0, 0),
            corner(0, cols - 1, 1),
            corner(rows - 1, cols - 1, 2),
            corner(rows - 1, 0, 3),
        ) {
            lines.extend([(tl, tr, w), (tr, br, w), (br, bl, w), (bl, tl, w)]);
        }
    }

    let previous = sink.transform.take();
    for (a, b, width) in lines {
        if width > 0 {
            sink.draw(RenderLayer::Board(table.layer), |m| {
                m.add_segment(point(a), point(b), f64::from(width), ctx.max_error)
            });
        }
    }
    sink.transform = previous;
}
