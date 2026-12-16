// Ported from KiCad: common/preview_items/ruler_item.cpp (RULER_ITEM's θ: `-EDA_ANGLE( rulerVec )`), libs/kimath/src/geometry/shape_collide.cpp, libs/kimath/src/geometry/shape_segment.cpp, libs/kimath/src/geometry/shape_arc.cpp (Collide as an exact minimum distance), pcbnew/pad.cpp (PAD::buildEffectiveShape), pcbnew/footprint.cpp (FOOTPRINT::GetEffectiveShape), pcbnew/zone.cpp (ZONE::GetEffectiveShape, ZONE::GetPosition), common/eda_shape.cpp (EDA_SHAPE::getCenter, EDA_SHAPE::getPosition) @ 2608f6001b
// Deliberate differences: KiCad has no "measure two items" command; this combines the ruler's numbers with the minimum distance DRC computes between effective shapes. The distance is computed in `f64` nanometres from closed forms (segment, arc, circle, polygon pairs) rather than KiCad's integer `Collide` with a clearance, so it is exact to well under a nanometre and never rounded to whole nanometres. Shapes come from `crate::geometry`, so a polygon's arcs, an ellipse, a chamfered or custom pad, and a zone fill's arcs are measured on their flattened outlines (at the board's max error), and a bezier on its flattened curve; a drawn rectangle's rounded corners are exact. Text, text boxes, tables, dimensions, targets and points measure on the shapes hit testing uses (their boxes), not their glyph strokes. A zone that isn't a rule area measures on its fill on the layer, falling back to its outline when it has no fill there (KiCad gives such a zone no shape). A footprint off its courtyard layers measures on its pads, drawings and barcodes, as KiCad's; with no layer, every one of its shapes on every layer counts. A group or generator measures on its members. A pad's hole is not part of its shape. Anchors: a track's is its midpoint and a track arc's its middle point (KiCad's `GetPosition` is the start and the centre); a table's is its first cell's corner; a drill map, constraint, group or generator answers its box's centre.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Measurements between two points or items: the ruler's distance and angle between their
//! anchors and between their boxes' centres, and between two items the exact gap between
//! their shapes.
//!
//! Anchors, per item type:
//! - footprint: its position
//! - pad: its centre, its position on the board
//! - via: its centre
//! - track: the midpoint of its two ends; track arc: its middle point
//! - drawn shape: `EDA_SHAPE::getCenter`: a segment's midpoint, an arc's or circle's centre,
//!   an ellipse's centre, and the centre of the box around a rectangle, polygon or bezier
//! - zone: `ZONE::GetPosition`, its outline's first corner
//! - text and fields: the text's position
//! - text box: its first corner; table: its first cell's first corner
//! - dimension: its start; target, point, barcode, reference image: its position
//! - anything else (groups, generators, drill maps, constraints): the centre of its box

use std::collections::BTreeMap;
use std::f64::consts::TAU;
use std::fmt;

use lf_board::pad_shape::{round_rect_radius, shape_pos};
use lf_board::padstack::PadShape;
use lf_board::{Board, BoardItem, Footprint, ItemId, LayerSet, Pad, PcbLayerId, ShapeKind};
use lf_geom::arc::{angle_of_vector, calc_arc_center};
use lf_geom::flatten::{ArcGeom, chain_points};
use lf_geom::{IU_PER_MM, TransformTrs, Vector2I, ki_round, mm_to_iu};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::frame::{FrameError, PointMm, ResolvedFrame};
use crate::geometry::{Geometry, GeometryOptions, footprint_owners, item_geometry_with_variables};
use crate::hit::{
    P, Prim, dist, geometry_prims, inside_rings, item_prims, segment_distance, segments_meet,
};
use crate::index::{Bbox, Inspector, bbox_union, max_error, page_frame};

/// One end of a measurement: a point in the frame, or an item on the board.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MeasureTarget {
    /// A point in the frame the measurement is made in, in millimetres.
    Point(PointMm),
    Item(ItemId),
}

/// The ruler between two points, in the frame: `dx` and `dy` along its axes (so `dy` changes
/// sign with Y up), the `distance`, which no frame changes, and `angle_deg`, the ruler's θ:
/// degrees, positive anticlockwise as seen on screen, in every frame.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Delta {
    pub dx: f64,
    pub dy: f64,
    pub distance: f64,
    pub angle_deg: f64,
}

/// A measurement from one target to another, in millimetres.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Measurement {
    /// Between the anchors: a point is its own anchor; an item's is listed in this module.
    pub anchors: Delta,
    /// Between the centres of the boxes around the two targets (a point is its own box).
    pub bbox_centers: Delta,
    /// Between two items only: the least distance between their shapes, 0 when they touch or
    /// overlap. With a layer, only their shapes on it count. `None` from or to a point, or
    /// when an item has no shape at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gap_mm: Option<f64>,
}

/// Why a measurement can't be made.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MeasureError {
    /// The board has no item with this ID.
    UnknownItem(ItemId),
    /// A layer was given and one of the two items has no shape on it.
    NoSharedLayer,
    /// A point has no place on the board.
    Point(FrameError),
}

impl fmt::Display for MeasureError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            MeasureError::UnknownItem(id) => write!(f, "no item has the ID {id}"),
            MeasureError::NoSharedLayer => write!(f, "an item has no shape on the layer"),
            MeasureError::Point(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for MeasureError {}

/// Measures from `from` to `to` in `frame`; with `layer`, the gap counts only the two items'
/// shapes on that layer. Points are in the frame.
pub fn measure(
    board: &Board,
    from: &MeasureTarget,
    to: &MeasureTarget,
    layer: Option<PcbLayerId>,
    frame: &ResolvedFrame,
) -> Result<Measurement, MeasureError> {
    let owners = footprint_owners(board);
    let owner = |id: &ItemId| owners.get(id).copied();
    let variables = BTreeMap::new();
    Ctx::new(board, &owner, &variables).measure(from, to, layer, frame)
}

/// An item's anchor in board units, as listed in this module; the origin for an ID the board
/// doesn't have.
pub fn anchor(board: &Board, id: &ItemId) -> Vector2I {
    let owners = footprint_owners(board);
    let owner = |id: &ItemId| owners.get(id).copied();
    let variables = BTreeMap::new();
    Ctx::new(board, &owner, &variables)
        .anchor(id)
        .unwrap_or_default()
}

impl Inspector {
    /// [`measure`] with the index's footprint owners and the project's text variables.
    pub fn measure(
        &self,
        board: &Board,
        from: &MeasureTarget,
        to: &MeasureTarget,
        layer: Option<PcbLayerId>,
        frame: &ResolvedFrame,
    ) -> Result<Measurement, MeasureError> {
        let owner = |id: &ItemId| self.owner(id).copied();
        Ctx::new(board, &owner, self.text_variables()).measure(from, to, layer, frame)
    }
}

/// What measuring reads: the board, each item's footprint, and the project's text variables.
struct Ctx<'a> {
    board: &'a Board,
    owner: &'a dyn Fn(&ItemId) -> Option<ItemId>,
    variables: &'a BTreeMap<String, String>,
    page: ResolvedFrame,
    max_error: i32,
}

/// Nested groups go no deeper than this.
const MAX_DEPTH: usize = 64;

impl<'a> Ctx<'a> {
    fn new(
        board: &'a Board,
        owner: &'a dyn Fn(&ItemId) -> Option<ItemId>,
        variables: &'a BTreeMap<String, String>,
    ) -> Ctx<'a> {
        Ctx {
            board,
            owner,
            variables,
            page: page_frame(board),
            max_error: max_error(board),
        }
    }

    fn measure(
        &self,
        from: &MeasureTarget,
        to: &MeasureTarget,
        layer: Option<PcbLayerId>,
        frame: &ResolvedFrame,
    ) -> Result<Measurement, MeasureError> {
        let ends = |t: &MeasureTarget| -> Result<(P, P), MeasureError> {
            match t {
                MeasureTarget::Point(p) => {
                    let v = frame.from_frame(*p).map_err(MeasureError::Point)?;
                    Ok((pf(v), pf(v)))
                }
                MeasureTarget::Item(id) => {
                    let a = self.anchor(id).ok_or(MeasureError::UnknownItem(*id))?;
                    let c = self
                        .bbox(id, 0)
                        .map_or(pf(a), |b| ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0));
                    Ok((pf(a), c))
                }
            }
        };
        let (a0, c0) = ends(from)?;
        let (a1, c1) = ends(to)?;
        let gap_mm = match (from, to) {
            (MeasureTarget::Item(x), MeasureTarget::Item(y)) => {
                let sx = self.shapes(x, layer, 0);
                let sy = self.shapes(y, layer, 0);
                if sx.is_empty() || sy.is_empty() {
                    // An item with no shape at all (an empty group, a constraint) has no gap.
                    if layer.is_some() {
                        return Err(MeasureError::NoSharedLayer);
                    }
                    None
                } else {
                    Some(shapes_gap(&sx, &sy) / IU_PER_MM)
                }
            }
            _ => None,
        };
        Ok(Measurement {
            anchors: delta(frame, a0, a1),
            bbox_centers: delta(frame, c0, c1),
            gap_mm,
        })
    }

    fn footprint_of(&self, id: &ItemId) -> Option<&'a Footprint> {
        match self.board.item(&(self.owner)(id)?) {
            Some(BoardItem::Footprint(fp)) => Some(&**fp),
            _ => None,
        }
    }

    fn transform(&self, id: &ItemId) -> Option<&'a TransformTrs> {
        self.footprint_of(id).map(|fp| &fp.transform)
    }

    fn geometry(&self, id: &ItemId) -> Option<Geometry> {
        let owner = (self.owner)(id);
        item_geometry_with_variables(
            self.board,
            id,
            owner.as_ref(),
            &self.page,
            &GeometryOptions::default(),
            self.variables,
        )
    }

    /// The item's anchor, or `None` when the board doesn't have it.
    fn anchor(&self, id: &ItemId) -> Option<Vector2I> {
        let item = self.board.item(id)?;
        let t = self.transform(id);
        let place = |p: Vector2I| t.map_or(p, |t| t.apply(p));
        let box_centre = || {
            self.bbox(id, 0).map_or(Vector2I::default(), |b| {
                Vector2I::new(ki_round((b[0] + b[2]) / 2.0), ki_round((b[1] + b[3]) / 2.0))
            })
        };
        Some(match item {
            BoardItem::Footprint(fp) => fp.position(),
            BoardItem::Pad(pad) => pad.position(t),
            BoardItem::Via(via) => via.position,
            BoardItem::Track(track) => midpoint(track.start, track.end),
            BoardItem::Arc(arc) => arc.mid,
            BoardItem::Shape(shape) => match shape.kind {
                ShapeKind::Segment => midpoint(place(shape.start), place(shape.end)),
                ShapeKind::Arc => {
                    calc_arc_center(place(shape.start), place(shape.arc_mid), place(shape.end))
                }
                ShapeKind::Circle => place(shape.start),
                ShapeKind::Ellipse | ShapeKind::EllipseArc => place(shape.ellipse.center),
                ShapeKind::Rectangle | ShapeKind::Poly | ShapeKind::Bezier => self
                    .geometry(id)
                    .map_or(place(shape.start), |g| self.points_centre(&g)),
            },
            BoardItem::Zone(_) => match self.geometry(id) {
                Some(Geometry::Zone { outline, .. }) => outline
                    .first()
                    .and_then(|poly| poly.outline.first())
                    .map_or(Vector2I::default(), |p| self.board_point(p)),
                _ => Vector2I::default(),
            },
            BoardItem::Text(_) | BoardItem::Field(_) => match self.geometry(id) {
                Some(Geometry::Text { anchor, .. }) => self.board_point(&anchor),
                _ => box_centre(),
            },
            BoardItem::TextBox(tb) if tb.shape.kind == ShapeKind::Rectangle => {
                place(tb.shape.start)
            }
            BoardItem::Table(table) => table
                .cells
                .first()
                .map_or_else(box_centre, |c| place(c.text_box.shape.start)),
            BoardItem::DrillChart(chart) => chart
                .table
                .cells
                .first()
                .map_or_else(box_centre, |c| place(c.text_box.shape.start)),
            BoardItem::Dimension(dim) => dim.board_start(t),
            BoardItem::Target(target) => target.pos,
            BoardItem::Point(point) => point.position(t),
            BoardItem::Barcode(barcode) => barcode.position(t),
            BoardItem::ReferenceImage(image) => image.pos,
            BoardItem::TextBox(_)
            | BoardItem::Group(_)
            | BoardItem::Generator(_)
            | BoardItem::DrillMap(_)
            | BoardItem::Constraint(_) => box_centre(),
        })
    }

    /// A page-frame point back on the board.
    fn board_point(&self, p: &PointMm) -> Vector2I {
        self.page.from_frame(*p).unwrap_or_default()
    }

    /// `BOX2I::Centre` of the box around a rectangle's, polygon's or bezier's points.
    fn points_centre(&self, g: &Geometry) -> Vector2I {
        let points: Vec<&PointMm> = match g {
            Geometry::Rect { corners, .. } => corners.iter().collect(),
            Geometry::Polygon { polygons, .. } => {
                polygons.iter().flat_map(|p| p.outline.iter()).collect()
            }
            Geometry::Bezier { points, .. } => points.iter().collect(),
            _ => Vec::new(),
        };
        let pts: Vec<Vector2I> = points.into_iter().map(|p| self.board_point(p)).collect();
        let (Some(x0), Some(x1), Some(y0), Some(y1)) = (
            pts.iter().map(|p| p.x).min(),
            pts.iter().map(|p| p.x).max(),
            pts.iter().map(|p| p.y).min(),
            pts.iter().map(|p| p.y).max(),
        ) else {
            return Vector2I::default();
        };
        let half = |lo: i32, hi: i32| (i64::from(lo) + (i64::from(hi) - i64::from(lo)) / 2) as i32;
        Vector2I::new(half(x0, x1), half(y0, y1))
    }

    /// The box around the item, as hit testing reads its shapes: a footprint's around its
    /// children, a group's around its members.
    fn bbox(&self, id: &ItemId, depth: usize) -> Option<Bbox> {
        let members: &[ItemId] = match self.board.item(id)? {
            BoardItem::Footprint(fp) => {
                let mut b = None;
                for child in fp
                    .pads
                    .iter()
                    .chain(&fp.drawings)
                    .chain(&fp.fields)
                    .chain(&fp.zones)
                {
                    b = bbox_union(b, self.bbox(child, depth + 1));
                }
                return b.or(Some(around(pf(fp.position()))));
            }
            BoardItem::Group(g) => &g.members,
            BoardItem::Generator(g) => &g.members,
            _ => {
                let owner = (self.owner)(id);
                return item_prims(self.board, id, owner.as_ref(), &self.page, self.variables)
                    .iter()
                    .fold(None, |b, prim| bbox_union(b, prim.bbox(self.max_error)));
            }
        };
        if depth >= MAX_DEPTH {
            return None;
        }
        members
            .iter()
            .fold(None, |b, m| bbox_union(b, self.bbox(m, depth + 1)))
    }

    /// The item's shapes on `layer`, or on every layer: KiCad's `GetEffectiveShape`.
    fn shapes(&self, id: &ItemId, layer: Option<PcbLayerId>, depth: usize) -> Vec<Prim> {
        let Some(item) = self.board.item(id) else {
            return Vec::new();
        };
        let layers = self.board.item_layer_set(id);
        let on = |l: Option<PcbLayerId>| l.is_none_or(|l| layers.contains(l));
        match item {
            BoardItem::Pad(pad) => {
                let layers = match layer {
                    Some(l) if layers.contains(l) => vec![l],
                    Some(_) => Vec::new(),
                    None => layers.seq(),
                };
                let mut out: Vec<Prim> = Vec::new();
                for l in layers {
                    for prim in self.pad_shapes(id, pad, l) {
                        if !out.contains(&prim) {
                            out.push(prim);
                        }
                    }
                }
                out
            }
            BoardItem::Via(via) => {
                let layers = match layer {
                    Some(l) if layers.contains(l) => vec![l],
                    Some(_) => Vec::new(),
                    None => LayerSet(layers.0 & LayerSet::all_cu_mask().0).seq(),
                };
                let mut out: Vec<Prim> = Vec::new();
                for l in layers {
                    let prim = Prim::Disc {
                        center: pf(via.position),
                        radius: f64::from(via.width(l) / 2),
                    };
                    if !out.contains(&prim) {
                        out.push(prim);
                    }
                }
                out
            }
            BoardItem::Zone(zone) => {
                if !on(layer) {
                    return Vec::new();
                }
                let fills: Vec<&lf_geom::ShapePolySet> = if zone.is_rule_area {
                    Vec::new()
                } else {
                    zone.filled
                        .iter()
                        .filter(|(l, set)| layer.is_none_or(|x| x == **l) && !set.polys.is_empty())
                        .map(|(_, set)| set)
                        .collect()
                };
                if fills.is_empty() {
                    return self
                        .geometry(id)
                        .map_or_else(Vec::new, |g| geometry_prims(&g));
                }
                fills
                    .into_iter()
                    .flat_map(|set| &set.polys)
                    .map(|poly| Prim::Fill {
                        rings: poly
                            .iter()
                            .map(|c| chain_points(c, self.max_error))
                            .collect(),
                        half: 0.0,
                    })
                    .collect()
            }
            BoardItem::Footprint(fp) => {
                if let Some(l @ (PcbLayerId::F_CRTYD | PcbLayerId::B_CRTYD)) = layer {
                    let Some(Geometry::Footprint { courtyard, .. }) = self.geometry(id) else {
                        return Vec::new();
                    };
                    let side = if l == PcbLayerId::F_CRTYD {
                        courtyard.front
                    } else {
                        courtyard.back
                    };
                    return side
                        .first()
                        .map(|poly| Prim::Fill {
                            rings: vec![poly.outline.iter().map(pm).collect()],
                            half: 0.0,
                        })
                        .into_iter()
                        .collect();
                }
                let graphics = fp.drawings.iter().filter(|d| {
                    matches!(
                        self.board.item(d),
                        Some(BoardItem::Shape(_) | BoardItem::Barcode(_))
                    )
                });
                fp.pads
                    .iter()
                    .chain(graphics)
                    .flat_map(|child| self.shapes(child, layer, depth + 1))
                    .collect()
            }
            BoardItem::Group(_) | BoardItem::Generator(_) => {
                let members = match item {
                    BoardItem::Group(g) => &g.members,
                    BoardItem::Generator(g) => &g.members,
                    _ => unreachable!(),
                };
                if depth >= MAX_DEPTH {
                    return Vec::new();
                }
                members
                    .iter()
                    .flat_map(|m| self.shapes(m, layer, depth + 1))
                    .collect()
            }
            BoardItem::Shape(_) => {
                if !on(layer) {
                    return Vec::new();
                }
                match self.geometry(id) {
                    Some(Geometry::Rect {
                        corners,
                        corner_radius_mm,
                        width_mm,
                        filled,
                    }) if corner_radius_mm > 0.0 => rounded_rect(
                        &corners.iter().map(pm).collect::<Vec<_>>(),
                        corner_radius_mm * IU_PER_MM,
                        (width_mm * IU_PER_MM / 2.0).max(0.0),
                        filled,
                    ),
                    Some(g) => geometry_prims(&g),
                    None => Vec::new(),
                }
            }
            _ => {
                if !on(layer) {
                    return Vec::new();
                }
                let owner = (self.owner)(id);
                item_prims(self.board, id, owner.as_ref(), &self.page, self.variables)
            }
        }
    }

    /// `PAD::buildEffectiveShape` on one layer: a circle as a disc, an oval as a capsule, a
    /// rectangle, trapezoid or rounded rectangle as its (inner) polygon grown by the corner
    /// radius; a chamfered or custom pad as its polygons.
    fn pad_shapes(&self, id: &ItemId, pad: &Pad, layer: PcbLayerId) -> Vec<Prim> {
        let t = self.transform(id);
        let size = pad.size(layer, t);
        let pos = shape_pos(pad, layer, t);
        let orientation = pad.orientation(t);
        let shape = pad.shape(layer);
        match shape {
            PadShape::Circle | PadShape::Oval => {
                let half = Vector2I::new(size.x / 2, size.y / 2);
                if shape == PadShape::Circle || size.x == size.y {
                    vec![Prim::Disc {
                        center: pf(pos),
                        radius: f64::from(half.x),
                    }]
                } else {
                    let half_width = half.x.min(half.y);
                    let half_len =
                        Vector2I::new(half.x - half_width, half.y - half_width).rotate(orientation);
                    vec![Prim::Stroke {
                        points: vec![pf(pos - half_len), pf(pos + half_len)],
                        half: f64::from(half_width),
                        closed: false,
                    }]
                }
            }
            PadShape::Rectangle | PadShape::Trapezoid | PadShape::RoundRect => {
                let r = if shape == PadShape::RoundRect {
                    round_rect_radius(pad, layer, size)
                } else {
                    0
                };
                let mut half = Vector2I::new(size.x / 2, size.y / 2);
                let mut trap = Vector2I::new(0, 0);
                if r != 0 {
                    half = half - Vector2I::new(r, r);
                    // A rounded rectangle very near a circle is only the circle.
                    let min_len = mm_to_iu(0.0001);
                    if half.x < min_len && half.y < min_len {
                        return vec![Prim::Disc {
                            center: pf(pos),
                            radius: f64::from(r),
                        }];
                    }
                } else if shape == PadShape::Trapezoid {
                    let d = pad.padstack.trapezoid_delta_size(layer);
                    trap = Vector2I::new(d.x / 2, d.y / 2);
                }
                let corners = [
                    Vector2I::new(-half.x - trap.y, half.y + trap.x),
                    Vector2I::new(half.x + trap.y, half.y - trap.x),
                    Vector2I::new(half.x - trap.y, -half.y + trap.x),
                    Vector2I::new(-half.x + trap.y, -half.y - trap.x),
                ]
                .map(|c| pf(c.rotate(orientation) + pos));
                vec![Prim::Fill {
                    rings: vec![corners.to_vec()],
                    half: f64::from(r),
                }]
            }
            PadShape::ChamferedRect | PadShape::Custom => {
                let Some(Geometry::Pad { shapes, .. }) = self.geometry(id) else {
                    return Vec::new();
                };
                // The geometry gives a pad without copper its front copper shape.
                let name = layer.name();
                let shape = shapes
                    .iter()
                    .find(|s| s.layers.contains(&name))
                    .or_else(|| shapes.first());
                shape
                    .into_iter()
                    .flat_map(|s| &s.polygons)
                    .map(|poly| Prim::Fill {
                        rings: vec![poly.iter().map(pm).collect()],
                        half: 0.0,
                    })
                    .collect()
            }
        }
    }
}

fn pf(v: Vector2I) -> P {
    (f64::from(v.x), f64::from(v.y))
}

/// A page-frame point in board units.
fn pm(p: &PointMm) -> P {
    (p.x * IU_PER_MM, p.y * IU_PER_MM)
}

fn around(p: P) -> Bbox {
    [p.0, p.1, p.0, p.1]
}

/// `( a + b ) / 2` as `VECTOR2I` does it: each half truncated toward zero.
fn midpoint(a: Vector2I, b: Vector2I) -> Vector2I {
    let half = |x: i32, y: i32| ((i64::from(x) + i64::from(y)) / 2) as i32;
    Vector2I::new(half(a.x, b.x), half(a.y, b.y))
}

/// The ruler from `a` to `b`, board points in board units, read in `frame`.
fn delta(frame: &ResolvedFrame, a: P, b: P) -> Delta {
    let fa = frame.to_frame_f64(a.0, a.1);
    let fb = frame.to_frame_f64(b.0, b.1);
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    // `-EDA_ANGLE( rulerVec )`, on the page's Y-down vector, so every frame reads the same.
    let angle = -angle_of_vector(dx, dy).as_degrees();
    Delta {
        dx: fb.x - fa.x,
        dy: fb.y - fa.y,
        distance: dx.hypot(dy) / IU_PER_MM,
        angle_deg: if angle == 0.0 { 0.0 } else { angle },
    }
}

/// A drawn rectangle with rounded corners, exactly: filled, its inner box grown by the radius
/// and half the pen; outlined, its four sides and four corner arcs drawn with the pen.
fn rounded_rect(corners: &[P], radius: f64, half: f64, filled: bool) -> Vec<Prim> {
    let [c0, c1, c2, c3] = corners else {
        return Vec::new();
    };
    let c = [*c0, *c1, *c2, *c3];
    let unit = |from: P, to: P| {
        let l = dist(from, to);
        if l > 0.0 {
            ((to.0 - from.0) / l, (to.1 - from.1) / l)
        } else {
            (0.0, 0.0)
        }
    };
    let short = dist(c[0], c[1]).min(dist(c[1], c[2]));
    let r = radius.min(short / 2.0);
    // Each corner moved in along both its sides.
    let inner: Vec<P> = (0..4)
        .map(|i| {
            let (a, b) = (unit(c[i], c[(i + 1) % 4]), unit(c[i], c[(i + 3) % 4]));
            (c[i].0 + r * (a.0 + b.0), c[i].1 + r * (a.1 + b.1))
        })
        .collect();
    if filled {
        return vec![Prim::Fill {
            rings: vec![inner],
            half: r + half,
        }];
    }
    let mut out = Vec::new();
    for i in 0..4 {
        let (q, next) = (inner[i], inner[(i + 1) % 4]);
        // Out from side i (corner i to i + 1), and out from side i − 1.
        let out_this = unit(c[(i + 3) % 4], c[i]);
        let out_prev = unit(c[(i + 1) % 4], c[i]);
        let at = |o: P, d: (f64, f64)| (o.0 + r * d.0, o.1 + r * d.1);
        out.push(Prim::Stroke {
            points: vec![at(q, out_this), at(next, out_this)],
            half,
            closed: false,
        });
        let diag = unit(
            (0.0, 0.0),
            (out_this.0 + out_prev.0, out_this.1 + out_prev.1),
        );
        out.push(Prim::Arc {
            start: at(q, out_prev),
            mid: at(q, diag),
            end: at(q, out_this),
            half,
        });
    }
    out
}

/// The least distance between two sets of shapes, in board units: 0 when any touch.
fn shapes_gap(a: &[Prim], b: &[Prim]) -> f64 {
    let a: Vec<Flat> = a.iter().map(Flat::new).collect();
    let b: Vec<Flat> = b.iter().map(Flat::new).collect();
    let mut best = f64::INFINITY;
    for x in &a {
        for y in &b {
            best = best.min(x.gap(y, best));
            if best <= 0.0 {
                return 0.0;
            }
        }
    }
    best
}

/// A curve a shape is drawn along: a point, a straight segment, or an arc (a full circle
/// when its sweep is a whole turn) with its two ends.
#[derive(Debug, Clone, Copy)]
enum Curve {
    Point(P),
    Segment(P, P),
    Arc { arc: ArcGeom, start: P, end: P },
}

/// A curve drawn with a pen of `half` the width, and the box around it.
#[derive(Debug, Clone, Copy)]
struct Part {
    curve: Curve,
    half: f64,
    bbox: Bbox,
}

/// A shape as the curves around it and the polygons it fills (closed rings, read even-odd).
struct Flat {
    parts: Vec<Part>,
    area: Option<Vec<Vec<P>>>,
    bbox: Option<Bbox>,
}

impl Flat {
    fn new(prim: &Prim) -> Flat {
        let mut parts = Vec::new();
        let mut area = None;
        let ring = |parts: &mut Vec<Part>, pts: &[P], half: f64, closed: bool| match pts {
            [] => {}
            [only] => parts.push(Part::new(Curve::Point(*only), half)),
            _ => {
                for w in pts.windows(2) {
                    parts.push(Part::new(Curve::Segment(w[0], w[1]), half));
                }
                if closed && pts.len() > 2 {
                    parts.push(Part::new(Curve::Segment(pts[pts.len() - 1], pts[0]), half));
                }
            }
        };
        match prim {
            Prim::Stroke {
                points,
                half,
                closed,
            } => ring(&mut parts, points, *half, *closed),
            Prim::Arc {
                start,
                mid,
                end,
                half,
            } => match ArcGeom::through(*start, *mid, *end) {
                Some(arc) => parts.push(Part::new(
                    Curve::Arc {
                        arc,
                        start: *start,
                        end: *end,
                    },
                    *half,
                )),
                None => ring(&mut parts, &[*start, *end], *half, false),
            },
            Prim::Disc { center, radius } => parts.push(Part::new(Curve::Point(*center), *radius)),
            Prim::Ring {
                center,
                radius,
                half,
            } => {
                let start = (center.0 + radius, center.1);
                parts.push(Part::new(
                    Curve::Arc {
                        arc: ArcGeom {
                            center: *center,
                            radius: *radius,
                            start: 0.0,
                            sweep: TAU,
                        },
                        start,
                        end: start,
                    },
                    *half,
                ));
            }
            Prim::Fill { rings, half } => {
                for r in rings {
                    ring(&mut parts, r, *half, true);
                }
                area = Some(rings.clone());
            }
            Prim::Box { corners } => {
                ring(&mut parts, corners, 0.0, true);
                area = Some(vec![corners.to_vec()]);
            }
        }
        let bbox = parts.iter().fold(None, |b, p| bbox_union(b, Some(p.bbox)));
        Flat { parts, area, bbox }
    }

    /// A point on the shape's curves.
    fn some_point(&self) -> Option<P> {
        self.parts.first().map(|p| match p.curve {
            Curve::Point(p) | Curve::Segment(p, _) => p,
            Curve::Arc { start, .. } => start,
        })
    }

    /// The least distance to `other`, 0 when they touch; anything at `best` or beyond may
    /// answer `best`.
    fn gap(&self, other: &Flat, best: f64) -> f64 {
        let (Some(ba), Some(bb)) = (self.bbox, other.bbox) else {
            return best;
        };
        if bbox_gap(&ba, &bb) >= best {
            return best;
        }
        // One inside the other's filled area: the shape is in one piece, so one of its
        // points tells.
        let inside = |f: &Flat, g: &Flat| {
            f.area
                .as_ref()
                .is_some_and(|rings| g.some_point().is_some_and(|p| inside_rings(rings, p)))
        };
        if inside(self, other) || inside(other, self) {
            return 0.0;
        }
        let mut best = best;
        for x in &self.parts {
            for y in &other.parts {
                if bbox_gap(&x.bbox, &y.bbox) >= best {
                    continue;
                }
                let d = (curve_distance(&x.curve, &y.curve) - x.half - y.half).max(0.0);
                if d < best {
                    best = d;
                    if best <= 0.0 {
                        return 0.0;
                    }
                }
            }
        }
        best
    }
}

impl Part {
    fn new(curve: Curve, half: f64) -> Part {
        let b = match curve {
            Curve::Point(p) => around(p),
            Curve::Segment(a, b) => [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)],
            // The whole circle's box: loose, but it only prunes.
            Curve::Arc { arc, .. } => {
                let (c, r) = (arc.center, arc.radius);
                [c.0 - r, c.1 - r, c.0 + r, c.1 + r]
            }
        };
        Part {
            curve,
            half,
            bbox: [b[0] - half, b[1] - half, b[2] + half, b[3] + half],
        }
    }
}

/// The distance between two boxes, 0 when they meet.
fn bbox_gap(a: &Bbox, b: &Bbox) -> f64 {
    let dx = (b[0] - a[2]).max(a[0] - b[2]).max(0.0);
    let dy = (b[1] - a[3]).max(a[1] - b[3]).max(0.0);
    dx.hypot(dy)
}

/// The least distance between two curves, exactly: 0 when they cross.
fn curve_distance(a: &Curve, b: &Curve) -> f64 {
    match (a, b) {
        (Curve::Point(p), Curve::Point(q)) => dist(*p, *q),
        (Curve::Point(p), Curve::Segment(s, e)) | (Curve::Segment(s, e), Curve::Point(p)) => {
            segment_distance(*s, *e, *p)
        }
        (Curve::Point(p), Curve::Arc { arc, start, end })
        | (Curve::Arc { arc, start, end }, Curve::Point(p)) => {
            point_arc_distance(*p, arc, *start, *end)
        }
        (Curve::Segment(a0, a1), Curve::Segment(b0, b1)) => {
            if segments_meet(*a0, *a1, *b0, *b1) {
                0.0
            } else {
                segment_distance(*b0, *b1, *a0)
                    .min(segment_distance(*b0, *b1, *a1))
                    .min(segment_distance(*a0, *a1, *b0))
                    .min(segment_distance(*a0, *a1, *b1))
            }
        }
        (Curve::Segment(s, e), Curve::Arc { arc, start, end })
        | (Curve::Arc { arc, start, end }, Curve::Segment(s, e)) => {
            segment_arc_distance(*s, *e, arc, *start, *end)
        }
        (
            Curve::Arc {
                arc: a,
                start: a0,
                end: a1,
            },
            Curve::Arc {
                arc: b,
                start: b0,
                end: b1,
            },
        ) => arc_arc_distance((a, *a0, *a1), (b, *b0, *b1)),
    }
}

/// Whether the direction `angle` (radians) from the arc's centre falls inside its sweep.
fn in_sweep(arc: &ArcGeom, angle: f64) -> bool {
    if arc.sweep.abs() >= TAU {
        true
    } else if arc.sweep >= 0.0 {
        (angle - arc.start).rem_euclid(TAU) <= arc.sweep
    } else {
        (arc.start - angle).rem_euclid(TAU) <= -arc.sweep
    }
}

fn direction(from: P, to: P) -> f64 {
    (to.1 - from.1).atan2(to.0 - from.0)
}

/// From a point to an arc: to its circle inside the sweep, to the nearer end outside it.
fn point_arc_distance(p: P, arc: &ArcGeom, start: P, end: P) -> f64 {
    let d = dist(p, arc.center);
    if d == 0.0 {
        return arc.radius;
    }
    if in_sweep(arc, direction(arc.center, p)) {
        (d - arc.radius).abs()
    } else {
        dist(p, start).min(dist(p, end))
    }
}

/// From a segment to an arc: 0 where the segment crosses the arc; otherwise the least of
/// each one's ends to the other, and of the segment's nearest point to the centre to the
/// circle, when that is inside the sweep.
fn segment_arc_distance(s: P, e: P, arc: &ArcGeom, start: P, end: P) -> f64 {
    let c = arc.center;
    let r = arc.radius;
    let mut best = point_arc_distance(s, arc, start, end)
        .min(point_arc_distance(e, arc, start, end))
        .min(segment_distance(s, e, start))
        .min(segment_distance(s, e, end));
    let d = (e.0 - s.0, e.1 - s.1);
    let len2 = d.0 * d.0 + d.1 * d.1;
    if len2 == 0.0 {
        return best;
    }
    let f = (s.0 - c.0, s.1 - c.1);
    let along = |t: f64| (s.0 + t * d.0, s.1 + t * d.1);
    // Where the line meets the circle: |f + t d|² = r².
    let half_b = f.0 * d.0 + f.1 * d.1;
    let cc = f.0 * f.0 + f.1 * f.1 - r * r;
    let disc = half_b * half_b - len2 * cc;
    if disc >= 0.0 {
        let root = disc.sqrt();
        for t in [(-half_b - root) / len2, (-half_b + root) / len2] {
            if (0.0..=1.0).contains(&t) && in_sweep(arc, direction(c, along(t))) {
                return 0.0;
            }
        }
    }
    // The foot of the centre on the segment, and the circle's point toward it.
    let t0 = -half_b / len2;
    if t0 > 0.0 && t0 < 1.0 {
        let q = along(t0);
        let dq = dist(q, c);
        if dq > 0.0 && in_sweep(arc, direction(c, q)) {
            best = best.min((dq - r).abs());
        }
    }
    best
}

/// Between two arcs: 0 where they cross; otherwise the least of each one's ends to the other,
/// and of the pairs of their points on the line through both centres, inside both sweeps.
fn arc_arc_distance(a: (&ArcGeom, P, P), b: (&ArcGeom, P, P)) -> f64 {
    let (aa, a0, a1) = a;
    let (ab, b0, b1) = b;
    let mut best = point_arc_distance(a0, ab, b0, b1)
        .min(point_arc_distance(a1, ab, b0, b1))
        .min(point_arc_distance(b0, aa, a0, a1))
        .min(point_arc_distance(b1, aa, a0, a1));
    let (ca, cb) = (aa.center, ab.center);
    let (ra, rb) = (aa.radius, ab.radius);
    let d = dist(ca, cb);
    if d == 0.0 {
        // Concentric: where the sweeps overlap, an end of one lies inside the other's.
        return best;
    }
    let u = ((cb.0 - ca.0) / d, (cb.1 - ca.1) / d);
    // Where the circles cross.
    if d <= ra + rb && d >= (ra - rb).abs() {
        let along = (d * d + ra * ra - rb * rb) / (2.0 * d);
        let h = (ra * ra - along * along).max(0.0).sqrt();
        let base = (ca.0 + along * u.0, ca.1 + along * u.1);
        for s in [1.0, -1.0] {
            let p = (base.0 - s * h * u.1, base.1 + s * h * u.0);
            if in_sweep(aa, direction(ca, p)) && in_sweep(ab, direction(cb, p)) {
                return 0.0;
            }
        }
    }
    for sa in [1.0, -1.0] {
        let pa = (ca.0 + sa * ra * u.0, ca.1 + sa * ra * u.1);
        if !in_sweep(aa, direction(ca, pa)) {
            continue;
        }
        for sb in [1.0, -1.0] {
            let pb = (cb.0 + sb * rb * u.0, cb.1 + sb * rb * u.1);
            if in_sweep(ab, direction(cb, pb)) {
                best = best.min(dist(pa, pb));
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn arc(start: P, mid: P, end: P) -> Curve {
        Curve::Arc {
            arc: ArcGeom::through(start, mid, end).unwrap(),
            start,
            end,
        }
    }

    #[test]
    fn segment_to_arc_crossing_tangent_and_apart() {
        // The upper half circle of radius 10 (Y down: through (0, -10)).
        let a = arc((10.0, 0.0), (0.0, -10.0), (-10.0, 0.0));
        // Crossing it.
        assert_eq!(
            curve_distance(&Curve::Segment((0.0, -5.0), (0.0, -15.0)), &a),
            0.0
        );
        // Above it, along the line y = −12: the foot of the centre answers.
        let d = curve_distance(&Curve::Segment((-5.0, -12.0), (5.0, -12.0)), &a);
        assert!((d - 2.0).abs() < 1e-9);
        // Below the centre, off the sweep: the ends answer.
        let d = curve_distance(&Curve::Segment((-5.0, 3.0), (5.0, 3.0)), &a);
        assert!((d - (25.0f64 + 9.0).sqrt()).abs() < 1e-9);
        // Inside the circle, wholly: from the segment's ends outward.
        let d = curve_distance(&Curve::Segment((-1.0, -2.0), (1.0, -2.0)), &a);
        assert!((d - (10.0 - 5f64.sqrt())).abs() < 1e-9);
    }

    #[test]
    fn arc_to_arc_on_the_centre_line_and_concentric() {
        let a = arc((10.0, 0.0), (0.0, -10.0), (-10.0, 0.0));
        // A small circle above: 30 between centres, radii 10 and 5.
        let b = Curve::Arc {
            arc: ArcGeom {
                center: (0.0, -30.0),
                radius: 5.0,
                start: 0.0,
                sweep: TAU,
            },
            start: (5.0, -30.0),
            end: (5.0, -30.0),
        };
        assert!((curve_distance(&a, &b) - 15.0).abs() < 1e-9);
        // Concentric, overlapping sweeps: the difference of the radii.
        let c = arc(
            (0.0, -12.0),
            (-12.0f64 / 2f64.sqrt(), -12.0 / 2f64.sqrt()),
            (-12.0, 0.0),
        );
        assert!((curve_distance(&a, &c) - 2.0).abs() < 1e-9);
        // An arc reaching out through it from inside crosses it.
        let e = arc((-5.0, 0.0), (0.0, -12.0), (5.0, 0.0));
        assert_eq!(curve_distance(&a, &e), 0.0);
        // The lower half of a circle about (0, −20) of radius 5: 5 between the two tops.
        let d = arc((-5.0, -20.0), (0.0, -15.0), (5.0, -20.0));
        assert!((curve_distance(&a, &d) - 5.0).abs() < 1e-9);
    }

    /// Points along a curve, at most `step` apart.
    fn samples(c: &Curve, n: usize) -> Vec<P> {
        match c {
            Curve::Point(p) => vec![*p],
            Curve::Segment(a, b) => (0..=n)
                .map(|k| {
                    let t = k as f64 / n as f64;
                    (a.0 + t * (b.0 - a.0), a.1 + t * (b.1 - a.1))
                })
                .collect(),
            Curve::Arc { arc, .. } => (0..=n).map(|k| arc.point_at(k as f64 / n as f64)).collect(),
        }
    }

    #[test]
    fn curve_distance_agrees_with_sampling() {
        // A small linear congruential generator, so the cases are the same every run.
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = move || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 11) as f64 / (1u64 << 53) as f64 * 20.0 - 10.0
        };
        let n = 400;
        for case in 0..300 {
            let mut curve = |kind: usize| -> Curve {
                let (a, b, m) = ((next(), next()), (next(), next()), (next(), next()));
                if kind == 0 {
                    Curve::Segment(a, b)
                } else {
                    match ArcGeom::through(a, m, b) {
                        Some(arc) if arc.radius < 100.0 => Curve::Arc {
                            arc,
                            start: a,
                            end: b,
                        },
                        _ => Curve::Segment(a, b),
                    }
                }
            };
            let (x, y) = (curve(case % 2), curve((case / 2) % 2));
            let (sx, sy) = (samples(&x, n), samples(&y, n));
            let sampled = sx
                .iter()
                .flat_map(|p| sy.iter().map(move |q| dist(*p, *q)))
                .fold(f64::INFINITY, f64::min);
            let exact = curve_distance(&x, &y);
            // The longest a curve here can be is a few hundred units: the samples are within
            // that over `n` of the curve, so the sampled answer is at most that much over.
            let slack = 2.0 * 2.0 * std::f64::consts::PI * 100.0 / n as f64;
            assert!(exact <= sampled + 1e-9, "case {case}: {exact} > {sampled}");
            assert!(
                exact >= sampled - slack,
                "case {case}: {exact} well under {sampled}"
            );
            // The exact distance is one between two real points: none closer is sampled.
            assert!(exact >= 0.0);
        }
    }

    #[test]
    fn rounded_rect_outline_is_exact() {
        // A 10 by 4 rectangle with corners of radius 1, drawn with no width.
        let corners = [(0.0, 0.0), (10.0, 0.0), (10.0, 4.0), (0.0, 4.0)];
        let outline = rounded_rect(&corners, 1.0, 0.0, false);
        // A point beyond the corner, on the diagonal from the corner's centre (1, 1).
        let p = Prim::Disc {
            center: (-2.0, -2.0),
            radius: 0.0,
        };
        let d = shapes_gap(&outline, std::slice::from_ref(&p));
        assert!((d - (3.0 * 2f64.sqrt() - 1.0)).abs() < 1e-9);
        // Inside the outline: the nearer side.
        let inside = Prim::Disc {
            center: (5.0, 1.5),
            radius: 0.0,
        };
        assert!((shapes_gap(&outline, std::slice::from_ref(&inside)) - 1.5).abs() < 1e-9);
        // Filled, the same point inside touches.
        let filled = rounded_rect(&corners, 1.0, 0.0, true);
        assert_eq!(shapes_gap(&filled, &[inside]), 0.0);
        assert!((shapes_gap(&filled, &[p]) - (3.0 * 2f64.sqrt() - 1.0)).abs() < 1e-9);
    }
}
