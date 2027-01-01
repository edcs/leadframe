// Ported from KiCad: pcbnew/connectivity/connectivity_algo.cpp (CN_CONNECTIVITY_ALGO::Build, Add, Remove, markItemNetAsDirty, MarkNetAsDirty, searchConnections, SearchClusters, PropagateNets, propagateConnections, updateJumperPads, CN_VISITOR, ItemsTouchOnLayer, flashingFor), pcbnew/connectivity/connectivity_items.cpp (CN_CLUSTER::Add) @ 97647cd
// Deliberate differences: (1) The vias that may take a zone's net aren't collected during the search: they are found from their contacts after it, which gives the same ones when a whole board is searched. (2) KiCad lets each of two items look for the other and skips one of the searches by address and by a flag the search itself clears, so either of the pair can be `aItemA`, or both in turn. Here the later item in rank looks for the earlier one, whose shape is `shapeA`, which is the search KiCad always makes on one thread. (3) An item's contacts are kept in order of rank, where KiCad keeps them by address. (4) KiCad goes through the layers two items share in order of number and stops at the first they touch on. Here the copper ones come first, as the shapes on the others are built only when they are needed; the answer is the same in any order. As in KiCad every shared layer counts, not only copper: two items whose copper is apart are joined where their solder mask openings meet, as long as their boxes, which leave the openings out, overlap too. (5) The threads are scoped ones that take blocks of items in turn, and their results are put in order at the end; a wasm32 build uses none. (6) No progress reports. (7) The jumper pads are joined after the search instead of before it, as the contacts are put in order in one go. (8) `SearchClusters` has no `CSM_CONNECTIVITY_CHECK` mode and goes over every net, and clusters on one net stay in order of their first items, where KiCad's sort isn't a stable one. (9) Spreading changes the nodes' nets only. `data.rs` puts them on the board. (10) After an edit, `Remove` and `Add` take the items it names, a footprint standing for its pads. An edit may name a footprint's pads without the footprint, as the server does when a footprint only gained or lost pads, where KiCad follows the whole footprint: a pad it names takes its place in the footprint as the last part of its rank, and the pads it doesn't name keep theirs, so when those would no longer rise along the footprint's pads the whole footprint is followed after all. The nodes are kept in a list with free places, and a node keeps the rank its item had while the item keeps its place on the board; KiCad puts an edited item at the end of its list. A rank need only be in the order of the board's list, so an item an edit adds or moves in the list takes a rank between those of its neighbours there, and every node is ranked again from the board only when no rank is left between them; the engine always equals one built from the board. As in KiCad only the new nodes are searched, and the later of each pair in rank looks for the earlier, as in a build. (11) `PropagateNets` after an edit forms again only the clusters, without zones, of the new nodes, of what the old ones touched and of the nodes whose net changed. KiCad forms every cluster again, but on a board whose nets have spread the others change nothing; an engine whose nets haven't all spread forms every one, as KiCad does. It reads a cluster's net without putting its items in order, which gives the answer `CN_CLUSTER::Add` gives in order of rank, and stops at the second net of pads. (12) The nets are numbered again, as a build numbers them, when the board's list changes, when an item names a net it doesn't have, and, when items name such nets, when the first item of one may have changed. (13) As in KiCad, spreading doesn't search again a node whose net it changes. `data.rs` searches again a via with no drill of its own, whose hole its net class gives.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Building the node list from a board, finding what touches what, and spreading nets, and
//! following an edit by searching only the items it changed.

use std::collections::BTreeMap;
use std::ops::Range;

use rustc_hash::{FxHashMap, FxHashSet};

use lf_board::{
    Board, BoardChild, BoardItem, Footprint, ItemId, LayerSet, PadAttrib, PcbLayerId,
    ZoneLayerOverride,
};

use crate::items::{
    Anchors, Copper, ItemNodes, NetCode, Node, NodeKind, RANK_STEP, Rank, Source, layers_of,
    ordinal, spaced,
};
use crate::rtree::{Bounds, CnRtree, Entry};
use crate::union_find::UnionFind;
use crate::zone_fill::ZoneFill;

/// Runs `work` over `0..len` in blocks, on up to `threads` threads, and gives what the blocks
/// pushed in order.
pub(crate) fn in_blocks<T: Send>(
    threads: usize,
    len: usize,
    work: impl Fn(Range<usize>, &mut Vec<T>) + Sync,
) -> Vec<T> {
    /// Small enough that a run of zone islands is shared out.
    const BLOCK: usize = 64;
    let blocks = len.div_ceil(BLOCK);
    let threads = if cfg!(target_arch = "wasm32") {
        1
    } else {
        threads.min(blocks)
    };
    let mut out = Vec::new();
    if threads <= 1 {
        work(0..len, &mut out);
        return out;
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let run = || {
        let mut done: Vec<(usize, Vec<T>)> = Vec::new();
        loop {
            let block = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if block >= blocks {
                return done;
            }
            let mut found = Vec::new();
            work(block * BLOCK..((block + 1) * BLOCK).min(len), &mut found);
            done.push((block, found));
        }
    };
    let mut done: Vec<(usize, Vec<T>)> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads).map(|_| scope.spawn(run)).collect();
        workers
            .into_iter()
            .flat_map(|w| w.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    });
    done.sort_unstable_by_key(|(block, _)| *block);
    out.reserve(done.iter().map(|(_, found)| found.len()).sum());
    for (_, found) in done {
        out.extend(found);
    }
    out
}

/// The number of each net name: its place in the board's list plus one. A name that isn't in
/// the list is numbered after it, in the order the items give them.
pub(crate) struct NetCodes<'a> {
    codes: FxHashMap<&'a str, u32>,
    names: Vec<&'a str>,
}

impl<'a> NetCodes<'a> {
    fn new(board: &'a Board) -> NetCodes<'a> {
        let names: Vec<&str> = board.nets.iter().map(|net| net.name.as_str()).collect();
        let mut codes = FxHashMap::default();
        for (i, name) in names.iter().enumerate() {
            codes.entry(*name).or_insert(i as u32 + 1);
        }
        NetCodes { codes, names }
    }

    /// No nets, for a build of some nodes that never names one.
    fn empty() -> NetCodes<'a> {
        NetCodes {
            codes: FxHashMap::default(),
            names: Vec::new(),
        }
    }

    fn of(&mut self, item: &'a BoardItem) -> NetCode {
        match item.net() {
            None | Some("") => NetCode(0),
            Some(name) => NetCode(*self.codes.entry(name).or_insert_with(|| {
                self.names.push(name);
                self.names.len() as u32
            })),
        }
    }

    /// The name of a net. `None` for no net.
    pub fn name(&self, net: NetCode) -> Option<&'a str> {
        let place = net.0.checked_sub(1)?;
        self.names.get(place as usize).copied()
    }

    /// The name of each net, from number 1.
    pub fn names(&self) -> impl Iterator<Item = &'a str> {
        self.names.iter().copied()
    }
}

/// `Build`: the items of `board` that become nodes, in order of rank, and their nets.
fn sources(board: &Board) -> (Vec<Source<'_>>, NetCodes<'_>) {
    let enabled = enabled_layers(board).0 & LayerSet::all_cu_mask().0;
    let mut groups: [Vec<Source>; 4] = Default::default();
    let mut nets = NetCodes::new(board);
    for (place, child) in board.children.iter().enumerate() {
        let BoardChild::Item(id) = child else {
            continue;
        };
        let Some(item) = board.item(id) else {
            continue;
        };
        let mut add = |group: u8, id: ItemId, item, part: usize, footprint, island| {
            groups[usize::from(group)].push(Source {
                id,
                item,
                footprint,
                island,
                rank: Rank {
                    group,
                    item: spaced(place),
                    part: part as u32,
                },
                net: nets.of(item),
            });
        };
        match item {
            BoardItem::Zone(zone) => {
                let on = LayerSet(zone.layer_set().0 & enabled);
                let islands = layers_of(on).flat_map(|layer| {
                    let count = zone.filled.get(&layer).map_or(0, |f| f.outline_count());
                    (0..count).map(move |i| (layer, i))
                });
                for (part, island) in islands.enumerate() {
                    add(0, *id, item, part, None, Some(island));
                }
            }
            BoardItem::Track(_) | BoardItem::Arc(_) | BoardItem::Via(_) => {
                add(1, *id, item, 0, None, None);
            }
            BoardItem::Footprint(fp) => {
                for (part, pad_id) in fp.pads.iter().enumerate() {
                    if let Some(item @ BoardItem::Pad(pad)) = board.item(pad_id)
                        && pad.layer_set().0 & LayerSet::all_cu_mask().0 != 0
                    {
                        add(2, *pad_id, item, part, Some((*id, &**fp)), None);
                    }
                }
            }
            BoardItem::Shape(shape) if shape.layer.is_copper() => {
                add(3, *id, item, 0, None, None);
            }
            _ => {}
        }
    }
    (groups.into_iter().flatten().collect(), nets)
}

/// `GetEnabledLayers`.
fn enabled_layers(board: &Board) -> LayerSet {
    let mut set = LayerSet::new();
    for (layer, _) in board.layers.iter() {
        set.set(layer);
    }
    set
}

/// A board with its nodes, while their contacts are being found.
pub(crate) struct Build<'a> {
    pub board: &'a Board,
    pub sources: Vec<Source<'a>>,
    pub nodes: Vec<Node>,
    pub copper: Vec<Copper>,
    pub nets: NetCodes<'a>,
    /// The index the contacts were found with.
    pub tree: CnRtree,
}

impl<'a> Build<'a> {
    /// `Build`, `searchConnections` and `updateJumperPads`.
    pub fn new(board: &'a Board, threads: usize) -> Build<'a> {
        let (sources, nets) = sources(board);
        let enabled = enabled_layers(board);
        let built = in_blocks(threads, sources.len(), |range, out| {
            out.extend(sources[range].iter().map(|s| s.build(board, enabled)));
        });
        let (nodes, copper) = built.into_iter().unzip();
        let mut build = Build {
            board,
            sources,
            nodes,
            copper,
            nets,
            tree: CnRtree::default(),
        };
        build.search_connections(threads);
        build
    }

    /// `searchConnections`: fills in each node's contacts.
    fn search_connections(&mut self, threads: usize) {
        let entries = self
            .nodes
            .iter()
            .enumerate()
            .map(|(i, n)| entry(i as u32, n))
            .collect();
        self.tree = CnRtree::bulk_load(entries);
        let tree = &self.tree;

        // The nodes are in order of rank here, so a place in the list stands for the rank.
        let mut pairs = in_blocks(threads, self.nodes.len(), |range, out| {
            for item in range {
                let node = &self.nodes[item];
                let first = out.len();
                let item = item as u32;
                tree.query(&node.bounds, node.start_layer, node.end_layer, &mut |c| {
                    if c < item && self.visit(c, item) {
                        out.push((item, c));
                    }
                });
                out[first..].sort_unstable();
            }
        });

        let jumpers = self.jumper_pads();
        if !jumpers.is_empty() {
            pairs.extend(jumpers);
            pairs.sort_unstable();
            pairs.dedup();
        }

        // Each node gets its earlier contacts, sorted, and then its later ones as they come.
        let mut counts = vec![0_usize; self.nodes.len()];
        for (a, b) in &pairs {
            counts[*a as usize] += 1;
            counts[*b as usize] += 1;
        }
        for (node, count) in self.nodes.iter_mut().zip(counts) {
            node.contacts.reserve_exact(count);
        }
        for (a, b) in pairs {
            self.nodes[a as usize].contacts.push(b);
            if a != b {
                self.nodes[b as usize].contacts.push(a);
            }
        }
    }

    /// `updateJumperPads`: the pairs of pads that a footprint's jumpers join, the later pad
    /// first.
    fn jumper_pads(&self) -> Vec<(u32, u32)> {
        let mut pairs = Vec::new();
        let mut first = 0;
        // The pads of a footprint come together.
        for pads in self
            .sources
            .chunk_by(|a, b| a.footprint.map(|(id, _)| id) == b.footprint.map(|(id, _)| id))
        {
            let start = first;
            first += pads.len() as u32;
            let Some((_, fp)) = pads[0].footprint else {
                continue;
            };
            let numbered = (start..)
                .zip(pads)
                .filter_map(|(n, source)| match source.item {
                    BoardItem::Pad(pad) => Some((n, pad.number.as_str())),
                    _ => None,
                });
            jumper_pairs(fp, numbered, &mut pairs);
        }
        pairs
    }

    /// `CN_VISITOR::operator()`: whether `candidate` and `item` connect.
    fn visit(&self, candidate: u32, item: u32) -> bool {
        let (a, b) = (&self.nodes[candidate as usize], &self.nodes[item as usize]);
        if !a.valid || !b.valid || a.id == b.id {
            return false;
        }
        // Don't connect items in different nets that can't be changed.
        if !a.can_change_net && !b.can_change_net && a.net != b.net {
            return false;
        }
        match (&a.kind, &b.kind) {
            (NodeKind::Zone { fill: fa, .. }, NodeKind::Zone { fill: fb, .. }) => {
                a.start_layer == b.start_layer && zones_connect(fb, fa)
            }
            (NodeKind::Zone { layer, fill, .. }, _) => self.zone_connects(*layer, fill, item),
            (_, NodeKind::Zone { layer, fill, .. }) => self.zone_connects(*layer, fill, candidate),
            _ => self.shapes_collide(candidate, item),
        }
    }

    /// Whether the shapes of two items, neither a zone, touch on a layer they share, whatever
    /// their nets.
    pub(crate) fn shapes_collide(&self, candidate: u32, item: u32) -> bool {
        let (a, b) = (&self.nodes[candidate as usize], &self.nodes[item as usize]);
        let shared = a.layers.0 & b.layers.0;
        let all_cu = LayerSet::all_cu_mask().0;
        let mut last = None;
        let on_copper = layers_of(LayerSet(shared & all_cu)).any(|layer| {
            let shape = |n: u32| self.copper[n as usize].certain(layer);
            let (Some(x), Some(y)) = (shape(candidate), shape(item)) else {
                return false;
            };
            // The same two shapes give the same answer on the next layer.
            let pair = (std::ptr::from_ref(x), std::ptr::from_ref(y));
            last.replace(pair) != Some(pair) && x.collides(y)
        });
        on_copper
            || layers_of(LayerSet(shared & !all_cu)).any(|layer| {
                let shape = |n: u32| {
                    let n = n as usize;
                    let (node, copper) = (&self.nodes[n], &self.copper[n]);
                    self.sources[n].certain_off_copper(self.board, node, copper, layer)
                };
                match (shape(candidate), shape(item)) {
                    (Some(x), Some(y)) => x.collides(y),
                    _ => false,
                }
            })
    }

    /// `checkZoneItemConnection`, without the vias that may take the zone's net.
    fn zone_connects(&self, layer: PcbLayerId, fill: &ZoneFill, item: u32) -> bool {
        let node = &self.nodes[item as usize];
        let board = self.board;
        let blocked = |conditional: bool, over: ZoneLayerOverride| {
            conditional && over == ZoneLayerOverride::ForceNoZoneConnection
        };
        // The anchors of `GetAnchor`: a pad's is its position.
        let pad_position;
        let mut anchors = node.anchors.as_slice();
        match self.sources[item as usize].item {
            BoardItem::Pad(pad) => {
                if !pad.layer_set().contains(layer)
                    || blocked(
                        pad.conditionally_flashed(layer),
                        pad.zone_layer_override(layer),
                    )
                    || pad.is_backdrilled_or_post_machined(board, layer)
                {
                    return false;
                }
                let fp = self.sources[item as usize].footprint;
                pad_position = [pad.position(fp.map(|(_, fp)| &fp.transform))];
                anchors = &pad_position;
            }
            BoardItem::Via(via) => {
                // `PCB_VIA::IsOnLayer`.
                let (a, b) = (node.start_layer, node.end_layer);
                if !(a.min(b)..=a.max(b)).contains(&ordinal(layer))
                    || blocked(
                        via.conditionally_flashed(layer),
                        via.zone_layer_override(layer),
                    )
                    || via.is_backdrilled_or_post_machined(board, layer)
                {
                    return false;
                }
            }
            _ if !node.layers.contains(layer) => return false,
            _ => {}
        }
        anchors.iter().any(|p| fill.contains_point(*p))
            || self.copper[item as usize]
                .flashed(layer)
                .is_some_and(|shape| fill.collides(shape))
    }
}

/// The entry of a node in the spatial index.
fn entry(n: u32, node: &Node) -> Entry {
    Entry {
        start: node.start_layer,
        end: node.end_layer,
        bounds: node.bounds,
        node: n,
    }
}

/// `updateJumperPads` for one footprint: the pairs of `pads` (nodes, with their numbers, in
/// order of rank) that its jumpers join, the greater node first.
fn jumper_pairs<'a>(
    fp: &Footprint,
    pads: impl Iterator<Item = (u32, &'a str)>,
    pairs: &mut Vec<(u32, u32)>,
) {
    if !fp.duplicate_pad_numbers_are_jumpers && fp.jumper_pad_groups.is_empty() {
        return;
    }
    // KiCad's inner loop starts at 1 for every pad, so each but the first joins itself.
    let mut join = |pads: &[u32]| {
        for a in pads {
            for b in pads.iter().skip(1) {
                pairs.push((*a.max(b), *a.min(b)));
            }
        }
    };
    let mut numbered: BTreeMap<&str, Vec<u32>> = BTreeMap::new();
    for (n, number) in pads {
        numbered.entry(number).or_default().push(n);
    }
    if fp.duplicate_pad_numbers_are_jumpers {
        numbered.values().for_each(|pads| join(pads));
    }
    for group in &fp.jumper_pad_groups {
        let named = group.iter().filter_map(|name| numbered.get(name.as_str()));
        join(&named.flatten().copied().collect::<Vec<_>>());
    }
}

/// `checkZoneZoneConnection` for two islands on one layer: an outline point of one inside the
/// other.
fn zones_connect(a: &ZoneFill, b: &ZoneFill) -> bool {
    let inside = |of: &ZoneFill, other: &ZoneFill| {
        of.outline()
            .iter()
            .any(|p| other.bounds.contains(*p) && other.contains_point(*p))
    };
    !a.outline().is_empty()
        && !b.outline().is_empty()
        && a.bounds.intersects(&b.bounds)
        && (inside(a, b) || inside(b, a))
}

/// `CN_CLUSTER`: items that copper joins.
#[derive(Debug, Default)]
pub(crate) struct Cluster {
    /// The nodes, in order of rank.
    pub items: Vec<u32>,
    /// The net the cluster takes, 0 when none of its items has one.
    pub origin_net: NetCode,
    has_origin_pad: bool,
    net_ranks: FxHashMap<NetCode, u32>,
    /// Two of its pads disagree.
    conflicting: bool,
}

impl Cluster {
    /// `Add`: pads rank the nets, and the first item with a net decides while there are none.
    fn add(&mut self, place: u32, node: &Node) {
        self.items.push(place);
        let net = node.net;
        if net == NetCode(0) {
            return;
        }
        if self.origin_net == NetCode(0) {
            self.origin_net = net;
            self.net_ranks.insert(net, 0);
        }
        if matches!(node.kind, NodeKind::Pad) && !node.free_pad {
            let rank = self.net_ranks.entry(net).or_default();
            *rank += 1;
            let rank = *rank;
            if !self.has_origin_pad || rank > self.net_ranks[&self.origin_net] {
                self.has_origin_pad = true;
                self.origin_net = net;
            }
            if net != self.origin_net {
                self.conflicting = true;
            }
        }
    }
}

/// What a cluster's items are joined by: `CLUSTER_SEARCH_MODE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Follow {
    /// `CSM_PROPAGATE`: copper, whatever the nets.
    Copper { exclude_zones: bool },
    /// `CSM_RATSNEST`: the copper of one net. Items without a net take no part.
    Ratsnest,
}

/// Whether a node takes part in clusters that follow `follow`.
fn takes_part(follow: Follow, n: &Node) -> bool {
    n.valid
        && match follow {
            Follow::Copper { exclude_zones } => {
                !(exclude_zones && matches!(n.kind, NodeKind::Zone { .. }))
            }
            Follow::Ratsnest => n.net != NetCode(0),
        }
}

/// `SearchClusters`: the clusters, in order of origin net.
pub(crate) fn search_clusters(nodes: &[Node], follow: Follow) -> Vec<Cluster> {
    let mut members: Vec<u32> = (0..nodes.len() as u32)
        .filter(|n| takes_part(follow, &nodes[*n as usize]))
        .collect();
    // The order of the items decides a cluster's net, so it can't be that of their places.
    members.sort_by_key(|n| nodes[*n as usize].rank);
    let mut member_of = vec![NONE; nodes.len()];
    for (member, n) in members.iter().enumerate() {
        member_of[*n as usize] = member as u32;
    }
    clusters_of(nodes, &members, follow, |n| member_of[n as usize])
}

/// [`search_clusters`] over the nodes of `members` that take part, which are in order of rank.
/// What they touch outside `members` is left out.
pub(crate) fn clusters_among(nodes: &[Node], members: &[u32], follow: Follow) -> Vec<Cluster> {
    let members: Vec<u32> = members
        .iter()
        .copied()
        .filter(|n| takes_part(follow, &nodes[*n as usize]))
        .collect();
    let member_of: FxHashMap<u32, u32> = (0..).zip(&members).map(|(m, n)| (*n, m)).collect();
    clusters_of(nodes, &members, follow, |n| {
        member_of.get(&n).copied().unwrap_or(NONE)
    })
}

/// Not a member.
const NONE: u32 = u32::MAX;

/// The clusters of `members`, which take part and are in order of rank. `member_of` gives a
/// node's place among them, or [`NONE`].
fn clusters_of(
    nodes: &[Node],
    members: &[u32],
    follow: Follow,
    member_of: impl Fn(u32) -> u32,
) -> Vec<Cluster> {
    let joins = |a: &Node, b: &Node| follow != Follow::Ratsnest || a.net == b.net;
    let mut forest = UnionFind::new(members.len());
    for (member, n) in members.iter().enumerate() {
        let node = &nodes[*n as usize];
        for neighbour in &node.contacts {
            let place = member_of(*neighbour);
            if place != NONE && joins(node, &nodes[*neighbour as usize]) {
                forest.unite(member as u32, place);
            }
        }
    }

    let mut clusters: Vec<Cluster> = Vec::new();
    let mut cluster_of = vec![NONE; members.len()];
    for (member, n) in members.iter().enumerate() {
        let root = forest.find_compress(member as u32) as usize;
        if cluster_of[root] == NONE {
            cluster_of[root] = clusters.len() as u32;
            clusters.push(Cluster::default());
        }
        clusters[cluster_of[root] as usize].add(*n, &nodes[*n as usize]);
    }
    clusters.sort_by_key(|c| c.origin_net);
    clusters
}

/// The end of `searchConnections`: the net a via that touches only zones takes from them.
/// `None` when it keeps its own.
pub(crate) fn net_from_zones(board: &Board, nodes: &[Node], via: &Node) -> Option<NetCode> {
    if !via.valid || !via.can_change_net || !matches!(via.kind, NodeKind::Via) {
        return None;
    }
    let touching = || via.contacts.iter().map(|n| &nodes[*n as usize]);
    // Tracks and pads come before zones, so their cluster decides.
    if touching().any(|n| !matches!(n.kind, NodeKind::Zone { .. })) {
        return None;
    }
    // A thieving zone has no net on purpose, and must never give it to a via.
    let nets = || {
        touching()
            .filter(|n| {
                !matches!(board.item(&n.id), Some(BoardItem::Zone(z)) if z.is_copper_thieving())
            })
            .map(|n| n.net)
    };
    if nets().any(|net| net == via.net) {
        return None;
    }
    nets().min()
}

/// `PropagateNets`, after the search: the vias that touch only zones, then
/// `propagateConnections` for the clusters without zones. It changes the nodes' nets.
pub(crate) fn propagate_nets(board: &Board, nodes: &mut [Node]) {
    for n in 0..nodes.len() {
        if let Some(net) = net_from_zones(board, nodes, &nodes[n]) {
            nodes[n].net = net;
        }
    }
    let without_zones = Follow::Copper {
        exclude_zones: true,
    };
    for cluster in search_clusters(nodes, without_zones) {
        // Where pads disagree there is no telling what was meant, so nothing changes.
        if cluster.conflicting || cluster.origin_net == NetCode(0) {
            continue;
        }
        for n in cluster.items {
            let node = &mut nodes[n as usize];
            if node.can_change_net {
                node.net = cluster.origin_net;
            }
        }
    }
}

/// `PAD::FlashLayer` and `PCB_VIA::FlashLayer` ask only about a padstack that drops copper from
/// unconnected layers.
pub(crate) fn flashes_conditionally(item: &BoardItem) -> bool {
    use lf_board::UnconnectedLayerMode::KeepAll;
    match item {
        BoardItem::Pad(pad) => {
            pad.attribute() == PadAttrib::Pth && pad.padstack.unconnected_layer_mode != KeepAll
        }
        BoardItem::Via(via) => via.padstack.unconnected_layer_mode != KeepAll,
        _ => false,
    }
}

/// The spatial index of an engine that follows edits: the packed tree it was built with, and
/// the nodes added since, which are looked through one by one until there are enough of them
/// to pack the tree again.
#[derive(Debug, Clone, Default)]
pub(crate) struct Tree {
    packed: CnRtree,
    /// Whether a node's entry in the packed tree is still its own.
    in_packed: Vec<bool>,
    /// The nodes added since the tree was packed, in no order.
    added: Vec<Entry>,
    /// The place of each node in `added`.
    added_at: FxHashMap<u32, usize>,
}

impl Tree {
    fn insert(&mut self, n: u32, node: &Node) {
        self.remove(n);
        self.added_at.insert(n, self.added.len());
        self.added.push(entry(n, node));
    }

    fn remove(&mut self, n: u32) {
        if let Some(own) = self.in_packed.get_mut(n as usize)
            && *own
        {
            *own = false;
        } else if let Some(at) = self.added_at.remove(&n) {
            self.added.swap_remove(at);
            if let Some(moved) = self.added.get(at) {
                self.added_at.insert(moved.node, at);
            }
        }
    }

    /// `Query` for what may touch `node`.
    pub(crate) fn query(&self, node: &Node, visit: &mut impl FnMut(u32)) {
        self.query_bounds(&node.bounds, node.start_layer, node.end_layer, visit);
    }

    /// The tree for `count` queries in a row. When the nodes added since it was packed are
    /// many, they are packed for these queries too, rather than looked through for each: a
    /// footprint of thousands of pads, turned, adds every pad and then asks about each.
    fn for_queries(&self, count: usize) -> Queries<'_> {
        /// Below this many queries times added nodes, looking through costs less than packing.
        const PACK_FROM: usize = 1 << 16;
        let added = (count.saturating_mul(self.added.len()) >= PACK_FROM)
            .then(|| CnRtree::bulk_load(self.added.clone()));
        Queries { tree: self, added }
    }

    /// `Query`: the nodes on the copper layers `start` to `end`, as ordinals, whose box meets
    /// `bounds`.
    pub(crate) fn query_bounds(
        &self,
        bounds: &Bounds,
        start: u8,
        end: u8,
        visit: &mut impl FnMut(u32),
    ) {
        self.packed.query(bounds, start, end, &mut |n| {
            if self.in_packed[n as usize] {
                visit(n);
            }
        });
        for e in &self.added {
            if e.start <= end && start <= e.end && e.bounds.intersects(bounds) {
                visit(e.node);
            }
        }
    }

    /// Packs the tree again when the added nodes are many, from the nodes of `live`.
    fn tidy(&mut self, nodes: &[Node], live: &[bool]) {
        /// Looking through this many takes about as long as a query of the packed tree.
        const MANY: usize = 1024;
        if self.added.len() <= MANY.max(nodes.len() / 16) {
            return;
        }
        let entries = (0..nodes.len() as u32)
            .filter(|n| live[*n as usize])
            .map(|n| entry(n, &nodes[n as usize]))
            .collect();
        self.packed = CnRtree::bulk_load(entries);
        self.in_packed = live.to_vec();
        self.added.clear();
        self.added_at.clear();
    }
}

/// A [`Tree`] for many queries: [`Tree::for_queries`].
struct Queries<'a> {
    tree: &'a Tree,
    /// The tree's added nodes, packed, when they are many.
    added: Option<CnRtree>,
}

impl Queries<'_> {
    /// [`Tree::query`]: the same nodes, perhaps in another order.
    fn query(&self, node: &Node, visit: &mut impl FnMut(u32)) {
        let Some(added) = &self.added else {
            self.tree.query(node, visit);
            return;
        };
        let (start, end) = (node.start_layer, node.end_layer);
        self.tree.packed.query(&node.bounds, start, end, &mut |n| {
            if self.tree.in_packed[n as usize] {
                visit(n);
            }
        });
        added.query(&node.bounds, start, end, visit);
    }
}

/// What following an edit changed, for the steps after the search.
#[derive(Debug, Default)]
pub(crate) struct Followed {
    /// The nodes searched again.
    pub added: Vec<u32>,
    /// The nodes the old ones touched, and those the new ones touch: their contacts changed.
    pub neighbours: Vec<u32>,
    /// The nets the old nodes were on.
    pub old_nets: Vec<NetCode>,
    /// The items that had nodes and have none now.
    pub gone: Vec<ItemId>,
    /// The vias that may take a zone's net: those that lost a contact, and those found touching
    /// a zone.
    zone_vias: Vec<u32>,
    /// The nodes whose net spreading changed, with the net each had before.
    pub changed: Vec<(u32, NetCode)>,
    /// The nodes of `changed`.
    changed_nodes: FxHashSet<u32>,
    /// When the nets were numbered again, the new number of each old one; 0 for a net no item
    /// has any more.
    pub renumbered: Option<Vec<NetCode>>,
}

/// `CN_CONNECTIVITY_ALGO` between edits: the nodes, where they are, and the nets.
#[derive(Debug, Clone)]
pub(crate) struct Algo {
    /// The nodes. A place that an item gave up is free until a new node takes it.
    pub nodes: Vec<Node>,
    /// Whether a place holds a node.
    pub live: Vec<bool>,
    /// `m_itemMap`: the nodes of each item, in order of rank. A zone has one for each island.
    pub index: FxHashMap<ItemId, ItemNodes>,
    /// The pads of each footprint that have nodes.
    footprint_pads: FxHashMap<ItemId, FxHashSet<ItemId>>,
    free: Vec<u32>,
    pub tree: Tree,
    /// The nodes on each net, in no order.
    by_net: Vec<Vec<u32>>,
    /// The place of each node in its net's list.
    net_slot: Vec<u32>,
    pub net_names: Vec<String>,
    /// The first net with each name.
    pub net_codes: FxHashMap<String, NetCode>,
    /// A net with no place in the board's list was given a number, which may not be the one a
    /// build would give it.
    renumber: bool,
    /// How many times an edit left no rank between two items, so that every node was ranked
    /// again. For tests.
    pub full_reranks: usize,
}

impl Algo {
    /// The engine for a build's nodes and nets as they are now.
    pub fn of(build: Build) -> Algo {
        let mut index: FxHashMap<ItemId, ItemNodes> = FxHashMap::default();
        index.reserve(build.nodes.len());
        let mut footprint_pads: FxHashMap<ItemId, FxHashSet<ItemId>> = FxHashMap::default();
        for (i, node) in build.nodes.iter().enumerate() {
            index.entry(node.id).or_default().push(i as u32);
            if let Some(fp) = node.footprint {
                footprint_pads.entry(fp).or_default().insert(node.id);
            }
        }
        let net_names: Vec<String> = build.nets.names().map(str::to_string).collect();
        let mut net_codes = FxHashMap::default();
        for (code, name) in (1..).zip(&net_names) {
            net_codes.entry(name.clone()).or_insert(NetCode(code));
        }
        let count = build.nodes.len();
        let mut algo = Algo {
            nodes: build.nodes,
            live: vec![true; count],
            index,
            footprint_pads,
            free: Vec::new(),
            tree: Tree {
                packed: build.tree,
                in_packed: vec![true; count],
                added: Vec::new(),
                added_at: FxHashMap::default(),
            },
            by_net: Vec::new(),
            net_slot: vec![0; count],
            net_names,
            net_codes,
            renumber: false,
            full_reranks: 0,
        };
        for n in 0..count as u32 {
            algo.join_net(n);
        }
        algo
    }

    fn join_net(&mut self, n: u32) {
        let net = self.nodes[n as usize].net.0 as usize;
        if net == 0 {
            return;
        }
        if self.by_net.len() <= net {
            self.by_net.resize_with(net + 1, Vec::new);
        }
        if self.net_slot.len() <= n as usize {
            self.net_slot.resize(n as usize + 1, 0);
        }
        self.net_slot[n as usize] = self.by_net[net].len() as u32;
        self.by_net[net].push(n);
    }

    fn leave_net(&mut self, n: u32) {
        let net = self.nodes[n as usize].net.0 as usize;
        if net == 0 {
            return;
        }
        let at = self.net_slot[n as usize] as usize;
        let on = &mut self.by_net[net];
        debug_assert_eq!(on[at], n);
        on.swap_remove(at);
        if let Some(moved) = on.get(at) {
            self.net_slot[*moved as usize] = at as u32;
        }
    }

    /// The nodes of a net, in order of rank.
    pub fn members(&self, net: NetCode) -> Vec<u32> {
        let mut members = self.by_net.get(net.0 as usize).cloned().unwrap_or_default();
        members.sort_by_key(|n| self.nodes[*n as usize].rank);
        members
    }

    /// The number of a net name, as `NetCodes::of` gives it.
    fn code_of(&mut self, name: Option<&str>) -> NetCode {
        match name {
            None | Some("") => NetCode(0),
            Some(name) => {
                if let Some(code) = self.net_codes.get(name) {
                    return *code;
                }
                self.renumber = true;
                self.net_names.push(name.to_string());
                let code = NetCode(self.net_names.len() as u32);
                self.net_codes.insert(name.to_string(), code);
                code
            }
        }
    }

    /// Numbers the nets the board's list gained at its end, as a command that makes nets adds
    /// them, when the engine's names are the rest of the list: each takes the next number, as a
    /// build would give it, and no node changes. Any other change to the list is left for
    /// [`Algo::renumber_nets`].
    fn take_appended_nets(&mut self, board: &Board) {
        let known = self.net_names.len();
        if board.nets.len() <= known
            || !board.nets[..known]
                .iter()
                .zip(&self.net_names)
                .all(|(net, name)| net.name == *name)
        {
            return;
        }
        for net in &board.nets[known..] {
            self.net_names.push(net.name.clone());
            let code = NetCode(self.net_names.len() as u32);
            self.net_codes.entry(net.name.clone()).or_insert(code);
        }
    }

    /// Whether the numbers of the nets are still those of the board's list.
    fn same_nets(&self, board: &Board) -> bool {
        board.nets.len() <= self.net_names.len()
            && board
                .nets
                .iter()
                .zip(&self.net_names)
                .all(|(net, name)| net.name == *name)
    }

    /// Whether the first node of a net the board's list lacks may have changed, which can change
    /// the numbers a build gives those nets: the nodes moved in rank, or a node on such a net
    /// came or went.
    fn extra_nets_moved(&self, board: &Board, followed: &Followed, reranked: bool) -> bool {
        let listed = board.nets.len() as u32;
        let extra = |net: &NetCode| net.0 > listed;
        if self.net_names.len() as u32 <= listed {
            return false;
        }
        reranked
            || followed.old_nets.iter().any(extra)
            || followed
                .added
                .iter()
                .any(|n| extra(&self.nodes[*n as usize].net))
    }

    /// Numbers the nets again, and the nets `followed` holds with them.
    fn renumber_into(&mut self, board: &Board, followed: &mut Followed) {
        let remap = self.renumber_nets(board);
        for net in &mut followed.old_nets {
            *net = remap[net.0 as usize];
        }
        for (_, net) in &mut followed.changed {
            *net = remap[net.0 as usize];
        }
        followed.renumbered = Some(match followed.renumbered.take() {
            Some(first) => first.iter().map(|net| remap[net.0 as usize]).collect(),
            None => remap,
        });
    }

    /// Numbers the nets again as a build would: the board's list, then the other names in the
    /// order of the nodes. Gives the new number of each old one.
    fn renumber_nets(&mut self, board: &Board) -> Vec<NetCode> {
        let old_names = std::mem::take(&mut self.net_names);
        self.net_codes.clear();
        for net in &board.nets {
            self.net_names.push(net.name.clone());
            let code = NetCode(self.net_names.len() as u32);
            self.net_codes.entry(net.name.clone()).or_insert(code);
        }
        let mut order: Vec<u32> = (0..self.nodes.len() as u32)
            .filter(|n| self.live[*n as usize])
            .collect();
        order.sort_by_key(|n| self.nodes[*n as usize].rank);
        for n in &order {
            let net = self.nodes[*n as usize].net;
            let name = net.0.checked_sub(1).map(|i| old_names[i as usize].clone());
            self.nodes[*n as usize].net = self.code_of(name.as_deref());
        }
        let remap = std::iter::once(NetCode(0))
            .chain(
                old_names
                    .iter()
                    .map(|name| self.net_codes.get(name).copied().unwrap_or_default()),
            )
            .collect();
        self.by_net.clear();
        for n in order {
            self.join_net(n);
        }
        self.renumber = false;
        remap
    }

    /// The items whose nodes an edit of `ids` may change: a footprint stands for its pads, those
    /// it has now and those it had.
    fn named(&self, board: &Board, ids: &[ItemId]) -> Vec<ItemId> {
        let mut items = Vec::new();
        for id in ids {
            if let Some(BoardItem::Footprint(fp)) = board.item(id) {
                items.extend(&fp.pads);
            }
            if let Some(pads) = self.footprint_pads.get(id) {
                items.extend(pads);
            }
            items.push(*id);
        }
        items.sort_unstable();
        items.dedup();
        items
    }

    /// The footprints whose pads `items` names, without naming the footprint, that must be
    /// followed whole to keep their pads in order of rank. A pad an edit adds or changes takes
    /// its place in its footprint as its part; the pads it didn't name keep the parts they had,
    /// which an earlier edit of only some pads may have left apart from their places. When the
    /// parts would then not rise along the footprint's pads, two pads could tie or swap, so
    /// the whole footprint is followed, which gives every pad its place again. So is a
    /// footprint a pad has left or joined, or one that is gone, and one with jumpers: a pad's
    /// jumper contacts, its join with itself included, depend on the other pads of its group.
    fn out_of_order(&self, board: &Board, ids: &[ItemId], items: &[ItemId]) -> Vec<ItemId> {
        let named: FxHashSet<ItemId> = items.iter().copied().collect();
        let whole: FxHashSet<ItemId> = ids.iter().copied().collect();
        let mut owners: Vec<ItemId> = Vec::new();
        for id in items {
            if let Some(n) = self.index.get(id).and_then(|nodes| nodes.first())
                && let Some(fp) = self.nodes[*n as usize].footprint
            {
                owners.push(fp);
            }
            if let Some(BoardItem::Pad(_)) = board.item(id)
                && let Some(fp) = board.index().listed_by(id).first()
            {
                owners.push(*fp);
            }
        }
        owners.sort_unstable();
        owners.dedup();
        owners.retain(|fp| !whole.contains(fp));
        owners.retain(|fp| {
            let Some(BoardItem::Footprint(footprint)) = board.item(fp) else {
                return true;
            };
            if footprint.duplicate_pad_numbers_are_jumpers
                || !footprint.jumper_pad_groups.is_empty()
            {
                return true;
            }
            let mut last: Option<u32> = None;
            for (place, pad) in (0..).zip(&footprint.pads) {
                let part = if named.contains(pad) {
                    place
                } else {
                    let Some(n) = self.index.get(pad).and_then(|nodes| nodes.first()) else {
                        continue;
                    };
                    let node = &self.nodes[*n as usize];
                    if node.footprint != Some(*fp) {
                        return true;
                    }
                    node.rank.part
                };
                if last.is_some_and(|last| part <= last) {
                    return true;
                }
                last = Some(part);
            }
            false
        });
        owners
    }

    /// `Remove` for one node: it leaves its neighbours' contacts, the index and its net.
    fn remove_node(&mut self, n: u32, followed: &mut Followed) {
        let contacts = std::mem::take(&mut self.nodes[n as usize].contacts);
        let rank = self.nodes[n as usize].rank;
        for c in contacts {
            if c == n {
                continue;
            }
            let list = &self.nodes[c as usize].contacts;
            let at = list
                .binary_search_by_key(&rank, |x| self.nodes[*x as usize].rank)
                .ok()
                .filter(|at| list[*at] == n)
                .or_else(|| list.iter().position(|x| *x == n));
            if let Some(at) = at {
                self.nodes[c as usize].contacts.remove(at);
            }
            followed.neighbours.push(c);
            let neighbour = &self.nodes[c as usize];
            if neighbour.can_change_net && matches!(neighbour.kind, NodeKind::Via) {
                followed.zone_vias.push(c);
            }
        }
        followed.old_nets.push(self.nodes[n as usize].net);
        self.leave_net(n);
        self.tree.remove(n);
        let node = &mut self.nodes[n as usize];
        if let Some(fp) = node.footprint
            && let Some(pads) = self.footprint_pads.get_mut(&fp)
        {
            pads.remove(&node.id);
            if pads.is_empty() {
                self.footprint_pads.remove(&fp);
            }
        }
        node.valid = false;
        node.anchors = Anchors::new();
        node.kind = NodeKind::Shape;
        self.live[n as usize] = false;
    }

    /// `Add` for one item: the sources of its nodes, as `Build` finds them, pushed onto `out`.
    /// `footprint` is the one its pad had. Their ranks are left for [`Algo::rank_items`]. Gives
    /// the top-level item they take their rank from, with its place among the board's
    /// children, when it pushed any.
    fn sources_of<'a>(
        &mut self,
        find: &mut Finder<'a>,
        id: &ItemId,
        footprint: Option<ItemId>,
        enabled: LayerSet,
        out: &mut Vec<Source<'a>>,
    ) -> Option<(u32, ItemId)> {
        let board = find.board;
        let first = out.len();
        let item = board.item(id)?;
        let mut add = |me: &mut Algo, group, part: usize, footprint, island| {
            out.push(Source {
                id: *id,
                item,
                footprint,
                island,
                rank: Rank {
                    group,
                    item: 0,
                    part: part as u32,
                },
                net: me.code_of(item.net()),
            });
        };
        let top = match item {
            BoardItem::Zone(zone) => {
                let place = find.place(id)?;
                let on = LayerSet(zone.layer_set().0 & enabled.0 & LayerSet::all_cu_mask().0);
                let islands = layers_of(on).flat_map(|layer| {
                    let count = zone.filled.get(&layer).map_or(0, |f| f.outline_count());
                    (0..count).map(move |i| (layer, i))
                });
                for (part, island) in islands.enumerate() {
                    add(self, 0, part, None, Some(island));
                }
                (place, *id)
            }
            BoardItem::Track(_) | BoardItem::Arc(_) | BoardItem::Via(_) => {
                let place = find.place(id)?;
                add(self, 1, 0, None, None);
                (place, *id)
            }
            BoardItem::Pad(pad) if pad.layer_set().0 & LayerSet::all_cu_mask().0 != 0 => {
                let (fp_id, fp, part) = find.owner(id, footprint)?;
                let place = find.place(&fp_id)?;
                add(self, 2, part as usize, Some((fp_id, fp)), None);
                (place, fp_id)
            }
            BoardItem::Shape(shape) if shape.layer.is_copper() => {
                let place = find.place(id)?;
                add(self, 3, 0, None, None);
                (place, *id)
            }
            _ => return None,
        };
        (out.len() > first).then_some(top)
    }

    /// The rank of a top-level item from the nodes it has now, for a footprint those of its
    /// pads.
    fn item_rank(&self, id: &ItemId) -> Option<u64> {
        let nodes = match self.footprint_pads.get(id) {
            Some(pads) => self.index.get(pads.iter().next()?)?,
            None => self.index.get(id)?,
        };
        Some(self.nodes[*nodes.first()? as usize].rank.item)
    }

    /// Ranks the top-level items `tops`, each with its place among the board's children,
    /// whose nodes an edit made again, so that the ranks of all items with nodes are in the
    /// order of the board's list, as a build's are. Each is ranked against its nearest
    /// neighbours in the list that have a rank, in the list's order: it keeps the rank it had,
    /// as `old` gives it, while that still lies between theirs, and otherwise takes a new one.
    /// The items an edit puts between the same two neighbours share the gap between their
    /// ranks evenly, so a long run put back in one edit leaves room on every side; items put
    /// after the last are [`RANK_STEP`] apart. A footprint that keeps the nodes of
    /// pads the edit didn't name keeps their rank. `None` when two neighbours have no rank left
    /// between them, or a footprint's kept rank no longer lies between its neighbours': then
    /// every node must be ranked again.
    fn rank_items(
        &self,
        board: &Board,
        tops: &mut Vec<(u32, ItemId)>,
        old: &FxHashMap<ItemId, u64>,
    ) -> Option<FxHashMap<ItemId, u64>> {
        tops.sort_unstable();
        tops.dedup();
        let mut ranks: FxHashMap<ItemId, u64> = FxHashMap::default();
        for (at, (place, id)) in tops.iter().enumerate() {
            let kept = self.item_rank(id);
            // The items still to be ranked have no rank yet, so they are passed over.
            let rank_of = |child: &BoardChild| match child {
                BoardChild::Item(i) => ranks.get(i).copied().or_else(|| self.item_rank(i)),
                BoardChild::Raw(_) => None,
            };
            let place = *place as usize;
            let before = board.children[..place].iter().rev().find_map(rank_of);
            let after = board.children[place + 1..]
                .iter()
                .enumerate()
                .find_map(|(i, child)| Some((place + 1 + i, rank_of(child)?)));
            let low = before.unwrap_or(0);
            let rank = match (kept.or_else(|| old.get(id).copied()), after) {
                (Some(rank), _) if rank > low && after.is_none_or(|(_, high)| rank < high) => rank,
                _ if kept.is_some() => return None,
                (_, None) => low.checked_add(RANK_STEP)?,
                (_, Some((next, high))) => {
                    // This item and the others still to be ranked before the same neighbour
                    // share what is left of the gap: this one takes the first share.
                    let run = tops.partition_point(|(p, _)| (*p as usize) < next) - at;
                    let share = (high - low) / (run as u64 + 1);
                    Some(low + share).filter(|rank| *rank > low && *rank < high)?
                }
            };
            ranks.insert(*id, rank);
        }
        Some(ranks)
    }

    /// Works out every node's rank again from the board, spaced as a build spaces them, when
    /// an edit left no rank between two items. The order of the nodes that stayed doesn't
    /// change.
    fn rerank(&mut self, board: &Board) {
        let index = &self.index;
        let mut ranks: Vec<(u32, Rank)> = Vec::with_capacity(self.nodes.len());
        let mut set = |id: &ItemId, group: u8, place: usize, part: Option<usize>| {
            for (i, n) in index.get(id).into_iter().flatten().enumerate() {
                let part = part.unwrap_or(i) as u32;
                let item = spaced(place);
                ranks.push((*n, Rank { group, item, part }));
            }
        };
        for (place, child) in board.children.iter().enumerate() {
            let BoardChild::Item(id) = child else {
                continue;
            };
            match board.item(id) {
                Some(BoardItem::Zone(_)) => set(id, 0, place, None),
                Some(BoardItem::Track(_) | BoardItem::Arc(_) | BoardItem::Via(_)) => {
                    set(id, 1, place, None);
                }
                Some(BoardItem::Footprint(fp)) => {
                    for (part, pad) in fp.pads.iter().enumerate() {
                        set(pad, 2, place, Some(part));
                    }
                }
                Some(BoardItem::Shape(_)) => set(id, 3, place, None),
                _ => {}
            }
        }
        for (n, rank) in ranks {
            self.nodes[n as usize].rank = rank;
        }
        self.full_reranks += 1;
    }

    /// `Remove` and `Add` for the items an edit of `ids` changed, then `searchConnections` for
    /// their new nodes. Only the new nodes are searched.
    pub fn follow(&mut self, board: &Board, ids: &[ItemId], threads: usize) -> Followed {
        let mut followed = Followed::default();
        let mut items = self.named(board, ids);
        let widened = self.out_of_order(board, ids, &items);
        let wide;
        let ids = if widened.is_empty() {
            ids
        } else {
            wide = [ids, &widened].concat();
            items = self.named(board, &wide);
            &wide[..]
        };
        self.take_appended_nets(board);
        let stale_nets = !self.same_nets(board);

        // The footprint each item's pad had, and the rank each top-level item had.
        let mut was: FxHashMap<ItemId, Option<ItemId>> = FxHashMap::default();
        let mut old_ranks: FxHashMap<ItemId, u64> = FxHashMap::default();
        let mut freed = Vec::new();
        for id in &items {
            let Some(old) = self.index.remove(id) else {
                continue;
            };
            let first = &self.nodes[old[0] as usize];
            was.insert(*id, first.footprint);
            old_ranks.insert(first.footprint.unwrap_or(*id), first.rank.item);
            for n in old {
                self.remove_node(n, &mut followed);
                freed.push(n);
            }
        }

        let enabled = enabled_layers(board);
        let mut sources = Vec::new();
        let mut tops = Vec::new();
        let mut find = Finder::new(board);
        for id in ids {
            find.learn(id);
        }
        for id in &items {
            let footprint = was.get(id).copied().flatten();
            match self.sources_of(&mut find, id, footprint, enabled, &mut sources) {
                Some(top) => tops.push(top),
                None if was.contains_key(id) => followed.gone.push(*id),
                None => {}
            }
        }
        let ranks = self.rank_items(board, &mut tops, &old_ranks);
        if let Some(ranks) = &ranks {
            for source in &mut sources {
                let top = source.footprint.map_or(source.id, |(fp, _)| fp);
                source.rank.item = ranks[&top];
            }
        }
        let built = in_blocks(threads, sources.len(), |range, out| {
            out.extend(sources[range].iter().map(|s| s.build(board, enabled)));
        });
        let mut copper = Vec::with_capacity(built.len());
        for (source, (node, c)) in sources.iter().zip(built) {
            let n = match self.free.pop() {
                Some(n) => {
                    self.nodes[n as usize] = node;
                    n
                }
                None => {
                    self.nodes.push(node);
                    self.live.push(false);
                    self.nodes.len() as u32 - 1
                }
            };
            self.live[n as usize] = true;
            self.index.entry(source.id).or_default().push(n);
            if let Some((fp, _)) = source.footprint {
                self.footprint_pads.entry(fp).or_default().insert(source.id);
            }
            self.join_net(n);
            self.tree.insert(n, &self.nodes[n as usize]);
            followed.added.push(n);
            copper.push(c);
        }
        // A place given up now is taken only by a later edit, so that nothing above names a
        // node that has become another.
        self.free.extend(freed);
        let rerank = ranks.is_none();
        if rerank {
            self.rerank(board);
        }
        if stale_nets || self.renumber || self.extra_nets_moved(board, &followed, rerank) {
            self.renumber_into(board, &mut followed);
        }
        self.search(board, enabled, &sources, copper, &mut followed, threads);
        self.tree.tidy(&self.nodes, &self.live);
        followed
    }

    /// `searchConnections` for the nodes just added: each is tested against what its box meets,
    /// and the later of each pair in rank looks for the earlier, as in a build.
    fn search(
        &mut self,
        board: &Board,
        enabled: LayerSet,
        sources: &[Source],
        copper: Vec<Copper>,
        followed: &mut Followed,
        threads: usize,
    ) {
        let added = &followed.added;
        let is_added: FxHashMap<u32, usize> = (0..).zip(added).map(|(i, n)| (*n, i)).collect();
        let rank = |n: u32| self.nodes[n as usize].rank;
        let tree = self.tree.for_queries(added.len());
        let mut pairs: Vec<(u32, u32)> = in_blocks(threads, added.len(), |range, pairs| {
            for a in &added[range] {
                tree.query(&self.nodes[*a as usize], &mut |c| {
                    if c != *a && (!is_added.contains_key(&c) || rank(c) < rank(*a)) {
                        let (x, y) = if rank(c) < rank(*a) { (c, *a) } else { (*a, c) };
                        pairs.push((x, y));
                    }
                });
            }
        });
        pairs.sort_unstable_by_key(|(x, y)| (rank(*y), rank(*x)));
        pairs.dedup();

        // The nodes of the pairs, each built with its copper. A zone needs only its fill.
        let mut local_of: FxHashMap<u32, u32> = FxHashMap::default();
        let mut local_sources = Vec::new();
        let mut local_nodes = Vec::new();
        let mut local_copper = Vec::new();
        for (n, (source, c)) in added.iter().zip(sources.iter().zip(copper)) {
            local_of.insert(*n, local_nodes.len() as u32);
            local_sources.push(*source);
            local_nodes.push(self.nodes[*n as usize].detached());
            local_copper.push(c);
        }
        let others: Vec<u32> = {
            let mut others: Vec<u32> = pairs
                .iter()
                .flat_map(|(x, y)| [*x, *y])
                .filter(|n| !is_added.contains_key(n))
                .collect();
            others.sort_unstable();
            others.dedup();
            others
        };
        let rebuilt = in_blocks(threads, others.len(), |range, out| {
            for n in &others[range] {
                let node = &self.nodes[*n as usize];
                let Some(source) = self.source_of(board, node) else {
                    continue;
                };
                let copper = match node.kind {
                    NodeKind::Zone { .. } => Copper::default(),
                    _ => source.build(board, enabled).1,
                };
                out.push((*n, source, node.detached(), copper));
            }
        });
        for (n, source, node, c) in rebuilt {
            local_of.insert(n, local_nodes.len() as u32);
            local_sources.push(source);
            local_nodes.push(node);
            local_copper.push(c);
        }
        let local = Build {
            board,
            sources: local_sources,
            nodes: local_nodes,
            copper: local_copper,
            nets: NetCodes::empty(),
            tree: CnRtree::default(),
        };
        let mut found = in_blocks(threads, pairs.len(), |range, out| {
            for (x, y) in &pairs[range] {
                if let (Some(lx), Some(ly)) = (local_of.get(x), local_of.get(y))
                    && local.visit(*lx, *ly)
                {
                    out.push((*y, *x));
                }
            }
        });
        drop(local);

        // The footprints whose pads were added join them as their jumpers say.
        let mut footprints: Vec<ItemId> = added
            .iter()
            .filter_map(|n| self.nodes[*n as usize].footprint)
            .collect();
        footprints.sort_unstable();
        footprints.dedup();
        for fp_id in footprints {
            let Some(BoardItem::Footprint(fp)) = board.item(&fp_id) else {
                continue;
            };
            let pads = fp.pads.iter().filter_map(|pad| {
                let n = *self.index.get(pad)?.first()?;
                match board.item(pad) {
                    Some(BoardItem::Pad(p)) => Some((n, p.number.as_str())),
                    _ => None,
                }
            });
            let mut jumpers = Vec::new();
            jumper_pairs(fp, pads, &mut jumpers);
            found.extend(
                jumpers
                    .into_iter()
                    .filter(|(x, y)| is_added.contains_key(x) || is_added.contains_key(y)),
            );
        }

        let mut touched = Vec::new();
        for (x, y) in found {
            for (a, b) in [(x, y), (y, x)] {
                let (node, other) = (&self.nodes[a as usize], &self.nodes[b as usize]);
                if matches!(node.kind, NodeKind::Zone { .. })
                    && other.can_change_net
                    && matches!(other.kind, NodeKind::Via)
                {
                    followed.zone_vias.push(b);
                }
            }
            self.nodes[x as usize].contacts.push(y);
            if x != y {
                self.nodes[y as usize].contacts.push(x);
            }
            touched.extend([x, y]);
        }
        touched.sort_unstable();
        touched.dedup();
        for n in touched {
            let mut contacts = std::mem::take(&mut self.nodes[n as usize].contacts);
            contacts.sort_by_key(|c| self.nodes[*c as usize].rank);
            contacts.dedup();
            self.nodes[n as usize].contacts = contacts;
            if !is_added.contains_key(&n) {
                followed.neighbours.push(n);
            }
        }
    }

    /// The source of a node that stays, as a build would make it.
    fn source_of<'a>(&self, board: &'a Board, node: &Node) -> Option<Source<'a>> {
        let item = board.item(&node.id)?;
        let footprint = match node.footprint {
            Some(fp) => match board.item(&fp) {
                Some(BoardItem::Footprint(f)) => Some((fp, &**f)),
                _ => return None,
            },
            None => None,
        };
        let island = match &node.kind {
            NodeKind::Zone { layer, island, .. } => Some((*layer, *island as usize)),
            _ => None,
        };
        Some(Source {
            id: node.id,
            item,
            footprint,
            island,
            rank: node.rank,
            net: node.net,
        })
    }

    /// Sets a node's net, and keeps the one it had before the first change.
    fn set_net(&mut self, n: u32, net: NetCode, followed: &mut Followed) {
        if followed.changed_nodes.insert(n) {
            followed.changed.push((n, self.nodes[n as usize].net));
        }
        self.leave_net(n);
        self.nodes[n as usize].net = net;
        self.join_net(n);
    }

    /// `PropagateNets` with a commit, after [`Algo::follow`]: the vias that may take a zone's
    /// net, then `propagateConnections`. With `everything`, every cluster spreads its net, as in
    /// KiCad. Otherwise only the clusters the edit may have changed do, which is the same when
    /// every other cluster spread its net already: the clusters, without zones, of the new
    /// nodes, of what the old ones touched and of the nodes whose net changed.
    pub fn propagate(&mut self, board: &Board, followed: &mut Followed, everything: bool) {
        let mut vias = std::mem::take(&mut followed.zone_vias);
        vias.retain(|n| self.live[*n as usize]);
        vias.sort_by_key(|n| self.nodes[*n as usize].rank);
        vias.dedup();
        for via in vias {
            if let Some(net) = net_from_zones(board, &self.nodes, &self.nodes[via as usize]) {
                self.set_net(via, net, followed);
            }
        }
        let seeds = if everything {
            (0..self.nodes.len() as u32).collect()
        } else {
            self.seeds(followed)
        };
        for (n, net) in self.spreading(seeds) {
            self.set_net(n, net, followed);
        }
        let listed = board.nets.len() as u32;
        let extra = |net: NetCode| net.0 > listed;
        if self.net_names.len() as u32 > listed
            && followed
                .changed
                .iter()
                .any(|(n, net)| extra(*net) || extra(self.nodes[*n as usize].net))
        {
            self.renumber_into(board, followed);
        }
    }

    /// Whether a commit would change a net in the clusters an edit may have changed.
    pub fn left_to_spread(&self, followed: &Followed) -> bool {
        !self.spreading(self.seeds(followed)).is_empty()
    }

    /// The nodes whose clusters an edit may have changed.
    fn seeds(&self, followed: &Followed) -> Vec<u32> {
        followed
            .added
            .iter()
            .chain(&followed.neighbours)
            .chain(followed.changed.iter().map(|(n, _)| n))
            .copied()
            .collect()
    }

    /// `propagateConnections` for the clusters, without zones, of `seeds`: the nodes that take
    /// another net, and that net.
    fn spreading(&self, mut seeds: Vec<u32>) -> Vec<(u32, NetCode)> {
        let follow = Follow::Copper {
            exclude_zones: true,
        };
        let joins = |n: u32| self.live[n as usize] && takes_part(follow, &self.nodes[n as usize]);
        seeds.retain(|n| joins(*n));
        seeds.sort_by_key(|n| self.nodes[*n as usize].rank);
        seeds.dedup();
        // A search that meets pads of two nets stops there, and its nodes stay seen: a later
        // search that reaches one is in the same cluster.
        // The search that last reached each node, `NONE` for none: a table over every node,
        // since a search can reach a great many of them.
        const NONE: u32 = u32::MAX;
        let mut seen: Vec<u32> = vec![NONE; self.nodes.len()];
        let visit = |seen: &mut Vec<u32>, n: u32, search: u32| {
            std::mem::replace(&mut seen[n as usize], search)
        };
        let mut changes = Vec::new();
        for (search, seed) in (0..).zip(seeds) {
            if visit(&mut seen, seed, search) != NONE {
                continue;
            }
            let mut summary = Summary::default();
            let mut members = vec![seed];
            let mut next = 0;
            while summary.origin().is_some() && next < members.len() {
                let n = members[next];
                next += 1;
                summary.add(&self.nodes[n as usize]);
                for c in &self.nodes[n as usize].contacts {
                    if !joins(*c) {
                        continue;
                    }
                    match visit(&mut seen, *c, search) {
                        NONE => members.push(*c),
                        by if by == search => {}
                        _ => {
                            summary.conflicting = true;
                            break;
                        }
                    }
                }
            }
            // Where pads disagree there is no telling what was meant, so nothing changes.
            let Some(origin) = summary.origin().filter(|net| *net != NetCode(0)) else {
                continue;
            };
            for n in members {
                let node = &self.nodes[n as usize];
                if node.can_change_net && node.net != origin {
                    changes.push((n, origin));
                }
            }
        }
        changes
    }
}

/// What [`Cluster::add`] makes of a cluster's nodes, in any order. It is conflicting when its
/// pads are on two nets: the first pad decides its net, and a pad of another net then counts
/// once, which is never more than the first net's count. Without pads, the first node in rank
/// with a net decides.
#[derive(Debug, Default)]
struct Summary {
    pad_net: Option<NetCode>,
    /// The first node in rank with a net, and that net.
    first: Option<(Rank, NetCode)>,
    conflicting: bool,
}

impl Summary {
    fn add(&mut self, node: &Node) {
        let net = node.net;
        if net == NetCode(0) {
            return;
        }
        if self.first.is_none_or(|(rank, _)| node.rank < rank) {
            self.first = Some((node.rank, net));
        }
        if matches!(node.kind, NodeKind::Pad) && !node.free_pad {
            match self.pad_net {
                None => self.pad_net = Some(net),
                Some(pad_net) => self.conflicting |= pad_net != net,
            }
        }
    }

    /// The net the cluster takes, `None` when it is conflicting, and 0 when it has no net.
    fn origin(&self) -> Option<NetCode> {
        if self.conflicting {
            return None;
        }
        Some(
            self.pad_net
                .or(self.first.map(|(_, net)| net))
                .unwrap_or_default(),
        )
    }
}

/// Finds where items are on the board for an edit, looking through the whole board at most
/// once for their places and once for the owners of pads.
struct Finder<'a> {
    board: &'a Board,
    /// The places looked for so far.
    found: FxHashMap<ItemId, Option<u32>>,
    /// The place of each top-level item, once more than a few were looked for.
    places: Option<FxHashMap<ItemId, u32>>,
    /// The footprint of each pad of the footprints looked at, and the pad's place in it.
    owners: FxHashMap<ItemId, (ItemId, u32)>,
    learnt: FxHashSet<ItemId>,
    learnt_all: bool,
}

impl<'a> Finder<'a> {
    fn new(board: &'a Board) -> Finder<'a> {
        Finder {
            board,
            found: FxHashMap::default(),
            places: None,
            owners: FxHashMap::default(),
            learnt: FxHashSet::default(),
            learnt_all: false,
        }
    }

    /// The place of a top-level item among the board's children. The first few are searched
    /// for one by one, which is quicker than a map of every child.
    fn place(&mut self, id: &ItemId) -> Option<u32> {
        /// Up to this many items, the list is searched for each.
        const FEW: usize = 8;
        if let Some(place) = self.found.get(id) {
            return *place;
        }
        let board = self.board;
        let place = if self.places.is_none() && self.found.len() < FEW {
            board.child_position(id).map(|place| place as u32)
        } else {
            let places = self.places.get_or_insert_with(|| {
                let mut places = FxHashMap::default();
                for (place, child) in board.children.iter().enumerate() {
                    if let BoardChild::Item(i) = child {
                        places.entry(*i).or_insert(place as u32);
                    }
                }
                places
            });
            places.get(id).copied()
        };
        self.found.insert(*id, place);
        place
    }

    /// Notes the pads of `id`, if it is a footprint.
    fn learn(&mut self, id: &ItemId) {
        if !self.learnt.insert(*id) {
            return;
        }
        if let Some(BoardItem::Footprint(fp)) = self.board.item(id) {
            for (part, pad) in (0..).zip(&fp.pads) {
                self.owners.entry(*pad).or_insert((*id, part));
            }
        }
    }

    /// The footprint that holds a pad, and the pad's place in it: `hint` when it still holds it.
    fn owner(
        &mut self,
        pad: &ItemId,
        hint: Option<ItemId>,
    ) -> Option<(ItemId, &'a Footprint, u32)> {
        if let Some(hint) = hint {
            self.learn(&hint);
        }
        if !self.owners.contains_key(pad)
            && let Some(fp) = self.board.index().listed_by(pad).first()
        {
            self.learn(fp);
        }
        if !self.owners.contains_key(pad) && !self.learnt_all {
            self.learnt_all = true;
            let board = self.board;
            for child in &board.children {
                if let BoardChild::Item(id) = child {
                    self.learn(id);
                }
            }
        }
        let (id, part) = *self.owners.get(pad)?;
        match self.board.item(&id) {
            Some(BoardItem::Footprint(fp)) => Some((id, &**fp, part)),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::items::Contacts;
    use crate::rtree::Bounds;
    use lf_geom::Vector2I;

    fn node(place: u32, pad: bool, free_pad: bool, net: u32) -> Node {
        Node {
            id: ItemId::default(),
            footprint: None,
            kind: if pad { NodeKind::Pad } else { NodeKind::Track },
            rank: Rank {
                group: 1,
                item: place.into(),
                part: 0,
            },
            valid: true,
            can_change_net: !pad,
            free_pad,
            net: NetCode(net),
            start_layer: 0,
            end_layer: 0,
            layers: LayerSet::new(),
            bounds: Bounds::of_point(Vector2I::new(0, 0)),
            anchors: Anchors::new(),
            contacts: Contacts::new(),
        }
    }

    #[test]
    fn a_summary_in_any_order_is_the_cluster_in_order_of_rank() {
        let mut state = 99_u64;
        let mut below = |n: u64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) % n
        };
        for _ in 0..5000 {
            let count = 1 + below(7) as u32;
            let nodes: Vec<Node> = (0..count)
                .map(|place| node(place, below(2) == 0, below(4) == 0, below(4) as u32))
                .collect();
            let mut cluster = Cluster::default();
            for (n, node) in nodes.iter().enumerate() {
                cluster.add(n as u32, node);
            }
            let expected = (!cluster.conflicting).then_some(cluster.origin_net);
            let mut order: Vec<usize> = (0..nodes.len()).collect();
            for i in (1..order.len()).rev() {
                order.swap(i, below(i as u64 + 1) as usize);
            }
            let mut summary = Summary::default();
            for i in order {
                summary.add(&nodes[i]);
            }
            assert_eq!(summary.origin(), expected, "{nodes:?}");
        }
    }

    /// Nodes on a grid with layer spans that vary, so queries meet some and miss others.
    fn placed(count: u32) -> Vec<Node> {
        (0..count)
            .map(|n| {
                let mut node = node(n, true, false, 1);
                let (x, y) = ((n % 40) as i32 * 1000, (n / 40) as i32 * 1000);
                node.bounds = Bounds::of_point(Vector2I::new(x, y))
                    .merge(Bounds::of_point(Vector2I::new(x + 1500, y + 1500)));
                node.start_layer = (n % 3) as u8;
                node.end_layer = node.start_layer + (n % 5) as u8;
                node
            })
            .collect()
    }

    #[test]
    fn packed_added_nodes_answer_queries_as_the_list_does() {
        let nodes = placed(1200);
        // Half packed, a few of those replaced, and the rest added since.
        let mut tree = Tree {
            packed: CnRtree::bulk_load((0..600).map(|n| entry(n, &nodes[n as usize])).collect()),
            in_packed: vec![true; 600],
            ..Tree::default()
        };
        for n in (0..600).step_by(7).chain(600..1200) {
            tree.insert(n, &nodes[n as usize]);
        }
        let queries = tree.for_queries(nodes.len());
        assert!(queries.added.is_some(), "many queries pack the added nodes");
        for node in &nodes {
            let (mut listed, mut packed) = (Vec::new(), Vec::new());
            tree.query(node, &mut |n| listed.push(n));
            queries.query(node, &mut |n| packed.push(n));
            listed.sort_unstable();
            packed.sort_unstable();
            assert_eq!(listed, packed);
        }
        assert!(
            tree.for_queries(1).added.is_none(),
            "one query looks through the list"
        );
    }
}
