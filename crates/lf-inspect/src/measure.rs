// Ported from KiCad: common/preview_items/ruler_item.cpp (RULER_ITEM's θ: `-EDA_ANGLE( rulerVec )`), pcbnew/pad.cpp (PAD::buildEffectiveShape), pcbnew/footprint.cpp (FOOTPRINT::GetEffectiveShape), pcbnew/zone.cpp (ZONE::GetEffectiveShape, ZONE::GetPosition), pcbnew/pcb_track.cpp (PCB_ARC::GetPosition), common/eda_shape.cpp (EDA_SHAPE::getCenter, EDA_SHAPE::getPosition) @ 2608f6001b
// Deliberate differences: KiCad has no "measure two items" command; this combines the ruler's numbers with the minimum distance DRC computes between effective shapes, computed exactly by `crate::distance` (see its header). Segments, arcs (a track's, a drawn shape's, and an arc inside a drawn polygon's or a zone's chains), circles and polygons are exact, as is a drawn rectangle's rounded corners. Flattened, at the board's max error, as KiCad's own effective shapes polygonise them: a chamfered or custom pad (its polygons), a footprint's courtyard outline, and an ellipse or elliptical arc (ellipse_points at the board's max error); a bezier is flattened too. Text, text boxes, tables, dimensions, targets and points measure on the shapes hit testing uses (their boxes), not their glyph strokes. A zone that isn't a rule area measures on its fill on the layer, falling back to its outline when it has no fill there (KiCad gives such a zone no shape). A footprint off its courtyard layers measures on its pads, drawings and barcodes, as KiCad's; with no layer, every one of its shapes on every layer counts. A group or generator measures on its members. A pad's hole is not part of its shape, except on a copper layer a plated pad has no copper on, where it is all of it, as `GetEffectiveShape` makes it. Without the connectivity engine's answer (`measure`, `anchor`), a pad or via has copper on every layer it may have it on. Anchors: a track's is its midpoint (KiCad's `GetPosition` is its start); a table's is its first cell's corner; a drill map, constraint, group or generator answers its box's centre.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Measurements between two points or items: the ruler's distance and angle between their
//! anchors and between their boxes' centres, and between two items the exact gap between
//! their shapes.
//!
//! Anchors, per item type:
//! - footprint: its position
//! - pad: its centre, its position on the board
//! - via: its centre
//! - track: the midpoint of its two ends; track arc: its centre (`PCB_ARC::GetPosition`)
//! - drawn shape: `EDA_SHAPE::getCenter`: a segment's midpoint, an arc's or circle's centre,
//!   an ellipse's centre, and the centre of the box around a rectangle, polygon or bezier
//! - zone: `ZONE::GetPosition`, its outline's first corner
//! - text and fields: the text's position
//! - text box: its first corner; table: its first cell's first corner
//! - dimension: its start; target, point, barcode, reference image: its position
//! - anything else (groups, generators, drill maps, constraints): the centre of its box

use std::collections::BTreeMap;
use std::fmt;

use lf_board::pad_shape::{effective_hole_shape, round_rect_radius, shape_pos};
use lf_board::padstack::PadShape;
use lf_board::{
    Board, BoardItem, Flashing, Footprint, ItemId, LayerSet, Pad, PadAttrib, PcbLayerId, ShapeKind,
};
use lf_geom::arc::{angle_of_vector, calc_arc_center};
use lf_geom::{IU_PER_MM, ShapePolySet, TransformTrs, Vector2I, ki_round, mm_to_iu};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::distance::{Flat, chain_curves, shapes_gap};
use crate::frame::{FrameError, PointMm, ResolvedFrame};
use crate::geometry::{Geometry, GeometryOptions, footprint_owners, geometry_with_flashing};
use crate::hit::{P, Prim, dist, f, geometry_prims, item_prims, pm};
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
    let flashing = Flashing::default();
    Ctx::new(board, &owner, &variables, &flashing).measure(from, to, layer, frame)
}

/// An item's anchor in board units, as listed in this module; the origin for an ID the board
/// doesn't have.
pub fn anchor(board: &Board, id: &ItemId) -> Vector2I {
    let owners = footprint_owners(board);
    let owner = |id: &ItemId| owners.get(id).copied();
    let variables = BTreeMap::new();
    let flashing = Flashing::default();
    Ctx::new(board, &owner, &variables, &flashing)
        .anchor(id)
        .unwrap_or_default()
}

impl Inspector {
    /// [`measure`] with the index's footprint owners, its copper layers of the pads and vias,
    /// and the project's text variables.
    pub fn measure(
        &self,
        board: &Board,
        from: &MeasureTarget,
        to: &MeasureTarget,
        layer: Option<PcbLayerId>,
        frame: &ResolvedFrame,
    ) -> Result<Measurement, MeasureError> {
        let owner = |id: &ItemId| self.owner(id).copied();
        Ctx::new(board, &owner, self.text_variables(), self.flashing())
            .measure(from, to, layer, frame)
    }

    /// [`anchor`] with the index's footprint owners: `None` for an ID the board doesn't have.
    /// It doesn't walk the board, so a viewer can ask it on every mouse move.
    pub fn anchor(&self, board: &Board, id: &ItemId) -> Option<Vector2I> {
        let owner = |id: &ItemId| self.owner(id).copied();
        Ctx::new(board, &owner, self.text_variables(), self.flashing()).anchor(id)
    }
}

/// What measuring reads: the board, each item's footprint, the project's text variables and
/// the copper layers of the pads and vias.
struct Ctx<'a> {
    board: &'a Board,
    owner: &'a dyn Fn(&ItemId) -> Option<ItemId>,
    variables: &'a BTreeMap<String, String>,
    flashing: &'a Flashing,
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
        flashing: &'a Flashing,
    ) -> Ctx<'a> {
        Ctx {
            board,
            owner,
            variables,
            flashing,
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
                    Ok((f(v), f(v)))
                }
                MeasureTarget::Item(id) => {
                    let a = self.anchor(id).ok_or(MeasureError::UnknownItem(*id))?;
                    let c = self
                        .bbox(id, 0)
                        .map_or(f(a), |b| ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0));
                    Ok((f(a), c))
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
        geometry_with_flashing(
            self.board,
            id,
            owner.as_ref(),
            &self.page,
            &GeometryOptions::default(),
            self.variables,
            self.flashing,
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
            BoardItem::Arc(arc) => calc_arc_center(arc.track.start, arc.mid, arc.track.end),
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
                return b.or(Some(around(f(fp.position()))));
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
    fn shapes(&self, id: &ItemId, layer: Option<PcbLayerId>, depth: usize) -> Vec<Flat> {
        let Some(item) = self.board.item(id) else {
            return Vec::new();
        };
        let layers = self.board.item_layer_set(id);
        let on = |l: Option<PcbLayerId>| l.is_none_or(|l| layers.contains(l));
        let flats = |prims: Vec<Prim>| prims.iter().map(Flat::new).collect::<Vec<_>>();
        // The same shape on several layers counts once.
        let unique = |prims: &mut Vec<Prim>, more: Vec<Prim>| {
            for prim in more {
                if !prims.contains(&prim) {
                    prims.push(prim);
                }
            }
        };
        match item {
            BoardItem::Pad(pad) => {
                let layers = match layer {
                    Some(l) if layers.contains(l) => vec![l],
                    Some(_) => Vec::new(),
                    None => layers.seq(),
                };
                let t = self.transform(id);
                let has_copper = self.flashing.pad_copper(id, pad, t);
                let mut prims = Vec::new();
                for l in layers {
                    // A plated pad is its hole on a copper layer it has no copper on.
                    let shapes =
                        if l.is_copper() && pad.attribute() == PadAttrib::Pth && !has_copper(l) {
                            effective_hole_shape(pad, t)
                                .map(|(a, b, width)| Prim::Stroke {
                                    points: vec![f(a), f(b)],
                                    half: f64::from(width) / 2.0,
                                    closed: false,
                                })
                                .into_iter()
                                .collect()
                        } else {
                            self.pad_shapes(id, pad, l)
                        };
                    unique(&mut prims, shapes);
                }
                flats(prims)
            }
            BoardItem::Via(via) => {
                let layers = match layer {
                    Some(l) if layers.contains(l) => vec![l],
                    Some(_) => Vec::new(),
                    None => LayerSet(layers.0 & LayerSet::all_cu_mask().0).seq(),
                };
                // As the renderer reads it: the default net class gives a via without its own
                // drill its drill.
                let netclass = &self.board.design_settings.net_settings.default_netclass;
                let drill = via.drill_value((netclass.via_drill, netclass.microvia_drill));
                let has_copper = self.flashing.via_copper(id, via);
                let mut prims = Vec::new();
                for l in layers {
                    // On a layer it has no copper on, a via is its hole.
                    let diameter = if has_copper(l) { via.width(l) } else { drill };
                    let disc = Prim::Disc {
                        center: f(via.position),
                        radius: f64::from(diameter / 2),
                    };
                    unique(&mut prims, vec![disc]);
                }
                flats(prims)
            }
            BoardItem::Zone(zone) => {
                if !on(layer) {
                    return Vec::new();
                }
                let fills: Vec<&ShapePolySet> = if zone.is_rule_area {
                    Vec::new()
                } else {
                    zone.filled
                        .iter()
                        .filter(|(l, set)| layer.is_none_or(|x| x == **l) && !set.polys.is_empty())
                        .map(|(_, set)| set)
                        .collect()
                };
                if fills.is_empty() {
                    // A footprint's zone outline is in its library frame; its fill is already
                    // on the board.
                    let t = self.transform(id);
                    let place = |p: P| t.map_or(p, |t| t.apply_f64(p.0, p.1));
                    return poly_flats(&zone.outline, &place, 0.0, true);
                }
                fills
                    .into_iter()
                    .flat_map(|set| poly_flats(set, &|p| p, 0.0, true))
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
                    return flats(
                        side.first()
                            .map(|poly| Prim::Fill {
                                rings: vec![poly.outline.iter().map(pm).collect()],
                                half: 0.0,
                            })
                            .into_iter()
                            .collect(),
                    );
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
            BoardItem::Shape(shape) => {
                if !on(layer) {
                    return Vec::new();
                }
                let t = self.transform(id);
                if shape.kind == ShapeKind::Poly {
                    // The polygon's own chains, so its arcs stay arcs.
                    let place = |p: P| t.map_or(p, |t| t.apply_f64(p.0, p.1));
                    let half = (f64::from(shape.width(t)) / 2.0).max(0.0);
                    return poly_flats(&shape.poly, &place, half, shape.is_any_fill());
                }
                match self.geometry(id) {
                    Some(Geometry::Rect {
                        corners,
                        corner_radius_mm,
                        width_mm,
                        filled,
                    }) if corner_radius_mm > 0.0 => flats(rounded_rect(
                        &corners.iter().map(pm).collect::<Vec<_>>(),
                        corner_radius_mm * IU_PER_MM,
                        (width_mm * IU_PER_MM / 2.0).max(0.0),
                        filled,
                    )),
                    Some(g) => flats(geometry_prims(&g)),
                    None => Vec::new(),
                }
            }
            _ => {
                if !on(layer) {
                    return Vec::new();
                }
                let owner = (self.owner)(id);
                flats(item_prims(
                    self.board,
                    id,
                    owner.as_ref(),
                    &self.page,
                    self.variables,
                ))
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
                        center: f(pos),
                        radius: f64::from(half.x),
                    }]
                } else {
                    let half_width = half.x.min(half.y);
                    let half_len =
                        Vector2I::new(half.x - half_width, half.y - half_width).rotate(orientation);
                    vec![Prim::Stroke {
                        points: vec![f(pos - half_len), f(pos + half_len)],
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
                            center: f(pos),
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
                .map(|c| f(c.rotate(orientation) + pos));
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

/// A polygon set's polygons, each its outline and holes with their arcs kept, placed through
/// `place` and drawn with a pen of `half` the width; with `filled`, their insides too.
fn poly_flats(set: &ShapePolySet, place: &dyn Fn(P) -> P, half: f64, filled: bool) -> Vec<Flat> {
    set.polys
        .iter()
        .filter(|poly| !poly.is_empty())
        .map(|poly| {
            let rings: Vec<_> = poly.iter().map(|c| chain_curves(c, place)).collect();
            Flat::from_rings(&rings, half, filled)
        })
        .collect()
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Shapes' least distance.
    fn gap(a: &[Prim], b: &[Prim]) -> f64 {
        let flat = |s: &[Prim]| s.iter().map(Flat::new).collect::<Vec<_>>();
        shapes_gap(&flat(a), &flat(b))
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
        let d = gap(&outline, std::slice::from_ref(&p));
        assert!((d - (3.0 * 2f64.sqrt() - 1.0)).abs() < 1e-9);
        // Inside the outline: the nearer side.
        let inside = Prim::Disc {
            center: (5.0, 1.5),
            radius: 0.0,
        };
        assert!((gap(&outline, std::slice::from_ref(&inside)) - 1.5).abs() < 1e-9);
        // Filled, the same point inside touches.
        let filled = rounded_rect(&corners, 1.0, 0.0, true);
        assert_eq!(gap(&filled, &[inside]), 0.0);
        assert!((gap(&filled, &[p]) - (3.0 * 2f64.sqrt() - 1.0)).abs() < 1e-9);
    }
}
