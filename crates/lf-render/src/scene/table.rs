// Ported from KiCad: pcbnew/pcb_painter.cpp (PCB_PAINTER::draw( const PCB_TEXTBOX* ) and draw( const PCB_TABLE* ) but their text, drawChartSymbols), pcbnew/pcb_table.cpp (DrawBorders, GetCell), pcbnew/pcb_textbox.cpp (TransformTextToPolySet and TransformShapeToPolygon, for a knockout), common/stroke_params.cpp (STROKE_PARAMS::Stroke, for a table's lines) @ 2608f6001b
// Deliberate differences: a knockout box is its corners filled, with the text cut out; KiCad adds the border's ovals to it, which the border drawn over it covers anyway, and turns a polygonal box by its text angle a second time, which isn't done here. The locked shadow and the selection wash aren't drawn.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Drawing text boxes and tables but their text: a text box's border and its knockout, a
//! table's borders and its cells, and a drill chart's symbols.

use lf_board::drill_markers::{MarkerPart, build_marker, curated_shape};
use lf_board::stroke_params::Stroke;
use lf_board::{BoardItem, DrillChart, Footprint, Table, TableCell, TextBox};
use lf_geom::Vector2I;

use super::dashes::Pattern;
use super::text::{self, CellAt};
use super::{Context, Sink, point};
use crate::layers::RenderLayer;

/// `draw( const PCB_TEXTBOX* )`: the border, then the text, or with knockout the box with the
/// text cut out of it.
pub(super) fn draw_text_box(
    ctx: &Context,
    sink: &mut Sink,
    tb: &TextBox,
    fp: Option<&Footprint>,
    cell: Option<&CellAt>,
) {
    let t = fp.map(|f| &f.transform);
    // The box is placed in the board frame, so the footprint's transform stays out of it.
    let previous = sink.transform.take();
    let layer = RenderLayer::Board(tb.shape.layer);
    let corners = tb.corners(t);
    // A table cell never has a border of its own: the table draws them.
    let thickness = tb.shape.stroke.width;
    if cell.is_none() && tb.border && thickness > 0 && corners.len() > 1 {
        let w = f64::from(thickness);
        let plot = &ctx.board.design_settings.plot_params;
        let pattern = Pattern::new(
            tb.shape.stroke.style,
            w,
            plot.dashed_line_dash_ratio,
            plot.dashed_line_gap_ratio,
        );
        let outline: Vec<_> = corners.iter().map(|p| point(*p)).collect();
        sink.draw(layer, |m| match &pattern {
            // `GetPolygonalBoxShape().MakeEffectiveShapes( true )`: each side afresh.
            Some(p) => {
                let mut pieces = Vec::new();
                p.sides(&outline, &mut pieces);
                for (a, b) in pieces {
                    m.add_segment(a, b, w, ctx.max_error);
                }
            }
            None => {
                for i in 0..outline.len() {
                    let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
                    m.add_segment(a, b, w, ctx.max_error);
                }
            }
        });
    }
    let shown = text::box_text(ctx, sink, tb, fp, cell);
    if tb.knockout {
        if corners.len() >= 3 {
            let outer: Vec<_> = corners.iter().map(|p| point(*p)).collect();
            let (cuts, keeps) = match &shown {
                Some(shown) => text::knockout_cuts(ctx, tb, shown),
                None => (Vec::new(), Vec::new()),
            };
            sink.draw(layer, |m| m.add_knockout(&outer, &cuts, &keeps));
        }
    } else if let Some(shown) = &shown {
        text::draw_box_text(ctx, sink, tb, shown);
    }
    sink.transform = previous;
}

/// `PCB_TABLE::GetCell`.
fn cell_at(table: &Table, row: i32, col: i32) -> Option<&TableCell> {
    let cols = table.col_count;
    if row < 0 || col < 0 || col >= cols {
        return None;
    }
    table.cells.get(usize::try_from(row * cols + col).ok()?)
}

/// `draw( const PCB_TABLE* )`: each cell that isn't spanned over, then the borders.
pub(super) fn draw_table(ctx: &Context, sink: &mut Sink, table: &Table, fp: Option<&Footprint>) {
    let cols = table.col_count;
    if table.cells.is_empty() || cols <= 0 {
        return;
    }
    for (i, cell) in table.cells.iter().enumerate() {
        // `draw( const PCB_TEXTBOX* )` skips a cell spanned over in either direction.
        if cell.col_span <= 0 || cell.row_span <= 0 {
            continue;
        }
        let i = i as i32;
        let at = CellAt {
            row: i / cols,
            col: i % cols,
        };
        draw_text_box(ctx, sink, &cell.text_box, fp, Some(&at));
    }
    draw_borders(ctx, sink, table, fp);
}

/// `PCB_TABLE::DrawBorders`, each line drawn as the callback in `draw( const PCB_TABLE* )`
/// draws it (pcb_painter.cpp:3643-3668): in the stroke's style, `STROKE_PARAMS::Stroke` over
/// a `SHAPE_SEGMENT` cutting it into dashes and dots, each piece a `DrawLine` with square
/// ends, the stroke's width. A solid or default style is one `DrawLine`.
fn draw_borders(ctx: &Context, sink: &mut Sink, table: &Table, fp: Option<&Footprint>) {
    let cols = table.col_count;
    let rows = table.row_count();
    if cols <= 0 || rows <= 0 {
        return;
    }
    let t = fp.map(|f| &f.transform);
    let Some(first) = cell_at(table, 0, 0) else {
        return;
    };
    let draw_angle = first.text_box.text_angle(t);
    let corners = |row: i32, col: i32| {
        cell_at(table, row, col).map(|c| c.text_box.corners_in_sequence(t, draw_angle))
    };
    let mut lines: Vec<(Vector2I, Vector2I, &Stroke)> = Vec::new();

    for col in 0..cols - 1 {
        for row in 0..rows {
            let stroke = if row == 0 && table.stroke_header_separator {
                &table.border_stroke
            } else if table.stroke_columns {
                &table.separators_stroke
            } else {
                continue;
            };
            let Some(cell) = cell_at(table, row, col) else {
                continue;
            };
            if cell.col_span == 0 || col + cell.col_span == cols {
                continue;
            }
            if let Some(c) = corners(row, col).filter(|c| c.len() == 4) {
                lines.push((c[1], c[2], stroke));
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
            let Some(cell) = cell_at(table, row, col) else {
                continue;
            };
            if cell.row_span == 0 || row + cell.row_span == rows {
                continue;
            }
            if let Some(c) = corners(row, col).filter(|c| c.len() == 4) {
                lines.push((c[2], c[3], stroke));
            }
        }
    }
    if table.stroke_external && table.border_stroke.width >= 0 {
        let w = &table.border_stroke;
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
    let plot = &ctx.board.design_settings.plot_params;
    sink.draw(RenderLayer::Board(table.layer), |m| {
        for (a, b, stroke) in lines {
            let width = f64::from(stroke.width);
            let pattern = Pattern::new(
                stroke.style,
                width,
                plot.dashed_line_dash_ratio,
                plot.dashed_line_gap_ratio,
            );
            let (a, b) = (point(a), point(b));
            let Some(pattern) = pattern else {
                m.add_line(a, b, width);
                continue;
            };
            let mut pieces = Vec::new();
            pattern.segment(a, b, &mut pieces);
            for (a, b) in pieces {
                // `DrawLine` has problems with lines of no length, so a piece that rounds to
                // one starts a nanometre off (`a+1`).
                if (a.0.round(), a.1.round()) == (b.0.round(), b.1.round()) {
                    m.add_line((a.0 + 1.0, a.1 + 1.0), b, width);
                } else {
                    m.add_line(a, b, width);
                }
            }
        }
    });
    sink.transform = previous;
}

/// The `PCB_DRILL_CHART_T` case of `PCB_PAINTER::Draw`: the symbols, then the table.
pub(super) fn draw_drill_chart(
    ctx: &Context,
    sink: &mut Sink,
    chart: &DrillChart,
    fp: Option<&Footprint>,
) {
    draw_chart_symbols(ctx, sink, chart, fp);
    draw_table(ctx, sink, &chart.table, fp);
}

/// `drawChartSymbols`: each row's mark, from the board's drill symbol profile, in the middle
/// of its cell in the symbol column, fitted to the cell.
fn draw_chart_symbols(ctx: &Context, sink: &mut Sink, chart: &DrillChart, fp: Option<&Footprint>) {
    if chart.symbol_column < 0 || chart.row_shapes.is_empty() {
        return;
    }
    let profile = &ctx.board.design_settings.drill_symbol_profile;
    let width = f64::from(profile.symbol_width);
    let t = fp.map(|f| &f.transform);
    let mut parts = Vec::new();
    for (&row, &shape_index) in &chart.row_shapes {
        let Some(cell) = cell_at(&chart.table, row, chart.symbol_column) else {
            continue;
        };
        let Some([x0, y0, x1, y1]) = cell.text_box.bounding_box(t) else {
            continue;
        };
        let (w, h) = (x1.wrapping_sub(x0), y1.wrapping_sub(y0));
        // `BOX2I::GetCenter`.
        let centre = Vector2I::new(x0.wrapping_add(w / 2), y0.wrapping_add(h / 2));
        // Fitted to the cell, so a tall symbol can't spill into the next row.
        let radius = (profile.symbol_size / 2).min(w.min(h) / 3);
        if radius <= 0 {
            continue;
        }
        let shape = curated_shape(shape_index);
        parts.extend(
            build_marker(centre, radius, shape)
                .into_iter()
                .map(|part| (centre, part)),
        );
    }
    let previous = sink.transform.take();
    sink.draw(RenderLayer::Board(chart.table.layer), |m| {
        for (centre, part) in &parts {
            match part {
                MarkerPart::Segment(a, b) => m.add_line(point(*a), point(*b), width),
                MarkerPart::Polyline(points) => {
                    for pair in points.windows(2) {
                        m.add_line(point(pair[0]), point(pair[1]), width);
                    }
                }
                MarkerPart::Circle(r) => {
                    let r = f64::from(*r);
                    m.add_stroke_ring(point(*centre), r, width, ctx.max_error);
                }
            }
        }
    });
    sink.transform = previous;
}

/// Draws a text box, table or drill chart; any other item draws nothing here.
pub(super) fn draw(ctx: &Context, sink: &mut Sink, item: &BoardItem, fp: Option<&Footprint>) {
    match item {
        BoardItem::TextBox(tb) => draw_text_box(ctx, sink, tb, fp, None),
        BoardItem::Table(table) => draw_table(ctx, sink, table, fp),
        BoardItem::DrillChart(chart) => draw_drill_chart(ctx, sink, chart, fp),
        _ => {}
    }
}
