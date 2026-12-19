// Ported from KiCad: pcbnew/connectivity/connectivity_items.h (CN_ITEM, CN_ZONE_LAYER), pcbnew/connectivity/connectivity_items.cpp (CN_LIST::Add, CN_ITEM::AnchorCount, GetAnchor, CN_ZONE_LAYER::GetAnchor), pcbnew/pcb_shape.cpp (PCB_SHAPE::GetConnectionPoints), common/eda_shape.cpp (EDA_SHAPE::getCenter, getPosition) @ 2608f6001b
// Deliberate differences: (1) A node names its board item by ID, and its neighbours by their place in the node list. (2) KiCad orders an item's neighbours by address. Here each node has a rank, its place in the order KiCad holds the items in after loading the file: zones (by layer, then island), tracks with arcs and vias, pads by footprint, then drawings. (3) KiCad's `Dirty` flag and cluster links are left out. (4) A node keeps whether its pad is a free one, which KiCad asks the pad.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The items of the connectivity engine: one node for each pad, track, arc, via and copper
//! shape, and one for each island of a zone's fill.

use std::sync::{Arc, OnceLock};

use smallvec::{SmallVec, smallvec};

use lf_board::pad_shape::shape_pos;
use lf_board::pcb_shape::FillMode;
use lf_board::solder_mask::with_mask_over;
use lf_board::{
    Board, BoardItem, Flash, Footprint, ItemId, LayerSet, Pad, PadAttrib, PcbLayerId,
    Shape as PcbShape, ShapeKind, Via, Zone, bounding_box, effective_shape,
};
use lf_geom::arc::calc_arc_center;
use lf_geom::{BezierPoly, Shape, Vector2I, ki_round, maths, polyline_of};

use crate::rtree::Bounds;
use crate::zone_fill::ZoneFill;

/// A net by its place in the board's net list plus one. 0 is no net, or an empty name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct NetCode(pub u32);

/// Where a node comes in the engine's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Rank {
    /// Zones, then tracks, pads and drawings.
    pub group: u8,
    /// The item's place among the board's children, for a pad its footprint's, as a number
    /// that need only be in the list's order: [`RANK_STEP`] apart after a build, so that an
    /// item put between two takes a number between theirs and no other changes.
    pub item: u64,
    /// The pad within its footprint, or the island within its zone.
    pub part: u32,
}

/// The step between the ranks of neighbouring items after a build: an item put between two
/// takes the rank halfway between theirs, so 32 can go between the same two before every node
/// is ranked again.
pub(crate) const RANK_STEP: u64 = 1 << 32;

/// The rank of the item at `place` among the board's children, after a build. None is 0,
/// which leaves room before the first.
pub(crate) fn spaced(place: usize) -> u64 {
    (place as u64 + 1) * RANK_STEP
}

/// What a node stands for.
#[derive(Debug, Clone)]
pub(crate) enum NodeKind {
    /// One island of a zone's fill on one layer (`CN_ZONE_LAYER`).
    Zone {
        layer: PcbLayerId,
        fill: Arc<ZoneFill>,
        /// Its place among the zone's islands on the layer.
        island: u32,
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
    /// `PAD::IsFreePad`: a pad that has no say in its cluster's net.
    pub free_pad: bool,
    pub net: NetCode,
    /// The copper layers it spans, as ordinals from 0 for F.Cu to 31 for B.Cu. A pad that isn't
    /// plated through spans only its first.
    pub start_layer: u8,
    pub end_layer: u8,
    /// The enabled layers the item is on (`GetLayerSet`), solder mask and all.
    pub layers: LayerSet,
    pub bounds: Bounds,
    /// `m_anchors`: where a connection can end. A zone island has none.
    pub anchors: Anchors,
    /// `m_connected`: the nodes it touches, and the pads a jumper joins it to, in order of rank.
    /// A jumper pad can be among its own, as in KiCad.
    pub contacts: Contacts,
}

/// A node's anchors. Most items have one or two, which are kept in the node.
pub(crate) type Anchors = SmallVec<[Vector2I; 2]>;

/// A node's contacts. Most items have a few, which are kept in the node.
pub(crate) type Contacts = SmallVec<[u32; 4]>;

/// The nodes of an item. Only a zone has more than one, one for each island.
pub(crate) type ItemNodes = SmallVec<[u32; 2]>;

impl Node {
    /// The node without its contacts.
    pub fn detached(&self) -> Node {
        Node {
            id: self.id,
            footprint: self.footprint,
            kind: self.kind.clone(),
            rank: self.rank,
            valid: self.valid,
            can_change_net: self.can_change_net,
            free_pad: self.free_pad,
            net: self.net,
            start_layer: self.start_layer,
            end_layer: self.end_layer,
            layers: self.layers,
            bounds: self.bounds,
            anchors: self.anchors.clone(),
            contacts: Contacts::new(),
        }
    }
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
            free_pad: false,
            net: self.net,
            start_layer: 0,
            end_layer: 0,
            layers: LayerSet::new(),
            bounds: Bounds::of_point(Vector2I::new(0, 0)),
            anchors: Anchors::new(),
            contacts: Contacts::new(),
        };
        let mut copper = Copper::default();
        match self.item {
            BoardItem::Pad(pad) => self.add_pad(board, pad, enabled, &mut node, &mut copper),
            BoardItem::Via(via) => self.add_via(board, via, enabled, &mut node, &mut copper),
            BoardItem::Zone(zone) => self.add_zone(zone, &mut node),
            BoardItem::Track(track) => {
                node.kind = NodeKind::Track;
                let on = with_mask_over(track.layer, track.has_solder_mask);
                self.add_plain(board, track.layer, on, enabled, &mut node, &mut copper);
                node.anchors = smallvec![track.start, track.end];
            }
            BoardItem::Arc(arc) => {
                node.kind = NodeKind::Arc;
                let on = with_mask_over(arc.track.layer, arc.track.has_solder_mask);
                self.add_plain(board, arc.track.layer, on, enabled, &mut node, &mut copper);
                node.anchors = smallvec![arc.track.start, arc.track.end];
            }
            BoardItem::Shape(shape) => {
                node.kind = NodeKind::Shape;
                let on = with_mask_over(shape.layer, shape.has_solder_mask);
                self.add_plain(board, shape.layer, on, enabled, &mut node, &mut copper);
                let max_error = board.design_settings.legacy.max_error;
                node.anchors = connection_points(shape, max_error).into();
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
        node.free_pad = pad.is_free_pad();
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
        node.anchors = smallvec![via.position];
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
            island: self.island.map_or(0, |(_, i)| i as u32),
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

/// `PCB_SHAPE::GetPosition`.
pub(crate) fn shape_position(s: &PcbShape, max_error: i32) -> Vector2I {
    match s.kind {
        ShapeKind::Arc | ShapeKind::Ellipse | ShapeKind::EllipseArc => shape_center(s, max_error),
        ShapeKind::Poly => poly_points(s).first().copied().unwrap_or(s.start),
        _ => s.start,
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
    let (phi_sin, phi_cos) = maths::sin_cos(e.rotation.as_radians());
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
                let lx = f64::from(e.major_radius) * maths::cos(theta);
                let ly = f64::from(e.minor_radius) * maths::sin(theta);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn v(x: i32, y: i32) -> Vector2I {
        Vector2I::new(x, y)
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
