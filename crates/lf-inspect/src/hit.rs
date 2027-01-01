// Ported from KiCad: pcbnew/collectors.cpp (GENERAL_COLLECTOR::Inspect, GENERAL_COLLECTOR::Collect), pcbnew/tools/pcb_selection_tool.cpp (getCollectorsGuide, collectAtPoint: the guide the selection tool builds), pcbnew/collectors.h (GENERAL_COLLECTORS_GUIDE), pcbnew/tools/pcb_selection_tool.cpp (Selectable), and each type's HitTest, of a point and of a box: pcbnew/pcb_track.cpp (PCB_TRACK, PCB_ARC, PCB_VIA), pcbnew/pad.cpp (PAD), common/eda_shape.cpp (EDA_SHAPE::hitTest), pcbnew/zone.cpp (HitTestForCorner, HitTestForEdge, HitTestFilledArea), pcbnew/footprint.cpp (FOOTPRINT::HitTest, HitTestAccurate), common/eda_text.cpp (EDA_TEXT::TextHitTest), pcbnew/pcb_textbox.cpp, pcbnew/pcb_table.cpp, pcbnew/pcb_drill_map.cpp, pcbnew/pcb_dimension.cpp, pcbnew/pcb_target.cpp, pcbnew/pcb_point.cpp, pcbnew/pcb_barcode.cpp, pcbnew/pcb_reference_image.cpp, pcbnew/pcb_group.cpp @ 97647cd
// Deliberate differences: the guide is the selection tool's with every element (footprints on both sides, pads, vias, tracks, text, values, references) shown and zone fills shown, so fills are hit. `HitOptions` carries only board layers, so they stand in for KiCad's separate pad, via and footprint switches: a pad or via is hit only when one of its layers is shown, leaving out the copper layers a plated pad or a via has no copper on (`FlashLayer`, the connectivity engine's answer, which `GetEffectiveShape` asks of those alone), where KiCad's `IsOnLayer` takes the whole span; a zone only when one of its layers is shown; and a footprint only when one of its children's layers is (or it has none). The collector's preferred-layer split stays: items on the active layer come first, then the rest, each in `BOARD::Visit` order. Shapes are tested on `crate::geometry`'s flattened shapes: a rectangle's rounded corners are square, an ellipse is its polygon, a hatched fill counts as filled, and line endings (arrows) aren't tested. A dimension is tested on its text and on the shapes `lf_board::pcb_dimension_update` works out. A pad's bounding-radius shortcut is left out. A drill map is hit on its marks (`lf_board`'s `DrillMap::hit_test_marks`) and on the edges of the board outline it draws. Groups and generators are never hit, as in KiCad. A box is tested on the same shapes, so it crosses a drawn line within half its width of the shape rather than of a grown box, and line endings aren't tested; a teardrop zone, which KiCad never selects, is left out of a box and of a click.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Hit testing: every item under a point, in KiCad's collector order, and the shapes it is
//! tested on, which `find` also reads.

use std::collections::{BTreeMap, BTreeSet};

use lf_board::pad_shape::effective_hole_shape;
use lf_board::pcb_dimension_update::{DimShape, dimension_drawing};
use lf_board::{Board, BoardItem, ItemId, PcbLayerId, ShapeKind};
use lf_geom::flatten::arc_points;
use lf_geom::{IU_PER_MM, Vector2I, ki_round};

use crate::distance::point_to_arc;
use crate::frame::{PointMm, ResolvedFrame};
use crate::geometry::{Geometry, geometry_for_prims, text_box};
use crate::index::{
    Bbox, Inspector, bbox_around, bbox_contains, bbox_inflate, bbox_intersects, bbox_union,
    max_error,
};

/// A point in board units.
pub(crate) type P = (f64, f64);

/// What a hit test looks through: the layers shown, the active layer (KiCad's preferred
/// layer, whose items come first), and how far from an item a point may be and still hit it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HitOptions {
    pub visible: BTreeSet<PcbLayerId>,
    pub active_layer: PcbLayerId,
    pub tolerance_iu: i32,
}

/// One item under the point, and whether it is on the active layer: the hits on it come
/// first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hit {
    pub id: ItemId,
    pub on_active_layer: bool,
}

impl Inspector {
    /// `GENERAL_COLLECTOR::Collect` with `AllBoardItems`: every item under `at`, those on the
    /// active layer first, then the rest, each in the order KiCad visits the board.
    pub fn hit_test(&self, board: &Board, at: Vector2I, opts: &HitOptions) -> Vec<ItemId> {
        self.hits(board, at, opts)
            .into_iter()
            .map(|h| h.id)
            .collect()
    }

    /// [`Inspector::hit_test`], saying of each hit whether it is on the active layer.
    pub fn hits(&self, board: &Board, at: Vector2I, opts: &HitOptions) -> Vec<Hit> {
        self.hits_of_kinds(board, at, opts, None)
    }

    /// [`Inspector::hits`] restricted to items of `kinds` (as `find` names them), when given.
    /// Items of other kinds aren't tested at all, so picking footprints does no zone fill or
    /// text work.
    pub fn hits_of_kinds(
        &self,
        board: &Board,
        at: Vector2I,
        opts: &HitOptions,
        kinds: Option<&[&str]>,
    ) -> Vec<Hit> {
        let p = (f64::from(at.x), f64::from(at.y));
        let accuracy = f64::from(opts.tolerance_iu.max(0));
        // A zone's corners answer from twice the accuracy and a dimension from one and a half.
        let reach = bbox_around(p, 2.0 * accuracy + 1.0);
        let mut first = Vec::new();
        let mut second = Vec::new();
        for id in self.candidates(&reach) {
            if let Some(kinds) = kinds
                && !self.entry(&id).is_some_and(|e| kinds.contains(&e.kind))
            {
                continue;
            }
            if let Some(on_active_layer) = self.inspect(board, &id, p, accuracy, opts) {
                let hit = Hit {
                    id,
                    on_active_layer,
                };
                if on_active_layer {
                    first.push(hit);
                } else {
                    second.push(hit);
                }
            }
        }
        first.extend(second);
        first
    }

    /// Whether a click at `at` is on a zone's outline, a corner or an edge of it
    /// (`HitTestForCorner`, `HitTestForEdge`), rather than only on its fill. KiCad starts a
    /// drag of an unselected zone only there: a drag from its fill draws a selection box.
    pub fn on_zone_outline(&self, id: &ItemId, at: Vector2I, tolerance_iu: i32) -> bool {
        let p = (f64::from(at.x), f64::from(at.y));
        let accuracy = f64::from(tolerance_iu.max(0));
        self.zone_cache(id).is_some_and(|cache| {
            cache
                .outline
                .iter()
                .any(|prim| prim.near_corner(p, 2.0 * accuracy) || prim.near_edge(p, accuracy))
        })
    }

    /// `PCB_SELECTION_TOOL::Selectable` for a click: everything the hit test gives but a
    /// teardrop zone, which is a property of its pad or via, not an item to select (unless the
    /// board uses legacy teardrops). The layers shown were checked by the hit test.
    pub(crate) fn clickable(&self, board: &Board, id: &ItemId) -> bool {
        board
            .item(id)
            .is_some_and(|item| !is_unselectable_teardrop(board, item))
    }

    /// `PCB_SELECTION_TOOL::Selectable` for a box selection: whether the layers shown let the
    /// item be taken. A group is selectable when any of its members is.
    pub(crate) fn selectable(
        &self,
        board: &Board,
        id: &ItemId,
        visible: &BTreeSet<PcbLayerId>,
        depth: usize,
    ) -> bool {
        let Some(item) = board.item(id) else {
            return false;
        };
        let Some(entry) = self.entry(id) else {
            return false;
        };
        let any_shown = |layers: &lf_board::LayerSet| {
            layers
                .seq()
                .into_iter()
                .any(|layer| visible.contains(&layer))
        };
        match item {
            BoardItem::Group(_) | BoardItem::Generator(_) => {
                depth < 64
                    && self
                        .members_of(id)
                        .iter()
                        .any(|m| self.selectable(board, m, visible, depth + 1))
            }
            BoardItem::Constraint(_) => false,
            BoardItem::Footprint(_) => self
                .footprint_cache(id)
                .is_some_and(|c| c.layers.0 == 0 || any_shown(&c.layers)),
            BoardItem::Zone(_) => {
                !is_unselectable_teardrop(board, item) && any_shown(&entry.layers)
            }
            BoardItem::Pad(_) | BoardItem::Via(_) => {
                any_shown(&self.with_copper(board, id, entry.layers))
            }
            BoardItem::Field(field) if !field.text.text.visible => false,
            _ => visible.contains(&item_layer(item)),
        }
    }

    /// Each type's `HitTest( BOX2I, aContained )`: whether the box `r` takes the item, wholly
    /// inside it when `contained`, else crossed by it.
    pub(crate) fn hit_box(&self, board: &Board, id: &ItemId, r: &Bbox, contained: bool) -> bool {
        let (Some(item), Some(entry)) = (board.item(id), self.entry(id)) else {
            return false;
        };
        let inside = |p: P| bbox_contains(r, p);
        let holds = |b: &Bbox| inside((b[0], b[1])) && inside((b[2], b[3]));
        let by_box = |b: Option<Bbox>| {
            b.is_some_and(|b| {
                if contained {
                    holds(&b)
                } else {
                    bbox_intersects(&b, r)
                }
            })
        };
        let max_error = max_error(board);
        match item {
            BoardItem::Group(_) | BoardItem::Generator(_) | BoardItem::Constraint(_) => false,
            BoardItem::Footprint(_) => {
                let Some(cache) = self.footprint_cache(id) else {
                    return false;
                };
                if contained {
                    return holds(&cache.bbox_no_text);
                }
                if !bbox_intersects(&cache.bbox_no_text, r) {
                    return false;
                }
                // Fields and texts are selectable on their own, so they aren't tested.
                let mut parts = self
                    .children_of(id)
                    .iter()
                    .filter(|c| {
                        !matches!(
                            board.item(c),
                            None | Some(BoardItem::Field(_) | BoardItem::Text(_))
                        )
                    })
                    .peekable();
                if parts.peek().is_none() {
                    return by_box(entry.bbox);
                }
                parts.any(|c| self.hit_box(board, c, r, false))
            }
            BoardItem::Track(t) => {
                let (a, b) = (f(t.start), f(t.end));
                if contained {
                    inside(a) && inside(b)
                } else {
                    segment_box_distance(a, b, r) <= 0.0
                }
            }
            BoardItem::Arc(a) => {
                let half = f64::from(a.track.width) / 2.0;
                by_box(
                    [a.track.start, a.mid, a.track.end]
                        .into_iter()
                        .fold(None, |b, p| bbox_union(b, Some(bbox_around(f(p), half)))),
                )
            }
            BoardItem::Via(_) => self.prims(board, id).iter().any(|prim| match prim {
                Prim::Disc { center, radius } => {
                    if contained {
                        holds(&bbox_around(*center, *radius))
                    } else {
                        point_box_distance(*center, r) <= *radius
                    }
                }
                _ => false,
            }),
            BoardItem::Pad(_) => {
                if contained {
                    by_box(entry.bbox)
                } else {
                    self.prims(board, id)
                        .iter()
                        .any(|prim| prim.outline_touches(r, max_error))
                }
            }
            BoardItem::Zone(_) => {
                if contained {
                    by_box(entry.bbox)
                } else {
                    // The outline only: a box inside the zone's area takes nothing.
                    self.zone_cache(id).is_some_and(|c| {
                        c.outline
                            .iter()
                            .any(|prim| prim.outline_touches(r, max_error))
                    })
                }
            }
            BoardItem::Shape(shape) => {
                if !contained {
                    self.prims(board, id)
                        .iter()
                        .any(|prim| prim.outline_touches(r, max_error))
                } else if shape.kind == ShapeKind::Segment {
                    // A segment is inside when its ends are, whatever its width.
                    self.prims(board, id).iter().all(|prim| match prim {
                        Prim::Stroke { points, .. } => points.iter().all(|p| inside(*p)),
                        _ => true,
                    })
                } else {
                    by_box(entry.bbox)
                }
            }
            BoardItem::Text(_) | BoardItem::Field(_) => {
                let prims = self.prims(board, id);
                if contained {
                    by_box(
                        prims
                            .iter()
                            .fold(None, |b, p| bbox_union(b, p.bbox(max_error))),
                    )
                } else {
                    prims.iter().any(|prim| prim.touches_box(r, max_error))
                }
            }
            _ => by_box(entry.bbox),
        }
    }

    /// `GENERAL_COLLECTOR::Inspect` for one item: `None` when it isn't hit, otherwise whether
    /// it is on the preferred layer (the first list) or only on another shown layer (the
    /// second).
    fn inspect(
        &self,
        board: &Board,
        id: &ItemId,
        p: P,
        accuracy: f64,
        opts: &HitOptions,
    ) -> Option<bool> {
        let item = board.item(id)?;
        let entry = self.entry(id)?;
        let shown = |layer: PcbLayerId| opts.visible.contains(&layer);
        let any_shown = |layers: &lf_board::LayerSet| layers.seq().into_iter().any(shown);
        let mut on_layers = entry.layers;
        let hit = match item {
            // Groups are selected by promoting a child; generators are groups.
            BoardItem::Group(_) | BoardItem::Generator(_) => false,
            // Not in `AllBoardItems`, and without a shape.
            BoardItem::Constraint(_) => false,
            BoardItem::Footprint(_) => {
                let cache = self.footprint_cache(id)?;
                on_layers = cache.layers;
                if cache.layers.0 != 0 && !any_shown(&cache.layers) {
                    return None;
                }
                // `HitTest` (the box without text) and `HitTestAccurate` (the hull).
                bbox_contains(&bbox_inflate(&cache.bbox_no_text, accuracy), p)
                    && Prim::Fill {
                        rings: vec![cache.hull.clone()],
                        half: 0.0,
                    }
                    .hit(p, accuracy)
            }
            BoardItem::Zone(_) => {
                if !any_shown(&entry.layers) {
                    return None;
                }
                let cache = self.zone_cache(id)?;
                let outline = &cache.outline;
                // `HitTestForCorner`, `HitTestForEdge`, then `HitTestFilledArea` on each
                // shown layer, each polygon behind its box.
                outline
                    .iter()
                    .any(|prim| prim.near_corner(p, 2.0 * accuracy))
                    || outline.iter().any(|prim| prim.near_edge(p, accuracy))
                    || cache.fills.iter().any(|(layer, polys)| {
                        shown(*layer) && polys.iter().any(|poly| poly.contains(p))
                    })
            }
            BoardItem::Pad(_) | BoardItem::Via(_) => {
                // A layer it has no copper on doesn't show it (`FlashLayer`).
                on_layers = self.with_copper(board, id, entry.layers);
                if !any_shown(&on_layers) {
                    return None;
                }
                self.prims(board, id)
                    .iter()
                    .any(|prim| prim.hit(p, accuracy))
            }
            BoardItem::Field(field) if !field.text.text.visible => false,
            _ => {
                if !shown(item_layer(item)) {
                    return None;
                }
                let bbox = || {
                    entry
                        .bbox
                        .is_some_and(|b| bbox_contains(&bbox_inflate(&b, accuracy), p))
                };
                match item {
                    // `GetBoundingBox().Inflate( aAccuracy ).Contains( aPosition )`.
                    BoardItem::TextBox(_)
                    | BoardItem::Table(_)
                    | BoardItem::DrillChart(_)
                    | BoardItem::ReferenceImage(_) => bbox(),
                    BoardItem::Barcode(_) => {
                        entry.bbox.is_some_and(|b| bbox_contains(&b, p))
                            && self
                                .prims(board, id)
                                .iter()
                                .any(|prim| prim.hit(p, accuracy))
                    }
                    // `PCB_DRILL_MAP::HitTest`: on one of its marks, or on the outline's
                    // edges without their width.
                    BoardItem::DrillMap(map) => {
                        let at = Vector2I::new(p.0 as i32, p.1 as i32);
                        map.hit_test_marks(board, at, accuracy as i32)
                            || self.prims(board, id).iter().any(|prim| match prim {
                                Prim::Stroke { points, closed, .. } => {
                                    stroke_distance(points, *closed, p) <= accuracy
                                }
                                _ => false,
                            })
                    }
                    BoardItem::Dimension(_) => {
                        // Dimensions feel hard to select, so they get half as much again.
                        let accuracy = f64::from(ki_round(accuracy * 1.5));
                        self.prims(board, id)
                            .iter()
                            .any(|prim| prim.hit(p, accuracy))
                    }
                    _ => self
                        .prims(board, id)
                        .iter()
                        .any(|prim| prim.hit(p, accuracy)),
                }
            }
        };
        hit.then(|| on_layers.contains(opts.active_layer))
    }
}

/// `GetLayer()`: the one layer an item is drawn on, for the layer visibility test.
fn item_layer(item: &BoardItem) -> PcbLayerId {
    match item {
        BoardItem::Track(t) => t.layer,
        BoardItem::Arc(a) => a.track.layer,
        BoardItem::Shape(s) => s.layer,
        BoardItem::Text(t) => t.layer,
        BoardItem::Field(f) => f.text.layer,
        BoardItem::TextBox(t) => t.shape.layer,
        BoardItem::Table(t) => t.layer,
        BoardItem::DrillChart(c) => c.table.layer,
        BoardItem::DrillMap(m) => m.layer,
        BoardItem::Dimension(d) => d.text.layer,
        BoardItem::Target(t) => t.layer,
        BoardItem::Point(p) => p.layer,
        BoardItem::Barcode(b) => b.layer,
        BoardItem::ReferenceImage(i) => i.layer,
        BoardItem::Footprint(fp) => fp.layer,
        BoardItem::Generator(g) => g.layer,
        BoardItem::Pad(_)
        | BoardItem::Via(_)
        | BoardItem::Zone(_)
        | BoardItem::Group(_)
        | BoardItem::Constraint(_) => PcbLayerId::UNDEFINED,
    }
}

/// A piece of an item's shape in board units, as hit testing and `find` read it.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Prim {
    /// A run of points drawn with a pen of `half` the width; `closed` joins the last point to
    /// the first.
    Stroke {
        points: Vec<P>,
        half: f64,
        closed: bool,
    },
    /// An arc from `start` through `mid` to `end`, drawn with a pen of `half` the width.
    Arc { start: P, mid: P, end: P, half: f64 },
    /// A filled circle.
    Disc { center: P, radius: f64 },
    /// A circle's outline drawn with a pen of `half` the width.
    Ring { center: P, radius: f64, half: f64 },
    /// A filled polygon: closed rings, read even-odd, with an outline pen of `half` the width.
    Fill { rings: Vec<Vec<P>>, half: f64 },
    /// A turned rectangle (a text's box): a point hits it inside the box grown by the
    /// accuracy on every side, as `TextHitTest` reads it.
    Box { corners: [P; 4] },
}

impl Prim {
    /// The distance from `p` to the shape, zero inside it.
    pub fn distance(&self, p: P) -> f64 {
        match self {
            Prim::Stroke {
                points,
                half,
                closed,
            } => (stroke_distance(points, *closed, p) - half).max(0.0),
            Prim::Arc {
                start,
                mid,
                end,
                half,
            } => (point_to_arc(*start, *mid, *end, p) - half).max(0.0),
            Prim::Disc { center, radius } => (dist(*center, p) - radius).max(0.0),
            Prim::Ring {
                center,
                radius,
                half,
            } => ((dist(*center, p) - radius).abs() - half).max(0.0),
            Prim::Fill { rings, half } => {
                if inside_rings(rings, p) {
                    0.0
                } else {
                    let edge = rings
                        .iter()
                        .map(|r| stroke_distance(r, true, p))
                        .fold(f64::INFINITY, f64::min);
                    (edge - half).max(0.0)
                }
            }
            Prim::Box { corners } => {
                if inside_rings(&[corners.to_vec()], p) {
                    0.0
                } else {
                    stroke_distance(corners, true, p)
                }
            }
        }
    }

    /// Whether `p` hits the shape with `accuracy`.
    pub fn hit(&self, p: P, accuracy: f64) -> bool {
        match self {
            Prim::Box { corners } => {
                // In the box's own axes, the box grown by the accuracy contains the point.
                let (o, a, b) = (corners[0], corners[1], corners[3]);
                let (ux, uy) = (a.0 - o.0, a.1 - o.1);
                let (vx, vy) = (b.0 - o.0, b.1 - o.1);
                let (lu, lv) = (ux.hypot(uy), vx.hypot(vy));
                let (dx, dy) = (p.0 - o.0, p.1 - o.1);
                let along = |len: f64, x: f64, y: f64| {
                    if len > 0.0 {
                        (dx * x + dy * y) / len
                    } else {
                        0.0
                    }
                };
                let u = along(lu, ux, uy);
                let v = along(lv, vx, vy);
                u >= -accuracy && u <= lu + accuracy && v >= -accuracy && v <= lv + accuracy
            }
            _ => self.distance(p) <= accuracy,
        }
    }

    /// `HitTestForCorner`: whether a polygon corner is within `accuracy`.
    fn near_corner(&self, p: P, accuracy: f64) -> bool {
        match self {
            Prim::Fill { rings, .. } => rings.iter().flatten().any(|c| dist(*c, p) <= accuracy),
            _ => false,
        }
    }

    /// `HitTestForEdge`: whether a polygon edge is within `accuracy`.
    fn near_edge(&self, p: P, accuracy: f64) -> bool {
        match self {
            Prim::Fill { rings, .. } => rings
                .iter()
                .any(|r| stroke_distance(r, true, p) <= accuracy),
            _ => false,
        }
    }

    /// Whether the shape touches the box `r`.
    pub fn touches_box(&self, r: &Bbox, max_error: i32) -> bool {
        match self {
            Prim::Stroke {
                points,
                half,
                closed,
            } => stroke_box_distance(points, *closed, r) <= *half,
            Prim::Arc {
                start,
                mid,
                end,
                half,
            } => stroke_box_distance(&arc_points(*start, *mid, *end, max_error), false, r) <= *half,
            Prim::Disc { center, radius } => point_box_distance(*center, r) <= *radius,
            Prim::Ring {
                center,
                radius,
                half,
            } => {
                let far = box_corners(r)
                    .iter()
                    .map(|c| dist(*c, *center))
                    .fold(0.0, f64::max);
                point_box_distance(*center, r) <= radius + half && far >= radius - half
            }
            Prim::Fill { rings, half } => {
                box_corners(r).iter().any(|c| inside_rings(rings, *c))
                    || rings
                        .iter()
                        .any(|ring| stroke_box_distance(ring, true, r) <= *half)
            }
            Prim::Box { corners } => {
                let rings = [corners.to_vec()];
                box_corners(r).iter().any(|c| inside_rings(&rings, *c))
                    || stroke_box_distance(corners, true, r) <= 0.0
            }
        }
    }

    /// Whether the box `r` crosses the shape's edge: a box wholly inside a filled shape
    /// doesn't, as the box tests of a pad, a zone and a drawn shape read it. A text's box is
    /// hit anywhere.
    fn outline_touches(&self, r: &Bbox, max_error: i32) -> bool {
        match self {
            Prim::Fill { rings, half } => rings
                .iter()
                .any(|ring| stroke_box_distance(ring, true, r) <= *half),
            Prim::Disc { center, radius } => Prim::Ring {
                center: *center,
                radius: *radius,
                half: 0.0,
            }
            .touches_box(r, max_error),
            _ => self.touches_box(r, max_error),
        }
    }

    /// The box around the shape.
    pub fn bbox(&self, max_error: i32) -> Option<Bbox> {
        let around = |pts: &[P], half: f64| {
            pts.iter()
                .fold(None, |b, p| bbox_union(b, Some(bbox_around(*p, half))))
        };
        match self {
            Prim::Stroke { points, half, .. } => around(points, *half),
            Prim::Arc {
                start,
                mid,
                end,
                half,
            } => around(&arc_points(*start, *mid, *end, max_error), *half),
            Prim::Disc { center, radius } => Some(bbox_around(*center, *radius)),
            Prim::Ring {
                center,
                radius,
                half,
            } => Some(bbox_around(*center, radius + half)),
            Prim::Fill { rings, half } => rings
                .iter()
                .fold(None, |b, ring| bbox_union(b, around(ring, *half))),
            Prim::Box { corners } => around(corners, 0.0),
        }
    }

    /// Points whose convex hull covers the shape, for a footprint's hull.
    pub fn hull_points(&self, out: &mut Vec<P>, max_error: i32) {
        let pen = |out: &mut Vec<P>, p: P, half: f64, steps: usize| {
            if half <= 0.0 {
                out.push(p);
                return;
            }
            for k in 0..steps {
                let a = std::f64::consts::TAU * k as f64 / steps as f64;
                out.push((p.0 + half * a.cos(), p.1 + half * a.sin()));
            }
        };
        match self {
            Prim::Stroke { points, half, .. } => {
                for p in points {
                    pen(out, *p, *half, 8);
                }
            }
            Prim::Arc {
                start,
                mid,
                end,
                half,
            } => {
                for p in arc_points(*start, *mid, *end, max_error) {
                    pen(out, p, *half, 8);
                }
            }
            Prim::Disc { center, radius } => pen(out, *center, *radius, 16),
            Prim::Ring {
                center,
                radius,
                half,
            } => pen(out, *center, radius + half, 16),
            Prim::Fill { rings, half } => {
                for p in rings.iter().flatten() {
                    pen(out, *p, *half, 8);
                }
            }
            Prim::Box { corners } => out.extend(corners),
        }
    }
}

/// An item's shapes in board units: its geometry from `crate::geometry` in the page frame,
/// with the pad's hole, the via's widest layer and the point's cross read from the board.
pub(crate) fn item_prims(
    board: &Board,
    id: &ItemId,
    owner: Option<&ItemId>,
    page: &ResolvedFrame,
    variables: &BTreeMap<String, String>,
) -> Vec<Prim> {
    let Some(item) = board.item(id) else {
        return Vec::new();
    };
    let fp = owner.and_then(|o| match board.item(o) {
        Some(BoardItem::Footprint(fp)) => Some(&**fp),
        _ => None,
    });
    let t = fp.map(|f| &f.transform);
    match item {
        BoardItem::Via(via) => {
            // `PCB_VIA::HitTest`: the widest of its layers.
            let width = board
                .item_layer_set(id)
                .seq()
                .into_iter()
                .filter(|l| l.is_copper())
                .map(|l| via.width(l))
                .max()
                .unwrap_or_else(|| via.width(via.layer_pair().0));
            return vec![Prim::Disc {
                center: f(via.position),
                radius: f64::from(width) / 2.0,
            }];
        }
        BoardItem::Point(point) => {
            // `PCB_POINT::HitTest`: the two bars of its cross and a circle of half its size.
            let c = f(point.position(t));
            let s = f64::from(point.size / 2);
            return vec![
                Prim::Stroke {
                    points: vec![(c.0 - s, c.1 - s), (c.0 + s, c.1 + s)],
                    half: 0.0,
                    closed: false,
                },
                Prim::Stroke {
                    points: vec![(c.0 - s, c.1 + s), (c.0 + s, c.1 - s)],
                    half: 0.0,
                    closed: false,
                },
                Prim::Disc {
                    center: c,
                    radius: f64::from(point.size / 2 / 2),
                },
            ];
        }
        BoardItem::Target(target) => {
            // `PCB_TARGET::HitTest`: the square around it.
            let (c, h) = (f(target.pos), f64::from(target.size / 2));
            return vec![Prim::Box {
                corners: [
                    (c.0 - h, c.1 - h),
                    (c.0 + h, c.1 - h),
                    (c.0 + h, c.1 + h),
                    (c.0 - h, c.1 + h),
                ],
            }];
        }
        BoardItem::Dimension(dim) => {
            // `TextHitTest`, then each of the shapes `Update` draws, out to half the line
            // thickness. `SHAPE_CIRCLE::Collide` takes in the whole disc.
            let (_, _, corners) = text_box(board, variables, &dim.text, fp);
            let mut prims = vec![Prim::Box { corners }];
            let half = f64::from(dim.line_thickness / 2);
            for shape in dimension_drawing(dim, t).shapes {
                prims.push(match shape {
                    DimShape::Segment { start, end } => Prim::Stroke {
                        points: vec![f(start), f(end)],
                        half,
                        closed: false,
                    },
                    DimShape::Circle { center, radius } => Prim::Disc {
                        center: f(center),
                        radius: f64::from(radius) + half,
                    },
                });
            }
            return prims;
        }
        _ => {}
    }
    let Some(geometry) = geometry_for_prims(board, id, owner, page, variables) else {
        return Vec::new();
    };
    let mut prims = geometry_prims(&geometry);
    if let BoardItem::Pad(pad) = item
        && let Some((a, b, width)) = effective_hole_shape(pad, t)
    {
        prims.push(Prim::Stroke {
            points: vec![f(a), f(b)],
            half: f64::from(width) / 2.0,
            closed: false,
        });
    }
    prims
}

pub(crate) fn f(p: Vector2I) -> P {
    (f64::from(p.x), f64::from(p.y))
}

/// A page-frame point in board units.
pub(crate) fn pm(p: &PointMm) -> P {
    (p.x * IU_PER_MM, p.y * IU_PER_MM)
}

fn ring(points: &[PointMm]) -> Vec<P> {
    points.iter().map(pm).collect()
}

/// `geometry`'s shapes in board units. It must be in the page frame.
pub(crate) fn geometry_prims(geometry: &Geometry) -> Vec<Prim> {
    let half = |w: f64| (w * IU_PER_MM / 2.0).max(0.0);
    match geometry {
        Geometry::Segment {
            start,
            end,
            width_mm,
            ..
        } => vec![Prim::Stroke {
            points: vec![pm(start), pm(end)],
            half: half(*width_mm),
            closed: false,
        }],
        Geometry::Arc {
            start,
            mid,
            end,
            width_mm,
            ..
        } => vec![Prim::Arc {
            start: pm(start),
            mid: pm(mid),
            end: pm(end),
            half: half(*width_mm),
        }],
        Geometry::Circle {
            center,
            radius_mm,
            width_mm,
            filled,
        } => {
            let radius = radius_mm * IU_PER_MM;
            if *filled {
                vec![Prim::Disc {
                    center: pm(center),
                    radius: radius + half(*width_mm),
                }]
            } else {
                vec![Prim::Ring {
                    center: pm(center),
                    radius,
                    half: half(*width_mm),
                }]
            }
        }
        Geometry::Rect {
            corners,
            width_mm,
            filled,
            ..
        } => {
            if *filled {
                vec![Prim::Fill {
                    rings: vec![ring(corners)],
                    half: half(*width_mm),
                }]
            } else {
                vec![Prim::Stroke {
                    points: ring(corners),
                    half: half(*width_mm),
                    closed: true,
                }]
            }
        }
        Geometry::Polygon {
            polygons,
            width_mm,
            filled,
        } => {
            if *filled {
                polygons
                    .iter()
                    .map(|poly| Prim::Fill {
                        rings: std::iter::once(&poly.outline)
                            .chain(&poly.holes)
                            .map(|r| ring(r))
                            .collect(),
                        half: half(*width_mm),
                    })
                    .collect()
            } else {
                polygons
                    .iter()
                    .flat_map(|poly| std::iter::once(&poly.outline).chain(&poly.holes))
                    .map(|r| Prim::Stroke {
                        points: ring(r),
                        half: half(*width_mm),
                        closed: true,
                    })
                    .collect()
            }
        }
        Geometry::Polyline { points, width_mm } => vec![Prim::Stroke {
            points: ring(points),
            half: half(*width_mm),
            closed: false,
        }],
        Geometry::Bezier {
            points, width_mm, ..
        } => vec![Prim::Stroke {
            points: ring(points),
            half: half(*width_mm),
            closed: false,
        }],
        Geometry::Pad { shapes, .. } => shapes
            .iter()
            .flat_map(|s| &s.polygons)
            .map(|poly| Prim::Fill {
                rings: vec![ring(poly)],
                half: 0.0,
            })
            .collect(),
        Geometry::Via {
            position,
            diameter_mm,
            ..
        } => vec![Prim::Disc {
            center: pm(position),
            radius: diameter_mm * IU_PER_MM / 2.0,
        }],
        Geometry::Zone { outline, .. } => outline
            .iter()
            .map(|poly| Prim::Fill {
                rings: std::iter::once(&poly.outline)
                    .chain(&poly.holes)
                    .map(|r| ring(r))
                    .collect(),
                half: 0.0,
            })
            .collect(),
        Geometry::Text { polygon, .. } => match ring(polygon).as_slice() {
            [a, b, c, d] => vec![Prim::Box {
                corners: [*a, *b, *c, *d],
            }],
            _ => Vec::new(),
        },
        Geometry::Image { corners } | Geometry::Barcode { corners } => vec![Prim::Fill {
            rings: vec![ring(corners)],
            half: 0.0,
        }],
        Geometry::Dimension { shapes, .. } => shapes.iter().flat_map(geometry_prims).collect(),
        Geometry::Footprint { .. } | Geometry::None => Vec::new(),
    }
}

pub(crate) fn dist(a: P, b: P) -> f64 {
    (a.0 - b.0).hypot(a.1 - b.1)
}

/// The distance from `p` to the segment `a`–`b`.
pub(crate) fn segment_distance(a: P, b: P, p: P) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 > 0.0 {
        (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    dist(p, (a.0 + t * dx, a.1 + t * dy))
}

/// The distance from `p` to a run of points (to the point itself when there is one).
pub(crate) fn stroke_distance(points: &[P], closed: bool, p: P) -> f64 {
    match points {
        [] => f64::INFINITY,
        [only] => dist(*only, p),
        _ => {
            let mut d = points
                .windows(2)
                .map(|w| segment_distance(w[0], w[1], p))
                .fold(f64::INFINITY, f64::min);
            if closed {
                d = d.min(segment_distance(points[points.len() - 1], points[0], p));
            }
            d
        }
    }
}

/// Even-odd point in polygon over closed rings; a point on an edge counts as inside.
pub(crate) fn inside_rings(rings: &[Vec<P>], p: P) -> bool {
    let mut odd = false;
    for ring in rings {
        let n = ring.len();
        if n < 3 {
            continue;
        }
        for k in 0..n {
            let (a, b) = (ring[k], ring[(k + 1) % n]);
            if segment_distance(a, b, p) == 0.0 {
                return true;
            }
            if (a.1 > p.1) != (b.1 > p.1) {
                let x = a.0 + (p.1 - a.1) * (b.0 - a.0) / (b.1 - a.1);
                if p.0 < x {
                    odd = !odd;
                }
            }
        }
    }
    odd
}

fn box_corners(r: &Bbox) -> [P; 4] {
    [(r[0], r[1]), (r[2], r[1]), (r[2], r[3]), (r[0], r[3])]
}

fn point_box_distance(p: P, r: &Bbox) -> f64 {
    let dx = (r[0] - p.0).max(0.0).max(p.0 - r[2]);
    let dy = (r[1] - p.1).max(0.0).max(p.1 - r[3]);
    dx.hypot(dy)
}

/// Whether segments `a`–`b` and `c`–`d` meet, ends included.
pub(crate) fn segments_meet(a: P, b: P, c: P, d: P) -> bool {
    let cross = |o: P, p: P, q: P| (p.0 - o.0) * (q.1 - o.1) - (p.1 - o.1) * (q.0 - o.0);
    let (d1, d2) = (cross(c, d, a), cross(c, d, b));
    let (d3, d4) = (cross(a, b, c), cross(a, b, d));
    if ((d1 > 0.0 && d2 < 0.0) || (d1 < 0.0 && d2 > 0.0))
        && ((d3 > 0.0 && d4 < 0.0) || (d3 < 0.0 && d4 > 0.0))
    {
        return true;
    }
    segment_distance(c, d, a) == 0.0
        || segment_distance(c, d, b) == 0.0
        || segment_distance(a, b, c) == 0.0
        || segment_distance(a, b, d) == 0.0
}

/// The distance from the segment `a`–`b` to the box `r`, zero when they meet.
fn segment_box_distance(a: P, b: P, r: &Bbox) -> f64 {
    let contains = |p: P| p.0 >= r[0] && p.0 <= r[2] && p.1 >= r[1] && p.1 <= r[3];
    if contains(a) || contains(b) {
        return 0.0;
    }
    let corners = box_corners(r);
    for k in 0..4 {
        if segments_meet(a, b, corners[k], corners[(k + 1) % 4]) {
            return 0.0;
        }
    }
    let ends = point_box_distance(a, r).min(point_box_distance(b, r));
    corners
        .iter()
        .map(|c| segment_distance(a, b, *c))
        .fold(ends, f64::min)
}

fn stroke_box_distance(points: &[P], closed: bool, r: &Bbox) -> f64 {
    match points {
        [] => f64::INFINITY,
        [only] => point_box_distance(*only, r),
        _ => {
            let mut d = points
                .windows(2)
                .map(|w| segment_box_distance(w[0], w[1], r))
                .fold(f64::INFINITY, f64::min);
            if closed {
                d = d.min(segment_box_distance(points[points.len() - 1], points[0], r));
            }
            d
        }
    }
}

/// A teardrop zone on a board that doesn't use legacy teardrops, which `Selectable` refuses.
fn is_unselectable_teardrop(board: &Board, item: &BoardItem) -> bool {
    matches!(item, BoardItem::Zone(zone) if zone.is_teardrop_area() && !board.legacy_teardrops)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The geometry hit testing reads, whose pads don't name their layers, gives every item
    /// of VCU118 and pic_programmer the prims its full geometry does.
    #[test]
    fn prims_from_geometry_without_layer_names_are_the_same() {
        use crate::frame::Frame;
        use crate::geometry::{GeometryOptions, footprint_owners, item_geometry_with_variables};
        for path in [
            "demos/pic_programmer/pic_programmer.kicad_pcb",
            "qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb",
        ] {
            let path = format!("{}/../../vendor/kicad/{path}", env!("CARGO_MANIFEST_DIR"));
            let text = std::fs::read_to_string(&path).expect("the board is in vendor/kicad");
            let board = lf_pcb_io::read_board(&text).expect("the board reads");
            let page = Frame::default().resolve(&board);
            let owners = footprint_owners(&board);
            let variables = BTreeMap::new();
            let mut pads = 0;
            for (id, item) in board.items() {
                let owner = owners.get(id);
                let full = item_geometry_with_variables(
                    &board,
                    id,
                    owner,
                    &page,
                    &GeometryOptions::default(),
                    &variables,
                )
                .map(|g| geometry_prims(&g));
                let lean = geometry_for_prims(&board, id, owner, &page, &variables)
                    .map(|g| geometry_prims(&g));
                assert_eq!(full, lean, "{id}");
                pads += usize::from(matches!(item, BoardItem::Pad(_)));
            }
            assert!(pads > 0);
        }
    }

    #[test]
    fn arc_distance_inside_and_outside_its_sweep() {
        // A quarter circle of radius 10 from (10, 0) through (7.07, 7.07) to (0, 10).
        let (s, m, e) = ((10.0, 0.0), (7.0710678, 7.0710678), (0.0, 10.0));
        assert!((point_to_arc(s, m, e, (0.0, 0.0)) - 10.0).abs() < 1e-6);
        assert!((point_to_arc(s, m, e, (14.0, 14.0)) - (14.0f64.hypot(14.0) - 10.0)).abs() < 1e-6);
        // Opposite the sweep, the nearer end answers.
        assert!((point_to_arc(s, m, e, (-10.0, 0.0)) - 200f64.sqrt()).abs() < 1e-6);
        // The same arc the other way round.
        assert!((point_to_arc(e, m, s, (14.0, 14.0)) - (14.0f64.hypot(14.0) - 10.0)).abs() < 1e-6);
    }

    /// `PCB_ARC::HitTest` and `EDA_SHAPE::hitTest`: past an end, only the round end within
    /// half the width and the accuracy hits, however long the sweep and whichever way it turns.
    #[test]
    fn an_arc_is_not_hit_on_its_circle_past_its_end() {
        let on = |deg: f64| {
            let a = deg.to_radians();
            (10.0 * a.cos(), 10.0 * a.sin())
        };
        // 270 degrees from 0 through 135 to 270, a pen of 1, either way round.
        for (s, e) in [(on(0.0), on(270.0)), (on(270.0), on(0.0))] {
            let arc = Prim::Arc {
                start: s,
                mid: on(135.0),
                end: e,
                half: 0.5,
            };
            for deg in [0.0, 90.0, 180.0, 269.0, 270.0] {
                assert!(arc.hit(on(deg), 0.1), "{deg} degrees");
            }
            // 5 degrees past either end is 0.87 from it on the circle: outside 0.5 + 0.1.
            for deg in [275.0, 355.0, 315.0] {
                assert!(!arc.hit(on(deg), 0.1), "{deg} degrees");
            }
            // Within the round end.
            assert!(arc.hit((10.55, 0.0), 0.1) && arc.hit((10.3, -0.3), 0.1));
            assert!(!arc.hit((10.5, -0.5), 0.1));
        }
    }

    #[test]
    fn even_odd_leaves_a_hole() {
        let square = |x0: f64, s: f64| vec![(x0, x0), (x0 + s, x0), (x0 + s, x0 + s), (x0, x0 + s)];
        let rings = vec![square(0.0, 10.0), square(4.0, 2.0)];
        assert!(inside_rings(&rings, (1.0, 1.0)));
        assert!(!inside_rings(&rings, (5.0, 5.0)));
        assert!(!inside_rings(&rings, (11.0, 5.0)));
        assert!(inside_rings(&rings, (10.0, 5.0)));
    }

    #[test]
    fn box_hit_grows_square() {
        let b = Prim::Box {
            corners: [(0.0, 0.0), (10.0, 0.0), (10.0, 4.0), (0.0, 4.0)],
        };
        assert!(b.hit((5.0, 2.0), 0.0));
        assert!(!b.hit((10.5, 4.5), 0.0));
        // The corner of the grown box is square, as `BOX2I::Inflate` makes it.
        assert!(b.hit((10.9, 4.9), 1.0));
    }

    #[test]
    fn fill_touches_a_box_inside_it_and_around_it() {
        let fill = Prim::Fill {
            rings: vec![vec![(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)]],
            half: 0.0,
        };
        assert!(fill.touches_box(&[4.0, 4.0, 5.0, 5.0], 1));
        assert!(fill.touches_box(&[-5.0, -5.0, 15.0, 15.0], 1));
        assert!(!fill.touches_box(&[11.0, 0.0, 12.0, 1.0], 1));
    }
}
