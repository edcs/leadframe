// Ported from KiCad: pcbnew/connectivity/connectivity_data.cpp (CONNECTIVITY_DATA::Build, IsConnectedOnLayer, GetConnectedItems, GetUnconnectedCount, RunOnUnconnectedEdges, TestTrackEndpointDangling, getMinDist) @ 2608f6001b
// Deliberate differences: (1) `IsConnectedOnLayer` is always asked about the types `PAD::FlashLayer` and `PCB_VIA::FlashLayer` give it: tracks, arcs, vias and pads, not zones or shapes, so its zone branches aren't here. (2) The layers each pad and via has copper on are worked out once, at the end of a build, where KiCad asks each time it draws one. (3) `Build` always spreads nets in KiCad; here `build` leaves the board as it is and `load` spreads them. As in KiCad, `load` finds the contacts before it spreads nets and doesn't look again, so a via that takes its drill from its net class keeps those of its old drill. (4) `GetConnectedItems` always ignores the nets (`IGNORE_NETS`). It leaves out the item asked about, names an item once, and keeps the engine's order over all the clusters an item is in, where KiCad goes by the clusters' nets first. (5) `TestTrackEndpointDangling` always ignores tracks inside a pad (`aIgnoreTracksInPads`), as the DRC asks it to. It tests an end against an item as a track of no length, which can differ by a nanometre from the test of a point.
// SPDX-License-Identifier: GPL-3.0-or-later

//! What KiCad's connectivity answers about a board.

use rustc_hash::FxHashMap;

use lf_board::{
    Board, BoardItem, Flash, Flashing, Footprint, ItemId, LayerSet, PadAttrib, PcbLayerId, Track,
    UnconnectedLayerMode, effective_shape, pad_flashes, via_flashes,
};
use lf_geom::{Circle, Seg, Shape, Vector2I, ki_round};

use crate::algo::{
    Build, Follow, flashes_conditionally, in_blocks, propagate_nets, search_clusters,
};
use crate::items::{NetCode, Node, NodeKind, flashing_for, layers_of, ordinal, shape_position};
use crate::ratsnest::{Unconnected, unconnected};

/// An item whose net changed, and the net it has now. `None` is no net.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetChange {
    pub id: ItemId,
    pub net: Option<String>,
}

/// How [`Connectivity::connected`] follows copper.
#[derive(Debug, Clone, Copy, Default)]
pub struct ConnectedOptions {
    /// Only what touches the item.
    pub direct: bool,
    /// `EXCLUDE_ZONES`: zones aren't followed or named, so a zone is joined to nothing.
    pub exclude_zones: bool,
}

/// `load` for a caller that only wants the nets, such as a conversion. Gives how many items
/// changed.
pub fn spread_nets(board: &mut Board) -> usize {
    let changes = spread(&mut Build::new(board, default_threads()));
    set_nets(board, &changes);
    changes.len()
}

/// Spreads nets over the nodes, and gives the items whose net isn't the board's any more, in
/// the engine's order.
fn spread(build: &mut Build) -> Vec<NetChange> {
    propagate_nets(build.board, &mut build.nodes);
    let nodes = build.nodes.iter().zip(&build.sources);
    nodes
        .filter(|(node, source)| node.net != source.net)
        .map(|(node, _)| NetChange {
            id: node.id,
            net: build.nets.name(node.net).map(str::to_string),
        })
        .collect()
}

fn set_nets(board: &mut Board, changes: &[NetChange]) {
    for change in changes {
        if let Some(item) = board.item_mut(&change.id) {
            item.set_net(change.net.clone());
        }
    }
}

fn default_threads() -> usize {
    /// More than this gains nothing on the largest boards.
    const MAX_THREADS: usize = 16;
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    cores.min(MAX_THREADS)
}

/// The copper contacts of a board's items, and the connections still missing. It names items by ID
/// and holds no part of the board.
#[derive(Debug, Clone)]
pub struct Connectivity {
    nodes: Vec<Node>,
    /// `m_itemMap`: the nodes of each item, in order of rank. A zone has one for each island.
    index: FxHashMap<ItemId, Vec<u32>>,
    flashing: Flashing,
    net_names: Vec<String>,
    /// The first net with each name.
    net_codes: FxHashMap<String, NetCode>,
    /// In order of net.
    unconnected: Vec<Unconnected>,
}

impl Connectivity {
    /// The contacts and missing connections of `board`. Nothing on the board changes.
    pub fn build(board: &Board) -> Connectivity {
        Connectivity::build_on(board, default_threads())
    }

    /// [`Connectivity::build`] on up to `threads` threads. The answer is the same for any
    /// number. A wasm32 build always uses one.
    pub fn build_on(board: &Board, threads: usize) -> Connectivity {
        Connectivity::of(Build::new(board, threads), threads)
    }

    /// Builds the engine and spreads nets onto `board`, as KiCad does when it loads one. Gives
    /// the changes it made.
    pub fn load(board: &mut Board) -> (Connectivity, Vec<NetChange>) {
        Connectivity::load_on(board, default_threads())
    }

    /// [`Connectivity::load`] on up to `threads` threads, as [`Connectivity::build_on`].
    pub fn load_on(board: &mut Board, threads: usize) -> (Connectivity, Vec<NetChange>) {
        let mut build = Build::new(board, threads);
        let changes = spread(&mut build);
        // The contacts stay as they were found, as KiCad searches once for a load. A new net
        // can change one, that of a via with no drill of its own: where its copper is
        // conditional it touches by its hole, whose size its net class gives. The next load
        // finds that contact.
        let mut connectivity = Connectivity::of(build, threads);
        set_nets(board, &changes);
        connectivity.update_drills(board, &changes);
        (connectivity, changes)
    }

    /// The engine for the nodes and their nets as they are now.
    fn of(build: Build, threads: usize) -> Connectivity {
        let flashing = flashing(&build, threads);
        let mut index: FxHashMap<ItemId, Vec<u32>> = FxHashMap::default();
        index.reserve(build.nodes.len());
        for (i, node) in build.nodes.iter().enumerate() {
            index.entry(node.id).or_default().push(i as u32);
        }
        let unconnected = unconnected(&build, threads);
        let net_names: Vec<String> = build.nets.names().map(str::to_string).collect();
        let mut net_codes = FxHashMap::default();
        for (code, name) in (1..).zip(&net_names) {
            net_codes.entry(name.clone()).or_insert(NetCode(code));
        }
        Connectivity {
            nodes: build.nodes,
            index,
            flashing,
            net_names,
            net_codes,
            unconnected,
        }
    }

    /// A via with no drill of its own has its net class's, so a new net can change its hole,
    /// and with it the layers where it or what it touches has copper.
    fn update_drills(&mut self, board: &Board, changes: &[NetChange]) {
        let mut stale = Vec::new();
        for change in changes {
            if matches!(board.item(&change.id), Some(BoardItem::Via(via)) if via.drill() <= 0) {
                for n in self.nodes_of(&change.id) {
                    stale.push(*n);
                    stale.extend(&self.nodes[*n as usize].contacts);
                }
            }
        }
        stale.sort_unstable();
        stale.dedup();
        for n in stale {
            let node = &self.nodes[n as usize];
            let Some(item) = board.item(&node.id).filter(|i| flashes_conditionally(i)) else {
                continue;
            };
            let fp = footprint_of(board, node);
            let on = copper_layers(board, &self.nodes, n, item, fp, |a, b, layer| {
                let node = |n: u32| &self.nodes[n as usize];
                touch_on_layer(board, node(a), node(b), layer)
            });
            self.flashing.set(node.id, on);
        }
    }

    fn nodes_of(&self, id: &ItemId) -> &[u32] {
        self.index.get(id).map_or(&[], Vec::as_slice)
    }

    /// The items whose copper touches the item's, and the pads a jumper joins it to, each once,
    /// in the engine's order.
    pub fn touching(&self, id: &ItemId) -> Vec<ItemId> {
        let contacts = |n: &u32| self.nodes[*n as usize].contacts.iter().copied();
        self.others(id, self.nodes_of(id).iter().flat_map(contacts))
    }

    /// What is joined to the item through copper, whatever the nets, without the item itself,
    /// in the engine's order. With `direct`, only what touches it.
    pub fn connected(&self, id: &ItemId, opts: ConnectedOptions) -> Vec<ItemId> {
        let takes_part = |n: &u32| {
            !opts.exclude_zones || !matches!(self.nodes[*n as usize].kind, NodeKind::Zone { .. })
        };
        let own: Vec<u32> = self
            .nodes_of(id)
            .iter()
            .copied()
            .filter(takes_part)
            .collect();
        if opts.direct {
            let contacts = |n: &u32| self.nodes[*n as usize].contacts.iter().copied();
            return self.others(id, own.iter().flat_map(contacts).filter(takes_part));
        }
        if own.is_empty() {
            return Vec::new();
        }
        let follow = Follow::Copper {
            exclude_zones: opts.exclude_zones,
        };
        let joined = search_clusters(&self.nodes, follow)
            .into_iter()
            .filter(|cluster| own.iter().any(|n| cluster.items.contains(n)))
            .flat_map(|cluster| cluster.items);
        self.others(id, joined)
    }

    /// The items of `nodes` but `id`, each once, in the engine's order.
    fn others(&self, id: &ItemId, nodes: impl Iterator<Item = u32>) -> Vec<ItemId> {
        let mut found: Vec<&Node> = nodes
            .map(|n| &self.nodes[n as usize])
            .filter(|n| n.id != *id)
            .collect();
        // The islands of one zone come together, so one pass drops the repeats.
        found.sort_by_key(|n| n.rank);
        let mut items: Vec<ItemId> = found.into_iter().map(|n| n.id).collect();
        items.dedup();
        items
    }

    /// `IsConnectedOnLayer` with KiCad's non-zone types.
    pub fn is_connected_on_layer(&self, board: &Board, id: &ItemId, layer: PcbLayerId) -> bool {
        self.nodes_of(id).iter().any(|n| {
            connected_on_layer(board, &self.nodes, *n, layer, |a, b| {
                touch_on_layer(
                    board,
                    &self.nodes[a as usize],
                    &self.nodes[b as usize],
                    layer,
                )
            })
        })
    }

    /// The copper layers of conditional pads and vias.
    pub fn flashing(&self) -> &Flashing {
        &self.flashing
    }

    /// The missing connections, in order of net and then in the order of `RN_NET::GetEdges`.
    pub fn unconnected(&self) -> impl Iterator<Item = &Unconnected> {
        self.unconnected.iter()
    }

    /// The missing connections of one net.
    pub fn unconnected_on(&self, net: &str) -> &[Unconnected] {
        let Some(net) = self.net_codes.get(net) else {
            return &[];
        };
        let start = self.unconnected.partition_point(|l| l.net < *net);
        let end = self.unconnected.partition_point(|l| l.net <= *net);
        &self.unconnected[start..end]
    }

    /// `GetUnconnectedCount`.
    pub fn unconnected_count(&self) -> usize {
        self.unconnected.len()
    }

    /// `SearchClusters` as the missing connections need it: the items that copper joins on each net.
    /// Items with no net are left out. A zone whose islands are in several clusters is in each of
    /// them.
    ///
    /// The clusters are in order of net, and within a net in the order of their first items. The
    /// items of each are in the engine's order: zones, then tracks, arcs and vias, then pads, then
    /// drawings, each in the order of the file.
    pub fn clusters(&self) -> Vec<(NetCode, Vec<ItemId>)> {
        search_clusters(&self.nodes, Follow::Ratsnest)
            .into_iter()
            .map(|cluster| {
                let nodes = cluster.items.iter().map(|n| &self.nodes[*n as usize]);
                let mut items: Vec<ItemId> = nodes.map(|node| node.id).collect();
                items.dedup();
                (cluster.origin_net, items)
            })
            .collect()
    }

    /// `GetAnchor`: the places on an item where a missing connection can end. A zone has none, as
    /// a line to it ends on the edge of its fill.
    pub fn anchors(&self, id: &ItemId) -> &[Vector2I] {
        self.nodes_of(id)
            .first()
            .map_or(&[], |n| &self.nodes[*n as usize].anchors)
    }

    /// The name of a net. Empty for no net, and for a number that isn't a net's.
    pub fn net_name(&self, net: NetCode) -> &str {
        let place = (net.0 as usize).checked_sub(1);
        place
            .and_then(|place| self.net_names.get(place))
            .map_or("", String::as_str)
    }

    /// Where a track, arc or via dangles, if it does (`TestTrackEndpointDangling`): the end of a
    /// track that nothing is at, or a via that joins nothing or only items of one layer.
    pub fn dangling(&self, board: &Board, id: &ItemId) -> Option<Vector2I> {
        let node = &self.nodes[*self.nodes_of(id).first()? as usize];
        if !node.valid {
            return None;
        }
        match board.item(id)? {
            BoardItem::Track(track) => self.dangling_end(board, node, track),
            BoardItem::Arc(arc) => self.dangling_end(board, node, &arc.track),
            BoardItem::Via(via) => {
                let layer = |n: &u32| self.nodes[*n as usize].start_layer;
                let dangles = match node.contacts.split_first() {
                    // A via with no net may stand alone.
                    None => node.net != NetCode(0),
                    Some((first, rest)) => rest.iter().all(|n| layer(n) == layer(first)),
                };
                dangles.then_some(via.position)
            }
            _ => None,
        }
    }

    fn dangling_end(&self, board: &Board, node: &Node, track: &Track) -> Option<Vector2I> {
        let reach = ki_round(f64::from(track.width) / 2.0);
        let (mut at_start, mut at_end) = (false, false);
        for n in &node.contacts {
            let contact = &self.nodes[*n as usize];
            let is_zone = matches!(contact.kind, NodeKind::Zone { .. });
            let Some(item) = board.item(&contact.id) else {
                continue;
            };
            let (hit_start, hit_end) = if is_zone {
                let hit = |p| self.zone_reaches(&contact.id, track.layer, p, reach);
                (hit(track.start), hit(track.end))
            } else {
                // Only a plated hole can stand in for the copper around it.
                let plated = match item {
                    BoardItem::Pad(pad) => pad.attribute() == PadAttrib::Pth,
                    _ => matches!(item, BoardItem::Via(_)),
                };
                let on = || self.flashing.copper_layers(board, &contact.id);
                let flash = if plated && !on().contains(track.layer) {
                    Flash::Never
                } else {
                    Flash::Always
                };
                let fp = footprint_of(board, contact);
                let shape = effective_shape(board, item, fp, track.layer, flash);
                let hit = |p| {
                    let end = Shape::Segment {
                        seg: Seg::new(p, p),
                        width: reach.saturating_mul(2),
                    };
                    shape.as_ref().is_some_and(|shape| shape.collides(&end))
                };
                (hit(track.start), hit(track.end))
            };
            if hit_start && hit_end {
                // A track inside a zone, pad or via may do nothing, but it doesn't dangle.
                if is_zone || matches!(item, BoardItem::Pad(_) | BoardItem::Via(_)) {
                    return None;
                }
                // A short track can be on one other item at both ends. That counts once.
                if min_dist(board, item, track.start) < min_dist(board, item, track.end) {
                    at_start = true;
                } else {
                    at_end = true;
                }
            } else {
                at_start |= hit_start;
                at_end |= hit_end;
            }
            if at_start && at_end {
                return None;
            }
        }
        Some(if at_start { track.end } else { track.start })
    }

    /// Whether any island of a zone on `layer` is within `reach` of `p`.
    fn zone_reaches(&self, zone: &ItemId, layer: PcbLayerId, p: Vector2I, reach: i32) -> bool {
        let near = Shape::Circle(Circle::new(p, reach));
        self.nodes_of(zone)
            .iter()
            .any(|n| match &self.nodes[*n as usize].kind {
                NodeKind::Zone { layer: on, fill } => *on == layer && fill.collides(&near),
                _ => false,
            })
    }
}

/// `getMinDist`, for an item that isn't a zone, a pad or a via: they never need it.
fn min_dist(board: &Board, item: &BoardItem, p: Vector2I) -> i32 {
    let max_error = board.design_settings.legacy.max_error;
    // Cut to whole units, as KiCad does.
    let to = |q: Vector2I| {
        let (dx, dy) = (
            f64::from(q.x) - f64::from(p.x),
            f64::from(q.y) - f64::from(p.y),
        );
        dx.hypot(dy) as i32
    };
    match item {
        BoardItem::Track(track) => to(track.start).min(to(track.end)),
        BoardItem::Arc(arc) => to(arc.track.start).min(to(arc.track.end)),
        BoardItem::Shape(shape) => to(shape_position(shape, max_error)),
        _ => 0,
    }
}

/// `IsConnectedOnLayer` for one of an item's nodes. `touch` is `ItemsTouchOnLayer` on `layer`.
fn connected_on_layer(
    board: &Board,
    nodes: &[Node],
    node: u32,
    layer: PcbLayerId,
    touch: impl Fn(u32, u32) -> bool,
) -> bool {
    let item = &nodes[node as usize];
    let at = ordinal(layer);
    item.contacts.iter().any(|c| {
        let other = &nodes[*c as usize];
        if !other.valid
            || other.start_layer > at
            || other.end_layer < at
            || matches!(other.kind, NodeKind::Zone { .. } | NodeKind::Shape)
            || other.net != item.net
        {
            return false;
        }
        if item.footprint.is_some() && other.footprint == item.footprint {
            return false;
        }
        if let (NodeKind::Pad, NodeKind::Pad) = (&item.kind, &other.kind)
            && drops_unconnected(board, &item.id)
            && drops_unconnected(board, &other.id)
        {
            return false;
        }
        // A pad or a via spans several layers, so touching us is not the same as touching us
        // here.
        !matches!(other.kind, NodeKind::Pad | NodeKind::Via) || touch(node, *c)
    })
}

/// `flashesConditionally`, which leaves out a pad with copper only at its ends.
fn drops_unconnected(board: &Board, pad: &ItemId) -> bool {
    matches!(
        board.item(pad),
        Some(BoardItem::Pad(p)) if matches!(
            p.padstack.unconnected_layer_mode,
            UnconnectedLayerMode::RemoveExceptStartAndEnd | UnconnectedLayerMode::RemoveAll
        )
    )
}

/// `ItemsTouchOnLayer`, with the shapes made for the question.
fn touch_on_layer(board: &Board, a: &Node, b: &Node, layer: PcbLayerId) -> bool {
    match (
        shape_on_layer(board, a, layer),
        shape_on_layer(board, b, layer),
    ) {
        (Some(a), Some(b)) => a.collides(&b),
        _ => false,
    }
}

/// `GetEffectiveShape( layer, flashingFor( item, layer ) )`.
fn shape_on_layer(board: &Board, node: &Node, layer: PcbLayerId) -> Option<Shape> {
    let item = board.item(&node.id)?;
    let fp = footprint_of(board, node);
    effective_shape(board, item, fp, layer, flashing_for(item, layer))
}

fn footprint_of<'a>(board: &'a Board, node: &Node) -> Option<&'a Footprint> {
    match board.item(&node.footprint?) {
        Some(BoardItem::Footprint(fp)) => Some(fp),
        _ => None,
    }
}

/// The copper layers where a conditional pad or via has copper: `PAD::FlashLayer` or
/// `PCB_VIA::FlashLayer`. `touch` is `ItemsTouchOnLayer`.
fn copper_layers(
    board: &Board,
    nodes: &[Node],
    n: u32,
    item: &BoardItem,
    footprint: Option<&Footprint>,
    touch: impl Fn(u32, u32, PcbLayerId) -> bool,
) -> LayerSet {
    let connected = |layer| connected_on_layer(board, nodes, n, layer, |a, b| touch(a, b, layer));
    let mut on = LayerSet::new();
    let copper = nodes[n as usize].layers.0 & LayerSet::all_cu_mask().0;
    for layer in layers_of(LayerSet(copper)) {
        let flashes = match item {
            BoardItem::Pad(pad) => {
                let transform = footprint.map(|fp| &fp.transform);
                pad_flashes(pad, transform, layer, || connected(layer))
            }
            BoardItem::Via(via) => via_flashes(via, layer, || connected(layer)),
            _ => false,
        };
        if flashes {
            on.set(layer);
        }
    }
    on
}

/// The layers each pad and via that drops copper from unconnected layers has copper on.
fn flashing(build: &Build, threads: usize) -> Flashing {
    let touch = |a: u32, b: u32, layer: PcbLayerId| {
        let shape = |n: u32| build.copper[n as usize].certain(layer);
        match (shape(a), shape(b)) {
            (Some(a), Some(b)) => a.collides(b),
            // A pad the layer isn't one of still has a shape there.
            _ => {
                let node = |n: u32| &build.nodes[n as usize];
                touch_on_layer(build.board, node(a), node(b), layer)
            }
        }
    };
    let found = in_blocks(threads, build.nodes.len(), |range, out| {
        for n in range {
            let source = &build.sources[n];
            if !flashes_conditionally(source.item) {
                continue;
            }
            let fp = source.footprint.map(|(_, fp)| fp);
            let on = copper_layers(build.board, &build.nodes, n as u32, source.item, fp, touch);
            out.push((source.id, on));
        }
    });
    let mut flashing = Flashing::default();
    for (id, layers) in found {
        flashing.set(id, layers);
    }
    flashing
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    #[test]
    fn nodes_and_contacts_are_in_order_of_rank() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../vendor/kicad/demos/pic_programmer/pic_programmer.kicad_pcb"
        );
        let text = std::fs::read_to_string(path).expect("the board is in vendor/kicad");
        let board = lf_pcb_io::read_board(&text).expect("the board reads");
        let c = Connectivity::build_on(&board, 4);
        let rank = |n: &u32| c.nodes[*n as usize].rank;
        assert!(c.nodes.len() > 500);
        assert!(c.nodes.is_sorted_by(|a, b| a.rank < b.rank));
        for node in &c.nodes {
            assert!(node.contacts.is_sorted_by(|a, b| rank(a) < rank(b)));
        }
    }

    #[test]
    fn jumper_contacts_and_clusters_are_in_order() {
        let track = |net: &str, y: i32| {
            format!(
                "(segment (start 50 {y}) (end 60 {y}) (width 0.2) (layer \"F.Cu\") (net \"{net}\"))"
            )
        };
        let pads: String = (0..3)
            .map(|x| {
                format!(
                    "(pad \"1\" smd rect (at {x} 0) (size 1.5 1) (layers \"F.Cu\") (net \"C\"))"
                )
            })
            .collect();
        let text = format!(
            "(kicad_pcb (version 20260206) (layers (0 \"F.Cu\" signal) (2 \"B.Cu\" signal))
             (net 1 \"A\") (net 2 \"B\") (net 3 \"C\") {}{}{}
             (footprint \"lib:part\" (layer \"F.Cu\") (at 0 0)
               (duplicate_pad_numbers_are_jumpers yes) {pads}))",
            track("C", 10),
            track("B", 20),
            track("A", 30),
        );
        let board = lf_pcb_io::read_board(&text).expect("the board reads");
        let c = Connectivity::build_on(&board, 1);
        // The pads touch as well, and each but the first joins itself: every contact is there
        // once.
        let contacts: Vec<&[u32]> = c.nodes[3..].iter().map(|n| &*n.contacts).collect();
        assert_eq!(contacts, [&[4, 5][..], &[3, 4, 5], &[3, 4, 5]]);
        // Clusters go by net, then by their first items.
        let clusters = search_clusters(
            &c.nodes,
            Follow::Copper {
                exclude_zones: true,
            },
        );
        let items: Vec<&[u32]> = clusters.iter().map(|c| &*c.items).collect();
        assert_eq!(items, [&[2][..], &[1], &[0], &[3, 4, 5]]);
    }
}
