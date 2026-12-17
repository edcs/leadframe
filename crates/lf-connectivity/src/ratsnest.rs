// Ported from KiCad: pcbnew/ratsnest/ratsnest_data.cpp (RN_NET: AddCluster, compute, TRIANGULATOR_STATE::Triangulate, areNodesColinear, kruskalMST, OptimizeRNEdges), pcbnew/ratsnest/ratsnest_data.h (RN_NET::GetEdges), pcbnew/connectivity/connectivity_data.cpp (internalRecalculateRatsnest, updateRatsnest), pcbnew/connectivity/connectivity_items.cpp (CN_ANCHOR::ConnectedItemsCount), libs/kimath/src/geometry/shape_line_chain.cpp (SHAPE_LINE_CHAIN::ClosestSegmentsFast, closestSegmentsBelow), libs/kimath/src/geometry/seg.cpp (SEG::NearestPoints), pcbnew/pad.cpp (PAD::HitTest), pcbnew/pcb_track.cpp (PCB_TRACK::HitTest, PCB_VIA::HitTest) @ 2608f6001b
// Deliberate differences: (1) The anchors of a cluster are joined in the forest at the start, where KiCad makes edges of no weight for it. (2) KiCad's sorts of clusters by net and of outline pieces by distance aren't stable ones; here what is level keeps its order. It can decide which of several anchors on one spot a line names. (3) Distances are worked out in 64 bits and the test for points on one line in 128, where KiCad's overflow for points more than 2.1 m apart. (4) Points that aren't on one line but that the triangulation can't cut are joined in a chain; KiCad throws. (5) `HitTest` of an arc, a shape or a custom pad asks the effective shape, which is the same to a nanometre, or to the board's maximum error for a curve of a custom pad. `PAD::HitTest`'s quick test by radius is left out. (6) Every net is worked out, as there are no dirty flags, and every line is visible. `NearestBicoloredPair`, for an item being dragged, isn't here.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The ratsnest: for each net, the shortest lines that would join what copper leaves apart.

use lf_board::pad_shape::{
    PadPolygon, effective_hole_shape, round_rect_radius, transform_shape_to_polygon,
};
use lf_board::solder_mask::with_mask_over;
use lf_board::{Board, BoardItem, Footprint, ItemId, Kiid, LayerSet, Pad};
use lf_geom::units::rounded_hypot;
use lf_geom::{Seg, Shape, ShapeLineChain, Vector2I};

use crate::algo::{Build, Cluster, Follow, in_blocks, search_clusters};
use crate::delaunator::{INVALID_INDEX, Point, triangulate};
use crate::filter_kruskal::filter_kruskal;
use crate::items::{NetCode, NodeKind};
use crate::union_find::UnionFind;
use crate::zone_fill::ZoneFill;

/// One end of a missing connection: a place on an item. On a zone it is on the edge of a fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct End {
    pub id: ItemId,
    pub pos: Vector2I,
}

/// A missing connection (`CN_EDGE`), from one group of joined items of a net to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unconnected {
    pub net: NetCode,
    pub from: End,
    pub to: End,
}

impl Unconnected {
    /// `GetLength`: the length of the straight line, to the nearest nanometre.
    pub fn length(&self) -> i64 {
        distance(self.from.pos, self.to.pos)
    }
}

/// `CN_ANCHOR`: where a line can end. Zones have none until a line is moved onto one.
#[derive(Debug, Clone, Copy)]
struct Anchor {
    pos: Vector2I,
    node: u32,
    /// The place of its cluster among the net's.
    cluster: u32,
}

/// `CN_EDGE`. The ends are places in the net's list of anchors, which is in order of position,
/// so they stand for KiCad's tags and for the positions it orders edges by.
#[derive(Debug, Clone, Copy)]
struct Edge {
    weight: i64,
    from: u32,
    to: u32,
}

/// `internalRecalculateRatsnest`: the missing connections, in order of net and then as
/// `RN_NET::GetEdges` gives them.
pub(crate) fn unconnected(build: &Build, threads: usize) -> Vec<Unconnected> {
    let clusters = search_clusters(&build.nodes, Follow::Ratsnest);
    let nets: Vec<&[Cluster]> = clusters
        .chunk_by(|a, b| a.origin_net == b.origin_net)
        // One cluster has nothing to be joined to.
        .filter(|clusters| clusters.len() > 1)
        .collect();
    in_blocks(threads, nets.len(), |range, out| {
        for clusters in &nets[range] {
            net_lines(build, clusters, out);
        }
    })
}

/// `UpdateNet` and `OptimizeRNEdges` for one net, then `GetEdges`.
fn net_lines(build: &Build, clusters: &[Cluster], out: &mut Vec<Unconnected>) {
    let anchors = anchors_of(build, clusters);
    let mut lines: Vec<(i64, Unconnected)> = compute(build, &anchors)
        .into_iter()
        .map(|edge| {
            let ends = [edge.from, edge.to].map(|a| anchors[a as usize]);
            let (from, to) = optimize(build, ends[0], ends[1]);
            let net = clusters[0].origin_net;
            (edge.weight, Unconnected { net, from, to })
        })
        .collect();
    // `CN_EDGE::StableSortCompare`.
    lines.sort_by_key(|(weight, line)| (line.from.pos.x, line.from.pos.y, *weight));
    out.extend(lines.into_iter().map(|(_, line)| line));
}

/// `AddCluster` for each of a net's clusters: their anchors, in order of position.
fn anchors_of(build: &Build, clusters: &[Cluster]) -> Vec<Anchor> {
    let mut anchors = Vec::new();
    for (at, cluster) in clusters.iter().enumerate() {
        for n in &cluster.items {
            anchors.extend(build.nodes[*n as usize].anchors.iter().map(|pos| Anchor {
                pos: *pos,
                node: *n,
                cluster: at as u32,
            }));
        }
    }
    anchors.sort_by_key(|a| (a.pos.x, a.pos.y));
    anchors
}

/// `RN_NET::compute`.
fn compute(build: &Build, anchors: &[Anchor]) -> Vec<Edge> {
    if let [a, b] = anchors {
        let missing = a.cluster != b.cluster;
        let edge = Edge {
            weight: 0,
            from: 0,
            to: 1,
        };
        return missing.then_some(edge).into_iter().collect();
    }
    let mut edges = Vec::with_capacity(3 * anchors.len());
    candidates(build, anchors, &mut edges);
    spanning_tree(anchors, &mut edges)
}

/// `Triangulate`: the edges that the shortest lines are among.
fn candidates(build: &Build, anchors: &[Anchor], edges: &mut Vec<Edge>) {
    // The first anchor on each spot, and where the spots end.
    let mut spots: Vec<u32> = Vec::with_capacity(anchors.len() + 1);
    for (i, a) in anchors.iter().enumerate() {
        if i == 0 || anchors[i - 1].pos != a.pos {
            spots.push(i as u32);
        }
    }
    let count = spots.len();
    spots.push(anchors.len() as u32);
    if count == 0 {
        return;
    }
    if count == 1 {
        // All on one spot, but maybe not on one layer.
        let layers = |a: &Anchor| layer_set(build.board, build.sources[a.node as usize].item);
        for (i, pair) in anchors.windows(2).enumerate() {
            if layers(&pair[0]).0 & layers(&pair[1]).0 == 0 {
                edges.push(Edge {
                    // Not 0, or it would count as joined.
                    weight: 1,
                    from: i as u32,
                    to: i as u32 + 1,
                });
            }
        }
        return;
    }

    let at = |spot: usize| anchors[spots[spot] as usize].pos;
    let mut add = |a: usize, b: usize| {
        edges.push(Edge {
            weight: distance(at(a), at(b)),
            from: spots[a],
            to: spots[b],
        });
    };
    let mut cut = Default::default();
    if !on_one_line(count, at) {
        let points: Vec<Point> = (0..count)
            .map(|i| Point {
                x: f64::from(at(i).x),
                y: f64::from(at(i).y),
            })
            .collect();
        cut = triangulate(&points);
    }
    if cut.triangles.is_empty() {
        for i in 1..count {
            add(i - 1, i);
        }
    }
    for (e, opposite) in cut.halfedges.iter().enumerate() {
        // The lower half of each pair, and the hull, so each edge comes once.
        if *opposite == INVALID_INDEX || *opposite >= e {
            let next = if e % 3 == 2 { e - 2 } else { e + 1 };
            add(cut.triangles[e], cut.triangles[next]);
        }
    }

    // The anchors on one spot, a cluster at a time, in the order the clusters are met.
    for spot in spots.windows(2).filter(|s| s[1] - s[0] > 1) {
        let mut firsts: Vec<(u32, u32)> = (spot[0]..spot[1])
            .map(|a| (anchors[a as usize].cluster, a))
            .collect();
        firsts.sort_unstable();
        let mut groups: Vec<(u32, u32)> = firsts
            .chunk_by(|a, b| a.0 == b.0)
            .map(|group| (group[0].1, group[group.len() - 1].1))
            .collect();
        groups.sort_unstable();
        for pair in groups.windows(2) {
            edges.push(Edge {
                weight: 1,
                from: pair[0].1,
                to: pair[1].0,
            });
        }
    }
}

/// `areNodesColinear`, for `count` different points.
fn on_one_line(count: usize, at: impl Fn(usize) -> Vector2I) -> bool {
    let from_first = |i: usize| {
        let (p, o) = (at(i), at(0));
        (
            i128::from(p.x) - i128::from(o.x),
            i128::from(p.y) - i128::from(o.y),
        )
    };
    count <= 2 || {
        let v0 = from_first(1);
        (2..count).all(|i| {
            let v1 = from_first(i);
            v0.0 * v1.1 == v0.1 * v1.0
        })
    }
}

/// `kruskalMST`: the edges to draw, shortest first.
fn spanning_tree(anchors: &[Anchor], edges: &mut [Edge]) -> Vec<Edge> {
    let mut forest = UnionFind::new(anchors.len());
    let clusters = anchors.iter().map(|a| a.cluster as usize + 1).max();
    let mut first_of = vec![None; clusters.unwrap_or(0)];
    for (i, a) in (0..).zip(anchors) {
        match first_of[a.cluster as usize] {
            Some(first) => {
                forest.unite(first, i);
            }
            None => first_of[a.cluster as usize] = Some(i),
        }
    }
    // An edge is the same either way round.
    let key = |e: &Edge| (e.weight, e.from.min(e.to), e.from.max(e.to));
    let mut tree = Vec::new();
    filter_kruskal(
        edges,
        &mut forest,
        &|a, b| key(a).cmp(&key(b)),
        &|e| (e.from, e.to),
        &mut |e| tree.push(*e),
    );
    tree
}

/// `OptimizeRNEdges` for one edge: its ends, moved to the zones they are joined to where that
/// makes it shorter.
fn optimize(build: &Build, from: Anchor, to: Anchor) -> (End, End) {
    let end = |a: Anchor| End {
        id: build.nodes[a.node as usize].id,
        pos: a.pos,
    };
    if !is_covered(build, from) {
        let moved = nearest_zone_corner(build, from, to);
        (end(from), moved.unwrap_or(end(to)))
    } else if !is_covered(build, to) {
        let moved = nearest_zone_corner(build, to, from);
        (moved.unwrap_or(end(from)), end(to))
    } else {
        zone_to_zone(build, from, to).unwrap_or((end(from), end(to)))
    }
}

/// `ConnectedItemsCount() != 0`: whether something that touches the anchor's item covers the
/// anchor.
fn is_covered(build: &Build, anchor: Anchor) -> bool {
    build.nodes[anchor.node as usize].contacts.iter().any(|n| {
        match &build.nodes[*n as usize].kind {
            NodeKind::Zone { fill, .. } => fill.contains_point(anchor.pos),
            _ => hit_test(build, *n, anchor.pos),
        }
    })
}

/// `HitTest( aPosition )` of a pad, track, arc, via or shape.
fn hit_test(build: &Build, n: u32, p: Vector2I) -> bool {
    let source = &build.sources[n as usize];
    let within = |a: Vector2I, reach: i32| {
        let reach = i64::from(reach);
        distance_sq(p, a) <= reach * reach
    };
    let on_copper = || build.copper[n as usize].covers(p);
    match source.item {
        BoardItem::Pad(pad) => {
            let fp = source.footprint.map(|(_, fp)| fp);
            pad_hit_test(build.board, pad, fp, p).unwrap_or_else(on_copper)
        }
        // `TestSegmentHit`.
        BoardItem::Track(track) => {
            let reach = i64::from(track.width / 2) + 1;
            Seg::new(track.start, track.end).squared_distance(p) < reach * reach
        }
        BoardItem::Via(via) => {
            let mut layers = via.padstack.unique_layers().into_iter();
            layers.any(|layer| within(via.position, via.width(layer) / 2))
        }
        _ => on_copper(),
    }
}

/// `PAD::HitTest`: inside the polygon of a layer, or in the hole. `None` when only the drawn parts
/// of a custom shape are left to ask.
fn pad_hit_test(board: &Board, pad: &Pad, fp: Option<&Footprint>, p: Vector2I) -> Option<bool> {
    let transform = fp.map(|fp| &fp.transform);
    let in_hole = match effective_hole_shape(pad, transform) {
        Some((a, b, width)) => Shape::Segment {
            seg: Seg::new(a, b),
            width,
        }
        .collides_point(p),
        // KiCad gives a pad without a hole one of no width.
        None => p == pad.position(transform),
    };
    if in_hole {
        return Some(true);
    }
    let mut custom = false;
    for layer in pad.padstack.unique_layers() {
        let polygon = transform_shape_to_polygon(
            pad,
            layer,
            transform,
            pad.size(layer, transform),
            round_rect_radius(pad, layer, pad.padstack.size(layer)),
            0,
            board.design_settings.legacy.max_error,
        );
        let outline = match polygon {
            PadPolygon::Convex(outline) => outline,
            PadPolygon::Custom { anchor, .. } => {
                custom = true;
                anchor
            }
        };
        if ShapeLineChain::from_points(outline, true).point_inside(p) {
            return Some(true);
        }
    }
    (!custom).then_some(false)
}

/// `Parent()->GetLayerSet()`, with the layers the board has turned off.
fn layer_set(board: &Board, item: &BoardItem) -> LayerSet {
    match item {
        BoardItem::Pad(pad) => pad.layer_set(),
        BoardItem::Via(via) => via.layer_set(board),
        BoardItem::Track(t) => with_mask_over(t.layer, t.has_solder_mask),
        BoardItem::Arc(a) => with_mask_over(a.track.layer, a.track.has_solder_mask),
        BoardItem::Shape(s) => with_mask_over(s.layer, s.has_solder_mask),
        _ => LayerSet::new(),
    }
}

/// `optimizeZoneAnchor`: the corner nearest `from` of the zones that `to` is joined to, on a
/// layer `from` is on, if it is nearer than `to`.
fn nearest_zone_corner(build: &Build, from: Anchor, to: Anchor) -> Option<End> {
    let layers = build.nodes[from.node as usize].layers;
    let item = &build.nodes[to.node as usize];
    let mut nearest = distance_sq(to.pos, from.pos);
    let mut found: Option<End> = None;
    for n in &item.contacts {
        let contact = &build.nodes[*n as usize];
        let NodeKind::Zone { layer, fill } = &contact.kind else {
            continue;
        };
        if contact.net != item.net || !layers.contains(*layer) {
            continue;
        }
        for p in &fill.outline {
            let d = distance_sq(*p, from.pos);
            let first_of_equals = |end: End| d == nearest && (p.x, p.y) < (end.pos.x, end.pos.y);
            if d < nearest || found.is_some_and(first_of_equals) {
                nearest = d;
                found = Some(End {
                    id: contact.id,
                    pos: *p,
                });
            }
        }
    }
    found
}

/// `optimizeZoneToZoneAnchors`: where a zone that `a` is joined to and one that `b` is come
/// closest.
fn zone_to_zone(build: &Build, a: Anchor, b: Anchor) -> Option<(End, End)> {
    /// `c_polyPairsLimit`.
    const PAIRS: usize = 3;
    struct Island<'a> {
        node: u32,
        id: ItemId,
        fill: &'a ZoneFill,
        center: Vector2I,
        /// `islandKey`.
        key: (Kiid, u8, usize),
    }
    let islands = |anchor: Anchor| -> Vec<Island> {
        let contacts = build.nodes[anchor.node as usize].contacts.iter();
        contacts
            .filter_map(|n| {
                let node = &build.nodes[*n as usize];
                let NodeKind::Zone { fill, .. } = &node.kind else {
                    return None;
                };
                let place = build.sources[*n as usize].island.map_or(0, |(_, i)| i);
                Some(Island {
                    node: *n,
                    id: node.id,
                    fill,
                    center: Extent::of(&fill.outline).box_center(),
                    key: (node.id, node.start_layer, place),
                })
            })
            .collect()
    };
    let (on_a, on_b) = (islands(a), islands(b));
    let mut pairs: Vec<(i64, &Island, &Island)> = on_a
        .iter()
        .flat_map(|x| on_b.iter().map(move |y| (x, y)))
        .map(|(x, y)| (distance_sq(x.center, y.center), x, y))
        .collect();
    pairs.sort_by_key(|p| (p.0, p.1.key, p.2.key));

    let mut nearest = i64::MAX;
    let mut found = None;
    // The pairs go by the islands' centres, not by the gap, so a later one can be closer.
    for (_, x, y) in pairs.into_iter().take(PAIRS) {
        if x.node == y.node {
            continue;
        }
        let Some((p, q)) = closest_segments(&x.fill.outline, &y.fill.outline) else {
            continue;
        };
        let d = distance_sq(p, q);
        if d < nearest {
            nearest = d;
            found = Some((End { id: x.id, pos: p }, End { id: y.id, pos: q }));
        }
    }
    found
}

/// `BOX2I_MINMAX`.
#[derive(Debug, Clone, Copy)]
struct Extent {
    min: Vector2I,
    max: Vector2I,
}

impl Extent {
    fn of(points: &[Vector2I]) -> Extent {
        let first = points.first().copied().unwrap_or_default();
        let mut extent = Extent::between(first, first);
        for p in points {
            extent = extent.with(*p);
        }
        extent
    }

    fn between(a: Vector2I, b: Vector2I) -> Extent {
        Extent {
            min: Vector2I::new(a.x.min(b.x), a.y.min(b.y)),
            max: Vector2I::new(a.x.max(b.x), a.y.max(b.y)),
        }
    }

    fn with(self, p: Vector2I) -> Extent {
        Extent {
            min: Vector2I::new(self.min.x.min(p.x), self.min.y.min(p.y)),
            max: Vector2I::new(self.max.x.max(p.x), self.max.y.max(p.y)),
        }
    }

    /// `BOX2I::GetCenter`, which rounds towards the first corner.
    fn box_center(self) -> Vector2I {
        let middle = |a: i32, b: i32| (i64::from(a) + (i64::from(b) - i64::from(a)) / 2) as i32;
        Vector2I::new(
            middle(self.min.x, self.max.x),
            middle(self.min.y, self.max.y),
        )
    }

    /// `BOX2I_MINMAX::GetCenter`, which rounds towards 0.
    fn center(self) -> Vector2I {
        let middle = |a: i32, b: i32| ((i64::from(a) + i64::from(b)) / 2) as i32;
        Vector2I::new(
            middle(self.min.x, self.max.x),
            middle(self.min.y, self.max.y),
        )
    }

    fn radius(self) -> i64 {
        let (dx, dy) = (
            f64::from(self.max.x) - f64::from(self.min.x),
            f64::from(self.max.y) - f64::from(self.min.y),
        );
        (dx.hypot(dy) / 2.0) as i64
    }

    /// `boxGapSq`: the squared distance between two boxes.
    fn gap_sq(self, other: Extent) -> i64 {
        let gap = |a: (i32, i32), b: (i32, i32)| {
            (i64::from(b.0) - i64::from(a.1))
                .max(i64::from(a.0) - i64::from(b.1))
                .max(0) as u64
        };
        norm_sq(
            gap((self.min.x, self.max.x), (other.min.x, other.max.x)),
            gap((self.min.y, self.max.y), (other.min.y, other.max.y)),
        )
    }
}

/// A run of an outline's points with the one before them, so that every segment is in one run.
struct Run<'a> {
    before: Vector2I,
    points: &'a [Vector2I],
    /// The box round the points, without the one before.
    center: Vector2I,
    radius: i64,
}

/// `ClosestSegmentsFast`: the closest points of two closed outlines, looked for where runs of
/// their points are closest.
fn closest_segments(a: &[Vector2I], b: &[Vector2I]) -> Option<(Vector2I, Vector2I)> {
    /// `c_polyPairsLimit`.
    const PAIRS: usize = 5;
    fn runs(points: &[Vector2I]) -> Vec<Run<'_>> {
        const MAX_BOXES: usize = 100;
        const MIN_POINTS: usize = 20;
        let length = (points.len() / MAX_BOXES + 1).max(MIN_POINTS);
        let mut before = points.last().copied().unwrap_or_default();
        points
            .chunks(length)
            .map(|chunk| {
                let extent = Extent::of(chunk);
                let run = Run {
                    before,
                    points: chunk,
                    center: extent.center(),
                    radius: extent.radius(),
                };
                before = chunk[chunk.len() - 1];
                run
            })
            .collect()
    }
    let (on_a, on_b) = (runs(a), runs(b));
    let mut pairs: Vec<(i64, &Run, &Run)> = Vec::with_capacity(on_a.len() * on_b.len());
    for x in &on_a {
        for y in &on_b {
            pairs.push((distance(x.center, y.center) - x.radius - y.radius, x, y));
        }
    }
    pairs.sort_by_key(|(distance, ..)| *distance);

    let mut nearest = i64::MAX;
    let mut found = None;
    for (_, x, y) in pairs.into_iter().take(PAIRS) {
        if let Some((d, p, q)) = closest_below(nearest, x, y) {
            nearest = d;
            found = Some((p, q));
        }
    }
    found
}

/// `closestSegmentsBelow`: the closest points of two runs, if they are less than `bound` apart.
/// The distances are squared.
fn closest_below(bound: i64, a: &Run, b: &Run) -> Option<(i64, Vector2I, Vector2I)> {
    // Points nearer than the boxes round them are can't be, so most pairs are passed over.
    let all_b = Extent::of(b.points).with(b.before);
    let mut nearest = bound;
    let mut found = None;
    let mut last_a = a.before;
    for p in a.points {
        let seg_a = Seg::new(std::mem::replace(&mut last_a, *p), *p);
        let near_a = Extent::between(seg_a.a, seg_a.b);
        if near_a.gap_sq(all_b) >= nearest {
            continue;
        }
        let mut last_b = b.before;
        for q in b.points {
            let seg_b = Seg::new(std::mem::replace(&mut last_b, *q), *q);
            if near_a.gap_sq(Extent::between(seg_b.a, seg_b.b)) >= nearest {
                continue;
            }
            let (d, p, q) = nearest_points(&seg_a, &seg_b);
            if d < nearest {
                nearest = d;
                found = Some((d, p, q));
            }
        }
    }
    found
}

/// `SEG::NearestPoints`: the closest points of two segments and their squared distance.
fn nearest_points(a: &Seg, b: &Seg) -> (i64, Vector2I, Vector2I) {
    if let Some(p) = a.intersect(b) {
        return (0, p, p);
    }
    let pairs = [
        (a.a, b.nearest_point(a.a)),
        (a.b, b.nearest_point(a.b)),
        (a.nearest_point(b.a), b.a),
        (a.nearest_point(b.b), b.b),
    ];
    let mut best = (i64::MAX, a.a, pairs[0].1);
    for (p, q) in pairs {
        let d = distance_sq(p, q);
        if d < best.0 {
            best = (d, p, q);
        }
    }
    best
}

/// `EuclideanNorm` of the way from `a` to `b`.
fn distance(a: Vector2I, b: Vector2I) -> i64 {
    rounded_hypot(
        i64::from(b.x) - i64::from(a.x),
        i64::from(b.y) - i64::from(a.y),
    ) as i64
}

/// `SquaredEuclideanNorm` of the way from `a` to `b`, no more than `i64::MAX`.
fn distance_sq(a: Vector2I, b: Vector2I) -> i64 {
    norm_sq(u64::from(a.x.abs_diff(b.x)), u64::from(a.y.abs_diff(b.y)))
}

/// The sum of two squares, no more than `i64::MAX`. The sides are below 2^32.
fn norm_sq(x: u64, y: u64) -> i64 {
    (x * x).saturating_add(y * y).min(i64::MAX as u64) as i64
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn v(x: i32, y: i32) -> Vector2I {
        Vector2I::new(x, y)
    }

    fn vendor(name: &str) -> Board {
        let path = format!(
            "{}/../../vendor/kicad/qa/data/pcbnew/{name}.kicad_pcb",
            env!("CARGO_MANIFEST_DIR")
        );
        let text = std::fs::read_to_string(path).expect("the board is in vendor/kicad");
        lf_pcb_io::read_board(&text).expect("the board reads")
    }

    /// The clusters of each net that have an anchor, found by following contacts.
    fn clusters_by_search(build: &Build) -> BTreeMap<NetCode, usize> {
        let mut counts = BTreeMap::new();
        let mut seen = vec![false; build.nodes.len()];
        for start in 0..build.nodes.len() {
            let net = build.nodes[start].net;
            if net == NetCode(0) || std::mem::replace(&mut seen[start], true) {
                continue;
            }
            let mut stack = vec![start];
            let mut has_anchor = false;
            while let Some(n) = stack.pop() {
                let node = &build.nodes[n];
                has_anchor |= !node.anchors.is_empty();
                for c in node.contacts.iter().map(|c| *c as usize) {
                    if build.nodes[c].net == net && !std::mem::replace(&mut seen[c], true) {
                        stack.push(c);
                    }
                }
            }
            if has_anchor {
                *counts.entry(net).or_default() += 1;
            }
        }
        counts
    }

    /// `checkRatsnestSpansClusters`, on the boards of `ClustersAndRatsnestMatchTheBoard`.
    #[test]
    fn edges_are_one_fewer_than_clusters() {
        for name in [
            "issue22267",
            "issue17429",
            "issue16182",
            "issue14559",
            "issue8909",
        ] {
            let board = vendor(name);
            let build = Build::new(&board, 4);
            let lines = unconnected(&build, 4);
            let clusters = clusters_by_search(&build);
            assert!(clusters.len() > 5, "{name}");
            for (net, count) in clusters {
                let on_net = lines.iter().filter(|l| l.net == net).count();
                assert_eq!(on_net, count - 1, "{name}, net {}", net.0);
            }
        }
    }

    #[test]
    fn several_anchors_on_one_spot_are_chained_by_cluster() {
        let anchor = |cluster: u32| Anchor {
            pos: v(0, 0),
            node: 0,
            cluster,
        };
        let mut anchors = [2, 0, 2, 1, 0].map(anchor).to_vec();
        anchors.push(Anchor {
            pos: v(0, 9),
            ..anchor(3)
        });
        let board = lf_pcb_io::read_board("(kicad_pcb (version 20260206))").expect("a board");
        let mut edges = Vec::new();
        candidates(&Build::new(&board, 1), &anchors, &mut edges);
        let ends: Vec<(i64, u32, u32)> = edges.iter().map(|e| (e.weight, e.from, e.to)).collect();
        // From the last anchor of one cluster to the first of the next, as they are met.
        assert_eq!(ends, [(9, 0, 5), (1, 2, 1), (1, 4, 3)]);
        let tree: Vec<(u32, u32)> = spanning_tree(&anchors, &mut edges)
            .iter()
            .map(|e| (e.from, e.to))
            .collect();
        assert_eq!(tree, [(2, 1), (4, 3), (0, 5)]);
    }

    #[test]
    fn anchors_all_on_one_spot_are_joined_across_layers() {
        // Two on the front and one on the back.
        let text = "(kicad_pcb (version 20260206) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal))
             (segment (start 0 0) (end 1 0) (width 0.2) (layer \"F.Cu\") (net \"A\"))
             (segment (start 0 0) (end 1 0) (width 0.2) (layer \"F.Cu\") (net \"A\"))
             (segment (start 0 0) (end 1 0) (width 0.2) (layer \"B.Cu\") (net \"A\")))";
        let board = lf_pcb_io::read_board(text).expect("the board reads");
        let anchors = [0, 1, 2].map(|n| Anchor {
            pos: v(0, 0),
            node: n,
            cluster: n,
        });
        let mut edges = Vec::new();
        candidates(&Build::new(&board, 1), &anchors, &mut edges);
        let ends: Vec<(i64, u32, u32)> = edges.iter().map(|e| (e.weight, e.from, e.to)).collect();
        assert_eq!(ends, [(1, 1, 2)]);
    }

    #[test]
    fn edges_as_long_as_each_other_go_by_their_lower_end() {
        let anchors: Vec<Anchor> = (0..6)
            .map(|i| Anchor {
                pos: v(i, 0),
                node: 0,
                cluster: i as u32,
            })
            .collect();
        let mut edges = [(2, 3), (5, 1)].map(|(from, to)| Edge {
            weight: 7,
            from,
            to,
        });
        let tree = spanning_tree(&anchors, &mut edges);
        assert_eq!(tree.iter().map(|e| e.from).collect::<Vec<_>>(), [5, 2]);
    }

    #[test]
    fn a_segment_between_two_runs_is_not_missed() {
        // The right-hand side runs from the last point of one run to the first of the next.
        let side = |y: i32| (0..20).map(move |i| v(i * 1000 - 9000, y));
        let a: Vec<Vector2I> = side(0).chain(side(10_000).rev()).collect();
        let b = [v(15_000, 5000), v(20_000, 0), v(20_000, 10_000)];
        let gap = Some((v(10_000, 5000), v(15_000, 5000)));
        assert_eq!(closest_segments(&a, &b), gap);
    }

    #[test]
    fn a_line_is_tested_without_overflow() {
        let far = i32::MAX;
        let line = [v(-far, -far), v(0, 0), v(far, far)];
        assert!(on_one_line(3, |i| line[i]));
        let bent = [v(-far, -far), v(0, 1), v(far, far)];
        assert!(!on_one_line(3, |i| bent[i]));
        assert_eq!(distance_sq(v(-far, -far), v(far, far)), i64::MAX);
        assert_eq!(distance(v(-far, 0), v(far, 0)), 2 * i64::from(far));
    }

    #[test]
    fn the_closest_points_of_two_segments() {
        let seg = |a, b| Seg::new(a, b);
        // Level pieces: the first end that is closest wins.
        let (a, b) = (seg(v(0, 0), v(10, 0)), seg(v(4, 3), v(20, 3)));
        assert_eq!(nearest_points(&a, &b), (9, v(10, 0), v(10, 3)));
        assert_eq!(nearest_points(&b, &a), (9, v(4, 3), v(4, 0)));
        // Crossing.
        let b = seg(v(5, -5), v(5, 5));
        assert_eq!(nearest_points(&a, &b), (0, v(5, 0), v(5, 0)));
        // Points.
        let (a, b) = (seg(v(1, 1), v(1, 1)), seg(v(4, 5), v(4, 5)));
        assert_eq!(nearest_points(&a, &b), (25, v(1, 1), v(4, 5)));
    }

    #[test]
    fn the_closest_points_of_two_outlines() {
        // Rings of many runs of points, side by side.
        let ring = |n: usize, center: Vector2I, wobble: f64| -> Vec<Vector2I> {
            (0..n)
                .map(|i| {
                    let a = std::f64::consts::TAU * i as f64 / n as f64;
                    let r = 1e6 * (1.0 + wobble * (a * 9.0).sin());
                    center + v((r * a.cos()) as i32, (r * a.sin()) as i32)
                })
                .collect()
        };
        for (n, m) in [(3, 4), (40, 7), (500, 300), (5000, 2100)] {
            for wobble in [0.0, 0.05] {
                let a = ring(n, v(0, 0), wobble);
                let b = ring(m, v(2_500_000, 700_000), wobble);
                let (p, q) = closest_segments(&a, &b).expect("two outlines");
                let segments = |points: &[Vector2I]| -> Vec<Seg> {
                    let before = points.iter().cycle().skip(points.len() - 1);
                    before.zip(points).map(|(a, b)| Seg::new(*a, *b)).collect()
                };
                let (on_a, on_b) = (segments(&a), segments(&b));
                let near = |s: &Seg| s.b.x > 500_000;
                let least = on_a
                    .iter()
                    .filter(|s| n < 100 || near(s))
                    .flat_map(|s| on_b.iter().map(|t| nearest_points(s, t).0))
                    .min();
                assert_eq!(Some(distance_sq(p, q)), least, "{n} and {m}, {wobble}");
            }
        }
        assert_eq!(closest_segments(&[], &[v(0, 0)]), None);
        let crossing = closest_segments(
            &[v(0, 0), v(10, 0), v(10, 10), v(0, 10)],
            &[v(5, 5), v(15, 5), v(15, 15), v(5, 15)],
        );
        assert!(crossing.is_some_and(|(p, q)| p == q));
    }

    #[test]
    fn a_pad_is_hit_in_its_copper_or_its_hole() {
        let pads = [
            // A circle, whose polygon is cut just inside it.
            "(pad \"1\" smd circle (at 0 0) (size 2 2) (layers \"F.Cu\") (net \"A\"))",
            // Its copper is beside its hole.
            "(pad \"2\" thru_hole rect (at 10 0) (size 1 1) (drill 0.8 (offset 3 0))
               (layers \"*.Cu\") (net \"A\"))",
            // Away from its place, with no hole.
            "(pad \"3\" smd rect (at 20 0) (size 1 1) (drill (offset 3 0)) (layers \"F.Cu\")
               (net \"A\"))",
            "(pad \"4\" smd custom (at 30 0) (size 1 1) (layers \"F.Cu\") (net \"A\")
               (options (clearance outline) (anchor rect))
               (primitives (gr_poly (pts (xy 2 -1) (xy 4 -1) (xy 4 1) (xy 2 1))
                 (width 0) (fill yes))))",
        ];
        let text = format!(
            "(kicad_pcb (version 20260206) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal))
             (footprint \"lib:part\" (layer \"F.Cu\") (at 0 0) {}))",
            pads.join("\n")
        );
        let board = lf_pcb_io::read_board(&text).expect("the board reads");
        let build = Build::new(&board, 1);
        let hit = |n: u32, x: f64| hit_test(&build, n, v(lf_geom::mm_to_iu(x), 0));
        assert!(hit(0, 0.0) && hit(0, 0.99) && !hit(0, 1.01));
        assert!(hit(1, 10.0) && hit(1, 10.39) && !hit(1, 10.6));
        assert!(hit(1, 12.6) && hit(1, 13.4) && !hit(1, 13.6));
        assert!(hit(2, 20.0) && !hit(2, 20.1) && hit(2, 23.0));
        assert!(hit(3, 30.4) && !hit(3, 31.0) && hit(3, 33.0) && !hit(3, 34.1));
    }

    #[test]
    fn a_track_and_a_via_are_hit_to_their_edges() {
        let text = "(kicad_pcb (version 20260206) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal))
             (segment (start 0 0) (end 10 0) (width 0.2) (layer \"F.Cu\") (net \"A\"))
             (via (at 20 0) (size 0.6) (drill 0.3) (layers \"F.Cu\" \"B.Cu\") (net \"A\")))";
        let board = lf_pcb_io::read_board(text).expect("the board reads");
        let build = Build::new(&board, 1);
        assert!(hit_test(&build, 0, v(5_000_000, 100_000)));
        assert!(!hit_test(&build, 0, v(5_000_000, 100_001)));
        assert!(hit_test(&build, 1, v(20_000_000, 300_000)));
        assert!(!hit_test(&build, 1, v(20_000_000, 300_001)));
    }
}
