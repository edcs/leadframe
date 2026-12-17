// Ported from KiCad: pcbnew/pad.cpp (PAD::GetBoundingBox, PAD::BuildEffectiveShapes), pcbnew/pcb_track.cpp (PCB_TRACK::GetBoundingBox, PCB_VIA::GetBoundingBox, PCB_VIA::IsGhostLayer), pcbnew/pcb_shape.cpp (PCB_SHAPE::GetBoundingBox), common/eda_shape.cpp (EDA_SHAPE::getBoundingBox, computeArcBBox, GetLineEndingsBoundingBox) @ 2608f6001b
// Deliberate differences: edges are worked in 64 bits, and one past the coordinate range stops at its end, where the C++ wraps or clamps its size. A polygon with no outline has no box, where KiCad gives an empty one at the origin.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The box of each item that can be connected, as connectivity indexes it.

use lf_geom::{BezierPoly, Box2I, EdaAngle, Seg, Shape, Vector2I, polyline_of};

use crate::Shape as PcbShape;
use crate::effective_shape::{
    arc_center, arc_effective_shape, calc_arc_angles, ellipse_of, pad_flashed_shape, radius,
};
use crate::pad_shape::{effective_hole_segment, is_round_drill};
use crate::padstack::PadstackMode;
use crate::shape_line_endings::line_endings_bounding_box;
use crate::{Board, BoardItem, Footprint, Pad, PcbLayerId, ShapeKind, Track, Via, ViaType};

/// Left, top, right and bottom.
#[derive(Clone, Copy)]
struct Edges(i64, i64, i64, i64);

impl Edges {
    fn point(p: Vector2I) -> Edges {
        let (x, y) = (i64::from(p.x), i64::from(p.y));
        Edges(x, y, x, y)
    }

    fn of(b: &Box2I) -> Edges {
        let (x, y) = (i64::from(b.origin.x), i64::from(b.origin.y));
        Edges(x, y, x + i64::from(b.size.x), y + i64::from(b.size.y))
    }

    fn merge(self, o: Edges) -> Edges {
        Edges(
            self.0.min(o.0),
            self.1.min(o.1),
            self.2.max(o.2),
            self.3.max(o.3),
        )
    }

    fn inflate(self, by: i64) -> Edges {
        Edges(self.0 - by, self.1 - by, self.2 + by, self.3 + by)
    }

    fn of_points(points: impl IntoIterator<Item = Vector2I>) -> Option<Edges> {
        points.into_iter().map(Edges::point).reduce(Edges::merge)
    }

    fn into_box(self) -> Box2I {
        let c = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX));
        let (x0, y0, x1, y1) = (c(self.0), c(self.1), c(self.2), c(self.3));
        Box2I::new(
            Vector2I::new(x0 as i32, y0 as i32),
            Vector2I::new(c(x1 - x0) as i32, c(y1 - y0) as i32),
        )
    }
}

/// `GetBoundingBox()` of a pad, track, arc, via or shape; `None` for anything else, and for a
/// polygon with no outline. `fp` is a pad's footprint. A size of `i32::MAX` has no end.
pub fn bounding_box(board: &Board, item: &BoardItem, fp: Option<&Footprint>) -> Option<Box2I> {
    let max_error = board.design_settings.legacy.max_error;
    let edges = match item {
        BoardItem::Pad(pad) => pad_box(pad, fp, max_error),
        BoardItem::Track(t) => track_box(t, Edges::point(t.start).merge(Edges::point(t.end))),
        BoardItem::Arc(a) => {
            // The arc's box has its width in it already, so this comes out wider than it needs.
            let t = &a.track;
            let shape = arc_effective_shape(t.start, a.mid, t.end, t.width);
            track_box(t, Edges::of(&shape.bbox()?))
        }
        BoardItem::Via(via) => via_box(board, via),
        BoardItem::Shape(s) => shape_box(s, max_error)?,
        _ => return None,
    };
    Some(edges.into_box())
}

/// `PCB_TRACK::GetBoundingBox` round the box of its line.
fn track_box(track: &Track, line: Edges) -> Edges {
    let e = line.inflate((i64::from(track.width) + 1) / 2);
    Edges(e.0, e.1, e.2 + 1, e.3 + 1)
}

/// `PCB_VIA::GetBoundingBox`.
fn via_box(board: &Board, via: &Via) -> Edges {
    let diameter = via
        .padstack
        .unique_layers()
        .into_iter()
        .filter(|layer| !is_ghost_layer(board, via, *layer))
        .map(|layer| via.width(layer))
        .fold(via.padstack.max_hole_size().max(0), i32::max);
    let e = Edges::point(via.position).inflate((i64::from(diameter) + 1) / 2);
    Edges(e.0, e.1, e.2 + 1, e.3 + 1)
}

/// `PCB_VIA::IsGhostLayer`: a layer the padstack describes and the via doesn't reach.
pub(crate) fn is_ghost_layer(board: &Board, via: &Via, layer: PcbLayerId) -> bool {
    if via.via_type == ViaType::Through || via.padstack.mode() != PadstackMode::FrontInnerBack {
        return false;
    }
    let drill = &via.padstack.drill;
    match layer {
        PcbLayerId::F_CU => drill.start != PcbLayerId::F_CU,
        PcbLayerId::B_CU => drill.end != PcbLayerId::B_CU,
        _ => board.layers.copper_layer_count() == 2,
    }
}

/// `PAD::GetBoundingBox`: the pad's shape on each layer its padstack describes, its hole, and
/// for a round one its widest machining.
fn pad_box(pad: &Pad, fp: Option<&Footprint>, max_error: i32) -> Edges {
    let transform = fp.map(|f| &f.transform);
    let (a, b, width) = effective_hole_segment(pad, transform);
    let hole = Shape::Segment {
        seg: Seg::new(a, b),
        width,
    };
    let pos = pad.position(transform);
    let shapes = pad
        .padstack
        .unique_layers()
        .into_iter()
        .map(|layer| pad_flashed_shape(pad, transform, layer, max_error));
    let mut edges = shapes
        .chain([hole])
        .filter_map(|s| s.bbox())
        .map(|b| Edges::of(&b))
        .fold(Edges::point(pos), Edges::merge);
    if is_round_drill(pad, transform) {
        let size = pad.padstack.max_hole_size().max(0);
        let half = Vector2I::new(size, size).div_round(2.0);
        edges = edges.merge(Edges::of(&Box2I::new(
            pos - half,
            Vector2I::new(size, size),
        )));
    }
    edges
}

/// `PCB_SHAPE::GetBoundingBox`.
fn shape_box(s: &PcbShape, max_error: i32) -> Option<Edges> {
    let body = match s.kind {
        ShapeKind::Rectangle | ShapeKind::Segment => {
            Edges::point(s.start).merge(Edges::point(s.end))
        }
        ShapeKind::Circle => Edges::point(s.start).inflate(i64::from(radius(s))),
        ShapeKind::Arc => arc_box(s),
        ShapeKind::Ellipse | ShapeKind::EllipseArc => Edges::of(&ellipse_of(s).bbox()),
        ShapeKind::Poly => Edges::of_points(
            (0..s.poly.outline_count()).flat_map(|i| polyline_of(s.poly.outline(i)).points),
        )?,
        ShapeKind::Bezier => Edges::of_points(
            BezierPoly::cubic(s.start, s.bezier_c1, s.bezier_c2, s.end).get_poly(max_error),
        )?,
    };
    let width = s.width(None);
    let body = body.inflate(i64::from(width / 2));
    Some(match line_endings_bounding_box(s, width, max_error) {
        Some(endings) => body.merge(Edges::of(&endings)),
        None => body,
    })
}

/// `EDA_SHAPE::computeArcBBox`: the ends, each axis point the arc crosses, and the centre of a
/// filled one.
fn arc_box(s: &PcbShape) -> Edges {
    let mut edges = Edges::point(s.start).merge(Edges::point(s.end));
    let center = arc_center(s);
    if s.is_any_fill() {
        edges = edges.merge(Edges::point(center));
    }
    let r = radius(s);
    let (t1, t2) = calc_arc_angles(s);
    let (t1, t2) = (t1.normalized(), t2.normalized());
    for (angle, offset) in [
        (0.0, Vector2I::new(r, 0)),
        (90.0, Vector2I::new(0, r)),
        (180.0, Vector2I::new(-r, 0)),
        (270.0, Vector2I::new(0, -r)),
    ] {
        let angle = EdaAngle(angle);
        let crosses = if t2 > t1 {
            t1 < angle && t2 > angle
        } else {
            t1 < angle || t2 > angle
        };
        if crosses {
            edges = edges.merge(Edges::point(center + offset));
        }
    }
    edges
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::Header;
    use crate::stroke_params::LineEndingStyle;
    use crate::{FillMode, PadAttrib, PostMachiningMode};

    fn v(x: i32, y: i32) -> Vector2I {
        Vector2I::new(x, y)
    }

    fn edges(item: BoardItem) -> (i32, i32, i32, i32) {
        let board = Board::new(Header {
            version: 20_260_206,
            generator: "test".to_string(),
            generator_version: None,
        });
        let b = bounding_box(&board, &item, None).expect("a box");
        (b.origin.x, b.origin.y, b.right(), b.bottom())
    }

    fn shape(change: impl FnOnce(&mut PcbShape)) -> (i32, i32, i32, i32) {
        let mut s = PcbShape {
            layer: PcbLayerId::F_CU,
            ..PcbShape::default()
        };
        s.stroke.width = 0;
        change(&mut s);
        edges(BoardItem::Shape(Box::new(s)))
    }

    #[test]
    fn a_tracks_box_rounds_its_radius_up_and_adds_one() {
        let track = Track {
            start: v(0, 0),
            end: v(100, 50),
            width: 11,
            ..Track::default()
        };
        assert_eq!(edges(BoardItem::Track(track)), (-6, -6, 107, 57));
    }

    #[test]
    fn a_vias_box_takes_in_its_machined_hole() {
        let mut via = Via::default();
        via.set_width(PcbLayerId::F_CU, 600);
        via.set_drill(300);
        assert_eq!(
            edges(BoardItem::Via(Box::new(via.clone()))),
            (-300, -300, 301, 301)
        );
        via.padstack.front_post_machining.size = 800;
        assert_eq!(edges(BoardItem::Via(Box::new(via.clone()))).0, -300);
        via.padstack.front_post_machining.mode = Some(PostMachiningMode::Counterbore);
        assert_eq!(edges(BoardItem::Via(Box::new(via))).0, -400);
    }

    #[test]
    fn a_pads_box_takes_in_its_hole_and_machining() {
        let mut pad = Pad::default();
        pad.set_attribute(PadAttrib::Pth);
        pad.padstack.set_size(v(1000, 600), PcbLayerId::F_CU);
        pad.padstack
            .set_shape(crate::PadShape::Rectangle, PcbLayerId::F_CU);
        pad.padstack.drill.size = v(800, 800);
        pad.padstack.drill.shape = crate::DrillShape::Circle;
        let b = edges(BoardItem::Pad(Box::new(pad.clone())));
        assert_eq!(b, (-500, -400, 500, 400));
        pad.padstack.back_post_machining.mode = Some(PostMachiningMode::Countersink);
        pad.padstack.back_post_machining.size = 1200;
        let b = edges(BoardItem::Pad(Box::new(pad)));
        assert_eq!(b, (-600, -600, 600, 600));
    }

    #[test]
    fn a_shapes_box_is_its_outline_and_half_its_width() {
        let line = shape(|s| {
            s.end = v(100, 50);
            s.stroke.width = 11;
        });
        assert_eq!(line, (-5, -5, 105, 55));
        let circle = shape(|s| {
            s.kind = ShapeKind::Circle;
            s.start = v(10, 10);
            s.end = v(10, 110);
        });
        assert_eq!(circle, (-90, -90, 110, 110));
        // A quarter circle about the origin, and the same filled.
        let quarter = |fill: FillMode| {
            shape(|s| {
                s.kind = ShapeKind::Arc;
                s.start = v(1000, 0);
                s.arc_mid = v(707, 707);
                s.end = v(0, 1000);
                s.fill = fill;
            })
        };
        assert_eq!(quarter(FillMode::NoFill).0, 0);
        let open = shape(|s| {
            s.kind = ShapeKind::Arc;
            s.start = v(707, -707);
            s.arc_mid = v(1000, 0);
            s.end = v(707, 707);
        });
        assert_eq!((open.0, open.2), (707, 1000));
        let filled = shape(|s| {
            s.kind = ShapeKind::Arc;
            s.start = v(707, -707);
            s.arc_mid = v(1000, 0);
            s.end = v(707, 707);
            s.fill = FillMode::FilledShape;
        });
        assert_eq!((filled.0, filled.2), (0, 1000));
        let ellipse = shape(|s| {
            s.kind = ShapeKind::Ellipse;
            s.ellipse.center = v(5, 5);
            s.ellipse.major_radius = 100;
            s.ellipse.minor_radius = 40;
        });
        assert_eq!(ellipse, (-95, -35, 105, 45));
    }

    #[test]
    fn a_line_endings_box_counts() {
        let plain = shape(|s| {
            s.end = v(1_000_000, 0);
            s.stroke.width = 100_000;
        });
        let arrow = shape(|s| {
            s.end = v(1_000_000, 0);
            s.stroke.width = 100_000;
            s.end_ending.style = LineEndingStyle::ArrowOpen;
            s.end_ending.length = 500_000;
            s.end_ending.width = 500_000;
        });
        assert!(
            arrow.1 < plain.1 && arrow.3 > plain.3,
            "{arrow:?} {plain:?}"
        );
    }
}
