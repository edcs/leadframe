// Ported from KiCad: pcbnew/ratsnest/ratsnest_data.cpp (RN_NET: AddCluster, UpdateNet, compute, TRIANGULATOR_STATE::Triangulate, areNodesColinear, kruskalMST, OptimizeRNEdges), pcbnew/ratsnest/ratsnest_data.h (RN_NET::GetEdges), pcbnew/connectivity/connectivity_data.cpp (internalRecalculateRatsnest, updateRatsnest), pcbnew/connectivity/connectivity_items.cpp (CN_ANCHOR::ConnectedItemsCount) @ 2608f6001b
// Deliberate differences: (1) The anchors of a cluster are joined in the forest at the start, where KiCad makes edges of no weight for it. (2) KiCad's `std::sort` breaks ties as the C++ library happens to; here what is level keeps its order, both among the clusters of a net and in the triangulation. The lines are the same, but the two ends of one can be swapped. Which of several anchors on one spot a line names can differ too. (3) Distances are worked out in 64 bits and the test for points on one line in 128, where KiCad's overflow for points more than 2.1 m apart. (4) Where the triangulation finds no triangle at all, points that aren't on one line are joined in a chain; KiCad throws. (5) A build works out every net. An edit marks dirty the nets `data.rs` chooses, as KiCad keeps a flag on each, and they are worked out when next asked for, where KiCad works them out at once. Every line is visible. `NearestBicoloredPair`, for the items of a drag, is in `local.rs`. Kept from KiCad: the triangulation can drop a point when the points are nearly on one line, and that point's cluster then gets no line, so a net can have fewer lines than it has gaps.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The ratsnest: for each net, the shortest lines that would join what copper leaves apart.

use lf_board::hit_test::hit_test;
use lf_board::solder_mask::with_mask_over;
use lf_board::{Board, BoardItem, Footprint, ItemId, Kiid, LayerSet};
use lf_geom::units::rounded_hypot;
use lf_geom::{Vector2I, closest_segments, pt_dist_sq};

use crate::algo::{Build, Cluster, Follow, clusters_among, in_blocks, search_clusters};
use crate::delaunator::{INVALID_INDEX, Point, triangulate};
use crate::filter_kruskal::filter_kruskal;
use crate::items::{NetCode, Node, NodeKind};
use crate::union_find::UnionFind;
use crate::zone_fill::ZoneFill;

/// The nodes, and the board items they stand for.
pub(crate) trait Lookup: Sync {
    fn board(&self) -> &Board;
    fn nodes(&self) -> &[Node];
    /// The item of a node. `None` when the board no longer has it.
    fn item(&self, n: u32) -> Option<&BoardItem>;
    /// The footprint of a pad's node.
    fn footprint(&self, n: u32) -> Option<&Footprint>;
}

impl Lookup for Build<'_> {
    fn board(&self) -> &Board {
        self.board
    }

    fn nodes(&self) -> &[Node] {
        &self.nodes
    }

    fn item(&self, n: u32) -> Option<&BoardItem> {
        Some(self.sources[n as usize].item)
    }

    fn footprint(&self, n: u32) -> Option<&Footprint> {
        self.sources[n as usize].footprint.map(|(_, fp)| fp)
    }
}

/// The nodes of an engine, with the board they were found on.
pub(crate) struct OnBoard<'a> {
    pub board: &'a Board,
    pub nodes: &'a [Node],
}

impl Lookup for OnBoard<'_> {
    fn board(&self) -> &Board {
        self.board
    }

    fn nodes(&self) -> &[Node] {
        self.nodes
    }

    fn item(&self, n: u32) -> Option<&BoardItem> {
        self.board.item(&self.nodes[n as usize].id)
    }

    fn footprint(&self, n: u32) -> Option<&Footprint> {
        match self.board.item(&self.nodes[n as usize].footprint?) {
            Some(BoardItem::Footprint(fp)) => Some(fp),
            _ => None,
        }
    }
}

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

/// `RN_NET::UpdateNet` for a net whose nodes are `members`, which are in order of rank: its
/// missing connections, as `GetEdges` gives them.
pub(crate) fn net_unconnected(at: &impl Lookup, members: &[u32]) -> Vec<Unconnected> {
    let clusters = clusters_among(at.nodes(), members, Follow::Ratsnest);
    let mut out = Vec::new();
    if clusters.len() > 1 {
        net_lines(at, &clusters, &mut out);
    }
    out
}

/// `UpdateNet` and `OptimizeRNEdges` for one net, then `GetEdges`.
fn net_lines(at: &impl Lookup, clusters: &[Cluster], out: &mut Vec<Unconnected>) {
    let anchors = anchors_of(at, clusters);
    let mut lines: Vec<(i64, Unconnected)> = compute(at, &anchors)
        .into_iter()
        .map(|edge| {
            let ends = [edge.from, edge.to].map(|a| anchors[a as usize]);
            let (from, to) = optimize(at, ends[0], ends[1]);
            let net = clusters[0].origin_net;
            (edge.weight, Unconnected { net, from, to })
        })
        .collect();
    // `CN_EDGE::StableSortCompare`.
    lines.sort_by_key(|(weight, line)| (line.from.pos.x, line.from.pos.y, *weight));
    out.extend(lines.into_iter().map(|(_, line)| line));
}

/// `AddCluster` for each of a net's clusters: their anchors, in order of position.
fn anchors_of(at: &impl Lookup, clusters: &[Cluster]) -> Vec<Anchor> {
    let mut anchors = Vec::new();
    for (place, cluster) in clusters.iter().enumerate() {
        for n in &cluster.items {
            anchors.extend(at.nodes()[*n as usize].anchors.iter().map(|pos| Anchor {
                pos: *pos,
                node: *n,
                cluster: place as u32,
            }));
        }
    }
    anchors.sort_by_key(|a| (a.pos.x, a.pos.y));
    anchors
}

/// `RN_NET::compute`.
fn compute(at: &impl Lookup, anchors: &[Anchor]) -> Vec<Edge> {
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
    candidates(at, anchors, &mut edges);
    spanning_tree(anchors, &mut edges)
}

/// `Triangulate`: the edges that the shortest lines are among.
fn candidates(at: &impl Lookup, anchors: &[Anchor], edges: &mut Vec<Edge>) {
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
        let layers = |a: &Anchor| layer_set(at.board(), at.item(a.node));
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
fn optimize(at: &impl Lookup, from: Anchor, to: Anchor) -> (End, End) {
    let end = |a: Anchor| End {
        id: at.nodes()[a.node as usize].id,
        pos: a.pos,
    };
    if !is_covered(at, from) {
        let moved = nearest_zone_corner(at, from, to);
        (end(from), moved.unwrap_or(end(to)))
    } else if !is_covered(at, to) {
        let moved = nearest_zone_corner(at, to, from);
        (moved.unwrap_or(end(from)), end(to))
    } else {
        zone_to_zone(at, from, to).unwrap_or((end(from), end(to)))
    }
}

/// `ConnectedItemsCount() != 0`: whether something that touches the anchor's item covers the
/// anchor.
fn is_covered(at: &impl Lookup, anchor: Anchor) -> bool {
    let nodes = at.nodes();
    nodes[anchor.node as usize]
        .contacts
        .iter()
        .any(|n| match &nodes[*n as usize].kind {
            NodeKind::Zone { fill, .. } => fill.contains_point(anchor.pos),
            _ => at
                .item(*n)
                .is_some_and(|item| hit_test(at.board(), item, at.footprint(*n), anchor.pos)),
        })
}

/// `Parent()->GetLayerSet()`, with the layers the board has turned off.
fn layer_set(board: &Board, item: Option<&BoardItem>) -> LayerSet {
    match item {
        Some(BoardItem::Pad(pad)) => pad.layer_set(),
        Some(BoardItem::Via(via)) => via.layer_set(board),
        Some(BoardItem::Track(t)) => with_mask_over(t.layer, t.has_solder_mask),
        Some(BoardItem::Arc(a)) => with_mask_over(a.track.layer, a.track.has_solder_mask),
        Some(BoardItem::Shape(s)) => with_mask_over(s.layer, s.has_solder_mask),
        _ => LayerSet::new(),
    }
}

/// `optimizeZoneAnchor`: the corner nearest `from` of the zones that `to` is joined to, on a
/// layer `from` is on, if it is nearer than `to`.
fn nearest_zone_corner(at: &impl Lookup, from: Anchor, to: Anchor) -> Option<End> {
    let nodes = at.nodes();
    let layers = nodes[from.node as usize].layers;
    let item = &nodes[to.node as usize];
    let mut nearest = pt_dist_sq(to.pos, from.pos);
    let mut found: Option<End> = None;
    for n in &item.contacts {
        let contact = &nodes[*n as usize];
        let NodeKind::Zone { layer, fill, .. } = &contact.kind else {
            continue;
        };
        if contact.net != item.net || !layers.contains(*layer) {
            continue;
        }
        for p in fill.outline() {
            let d = pt_dist_sq(*p, from.pos);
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
fn zone_to_zone(at: &impl Lookup, a: Anchor, b: Anchor) -> Option<(End, End)> {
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
        let nodes = at.nodes();
        let contacts = nodes[anchor.node as usize].contacts.iter();
        contacts
            .filter_map(|n| {
                let node = &nodes[*n as usize];
                let NodeKind::Zone { fill, island, .. } = &node.kind else {
                    return None;
                };
                let place = *island as usize;
                Some(Island {
                    node: *n,
                    id: node.id,
                    fill,
                    center: box_center(fill.outline()),
                    key: (node.id, node.start_layer, place),
                })
            })
            .collect()
    };
    let (on_a, on_b) = (islands(a), islands(b));
    let mut pairs: Vec<(i64, &Island, &Island)> = on_a
        .iter()
        .flat_map(|x| on_b.iter().map(move |y| (x, y)))
        .map(|(x, y)| (pt_dist_sq(x.center, y.center), x, y))
        .collect();
    pairs.sort_by_key(|p| (p.0, p.1.key, p.2.key));

    let mut nearest = i64::MAX;
    let mut found = None;
    // The pairs go by the islands' centres, not by the gap, so a later one can be closer.
    for (_, x, y) in pairs.into_iter().take(PAIRS) {
        if x.node == y.node {
            continue;
        }
        let Some((p, q)) = closest_segments(x.fill.outline(), y.fill.outline()) else {
            continue;
        };
        let d = pt_dist_sq(p, q);
        if d < nearest {
            nearest = d;
            found = Some((End { id: x.id, pos: p }, End { id: y.id, pos: q }));
        }
    }
    found
}

/// The centre of the box round some points, as `BOX2I::GetCenter` rounds it.
fn box_center(points: &[Vector2I]) -> Vector2I {
    let middle = |of: fn(&Vector2I) -> i32| {
        let (low, high) = points
            .iter()
            .map(|p| i64::from(of(p)))
            .fold((i64::MAX, i64::MIN), |(l, h), x| (l.min(x), h.max(x)));
        if low > high {
            0
        } else {
            (low + (high - low) / 2) as i32
        }
    };
    Vector2I::new(middle(|p| p.x), middle(|p| p.y))
}

/// `EuclideanNorm` of the way from `a` to `b`.
fn distance(a: Vector2I, b: Vector2I) -> i64 {
    rounded_hypot(
        i64::from(b.x) - i64::from(a.x),
        i64::from(b.y) - i64::from(a.y),
    ) as i64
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
    fn the_centre_of_a_box_is_rounded_to_its_first_corner() {
        assert_eq!(box_center(&[v(0, -9), v(5, 0), v(3, -2)]), v(2, -5));
        let far = i32::MAX;
        assert_eq!(box_center(&[v(-far, 1), v(far, 1)]), v(0, 1));
        assert_eq!(box_center(&[]), v(0, 0));
    }

    #[test]
    fn a_line_is_tested_without_overflow() {
        let far = i32::MAX;
        let line = [v(-far, -far), v(0, 0), v(far, far)];
        assert!(on_one_line(3, |i| line[i]));
        let bent = [v(-far, -far), v(0, 1), v(far, far)];
        assert!(!on_one_line(3, |i| bent[i]));
        assert_eq!(pt_dist_sq(v(-far, -far), v(far, far)), i64::MAX);
        assert_eq!(distance(v(-far, 0), v(far, 0)), 2 * i64::from(far));
    }
}
