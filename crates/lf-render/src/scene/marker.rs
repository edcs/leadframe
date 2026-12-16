// Ported from KiCad: pcbnew/pcb_painter.cpp (PCB_PAINTER::draw( const PCB_POINT* ), draw( const PCB_TARGET* ), draw( const PCB_DRILL_MAP* )), pcbnew/pcb_drill_map.cpp (GetBoardOutlines) @ 2608f6001b
// Deliberate differences: a point draws on its own board layer in that layer's colour, where KiCad draws it on the point layer for that board layer with the cross in the points colour; its lines are a twentieth of its size wide, where KiCad draws them a pixel wide whatever the zoom. A target with a line of zero width draws nothing, where KiCad draws a hairline. A drill map draws its outline only: the marks on each hole (`drawDrillSymbol` on the pads and vias, from the board's drill symbol cache) aren't drawn, because the drill enumeration and symbol assignment aren't ported, and neither are the marks a map draws while it is dragged or its selection box. The board outline comes from `lf_inspect::board_polygon_rings`, cut at the board's maximum error.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Drawing markers: points, targets and drill maps.

use lf_board::{DrillMap, Footprint, Point as PcbPoint, Target};
use lf_geom::Vector2I;
use lf_inspect::board_polygon_rings;

use super::{Context, Sink, point};
use crate::layers::RenderLayer;
use crate::tessellate::Point;

/// How wide a point's lines are, as a fraction of its size: KiCad draws them a pixel wide.
const POINT_LINE_FRACTION: f64 = 1.0 / 20.0;

/// `draw( const PCB_POINT* )`: an X across the point's size, and a ring of a quarter of it.
pub(super) fn draw_point(ctx: &Context, sink: &mut Sink, p: &PcbPoint, fp: Option<&Footprint>) {
    let size = f64::from(p.size) / 2.0;
    let thickness = f64::from(p.size) * POINT_LINE_FRACTION;
    let c = point(p.position(fp.map(|f| &f.transform)));
    // The position is already in the board frame.
    let previous = sink.transform.take();
    sink.draw(RenderLayer::Board(p.layer), |m| {
        m.add_line(
            (c.0 - size, c.1 - size),
            (c.0 + size, c.1 + size),
            thickness,
        );
        m.add_line(
            (c.0 + size, c.1 - size),
            (c.0 - size, c.1 + size),
            thickness,
        );
        let r = size / 2.0;
        m.add_ring(c, r - thickness / 2.0, r + thickness / 2.0, ctx.max_error);
    });
    sink.transform = previous;
}

/// `draw( const PCB_TARGET* )`: a plus (shape 0) with arms of half its size and a circle of a
/// third of it, or an X (any other shape) with arms of two thirds and a circle of a half.
pub(super) fn draw_target(ctx: &Context, sink: &mut Sink, target: &Target) {
    let width = f64::from(target.width);
    let c = point(target.pos);
    let s = f64::from(target.size);
    let (size, radius, turn) = if target.shape != 0 {
        (2.0 * s / 3.0, s / 2.0, std::f64::consts::FRAC_PI_4)
    } else {
        (s / 2.0, s / 3.0, 0.0)
    };
    let (sin, cos) = turn.sin_cos();
    let at = |x: f64, y: f64| -> Point { (c.0 + x * cos - y * sin, c.1 + x * sin + y * cos) };
    let previous = sink.transform.take();
    sink.draw(RenderLayer::Board(target.layer), |m| {
        m.add_line(at(-size, 0.0), at(size, 0.0), width);
        m.add_line(at(0.0, -size), at(0.0, size), width);
        if width > 0.0 {
            m.add_ring(c, radius - width / 2.0, radius + width / 2.0, ctx.max_error);
        }
    });
    sink.transform = previous;
}

/// `draw( const PCB_DRILL_MAP* )`: the board's outline moved by the map's offset, drawn as
/// segment chains of the drill symbol profile's width.
pub(super) fn draw_drill_map(ctx: &Context, sink: &mut Sink, map: &DrillMap) {
    let width = f64::from(
        ctx.board
            .design_settings
            .drill_symbol_profile
            .symbol_width
            .max(1),
    );
    let rings = board_outline_rings(ctx, map.offset);
    let previous = sink.transform.take();
    sink.draw(RenderLayer::Board(map.layer), |m| {
        for ring in &rings {
            m.add_polyline(ring, true, width, ctx.max_error);
        }
    });
    sink.transform = previous;
}

/// `PCB_DRILL_MAP::GetBoardOutlines`: the board polygon's rings moved by `offset`.
fn board_outline_rings(ctx: &Context, offset: Vector2I) -> Vec<Vec<Point>> {
    let (dx, dy) = (f64::from(offset.x), f64::from(offset.y));
    board_polygon_rings(ctx.board, ctx.max_error)
        .into_iter()
        .map(|ring| ring.into_iter().map(|p| (p.0 + dx, p.1 + dy)).collect())
        .collect()
}
