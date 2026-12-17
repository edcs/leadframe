// Ported from KiCad: pcbnew/connectivity/connectivity_items.h (CN_ITEM, CN_ZONE_LAYER), pcbnew/connectivity/connectivity_items.cpp (CN_LIST::Add, CN_ITEM::AnchorCount, GetAnchor, CN_ZONE_LAYER::GetAnchor), libs/kimath/include/geometry/shape_poly_tri_index.h (AnyTriangleHit), pcbnew/pcb_track.cpp (PCB_TRACK::GetLayerSet), pcbnew/pcb_shape.cpp (PCB_SHAPE::GetLayerSet, PCB_SHAPE::GetConnectionPoints), common/eda_shape.cpp (EDA_SHAPE::getCenter) @ 2608f6001b
// Deliberate differences: (1) A node names its board item by ID, and its neighbours by their place in the node list. (2) KiCad orders an item's neighbours by address. Here each node has a rank, its place in the order KiCad holds the items in after loading the file: zones (by layer, then island), tracks with arcs and vias, pads by footprint, then drawings. (3) A zone island is tested against its fill outline, with the edges in bands by Y, where KiCad tests the triangles it cuts the outline into. A point in the fill or on its edge is inside both ways, the two sides of a slit that joins a hole cancel out, and a line out and back on itself is dropped, as is an outline with nothing inside it, since neither gets a triangle. What is left: before it cuts triangles KiCad drops points within 50 nm of each other and bends of up to 50 nm (`TriangulateSimplificationLevel`), so a contact that close to the edge of a fill can differ; an inner triangle edge can round a distance the other way by a nanometre; a bridge of no width between two parts of one outline counts as copper here and has no triangle in KiCad; and an outline that crosses itself is filled by the even-odd rule here. (4) KiCad's `Dirty` flag and cluster links are left out.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The items of the connectivity engine: one node for each pad, track, arc, via and copper
//! shape, and one for each island of a zone's fill.

use std::sync::{Arc, OnceLock};

use lf_board::pad_shape::shape_pos;
use lf_board::pcb_shape::FillMode;
use lf_board::{
    Board, BoardItem, Flash, Footprint, ItemId, LayerSet, Pad, PadAttrib, PcbLayerId,
    Shape as PcbShape, ShapeKind, Via, Zone, bounding_box, effective_shape,
};
use lf_geom::arc::calc_arc_center;
use lf_geom::units::rescale;
use lf_geom::{
    BezierPoly, Seg, Shape, ShapeArc, ShapeLineChain, Vector2I, arc_is_effective_line, ki_round,
    polyline_of,
};

use crate::rtree::Bounds;

/// A net by its place in the board's net list plus one. 0 is no net, or an empty name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct NetCode(pub u32);

/// Where a node comes in the engine's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Rank {
    /// Zones, then tracks, pads and drawings.
    pub group: u8,
    /// The item's place among the board's children; for a pad, its footprint's.
    pub item: u32,
    /// The pad within its footprint, or the island within its zone.
    pub part: u32,
}

/// What a node stands for.
#[derive(Debug, Clone)]
pub(crate) enum NodeKind {
    /// One island of a zone's fill on one layer (`CN_ZONE_LAYER`).
    Zone {
        layer: PcbLayerId,
        fill: Arc<ZoneFill>,
    },
    Pad,
    Track,
    Arc,
    Via,
    Shape,
}

/// `CN_ITEM`.
#[derive(Debug, Clone)]
pub(crate) struct Node {
    pub id: ItemId,
    /// The footprint a pad belongs to.
    pub footprint: Option<ItemId>,
    pub kind: NodeKind,
    pub rank: Rank,
    /// `m_valid`: false for a free place in the list.
    pub valid: bool,
    pub can_change_net: bool,
    pub net: NetCode,
    /// The copper layers it spans, as ordinals from 0 for F.Cu to 31 for B.Cu. A pad that isn't
    /// plated through spans only its first.
    pub start_layer: u8,
    pub end_layer: u8,
    /// The enabled layers the item is on (`GetLayerSet`), solder mask and all.
    pub layers: LayerSet,
    pub bounds: Bounds,
    /// `m_anchors`: where a connection can end. A zone island has none.
    pub anchors: Vec<Vector2I>,
    /// `m_connected`: the nodes it touches, in order of rank.
    pub contacts: Vec<u32>,
}

/// `CopperLayerToOrdinal`: a layer that isn't copper gives 0.
pub(crate) fn ordinal(layer: PcbLayerId) -> u8 {
    match layer {
        PcbLayerId::B_CU => 31,
        l if l.is_copper() && l != PcbLayerId::F_CU => ((l.0 - PcbLayerId::B_CU.0) / 2) as u8,
        _ => 0,
    }
}

/// The layers of a set, lowest number first.
pub(crate) fn layers_of(set: LayerSet) -> impl Iterator<Item = PcbLayerId> {
    let mut bits = set.0;
    std::iter::from_fn(move || {
        if bits == 0 {
            return None;
        }
        let layer = PcbLayerId(bits.trailing_zeros() as i32);
        bits &= bits - 1;
        Some(layer)
    })
}

fn intersection(a: LayerSet, b: LayerSet) -> LayerSet {
    LayerSet(a.0 & b.0)
}

/// The copper of a pad, track, arc, via or shape, built once for every contact test.
#[derive(Debug, Default)]
pub(crate) struct Copper {
    /// The flashed shape on each layer the item is on. Layers with one shape share it.
    rings: Vec<(LayerSet, Shape)>,
    /// The hole of a plated pad or a via, and the layers where it is all that is sure to be
    /// there: those flashed only on a condition.
    hole: Option<(LayerSet, Shape)>,
    /// `certain` on each layer that isn't copper, worked out when first asked for: only two
    /// items whose copper doesn't touch need it.
    rest: OnceLock<Vec<(PcbLayerId, Shape)>>,
}

impl Copper {
    /// The shape with `FLASHING::ALWAYS_FLASHED`.
    pub fn flashed(&self, layer: PcbLayerId) -> Option<&Shape> {
        self.rings
            .iter()
            .find(|(on, _)| on.contains(layer))
            .map(|(_, shape)| shape)
    }

    /// The shape with `flashingFor( item, layer )`.
    pub fn certain(&self, layer: PcbLayerId) -> Option<&Shape> {
        match &self.hole {
            Some((on, shape)) if on.contains(layer) => Some(shape),
            _ => self.flashed(layer),
        }
    }
}

/// An item that becomes a node, found on the board but not built yet.
#[derive(Clone, Copy)]
pub(crate) struct Source<'a> {
    pub id: ItemId,
    pub item: &'a BoardItem,
    pub footprint: Option<(ItemId, &'a Footprint)>,
    /// The layer and the index of a zone's island.
    pub island: Option<(PcbLayerId, usize)>,
    pub rank: Rank,
    pub net: NetCode,
}

impl Source<'_> {
    /// `CN_LIST::Add`: the node, with no contacts yet, and its copper.
    pub fn build(&self, board: &Board, enabled: LayerSet) -> (Node, Copper) {
        let mut node = Node {
            id: self.id,
            footprint: self.footprint.map(|(id, _)| id),
            kind: NodeKind::Pad,
            rank: self.rank,
            valid: true,
            can_change_net: true,
            net: self.net,
            start_layer: 0,
            end_layer: 0,
            layers: LayerSet::new(),
            bounds: Bounds::of_point(Vector2I::new(0, 0)),
            anchors: Vec::new(),
            contacts: Vec::new(),
        };
        let mut copper = Copper::default();
        match self.item {
            BoardItem::Pad(pad) => self.add_pad(board, pad, enabled, &mut node, &mut copper),
            BoardItem::Via(via) => self.add_via(board, via, enabled, &mut node, &mut copper),
            BoardItem::Zone(zone) => self.add_zone(zone, &mut node),
            BoardItem::Track(track) => {
                node.kind = NodeKind::Track;
                let on = with_mask(track.layer, track.has_solder_mask);
                self.add_plain(board, track.layer, on, enabled, &mut node, &mut copper);
                node.anchors = vec![track.start, track.end];
            }
            BoardItem::Arc(arc) => {
                node.kind = NodeKind::Arc;
                let on = with_mask(arc.track.layer, arc.track.has_solder_mask);
                self.add_plain(board, arc.track.layer, on, enabled, &mut node, &mut copper);
                node.anchors = vec![arc.track.start, arc.track.end];
            }
            BoardItem::Shape(shape) => {
                node.kind = NodeKind::Shape;
                let on = with_mask(shape.layer, shape.has_solder_mask);
                self.add_plain(board, shape.layer, on, enabled, &mut node, &mut copper);
                let max_error = board.design_settings.legacy.max_error;
                node.anchors = connection_points(shape, max_error);
            }
            _ => node.valid = false,
        }
        // `CN_ITEM::BBox`; an island has its own. An item with no box has no copper.
        let fp = self.footprint.map(|(_, fp)| fp);
        if let Some(b) = bounding_box(board, self.item, fp) {
            node.bounds = Bounds::of_box(&b);
        }
        (node, copper)
    }

    /// The item's shape with `flashingFor( item, layer )` on a layer that isn't copper.
    pub fn certain_off_copper<'c>(
        &self,
        board: &Board,
        node: &Node,
        copper: &'c Copper,
        layer: PcbLayerId,
    ) -> Option<&'c Shape> {
        let fp = self.footprint.map(|(_, fp)| fp);
        let rest = copper.rest.get_or_init(|| {
            layers_of(LayerSet(node.layers.0 & !LayerSet::all_cu_mask().0))
                .filter_map(|l| {
                    let shape =
                        effective_shape(board, self.item, fp, l, flashing_for(self.item, l))?;
                    Some((l, shape))
                })
                .collect()
        });
        rest.iter().find(|(l, _)| *l == layer).map(|(_, s)| s)
    }

    /// An item with copper on one layer, and an opening in the mask over it when `on` has one.
    fn add_plain(
        &self,
        board: &Board,
        layer: PcbLayerId,
        on: LayerSet,
        enabled: LayerSet,
        node: &mut Node,
        copper: &mut Copper,
    ) {
        node.start_layer = ordinal(layer);
        node.end_layer = node.start_layer;
        node.layers = intersection(on, enabled);
        if let Some(shape) = effective_shape(board, self.item, None, layer, Flash::Always) {
            copper.rings.push((copper_of(node.layers), shape));
        }
    }

    /// `CN_LIST::Add( PAD* )`.
    fn add_pad(
        &self,
        board: &Board,
        pad: &Pad,
        enabled: LayerSet,
        node: &mut Node,
        copper: &mut Copper,
    ) {
        let fp = self.footprint.map(|(_, fp)| fp);
        let transform = fp.map(|fp| &fp.transform);
        node.kind = NodeKind::Pad;
        node.can_change_net = false;
        (node.start_layer, node.end_layer) = if pad.attribute() == PadAttrib::Pth {
            (0, 31)
        } else {
            // `GetLayerSet().CuStack().front()`.
            let first = layers_of(intersection(pad.layer_set(), LayerSet::all_cu_mask()))
                .map(ordinal)
                .min()
                .unwrap_or(0);
            (first, first)
        };
        node.layers = intersection(pad.layer_set(), enabled);
        let on_copper = copper_of(node.layers);
        self.add_stack(board, on_copper, &pad.padstack, copper);
        if pad.attribute() == PadAttrib::Pth {
            let on = layers_where(on_copper, |l| pad.conditionally_flashed(l));
            self.add_hole(board, on, copper);
        }

        // `std::set<VECTOR2I>`: each position once, by x and then y.
        node.anchors = pad
            .padstack
            .unique_layers()
            .into_iter()
            .map(|layer| shape_pos(pad, layer, transform))
            .collect();
        node.anchors.sort_unstable_by_key(|p| (p.x, p.y));
        node.anchors.dedup();
    }

    /// `CN_LIST::Add( PCB_VIA* )`.
    fn add_via(
        &self,
        board: &Board,
        via: &Via,
        enabled: LayerSet,
        node: &mut Node,
        copper: &mut Copper,
    ) {
        node.kind = NodeKind::Via;
        node.can_change_net = !via.is_free;
        node.start_layer = ordinal(via.padstack.drill.start);
        node.end_layer = ordinal(via.padstack.drill.end);
        node.layers = intersection(via.layer_set(board), enabled);
        let on_copper = copper_of(node.layers);
        self.add_stack(board, on_copper, &via.padstack, copper);
        let on = layers_where(on_copper, |l| via.conditionally_flashed(l));
        self.add_hole(board, on, copper);
        node.anchors = vec![via.position];
    }

    /// The flashed shape of each of the layers, one for all the layers the padstack gives the
    /// same copper.
    fn add_stack(
        &self,
        board: &Board,
        on: LayerSet,
        padstack: &lf_board::Padstack,
        copper: &mut Copper,
    ) {
        let fp = self.footprint.map(|(_, fp)| fp);
        let mut stacks = Vec::new();
        for layer in layers_of(on) {
            let props = padstack.copper_layer(layer);
            if let Some(i) = stacks.iter().position(|p| std::ptr::eq(*p, props)) {
                copper.rings[i].0.set(layer);
            } else if let Some(shape) = effective_shape(board, self.item, fp, layer, Flash::Always)
            {
                stacks.push(props);
                copper.rings.push((LayerSet::from_layers(&[layer]), shape));
            }
        }
    }

    /// The hole, where it is all the copper that is sure to be there.
    fn add_hole(&self, board: &Board, on: LayerSet, copper: &mut Copper) {
        let fp = self.footprint.map(|(_, fp)| fp);
        if let Some(layer) = layers_of(on).next()
            && let Some(shape) = effective_shape(board, self.item, fp, layer, Flash::Never)
        {
            copper.hole = Some((on, shape));
        }
    }

    /// The constructor of `CN_ZONE_LAYER`, and `BuildIndexes`.
    fn add_zone(&self, zone: &Zone, node: &mut Node) {
        let polygon = self
            .island
            .and_then(|(layer, i)| Some((layer, zone.filled.get(&layer)?.polys.get(i)?)));
        let Some((layer, polygon)) = polygon else {
            node.valid = false;
            return;
        };
        let fill = ZoneFill::new(polygon, zone.is_teardrop_area());
        node.can_change_net = false;
        node.start_layer = ordinal(layer);
        node.end_layer = node.start_layer;
        node.layers = LayerSet::from_layers(&[layer]);
        node.bounds = fill.bounds;
        node.kind = NodeKind::Zone {
            layer,
            fill: Arc::new(fill),
        };
    }
}

fn layers_where(set: LayerSet, test: impl Fn(PcbLayerId) -> bool) -> LayerSet {
    LayerSet::from_layers(&layers_of(set).filter(|l| test(*l)).collect::<Vec<_>>())
}

/// The copper layers of a set.
fn copper_of(set: LayerSet) -> LayerSet {
    intersection(set, LayerSet::all_cu_mask())
}

/// `GetLayerSet` of a track or a shape: its layer, and the mask over an outer one it opens.
fn with_mask(layer: PcbLayerId, has_solder_mask: bool) -> LayerSet {
    let mut set = LayerSet::from_layers(&[layer]);
    if has_solder_mask && layer == PcbLayerId::F_CU {
        set.set(PcbLayerId::F_MASK);
    }
    if has_solder_mask && layer == PcbLayerId::B_CU {
        set.set(PcbLayerId::B_MASK);
    }
    set
}

/// `flashingFor`: whether the item's copper is sure to be on `layer`. It is asked about mask
/// layers too, where a pad or via that drops copper from any unconnected layer counts as
/// conditional.
pub(crate) fn flashing_for(item: &BoardItem, layer: PcbLayerId) -> Flash {
    let conditional = match item {
        BoardItem::Pad(pad) => pad.conditionally_flashed(layer),
        BoardItem::Via(via) => via.conditionally_flashed(layer),
        _ => true,
    };
    if conditional {
        Flash::Never
    } else {
        Flash::Always
    }
}

/// `EDA_SHAPE::getCenter`.
fn shape_center(s: &PcbShape, max_error: i32) -> Vector2I {
    // `getBoundingBox().Centre()`: the line width widens the box evenly.
    let middle = |points: &[Vector2I]| {
        let b = points.iter().copied().map(Bounds::of_point);
        b.reduce(Bounds::merge).map_or(Vector2I::new(0, 0), |b| {
            let mid =
                |lo: i32, hi: i32| (i64::from(lo) + (i64::from(hi) - i64::from(lo)) / 2) as i32;
            Vector2I::new(mid(b.x0, b.x1), mid(b.y0, b.y1))
        })
    };
    match s.kind {
        ShapeKind::Arc => calc_arc_center(s.start, s.arc_mid, s.end),
        ShapeKind::Circle => s.start,
        ShapeKind::Segment => {
            let half = |a: i32, b: i32| ki_round((f64::from(a) + f64::from(b)) / 2.0);
            Vector2I::new(half(s.start.x, s.end.x), half(s.start.y, s.end.y))
        }
        ShapeKind::Rectangle => middle(&[s.start, s.end]),
        ShapeKind::Poly => middle(&poly_points(s)),
        ShapeKind::Bezier => {
            middle(&BezierPoly::cubic(s.start, s.bezier_c1, s.bezier_c2, s.end).get_poly(max_error))
        }
        ShapeKind::Ellipse | ShapeKind::EllipseArc => s.ellipse.center,
    }
}

/// The points of a polygon's outlines, without its holes.
fn poly_points(s: &PcbShape) -> Vec<Vector2I> {
    (0..s.poly.outline_count())
        .flat_map(|i| polyline_of(s.poly.outline(i)).points)
        .collect()
}

/// `PCB_SHAPE::GetConnectionPoints`.
pub(crate) fn connection_points(s: &PcbShape, max_error: i32) -> Vec<Vector2I> {
    if s.fill == FillMode::FilledShape {
        return vec![shape_center(s, max_error)];
    }
    let v = Vector2I::new;
    let e = &s.ellipse;
    let (phi_sin, phi_cos) = e.rotation.as_radians().sin_cos();
    match s.kind {
        ShapeKind::Circle => {
            // `GetRadius`: at least 1.
            let (dx, dy) = (
                f64::from(s.end.x) - f64::from(s.start.x),
                f64::from(s.end.y) - f64::from(s.start.y),
            );
            let length = (dx * dx + dy * dy).sqrt();
            let r = ki_round(length.min(f64::from(i32::MAX) / 2.0)).max(1);
            [v(0, r), v(r, 0), v(0, -r), v(-r, 0)]
                .map(|p| p + s.start)
                .to_vec()
        }
        ShapeKind::Arc => vec![s.arc_mid, s.start, s.end],
        ShapeKind::Segment | ShapeKind::Bezier => vec![s.start, s.end],
        ShapeKind::Poly => poly_points(s),
        ShapeKind::Rectangle => vec![s.start, v(s.end.x, s.start.y), s.end, v(s.start.x, s.end.y)],
        ShapeKind::Ellipse => {
            let (a, b) = (f64::from(e.major_radius), f64::from(e.minor_radius));
            [
                (a * phi_cos, a * phi_sin),
                (-a * phi_cos, -a * phi_sin),
                (-b * phi_sin, b * phi_cos),
                (b * phi_sin, -b * phi_cos),
            ]
            .map(|(x, y)| e.center + v(ki_round(x), ki_round(y)))
            .to_vec()
        }
        ShapeKind::EllipseArc => {
            let at = |theta: f64| {
                let lx = f64::from(e.major_radius) * theta.cos();
                let ly = f64::from(e.minor_radius) * theta.sin();
                e.center
                    + v(
                        ki_round(lx * phi_cos - ly * phi_sin),
                        ki_round(lx * phi_sin + ly * phi_cos),
                    )
            };
            let start = e.start_angle.as_radians();
            let mut end = e.end_angle.as_radians();
            if end < start {
                end += 2.0 * std::f64::consts::PI;
            }
            vec![at(start), at(end), at(0.5 * (start + end))]
        }
    }
}

// ---------------------------------------------------------------------------------------
// Zone islands

/// The copper of one zone island: `CN_ZONE_LAYER`'s outline and index.
#[derive(Debug)]
pub(crate) struct ZoneFill {
    /// The points of the outline, as the file gave them.
    pub outline: Vec<Vector2I>,
    pub bounds: Bounds,
    area: FillArea,
}

#[derive(Debug)]
enum FillArea {
    /// A teardrop is tested as the outline it is, with no triangles in KiCad either.
    Teardrop(Shape),
    Edges(Bands),
}

/// The edges of an outline and its holes, in bands of equal height. An edge is in every band it
/// passes through.
#[derive(Debug, Default)]
struct Bands {
    top: i64,
    height: i64,
    /// Where each band starts in `edges`, with the end of the last.
    starts: Vec<u32>,
    edges: Vec<Seg>,
}

impl ZoneFill {
    fn new(polygon: &[ShapeLineChain], teardrop: bool) -> ZoneFill {
        let outline = polygon.first().map(ring_points).unwrap_or_default();
        let mut bounds = outline
            .iter()
            .copied()
            .map(Bounds::of_point)
            .reduce(Bounds::merge)
            .unwrap_or(Bounds::of_point(Vector2I::new(0, 0)));
        // The arcs can reach past the points.
        for arc in polygon.first().iter().flat_map(|ring| &ring.arcs) {
            let shape = Shape::Arc {
                arc: *arc,
                width: arc.width,
            };
            if let Some(b) = shape.bbox() {
                bounds = bounds.merge(Bounds::of_box(&b));
            }
        }
        let area = if teardrop {
            let mut chain = polygon.first().cloned().unwrap_or_default();
            chain.set_closed(true);
            FillArea::Teardrop(Shape::chain(chain, 0))
        } else {
            let mut edges = Vec::new();
            for (i, ring) in polygon.iter().enumerate() {
                let points = if i == 0 {
                    without_spikes(&outline)
                } else {
                    without_spikes(&ring_points(ring))
                };
                // No area means no triangles, whatever the holes.
                if i == 0 && points.is_empty() {
                    break;
                }
                let next = points.iter().cycle().skip(1);
                edges.extend(points.iter().zip(next).map(|(a, b)| Seg::new(*a, *b)));
            }
            FillArea::Edges(Bands::new(edges))
        };
        ZoneFill {
            outline,
            bounds,
            area,
        }
    }

    /// `CN_ZONE_LAYER::ContainsPoint`: a point on the edge is inside.
    pub fn contains_point(&self, p: Vector2I) -> bool {
        match &self.area {
            FillArea::Teardrop(shape) => shape.collides_point(p),
            FillArea::Edges(bands) => self.bounds.contains(p) && bands.contains_point(p),
        }
    }

    /// `CN_ZONE_LAYER::Collide`.
    pub fn collides(&self, shape: &Shape) -> bool {
        match &self.area {
            FillArea::Teardrop(outline) => shape.collides(outline),
            FillArea::Edges(bands) => match shape {
                Shape::Compound(parts) => parts.iter().any(|s| bands.collides(s)),
                single => bands.collides(single),
            },
        }
    }
}

/// A ring's points, with its arcs cut into lines and no repeat of the first at the end.
fn ring_points(ring: &ShapeLineChain) -> Vec<Vector2I> {
    let mut points = if ring.arcs.is_empty() {
        ring.points.clone()
    } else {
        polyline_of(ring).points
    };
    if points.len() > 1 && points.first() == points.last() {
        points.pop();
    }
    points
}

/// Whether the ring goes from `a` to `b` and straight back towards where it came from.
fn folds_back(a: Vector2I, b: Vector2I, c: Vector2I) -> bool {
    let wide = |p: Vector2I, q: Vector2I| {
        (
            i128::from(q.x) - i128::from(p.x),
            i128::from(q.y) - i128::from(p.y),
        )
    };
    let (u, w) = (wide(a, b), wide(b, c));
    u.0 * w.1 == u.1 * w.0 && u.0 * w.0 + u.1 * w.1 < 0
}

/// The ring without repeated points and without the lines that run out and back, which hold no
/// area. Empty when nothing is left.
fn without_spikes(points: &[Vector2I]) -> Vec<Vector2I> {
    let mut out: Vec<Vector2I> = Vec::with_capacity(points.len());
    for p in points {
        while let [.., a, b] = out[..]
            && folds_back(a, b, *p)
        {
            out.pop();
        }
        if out.last() != Some(p) {
            out.push(*p);
        }
    }
    // The ends meet too.
    let mut first = 0;
    while out.len() - first >= 3 {
        let (a, b) = (out[out.len() - 2], out[out.len() - 1]);
        let (c, d) = (out[first], out[first + 1]);
        if b == c || folds_back(a, b, c) {
            out.pop();
        } else if folds_back(b, c, d) {
            first += 1;
        } else {
            break;
        }
    }
    out.drain(..first);
    if out.len() < 3 {
        out.clear();
    }
    out
}

impl Bands {
    fn new(edges: Vec<Seg>) -> Bands {
        let (Some(top), Some(bottom)) = (
            edges.iter().map(|e| e.a.y).min(),
            edges.iter().map(|e| e.a.y).max(),
        ) else {
            return Bands::default();
        };
        let (top, bottom) = (i64::from(top), i64::from(bottom));
        // About two edges start in each band, unless long edges would then be in too many.
        let mut count = (edges.len() / 2).clamp(1, 1 << 14) as i64;
        let mut out = Bands::default();
        loop {
            out.top = top;
            out.height = (bottom - top) / count + 1;
            let held: i64 = edges
                .iter()
                .map(|e| {
                    let (a, b) = out.rows(e);
                    (b - a + 1) as i64
                })
                .sum();
            if count == 1 || held <= 6 * edges.len() as i64 {
                break;
            }
            count /= 2;
        }

        let mut starts = vec![0_u32; count as usize + 1];
        for edge in &edges {
            let (a, b) = out.rows(edge);
            for row in a..=b {
                starts[row + 1] += 1;
            }
        }
        for i in 1..starts.len() {
            starts[i] += starts[i - 1];
        }
        let mut at = starts.clone();
        out.edges = vec![edges[0]; starts[count as usize] as usize];
        for edge in &edges {
            let (a, b) = out.rows(edge);
            for row in &mut at[a..=b] {
                out.edges[*row as usize] = *edge;
                *row += 1;
            }
        }
        out.starts = starts;
        out
    }

    /// The band `y` is in, which is below 0 or past the last for a point outside.
    fn row(&self, y: i32) -> i64 {
        (i64::from(y) - self.top).div_euclid(self.height)
    }

    /// The first and last bands of an edge.
    fn rows(&self, e: &Seg) -> (usize, usize) {
        let (a, b) = (self.row(e.a.y), self.row(e.b.y));
        (a.min(b) as usize, a.max(b) as usize)
    }

    fn band(&self, row: usize) -> &[Seg] {
        &self.edges[self.starts[row] as usize..self.starts[row + 1] as usize]
    }

    /// Whether `p` is inside (`PointInside`) or on an edge (`SEG::NearestPoint` gives `p`).
    fn contains_point(&self, p: Vector2I) -> bool {
        if self.edges.is_empty() {
            return false;
        }
        let row = self.row(p.y);
        if row < 0 || row + 1 >= self.starts.len() as i64 {
            return false;
        }
        let mut inside = false;
        for e in self.band(row as usize) {
            let (a, b) = (e.a, e.b);
            if p.x > a.x.max(b.x) {
                continue;
            }
            let crosses = (a.y >= p.y) != (b.y >= p.y);
            if p.x < a.x.min(b.x) {
                inside ^= crosses;
                continue;
            }
            if p.y >= a.y.min(b.y) && p.y <= a.y.max(b.y) && e.nearest_point(p) == p {
                return true;
            }
            if crosses {
                let wide = |v: i32| i64::from(v);
                let d = rescale(
                    wide(b.x) - wide(a.x),
                    wide(p.y) - wide(a.y),
                    wide(b.y) - wide(a.y),
                );
                inside ^= wide(p.x) - wide(a.x) < d;
            }
        }
        inside
    }

    /// `AnyTriangleHit( shape )` for a shape that isn't a compound: some of it is inside, or an
    /// edge of the fill touches it.
    fn collides(&self, shape: &Shape) -> bool {
        let (Some(bbox), Some(within)) = (shape.bbox(), a_point_of(shape)) else {
            return false;
        };
        if self.edges.is_empty() {
            return false;
        }
        if self.contains_point(within) {
            return true;
        }
        let b = Bounds::of_box(&bbox);
        let last = self.starts.len() as i64 - 2;
        let (from, to) = (self.row(b.y0).max(0), self.row(b.y1).min(last));
        (from..=to).any(|row| {
            self.band(row as usize).iter().any(|e| {
                let near = Bounds::of_point(e.a).merge(Bounds::of_point(e.b));
                // An edge in several of these bands is tested in the first.
                near.intersects(&b) && self.row(near.y0).max(from) == row && edge_touches(e, shape)
            })
        })
    }
}

/// The point of a shape KiCad asks `PointInside` about when it tests it against a triangle.
fn a_point_of(shape: &Shape) -> Option<Vector2I> {
    match shape {
        Shape::Circle(c) => Some(c.center),
        Shape::Segment { seg, .. } => Some(seg.a),
        Shape::Rect(r) => {
            let mut r = *r;
            r.normalize();
            Some(r.center())
        }
        Shape::Arc { arc, .. } => Some(arc.start),
        Shape::Simple(outline) | Shape::Chain { chain: outline, .. } => {
            outline.points().first().copied()
        }
        Shape::Compound(_) => None,
    }
}

/// Whether an edge of the fill touches a shape, as an edge of a triangle would.
fn edge_touches(e: &Seg, shape: &Shape) -> bool {
    // The same test as an outline's, without building one. The edge is measured against a
    // track as an outline measures it, which halves an odd width downwards.
    let line = |seg: &Seg, width: i32| {
        let d = e.squared_distance_to(seg);
        let reach = i64::from(width / 2);
        d == 0 || d < reach * reach
    };
    match shape {
        Shape::Segment { seg, width } => line(seg, *width),
        Shape::Arc { arc, width }
            if arc_is_effective_line(&ShapeArc {
                width: *width,
                ..*arc
            }) =>
        {
            line(&Seg::new(arc.start, arc.end), *width)
        }
        Shape::Simple(_) | Shape::Chain { .. } => {
            Shape::simple(ShapeLineChain::from_points(vec![e.a, e.b], true)).collides(shape)
        }
        _ => Shape::Segment { seg: *e, width: 0 }.collides(shape),
    }
}

#[cfg(test)]
mod tests {
    use lf_geom::{Box2I, Circle};

    use super::*;

    fn v(x: i32, y: i32) -> Vector2I {
        Vector2I::new(x, y)
    }

    /// A repeatable run of numbers from `-reach` to `reach`.
    fn numbers() -> impl FnMut(i32) -> i32 {
        let mut state = 99_u64;
        move |reach| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            ((state >> 33) % (2 * reach as u64 + 1)) as i32 - reach
        }
    }

    /// A ring of `n` points round the origin that doesn't cross itself.
    fn star(n: usize, next: &mut impl FnMut(i32) -> i32) -> Vec<Vector2I> {
        (0..n)
            .map(|i| {
                let a = std::f64::consts::TAU * i as f64 / n as f64;
                let r = f64::from(700 + next(300));
                v((r * a.cos()) as i32, (r * a.sin()) as i32)
            })
            .collect()
    }

    fn fill(points: &[Vector2I]) -> ZoneFill {
        ZoneFill::new(&[ShapeLineChain::from_points(points.to_vec(), true)], false)
    }

    #[test]
    fn a_fill_answers_as_its_outline_does() {
        let mut next = numbers();
        let (mut hits, mut misses) = (0, 0);
        for n in [3, 4, 7, 40, 400] {
            let ring = star(n, &mut next);
            let fill = fill(&ring);
            let outline = Shape::simple(ShapeLineChain::from_points(ring.clone(), true));
            for p in &ring {
                assert!(fill.contains_point(*p), "corner {p:?} of {n}");
            }
            for _ in 0..2000 {
                let p = v(next(1100), next(1100));
                let inside = outline.collides_point(p);
                assert_eq!(fill.contains_point(p), inside, "{p:?} in {ring:?}");

                let q = p + v(next(200), next(200));
                let r = p + v(next(200), next(200));
                let width = 10 + next(9);
                for shape in [
                    Shape::Circle(Circle::new(p, width)),
                    Shape::Segment {
                        seg: Seg::new(p, q),
                        width,
                    },
                    Shape::Segment {
                        seg: Seg::new(p, p),
                        width,
                    },
                    Shape::Rect(Box2I::new(p, v(width, 2 * width))),
                    Shape::simple(ShapeLineChain::from_points(vec![p, q, r], true)),
                    Shape::Arc {
                        arc: ShapeArc {
                            start: p,
                            mid: q,
                            end: r,
                            width,
                        },
                        width,
                    },
                ] {
                    let touches = outline.collides(&shape);
                    assert_eq!(fill.collides(&shape), touches, "{shape:?} and {ring:?}");
                    if touches {
                        hits += 1;
                    } else {
                        misses += 1;
                    }
                }
            }
        }
        assert!(hits > 10_000 && misses > 10_000, "{hits} and {misses}");
    }

    #[test]
    fn a_shape_round_the_whole_fill_touches_it() {
        let fill = fill(&[v(0, 0), v(10, 0), v(10, 10), v(0, 10)]);
        let around = [v(-90, -90), v(90, -90), v(90, 90), v(-90, 90)];
        assert!(fill.collides(&Shape::Circle(Circle::new(v(40, 40), 100))));
        assert!(fill.collides(&Shape::Rect(Box2I::new(v(-90, -90), v(180, 180)))));
        assert!(fill.collides(&Shape::simple(ShapeLineChain::from_points(
            around.to_vec(),
            true
        ))));
    }

    #[test]
    fn a_hole_is_outside() {
        let ring = |r: i32| {
            ShapeLineChain::from_points(vec![v(-r, -r), v(r, -r), v(r, r), v(-r, r)], true)
        };
        let fill = ZoneFill::new(&[ring(100), ring(50)], false);
        assert!(!fill.contains_point(v(0, 0)));
        assert!(fill.contains_point(v(50, 0)));
        assert!(fill.contains_point(v(75, 0)));
        assert!(!fill.collides(&Shape::Circle(Circle::new(v(0, 0), 50))));
        assert!(fill.collides(&Shape::Circle(Circle::new(v(0, 0), 51))));
    }

    #[test]
    fn spikes_and_repeats_are_dropped() {
        let square = [v(0, 0), v(10, 0), v(10, 10), v(0, 10)];
        assert_eq!(without_spikes(&square), square);
        // In the middle, twice over, and across the ends.
        let mid = [
            v(0, 0),
            v(10, 0),
            v(20, 0),
            v(30, 0),
            v(20, 0),
            v(10, 0),
            v(10, 10),
            v(0, 10),
        ];
        assert_eq!(without_spikes(&mid), square);
        let ends = [v(-5, 0), v(0, 0), v(10, 0), v(10, 10), v(0, 10), v(0, 0)];
        assert_eq!(
            without_spikes(&ends),
            [v(0, 0), v(10, 0), v(10, 10), v(0, 10)]
        );
        let last = [v(0, 0), v(10, 0), v(10, 10), v(0, 10), v(0, -5)];
        assert_eq!(without_spikes(&last), square);
        assert!(without_spikes(&[v(0, 0), v(10, 0), v(5, 0)]).is_empty());
        assert!(without_spikes(&[v(3, 3); 5]).is_empty());
        assert!(without_spikes(&[]).is_empty());
    }

    #[test]
    fn a_shape_offers_kicads_connection_points() {
        let mut s = PcbShape {
            kind: ShapeKind::Rectangle,
            start: v(0, 0),
            end: v(10, 20),
            ..PcbShape::default()
        };
        assert_eq!(
            connection_points(&s, 5000),
            [v(0, 0), v(10, 0), v(10, 20), v(0, 20)]
        );
        s.kind = ShapeKind::Circle;
        s.end = v(7, 0);
        assert_eq!(
            connection_points(&s, 5000),
            [v(0, 7), v(7, 0), v(0, -7), v(-7, 0)]
        );
        s.kind = ShapeKind::Arc;
        s.arc_mid = v(3, 3);
        assert_eq!(connection_points(&s, 5000), [v(3, 3), v(0, 0), v(7, 0)]);
        s.kind = ShapeKind::Rectangle;
        s.end = v(10, 20);
        s.fill = FillMode::FilledShape;
        assert_eq!(connection_points(&s, 5000), [v(5, 10)]);
        s.kind = ShapeKind::Ellipse;
        s.fill = FillMode::NoFill;
        s.ellipse.center = v(100, 100);
        s.ellipse.major_radius = 50;
        s.ellipse.minor_radius = 20;
        assert_eq!(
            connection_points(&s, 5000),
            [v(150, 100), v(50, 100), v(100, 120), v(100, 80)]
        );
    }
}
