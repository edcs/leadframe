// Ported from KiCad: pcbnew/pcb_painter.cpp (PCB_PAINTER::draw( const PCB_DIMENSION_BASE* ): the shapes) @ 2608f6001b
// Deliberate differences: the shapes come from `lf_board::pcb_dimension_update::dimension_drawing`, worked out each time the dimension is drawn rather than stored on it. The text is the `text` module's, as stored in the file. A segment draws as a stroke with round ends and a circle as a ring, both of the dimension's line thickness; a thickness of zero draws nothing, where KiCad draws a hairline, and the outline display mode isn't ported. The locked and constraint shadows aren't drawn.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Drawing a dimension: its shapes, then its text.

use lf_board::pcb_dimension_update::{DimShape, dimension_drawing};
use lf_board::{BoardItem, Dimension, Footprint};

use super::{Context, Sink, point, text};
use crate::layers::RenderLayer;

/// `draw( const PCB_DIMENSION_BASE* )`.
pub(super) fn draw_dimension(
    ctx: &Context,
    sink: &mut Sink,
    item: &BoardItem,
    dim: &Dimension,
    fp: Option<&Footprint>,
) {
    let drawing = dimension_drawing(dim, fp.map(|f| &f.transform));
    let width = f64::from(dim.line_thickness);
    // The shapes are in the board frame, so the footprint's transform stays out of them.
    let previous = sink.transform.take();
    sink.draw(RenderLayer::Board(dim.text.layer), |m| {
        for shape in &drawing.shapes {
            match *shape {
                DimShape::Segment { start, end } => {
                    m.add_segment(point(start), point(end), width, ctx.max_error);
                }
                DimShape::Circle { center, radius } => {
                    let r = f64::from(radius);
                    m.add_ring(
                        point(center),
                        r - width / 2.0,
                        r + width / 2.0,
                        ctx.max_error,
                    );
                }
            }
        }
    });
    sink.transform = previous;
    text::draw_text(ctx, sink, item, fp);
}
