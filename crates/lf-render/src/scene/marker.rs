// Ported from KiCad: pcbnew/pcb_painter.cpp (PCB_PAINTER::draw( const PCB_POINT* ), draw( const PCB_TARGET* ), draw( const PCB_DRILL_MAP* ), drawDrillSymbol, drawDrillMarks), pcbnew/pcb_drill_map.cpp (GetBoardOutlines), pcbnew/pad.cpp and pcbnew/pcb_track.cpp (the drill symbol layers in PAD::ViewGetLayers and PCB_VIA::ViewGetLayers), common/render_settings.cpp (m_outlineWidth) @ 2608f6001b
// Deliberate differences: a point's lines are `m_outlineWidth`, one nanometre, wide, but the GAL's shaders widen a line to at least a pixel and this renderer doesn't, so a point is all but invisible on screen; its colours aren't dimmed with a faded board layer, and the locked shadow isn't drawn. A target with a line of zero width draws nothing, where KiCad draws a hairline. The marks a dragged drill map draws itself, and a map's selection box, aren't drawn. The board outline comes from `lf_inspect::board_polygon_rings`, cut at the board's maximum error. A slot's outline is its oval stroked as a closed polyline with round joins, where the GAL strokes the oval's two sides and two arcs. The drill marks are resolved for the whole board each time the scene draws or updates, rather than kept on the board between edits.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Drawing markers: points, targets, drill maps and the marks holes draw for them.

use std::collections::{BTreeMap, BTreeSet};

use lf_board::design_settings::DrillMarkMode;
use lf_board::drill_markers::{MarkerPart, build_marker, curated_shape};
use lf_board::drill_symbol_assigner::{
    DrillSymbolEntry, drill_maps, resolve_drill_symbols, resolve_drill_symbols_by_item,
};
use lf_board::{
    Board, DrillMap, Footprint, HorizAlign, ItemId, Point as PcbPoint, Target, TextAttributes,
    VertAlign, font,
};
use lf_geom::shape_polygon::transform_oval_to_polygon;
use lf_geom::{EdaAngle, Vector2I};
use lf_inspect::board_polygon_rings;

use super::{Context, Sink, point};
use crate::layers::RenderLayer;
use crate::tessellate::{Mesh, Point};

/// `RENDER_SETTINGS::m_outlineWidth`: the width of a point's lines.
const OUTLINE_WIDTH: f64 = 1.0;

/// The multiple of the board's maximum error that a mark's text is cut to, as for other text.
const TEXT_ERROR_FACTOR: i32 = 4;

/// `draw( const PCB_POINT* )` on `POINT_LAYER_FOR( layer )`: an X across the point's size in
/// the points colour, then a ring of a quarter of the size in the board layer's colour.
pub(super) fn draw_point(ctx: &Context, sink: &mut Sink, p: &PcbPoint, fp: Option<&Footprint>) {
    let size = f64::from(p.size) / 2.0;
    let c = point(p.position(fp.map(|f| &f.transform)));
    // The position is already in the board frame.
    let previous = sink.transform.take();
    sink.draw(RenderLayer::Point(p.layer), |m| {
        m.add_line(
            (c.0 - size, c.1 - size),
            (c.0 + size, c.1 + size),
            OUTLINE_WIDTH,
        );
        m.add_line(
            (c.0 + size, c.1 - size),
            (c.0 - size, c.1 + size),
            OUTLINE_WIDTH,
        );
    });
    sink.draw(RenderLayer::PointRing(p.layer), |m| {
        let r = size / 2.0;
        m.add_ring(
            c,
            r - OUTLINE_WIDTH / 2.0,
            r + OUTLINE_WIDTH / 2.0,
            ctx.max_error,
        );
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
/// segment chains of the drill symbol profile's width. The holes draw the marks.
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

/// What the holes draw for the board's drill maps: the maps, the profile's line width and
/// each hole's marks (`BOARD::DrillSymbolCache()->m_ByItem`). Empty on a board without maps,
/// where nothing is resolved.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct DrillMarks {
    /// The drill maps, in board order.
    maps: Vec<DrillMap>,
    symbol_width: i32,
    by_item: BTreeMap<ItemId, Vec<DrillSymbolEntry>>,
}

impl DrillMarks {
    pub(super) fn of(board: &Board) -> DrillMarks {
        let maps: Vec<DrillMap> = drill_maps(board).map(|(_, m)| m.clone()).collect();
        if maps.is_empty() {
            return DrillMarks::default();
        }
        DrillMarks {
            maps,
            symbol_width: board.design_settings.drill_symbol_profile.symbol_width,
            by_item: resolve_drill_symbols_by_item(board, &resolve_drill_symbols(board)),
        }
    }

    /// The holes whose marks differ from `other`'s: every hole when the maps or the width
    /// changed, else those whose entries did.
    pub(super) fn changed(&self, other: &DrillMarks) -> BTreeSet<ItemId> {
        let keys = self.by_item.keys().chain(other.by_item.keys());
        if self.maps != other.maps || self.symbol_width != other.symbol_width {
            return keys.copied().collect();
        }
        keys.filter(|id| self.by_item.get(id) != other.by_item.get(id))
            .copied()
            .collect()
    }
}

/// `drawDrillSymbol`: a pad's or via's marks on the drill symbol layer of each map, from the
/// board's resolved marks.
pub(super) fn draw_drill_symbols(ctx: &Context, sink: &mut Sink, hole: &ItemId) {
    let Some(entries) = ctx.drill.by_item.get(hole) else {
        return;
    };
    // The marks are placed in the board frame.
    let previous = sink.transform.take();
    for map in &ctx.drill.maps {
        sink.draw(RenderLayer::DrillSymbol(map.layer), |m| {
            draw_drill_marks(ctx, m, map, entries)
        });
    }
    sink.transform = previous;
}

/// `drawDrillMarks`: each entry's mark that `map` covers, moved by the map's offset.
fn draw_drill_marks(ctx: &Context, m: &mut Mesh, map: &DrillMap, entries: &[DrillSymbolEntry]) {
    let width = f64::from(ctx.drill.symbol_width);
    let symbol_size = map.symbol_size;
    let radius = symbol_size / 2;
    for entry in entries {
        if !map.all_spans && entry.span != map.span {
            continue;
        }
        // The mark is displaced from the hole it reports.
        let pos = entry.position + map.offset;
        let p = point(pos);
        if entry.symbol.mark_mode == DrillMarkMode::Shape {
            let shape = curated_shape(entry.symbol.shape_index);
            for part in build_marker(pos, radius, shape) {
                match part {
                    MarkerPart::Segment(a, b) => m.add_line(point(a), point(b), width),
                    MarkerPart::Polyline(points) => {
                        for pair in points.windows(2) {
                            m.add_line(point(pair[0]), point(pair[1]), width);
                        }
                    }
                    MarkerPart::Circle(r) => {
                        let r = f64::from(r);
                        m.add_ring(p, r - width / 2.0, r + width / 2.0, ctx.max_error);
                    }
                }
            }
        } else {
            // The hole's own diameter, not the glyph size.
            let text = if entry.symbol.mark_mode == DrillMarkMode::Letter {
                entry.symbol.letter.clone()
            } else {
                format!("{:.2}", f64::from(entry.diameter) / 1e6)
            };
            let attrs = TextAttributes {
                size: Vector2I::new(symbol_size, symbol_size),
                stroke_width: ctx.drill.symbol_width,
                h_align: HorizAlign::Center,
                v_align: VertAlign::Center,
                ..TextAttributes::default()
            };
            let text_error = ctx.max_error.saturating_mul(TEXT_ERROR_FACTOR);
            for line in font::stroke_polylines(&text, &attrs, pos, EdaAngle::ANGLE_0) {
                m.add_stroke(&line, width, text_error);
            }
        }
        if map.guide_cross {
            let reach = f64::from(symbol_size);
            m.add_line((p.0 - reach, p.1), (p.0 + reach, p.1), width);
            m.add_line((p.0, p.1 - reach), (p.0, p.1 + reach), width);
        }
        // A slot's true extent is outlined as well as marked.
        if map.outline_slots && entry.is_slot {
            let mut size = entry.size_xy;
            let mut orientation = entry.orientation;
            if size.x > size.y {
                std::mem::swap(&mut size.x, &mut size.y);
                orientation = orientation + EdaAngle(90.0);
            }
            let half = (size.y - size.x) / 2;
            let start = Vector2I::new(0, half).rotate(orientation);
            let end = Vector2I::new(0, -half).rotate(orientation);
            // `DrawSegment` with fill off strokes the oval's outline.
            let oval = transform_oval_to_polygon(pos + start, pos + end, size.x, ctx.max_error, 0);
            let ring: Vec<Point> = oval.into_iter().map(point).collect();
            m.add_polyline(&ring, true, width, ctx.max_error);
        }
    }
}
