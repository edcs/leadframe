// Ported from KiCad: pcbnew/connectivity/connectivity_data.cpp (CONNECTIVITY_DATA::Build, Update, RecalculateRatsnest, internalRecalculateRatsnest, updateRatsnest, IsConnectedOnLayer, GetConnectedItems, GetUnconnectedCount, RunOnUnconnectedEdges, TestTrackEndpointDangling, getMinDist), pcbnew/board_commit.cpp (BOARD_COMMIT::Push, its connectivity steps) @ 97647cd
// Deliberate differences: (1) `IsConnectedOnLayer` is always asked about the types `PAD::FlashLayer` and `PCB_VIA::FlashLayer` give it: tracks, arcs, vias and pads, not zones or shapes, so its zone branches aren't here. (2) The layers each pad and via has copper on are worked out once, at the end of a build, where KiCad asks each time it draws one. (3) `Build` always spreads nets in KiCad; here `build` leaves the board as it is and `load` spreads them. (4) `GetConnectedItems` ignores the nets (`IGNORE_NETS`) in `connected`, and keeps to the item's own net in `connected_on_net` (with `EXCLUDE_ZONES`) and `connected_on_net_with_zones` (without); all follow the item's contacts out from it instead of forming every cluster of the board, which finds the same items. It leaves out the item asked about, names an item once, and keeps the engine's order over all the clusters an item is in, where KiCad goes by the clusters' nets first. (5) `TestTrackEndpointDangling` ignores tracks inside a pad (`aIgnoreTracksInPads`) in `dangling`, as the DRC asks it to; `dangling_with` takes that choice, and passes over the items a caller has marked deleted, for the track cleaner. It tests an end against an item as a track of no length, which can differ by a nanometre from the test of a point. (6) `commit` is the connectivity part of `BOARD_COMMIT::Push`: it follows the named items, spreads nets, puts the changes on the board and gives them to the caller, with the nets the items had before for its undo, where KiCad adds them to the commit. `update` follows a change without spreading nets: undo, redo and a change set, which restore the nets they recorded. The engine notes whether every cluster has spread its net: not after `build`, nor after an `update` that left one to spread. Then the next commit spreads every cluster, as KiCad's does, and otherwise only those its edit may change. KiCad's undo builds the whole engine again when a pad changes. (7) An edit marks dirty the nets KiCad marks and also the nets of everything the edited items touched before or after it. Something of another net can cover the end of a line, which decides where a line to a zone ends, and KiCad would leave that net's lines as they were. So the engine always equals one built from the board. KiCad works out the dirty nets' missing connections again at the end of `Push`; here they are worked out when next asked for (`refresh_unconnected`), and asking before then is a fault. (8) After an edit the copper layers are worked out again for the pads and vias it may have changed, and those that changed are reported for drawing again (`take_flash_changes`). (9) Two engines compare equal by item ID (`PartialEq`, `difference`). (10) A via with no drill of its own takes its hole from its net class, so the net spreading gives it can change its hole. `load` and `commit` search such a via again once its net is set, without spreading nets again; KiCad keeps the contacts its old hole made until it or what it touched is searched again, or the board is loaded again. So the engine after a load or a commit equals one built from the board, as the browser's copy builds it.
// SPDX-License-Identifier: GPL-3.0-or-later

//! What KiCad's connectivity answers about a board.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use rustc_hash::FxHashSet;

use lf_board::{
    Board, BoardItem, Flash, Flashing, Footprint, ItemId, LayerSet, PadAttrib, PcbLayerId, Track,
    UnconnectedLayerMode, effective_shape, pad_flashes, via_flashes,
};
use lf_geom::{Circle, Seg, Shape, Vector2I, ki_round, maths};

use crate::algo::{
    Algo, Build, Follow, Followed, flashes_conditionally, in_blocks, propagate_nets,
    search_clusters,
};
use crate::items::{
    NetCode, Node, NodeKind, Rank, flashing_for, layers_of, ordinal, shape_position,
};
use crate::ratsnest::{End, OnBoard, Unconnected, net_unconnected, unconnected};
use crate::rtree::Bounds;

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

/// The threads the engine uses unless told otherwise: one for each core, up to a limit.
pub fn default_threads() -> usize {
    if let Some(n) = lf_board::threads::forced() {
        return n;
    }
    /// More than this gains nothing on the largest boards.
    const MAX_THREADS: usize = 16;
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    cores.min(MAX_THREADS)
}

/// The copper contacts of a board's items, and the connections still missing. It names items by ID
/// and holds no part of the board.
#[derive(Debug, Clone)]
pub struct Connectivity {
    algo: Algo,
    flashing: Flashing,
    /// The missing connections of each net. Those of `dirty_nets` are out of date.
    unconnected: BTreeMap<NetCode, Vec<Unconnected>>,
    unconnected_count: usize,
    /// The nets whose missing connections an edit may have changed, to be worked out again
    /// when they are next asked for (`RN_NET::IsDirty`).
    dirty_nets: BTreeSet<NetCode>,
    threads: usize,
    /// The pads and vias whose copper layers changed since they were last asked for.
    flash_changes: FxHashSet<ItemId>,
    /// Whether every cluster has spread its net, so that a commit need spread only those its
    /// edit may change.
    spread: bool,
}

impl Connectivity {
    /// The contacts and missing connections of `board`. Nothing on the board changes.
    pub fn build(board: &Board) -> Connectivity {
        Connectivity::build_on(board, default_threads())
    }

    /// [`Connectivity::build`] on up to `threads` threads. The answer is the same for any
    /// number. A wasm32 build always uses one.
    pub fn build_on(board: &Board, threads: usize) -> Connectivity {
        Connectivity::of(Build::new(board, threads), threads, false)
    }

    /// Builds the engine and spreads nets onto `board`, as KiCad does when it loads one. Gives
    /// the changes it made.
    pub fn load(board: &mut Board) -> (Connectivity, Vec<NetChange>) {
        Connectivity::load_on(board, default_threads())
    }

    /// [`Connectivity::load`] on up to `threads` threads, as [`Connectivity::build_on`]. The
    /// engine keeps to that number when it follows edits.
    pub fn load_on(board: &mut Board, threads: usize) -> (Connectivity, Vec<NetChange>) {
        let mut build = Build::new(board, threads);
        let changes = spread(&mut build);
        let mut connectivity = Connectivity::of(build, threads, true);
        set_nets(board, &changes);
        connectivity.search_drill_less_vias(board, &changes);
        connectivity.refresh_unconnected(board);
        (connectivity, changes)
    }

    /// Follows edits on up to `threads` threads from now on. The answer is the same for any
    /// number.
    pub fn set_threads(&mut self, threads: usize) {
        self.threads = threads.max(1);
    }

    /// The engine for the nodes and their nets as they are now.
    fn of(build: Build, threads: usize, spread: bool) -> Connectivity {
        let flashing = flashing(&build, threads);
        let lines = unconnected(&build, threads);
        let unconnected_count = lines.len();
        let mut unconnected: BTreeMap<NetCode, Vec<Unconnected>> = BTreeMap::new();
        for net in lines.chunk_by(|a, b| a.net == b.net) {
            unconnected.insert(net[0].net, net.to_vec());
        }
        Connectivity {
            algo: Algo::of(build),
            flashing,
            unconnected,
            unconnected_count,
            dirty_nets: BTreeSet::new(),
            threads,
            flash_changes: FxHashSet::default(),
            spread,
        }
    }

    /// Follows an edit that has been made to the items `ids`, spreads nets onto `board`, and
    /// gives the net changes, for the edit to record. `BOARD_COMMIT::Push`.
    ///
    /// `ids` names every item the edit added, changed or removed; a footprint stands for its
    /// pads. It may name a footprint's children, items that are gone and items that carry no
    /// copper, and an ID more than once. The changes are in the engine's order.
    ///
    /// The missing connections the edit may have changed are worked out when next asked for:
    /// call [`Connectivity::refresh_unconnected`] before reading them.
    ///
    /// Every cluster spreads its net in a commit, as in KiCad. When every cluster has spread
    /// its net already, only those the edit may have changed are looked at. That is so after
    /// [`Connectivity::load`] and after any commit, but not for an engine from
    /// [`Connectivity::build`], nor after an [`Connectivity::update`] that left a net to spread:
    /// then the next commit spreads every cluster, and gives all those changes.
    pub fn commit(&mut self, board: &mut Board, ids: &[ItemId]) -> Vec<NetChange> {
        self.commit_with_old_nets(board, ids).0
    }

    /// [`Connectivity::commit`], with the net each changed item had before, in the same order,
    /// for an undo to put back.
    pub fn commit_with_old_nets(
        &mut self,
        board: &mut Board,
        ids: &[ItemId],
    ) -> (Vec<NetChange>, Vec<Option<String>>) {
        let mut followed = self.algo.follow(board, ids, self.threads);
        self.algo.propagate(board, &mut followed, !self.spread);
        self.spread = true;
        let nodes = &self.algo.nodes;
        let mut changed: Vec<(u32, NetCode)> = followed
            .changed
            .iter()
            .copied()
            .filter(|(n, net)| self.algo.live[*n as usize] && nodes[*n as usize].net != *net)
            .collect();
        changed.sort_by_key(|(n, _)| nodes[*n as usize].rank);
        let mut changes: Vec<NetChange> = changed
            .iter()
            .map(|(n, _)| {
                let node = &nodes[*n as usize];
                NetChange {
                    id: node.id,
                    net: Some(self.net_name(node.net))
                        .filter(|name| !name.is_empty())
                        .map(str::to_string),
                }
            })
            .collect();
        changes.dedup_by_key(|c| c.id);
        let old = changes
            .iter()
            .map(|c| {
                board
                    .item(&c.id)
                    .and_then(BoardItem::net)
                    .map(str::to_string)
            })
            .collect();
        set_nets(board, &changes);
        self.finish(board, &followed);
        self.search_drill_less_vias(board, &changes);
        (changes, old)
    }

    /// Follows a change that already holds its net changes: undo, redo, or a change set. Nets
    /// don't spread. `ids` is as for [`Connectivity::commit`].
    pub fn update(&mut self, board: &Board, ids: &[ItemId]) {
        let followed = self.algo.follow(board, ids, self.threads);
        if self.spread && self.algo.left_to_spread(&followed) {
            self.spread = false;
        }
        self.finish(board, &followed);
    }

    /// The pads and vias whose copper layers changed since this was last asked, in the engine's
    /// order.
    pub fn take_flash_changes(&mut self) -> Vec<ItemId> {
        let nodes = &self.algo.nodes;
        let mut changed: Vec<(Rank, ItemId)> = self
            .flash_changes
            .drain()
            .filter_map(|id| {
                let n = self.algo.index.get(&id)?.first()?;
                Some((nodes[*n as usize].rank, id))
            })
            .collect();
        changed.sort_unstable();
        changed.into_iter().map(|(_, id)| id).collect()
    }

    /// The end of `RecalculateRatsnest` after an edit: the nets whose missing connections it
    /// may have changed are marked, and the copper layers of the pads and vias it may have
    /// changed are worked out again.
    fn finish(&mut self, board: &Board, followed: &Followed) {
        if let Some(remap) = &followed.renumbered {
            let dirty = std::mem::take(&mut self.dirty_nets);
            self.dirty_nets = dirty
                .into_iter()
                .map(|net| remap[net.0 as usize])
                .filter(|net| *net != NetCode(0))
                .collect();
            let old = std::mem::take(&mut self.unconnected);
            for (net, mut lines) in old {
                let net = remap[net.0 as usize];
                if net == NetCode(0) {
                    self.unconnected_count -= lines.len();
                    continue;
                }
                lines.iter_mut().for_each(|l| l.net = net);
                self.unconnected.insert(net, lines);
            }
        }
        let algo = &self.algo;
        let live = |n: &&u32| algo.live[**n as usize];
        let touched: Vec<u32> = followed
            .added
            .iter()
            .chain(&followed.neighbours)
            .chain(followed.changed.iter().map(|(n, _)| n))
            .filter(live)
            .copied()
            .collect();

        // The nets of what changed, and of what it touched, which can cover the end of a line.
        let mut nets: Vec<NetCode> = followed.old_nets.clone();
        nets.extend(touched.iter().map(|n| algo.nodes[*n as usize].net));
        nets.extend(followed.changed.iter().map(|(_, net)| *net));
        nets.sort_unstable();
        nets.dedup();
        nets.retain(|net| *net != NetCode(0));
        self.dirty_nets.extend(nets);

        // A pad or via has copper where something of its net touches it, so its layers follow
        // its contacts and their nets.
        let mut flash = touched.clone();
        for (n, _) in &followed.changed {
            flash.extend(&algo.nodes[*n as usize].contacts);
        }
        flash.sort_unstable();
        flash.dedup();
        for n in flash {
            let node = &algo.nodes[n as usize];
            if !algo.live[n as usize] {
                continue;
            }
            let on = board
                .item(&node.id)
                .filter(|item| flashes_conditionally(item))
                .map(|item| {
                    let fp = footprint_of(board, node);
                    copper_layers(board, &algo.nodes, n, item, fp, |a, b, layer| {
                        let node = |n: u32| &algo.nodes[n as usize];
                        touch_on_layer(board, node(a), node(b), layer)
                    })
                });
            if on != self.flashing.get(&node.id) {
                match on {
                    Some(on) => self.flashing.set(node.id, on),
                    None => self.flashing.remove(&node.id),
                }
                self.flash_changes.insert(node.id);
            }
        }
        for id in &followed.gone {
            self.flashing.remove(id);
            self.flash_changes.remove(id);
        }
    }

    /// `updateRatsnest`: works out again the missing connections that edits since the last call
    /// may have changed. `board` is the one the engine follows.
    pub fn refresh_unconnected(&mut self, board: &Board) {
        if self.dirty_nets.is_empty() {
            return;
        }
        let nets: Vec<NetCode> = std::mem::take(&mut self.dirty_nets).into_iter().collect();
        let algo = &self.algo;
        let at = OnBoard {
            board,
            nodes: &algo.nodes,
        };
        let lines = in_blocks(self.threads, nets.len(), |range, out| {
            for net in &nets[range] {
                out.push((*net, net_unconnected(&at, &algo.members(*net))));
            }
        });
        for (net, lines) in lines {
            self.unconnected_count += lines.len();
            let old = if lines.is_empty() {
                self.unconnected.remove(&net)
            } else {
                self.unconnected.insert(net, lines)
            };
            self.unconnected_count -= old.map_or(0, |l| l.len());
        }
    }

    /// Whether the missing connections are up to date, so they can be read without
    /// [`Connectivity::refresh_unconnected`].
    pub fn unconnected_current(&self) -> bool {
        self.dirty_nets.is_empty()
    }

    /// Fails when an edit has left missing connections to be worked out: an answer from them
    /// would be out of date.
    #[track_caller]
    fn expect_current(&self) {
        assert!(
            self.dirty_nets.is_empty(),
            "the missing connections are out of date: call refresh_unconnected first"
        );
    }

    /// A via with no drill of its own has its net class's hole, so a new net can give it
    /// another. Such a via whose net changed is searched again with its new hole, as a build
    /// would search it. Nets don't spread.
    fn search_drill_less_vias(&mut self, board: &Board, changes: &[NetChange]) {
        let vias: Vec<ItemId> = changes
            .iter()
            .filter(|c| matches!(board.item(&c.id), Some(BoardItem::Via(via)) if via.drill() <= 0))
            .map(|c| c.id)
            .collect();
        if !vias.is_empty() {
            self.update(board, &vias);
        }
    }

    /// The places of an item's nodes.
    pub(crate) fn nodes_of(&self, id: &ItemId) -> &[u32] {
        self.algo
            .index
            .get(id)
            .map_or(&[], |nodes| nodes.as_slice())
    }

    /// The nodes, by place.
    pub(crate) fn nodes(&self) -> &[Node] {
        &self.algo.nodes
    }

    /// The places of a net's nodes, in order of rank.
    pub(crate) fn net_members(&self, net: NetCode) -> Vec<u32> {
        self.algo.members(net)
    }

    /// The missing connections of a net, by its number.
    #[track_caller]
    pub(crate) fn unconnected_of(&self, net: NetCode) -> &[Unconnected] {
        self.expect_current();
        self.unconnected.get(&net).map_or(&[], Vec::as_slice)
    }

    /// The items whose copper touches the item's, and the pads a jumper joins it to, each once,
    /// in the engine's order.
    pub fn touching(&self, id: &ItemId) -> Vec<ItemId> {
        let contacts = |n: &u32| self.algo.nodes[*n as usize].contacts.iter().copied();
        self.others(id, self.nodes_of(id).iter().flat_map(contacts))
    }

    /// The items on a layer of the item's whose box meets its box, whatever the nets and
    /// whether or not they are joined, without the item itself, in the engine's order: what
    /// may collide with it.
    pub fn near(&self, id: &ItemId) -> Vec<ItemId> {
        let mut found = Vec::new();
        for n in self.nodes_of(id) {
            let node = &self.algo.nodes[*n as usize];
            self.algo.tree.query(node, &mut |other| found.push(other));
        }
        self.others(id, found.into_iter())
    }

    /// What is joined to the item through copper, whatever the nets, without the item itself,
    /// in the engine's order. With `direct`, only what touches it.
    pub fn connected(&self, id: &ItemId, opts: ConnectedOptions) -> Vec<ItemId> {
        let takes_part = |n: &u32| {
            !opts.exclude_zones
                || !matches!(self.algo.nodes[*n as usize].kind, NodeKind::Zone { .. })
        };
        let own: Vec<u32> = self
            .nodes_of(id)
            .iter()
            .copied()
            .filter(takes_part)
            .collect();
        if opts.direct {
            let contacts = |n: &u32| self.algo.nodes[*n as usize].contacts.iter().copied();
            return self.others(id, own.iter().flat_map(contacts).filter(takes_part));
        }
        let mut seen = vec![false; self.algo.nodes.len()];
        let joined = self.spread(&own, opts.exclude_zones, |n| {
            !std::mem::replace(&mut seen[n as usize], true)
        });
        self.others(id, joined.into_iter())
    }

    /// `GetConnectedItems( item, EXCLUDE_ZONES )` without `IGNORE_NETS`: what joins the item
    /// through copper of its own net, without the item itself, in the engine's order. An item
    /// on no net is joined to nothing; zones are neither followed nor named.
    pub fn connected_on_net(&self, id: &ItemId) -> Vec<ItemId> {
        self.on_net(id, true)
    }

    /// `GetConnectedItems( item )` with no flags: [`Connectivity::connected_on_net`] with the
    /// zones of the item's net followed and named too.
    pub fn connected_on_net_with_zones(&self, id: &ItemId) -> Vec<ItemId> {
        self.on_net(id, false)
    }

    fn on_net(&self, id: &ItemId, exclude_zones: bool) -> Vec<ItemId> {
        let nodes = &self.algo.nodes;
        let takes_part = |n: u32, net: NetCode| {
            let node = &nodes[n as usize];
            node.valid
                && node.net == net
                && !(exclude_zones && matches!(node.kind, NodeKind::Zone { .. }))
        };
        let Some(net) = self
            .nodes_of(id)
            .iter()
            .map(|n| nodes[*n as usize].net)
            .find(|net| *net != NetCode(0))
        else {
            return Vec::new();
        };
        let mut seen = vec![false; nodes.len()];
        let mut found: Vec<u32> = Vec::new();
        for n in self.nodes_of(id) {
            if takes_part(*n, net) && !std::mem::replace(&mut seen[*n as usize], true) {
                found.push(*n);
            }
        }
        let mut next = 0;
        while next < found.len() {
            let n = found[next];
            next += 1;
            for other in &nodes[n as usize].contacts {
                if takes_part(*other, net) && !std::mem::replace(&mut seen[*other as usize], true) {
                    found.push(*other);
                }
            }
        }
        self.others(id, found.into_iter())
    }

    /// The nodes that copper joins to the nodes `from`, whatever the nets, those of `from`
    /// included, in no order. With `exclude_zones`, zones are neither followed nor named.
    /// `take` marks a node found, and says whether it wasn't marked before.
    ///
    /// The clusters `SearchClusters` forms are the sets that contacts join, and contacts go both
    /// ways, so following them out from `from` finds its clusters without forming the rest of
    /// the board's.
    pub(crate) fn spread(
        &self,
        from: &[u32],
        exclude_zones: bool,
        mut take: impl FnMut(u32) -> bool,
    ) -> Vec<u32> {
        let takes_part = |n: u32| {
            let node = &self.algo.nodes[n as usize];
            node.valid && !(exclude_zones && matches!(node.kind, NodeKind::Zone { .. }))
        };
        let mut found: Vec<u32> = from
            .iter()
            .copied()
            .filter(|n| takes_part(*n) && take(*n))
            .collect();
        let mut next = 0;
        while next < found.len() {
            let n = found[next];
            next += 1;
            for other in &self.algo.nodes[n as usize].contacts {
                if takes_part(*other) && take(*other) {
                    found.push(*other);
                }
            }
        }
        found
    }

    /// The nodes whose box meets `bounds`, on any copper layer, in no order.
    pub(crate) fn nodes_in(&self, bounds: &Bounds, visit: &mut impl FnMut(u32)) {
        self.algo.tree.query_bounds(bounds, 0, 31, visit);
    }

    /// [`Connectivity::connected`] by forming every cluster, as `SearchClusters` does, to
    /// check the walk against.
    #[cfg(test)]
    fn connected_by_clusters(&self, id: &ItemId, exclude_zones: bool) -> Vec<ItemId> {
        let own: Vec<u32> = self
            .nodes_of(id)
            .iter()
            .copied()
            .filter(|n| {
                !exclude_zones
                    || !matches!(self.algo.nodes[*n as usize].kind, NodeKind::Zone { .. })
            })
            .collect();
        if own.is_empty() {
            return Vec::new();
        }
        let joined = search_clusters(&self.algo.nodes, Follow::Copper { exclude_zones })
            .into_iter()
            .filter(|cluster| own.iter().any(|n| cluster.items.contains(n)))
            .flat_map(|cluster| cluster.items);
        self.others(id, joined)
    }

    /// The items of `nodes` but `id`, each once, in the engine's order.
    fn others(&self, id: &ItemId, nodes: impl Iterator<Item = u32>) -> Vec<ItemId> {
        let mut found: Vec<&Node> = nodes
            .map(|n| &self.algo.nodes[n as usize])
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
            connected_on_layer(board, &self.algo.nodes, *n, layer, |a, b| {
                touch_on_layer(
                    board,
                    &self.algo.nodes[a as usize],
                    &self.algo.nodes[b as usize],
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
    /// After an edit, call [`Connectivity::refresh_unconnected`] first.
    #[track_caller]
    pub fn unconnected(&self) -> impl Iterator<Item = &Unconnected> {
        self.expect_current();
        self.unconnected.values().flatten()
    }

    /// The missing connections of one net. After an edit, call
    /// [`Connectivity::refresh_unconnected`] first.
    #[track_caller]
    pub fn unconnected_on(&self, net: &str) -> &[Unconnected] {
        self.expect_current();
        let Some(net) = self.algo.net_codes.get(net) else {
            return &[];
        };
        self.unconnected.get(net).map_or(&[], Vec::as_slice)
    }

    /// `GetUnconnectedCount`. After an edit, call [`Connectivity::refresh_unconnected`] first.
    #[track_caller]
    pub fn unconnected_count(&self) -> usize {
        self.expect_current();
        self.unconnected_count
    }

    /// `SearchClusters` as the missing connections need it: the items that copper joins on each net.
    /// Items with no net are left out. A zone whose islands are in several clusters is in each of
    /// them.
    ///
    /// The clusters are in order of net, and within a net in the order of their first items. The
    /// items of each are in the engine's order: zones, then tracks, arcs and vias, then pads, then
    /// drawings, each in the order of the file.
    pub fn clusters(&self) -> Vec<(NetCode, Vec<ItemId>)> {
        search_clusters(&self.algo.nodes, Follow::Ratsnest)
            .into_iter()
            .map(|cluster| {
                let nodes = cluster.items.iter().map(|n| &self.algo.nodes[*n as usize]);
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
            .map_or(&[], |n| &self.algo.nodes[*n as usize].anchors)
    }

    /// The name of a net. Empty for no net, and for a number that isn't a net's.
    pub fn net_name(&self, net: NetCode) -> &str {
        let place = (net.0 as usize).checked_sub(1);
        place
            .and_then(|place| self.algo.net_names.get(place))
            .map_or("", String::as_str)
    }

    /// Where a track, arc or via dangles, if it does (`TestTrackEndpointDangling`): the end of a
    /// track that nothing is at, or a via that joins nothing or only items of one layer.
    pub fn dangling(&self, board: &Board, id: &ItemId) -> Option<Vector2I> {
        self.dangling_with(board, id, true, &|_| false)
    }

    /// [`Connectivity::dangling`] with `TestTrackEndpointDangling`'s choices: a track whose
    /// both ends are inside one pad or via dangles unless `ignore_tracks_in_pads`, and the items
    /// `deleted` names (KiCad's `IS_DELETED` flag) are passed over, as if gone. A via that
    /// touches only deleted items dangles, as KiCad's does.
    pub fn dangling_with(
        &self,
        board: &Board,
        id: &ItemId,
        ignore_tracks_in_pads: bool,
        deleted: &dyn Fn(&ItemId) -> bool,
    ) -> Option<Vector2I> {
        let node = &self.algo.nodes[*self.nodes_of(id).first()? as usize];
        if !node.valid {
            return None;
        }
        match board.item(id)? {
            BoardItem::Track(track) => {
                self.dangling_end(board, node, track, ignore_tracks_in_pads, deleted)
            }
            BoardItem::Arc(arc) => {
                self.dangling_end(board, node, &arc.track, ignore_tracks_in_pads, deleted)
            }
            BoardItem::Via(via) => {
                let layer = |n: &u32| self.algo.nodes[*n as usize].start_layer;
                let left: Vec<u32> = node
                    .contacts
                    .iter()
                    .copied()
                    .filter(|n| !deleted(&self.algo.nodes[*n as usize].id))
                    .collect();
                let dangles = match left.split_first() {
                    // A via with no net may stand alone.
                    None if node.contacts.is_empty() => node.net != NetCode(0),
                    None => true,
                    Some((first, rest)) => rest.iter().all(|n| layer(n) == layer(first)),
                };
                dangles.then_some(via.position)
            }
            _ => None,
        }
    }

    fn dangling_end(
        &self,
        board: &Board,
        node: &Node,
        track: &Track,
        ignore_tracks_in_pads: bool,
        deleted: &dyn Fn(&ItemId) -> bool,
    ) -> Option<Vector2I> {
        let reach = ki_round(f64::from(track.width) / 2.0);
        let (mut at_start, mut at_end) = (false, false);
        for n in &node.contacts {
            let contact = &self.algo.nodes[*n as usize];
            if deleted(&contact.id) {
                continue;
            }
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
                if is_zone
                    || (ignore_tracks_in_pads
                        && matches!(item, BoardItem::Pad(_) | BoardItem::Via(_)))
                {
                    return None;
                }
                // A short track can be on one other item at both ends. That counts once.
                let fp = footprint_of(board, contact);
                if min_dist(board, item, fp, track.start) < min_dist(board, item, fp, track.end) {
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
            .any(|n| match &self.algo.nodes[*n as usize].kind {
                NodeKind::Zone {
                    layer: on, fill, ..
                } => *on == layer && fill.collides(&near),
                _ => false,
            })
    }
}

impl PartialEq for Connectivity {
    /// The items, their nodes, contacts in order and nets, the missing connections in order and
    /// the copper layers of pads and vias, compared by item ID. That is all a dangling end reads
    /// from the engine, so two equal engines give the same dangling ends on one board. Whether
    /// the nets have spread isn't compared.
    fn eq(&self, other: &Connectivity) -> bool {
        self.differ(other, None).is_none()
    }
}

impl Connectivity {
    /// The first way in which two engines differ, if they do, said plainly: what
    /// [`PartialEq`] compares, and then where each track, arc and via of `board` dangles.
    pub fn difference(&self, other: &Connectivity, board: &Board) -> Option<String> {
        self.differ(other, Some(board))
    }

    /// The items that have nodes, in the engine's order.
    fn items_in_order(&self) -> Vec<ItemId> {
        let mut items: Vec<(Rank, ItemId)> = self
            .algo
            .index
            .iter()
            .map(|(id, nodes)| (self.algo.nodes[nodes[0] as usize].rank, *id))
            .collect();
        items.sort_unstable();
        items.into_iter().map(|(_, id)| id).collect()
    }

    /// Every node, as its item and its place among the item's nodes, in order of rank: the
    /// order KiCad keeps its items in. For tests, to compare with a fresh build's. Panics when
    /// two nodes share a rank, which no two may.
    pub fn node_order(&self) -> Vec<(ItemId, usize)> {
        let algo = &self.algo;
        let mut nodes: Vec<u32> = (0..algo.nodes.len() as u32)
            .filter(|n| algo.live[*n as usize])
            .collect();
        nodes.sort_unstable_by_key(|n| algo.nodes[*n as usize].rank);
        let rank = |n: &u32| algo.nodes[*n as usize].rank;
        if let Some(pair) = nodes.windows(2).find(|w| rank(&w[0]) == rank(&w[1])) {
            panic!(
                "two nodes share a rank: {:?} and {:?}",
                self.name_node(pair[0]),
                self.name_node(pair[1])
            );
        }
        nodes.into_iter().map(|n| self.name_node(n)).collect()
    }

    /// How many times following an edit ranked every node again, because the edit left no
    /// rank between two items. For tests.
    pub fn full_reranks(&self) -> usize {
        self.algo.full_reranks
    }

    /// A node as its item and its place among the item's nodes.
    fn name_node(&self, n: u32) -> (ItemId, usize) {
        let id = self.algo.nodes[n as usize].id;
        let part = self.nodes_of(&id).iter().position(|x| *x == n);
        (id, part.unwrap_or(usize::MAX))
    }

    fn differ(&self, other: &Connectivity, board: Option<&Board>) -> Option<String> {
        let (mine, theirs) = (self.items_in_order(), other.items_in_order());
        let named = |id: Option<&ItemId>| id.map_or("nothing".to_string(), ItemId::to_string);
        if mine != theirs {
            let at = mine.iter().zip(&theirs).take_while(|(a, b)| a == b).count();
            return Some(format!(
                "the items with nodes differ from place {at}: {} against {}",
                named(mine.get(at)),
                named(theirs.get(at))
            ));
        }
        for id in &mine {
            let (a, b) = (self.nodes_of(id), other.nodes_of(id));
            if a.len() != b.len() {
                return Some(format!(
                    "item {id} has {} nodes against {}",
                    a.len(),
                    b.len()
                ));
            }
            for (part, (x, y)) in a.iter().zip(b).enumerate() {
                if let Some(what) = self.node_difference(*x, other, *y) {
                    return Some(format!("item {id}, node {part}: {what}"));
                }
            }
        }
        let (a, b): (Vec<_>, Vec<_>) =
            (self.unconnected().collect(), other.unconnected().collect());
        let same = |x: &Unconnected, y: &Unconnected| {
            (x.from, x.to) == (y.from, y.to) && self.net_name(x.net) == other.net_name(y.net)
        };
        let line = |c: &Connectivity, l: Option<&&Unconnected>| {
            l.map_or("none".to_string(), |l| {
                let end = |e: &End| format!("{} at {:?}", e.id, (e.pos.x, e.pos.y));
                let net = c.net_name(l.net);
                format!("{net:?} from {} to {}", end(&l.from), end(&l.to))
            })
        };
        if a.len() != b.len() || !a.iter().zip(&b).all(|(x, y)| same(x, y)) {
            let i = a.iter().zip(&b).take_while(|(x, y)| same(x, y)).count();
            let (x, y) = (line(self, a.get(i)), line(other, b.get(i)));
            return Some(format!("missing connection {i}: {x} against {y}"));
        }
        if self.unconnected_count != other.unconnected_count {
            return Some(format!(
                "{} missing connections are counted against {}",
                self.unconnected_count, other.unconnected_count
            ));
        }
        for id in &mine {
            let (x, y) = (self.flashing.get(id), other.flashing.get(id));
            if x != y {
                let layers = |l: Option<LayerSet>| l.map(|l| l.seq());
                return Some(format!(
                    "item {id} has copper on {:?} against {:?}",
                    layers(x),
                    layers(y)
                ));
            }
        }
        if self.flashing != other.flashing {
            return Some("the copper layers of an item with no nodes differ".to_string());
        }
        for id in mine.iter().filter(|_| board.is_some()) {
            let board = board?;
            let (x, y) = (self.dangling(board, id), other.dangling(board, id));
            if x != y {
                return Some(format!("item {id} dangles at {x:?} against {y:?}"));
            }
        }
        None
    }

    /// How node `x` of this engine differs from node `y` of `other`. Only a difference is
    /// written out.
    fn node_difference(&self, x: u32, other: &Connectivity, y: u32) -> Option<String> {
        let (a, b) = (&self.algo.nodes[x as usize], &other.algo.nodes[y as usize]);
        let (net_a, net_b) = (self.net_name(a.net), other.net_name(b.net));
        if net_a != net_b {
            return Some(format!("net {net_a:?} against {net_b:?}"));
        }
        let same_contacts = a.contacts.len() == b.contacts.len()
            && a.contacts
                .iter()
                .zip(&b.contacts)
                .all(|(p, q)| self.name_node(*p) == other.name_node(*q));
        if !same_contacts {
            let contacts = |c: &Connectivity, n: &Node| -> Vec<String> {
                let name = |m: &u32| {
                    let (id, part) = c.name_node(*m);
                    format!("{id} node {part}")
                };
                n.contacts.iter().map(name).collect()
            };
            let (ca, cb) = (contacts(self, a), contacts(other, b));
            return Some(format!("contacts {ca:?} against {cb:?}"));
        }
        let shape = |n: &Node| {
            (
                n.footprint,
                n.valid,
                n.can_change_net,
                n.free_pad,
                (n.start_layer, n.end_layer),
                n.layers,
                n.bounds,
            )
        };
        let same_kind = match (&a.kind, &b.kind) {
            (
                NodeKind::Zone {
                    layer: la,
                    island: ia,
                    ..
                },
                NodeKind::Zone {
                    layer: lb,
                    island: ib,
                    ..
                },
            ) => la == lb && ia == ib,
            (p, q) => std::mem::discriminant(p) == std::mem::discriminant(q),
        };
        if !same_kind || shape(a) != shape(b) || a.anchors != b.anchors {
            let kind = |n: &Node| match &n.kind {
                NodeKind::Zone {
                    layer,
                    fill,
                    island,
                } => format!(
                    "zone island {island} on {layer:?} of {} points",
                    fill.outline().len()
                ),
                other => format!("{other:?}"),
            };
            let written = |n: &Node| format!("{} {:?} {:?}", kind(n), shape(n), n.anchors);
            return Some(format!("{} against {}", written(a), written(b)));
        }
        let fill = |n: &Node| match &n.kind {
            NodeKind::Zone { fill, .. } => Some(fill.clone()),
            _ => None,
        };
        if let (Some(fa), Some(fb)) = (fill(a), fill(b))
            && !Arc::ptr_eq(&fa, &fb)
            && fa.outline() != fb.outline()
        {
            return Some("the outlines of the fills differ".to_string());
        }
        None
    }
}

/// `getMinDist`: from a track's ends, or from the item's position. A zone never needs it.
fn min_dist(board: &Board, item: &BoardItem, fp: Option<&Footprint>, p: Vector2I) -> i32 {
    let max_error = board.design_settings.legacy.max_error;
    // Cut to whole units, as KiCad does.
    let to = |q: Vector2I| {
        let (dx, dy) = (
            f64::from(q.x) - f64::from(p.x),
            f64::from(q.y) - f64::from(p.y),
        );
        maths::hypot(dx, dy) as i32
    };
    match item {
        BoardItem::Track(track) => to(track.start).min(to(track.end)),
        BoardItem::Arc(arc) => to(arc.track.start).min(to(arc.track.end)),
        BoardItem::Shape(shape) => to(shape_position(shape, max_error)),
        BoardItem::Pad(pad) => to(pad.position(fp.map(|fp| &fp.transform))),
        BoardItem::Via(via) => to(via.position),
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
        let rank = |n: &u32| c.algo.nodes[*n as usize].rank;
        assert!(c.algo.nodes.len() > 500);
        assert!(c.algo.nodes.is_sorted_by(|a, b| a.rank < b.rank));
        for node in &c.algo.nodes {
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
        let contacts: Vec<&[u32]> = c.algo.nodes[3..].iter().map(|n| &*n.contacts).collect();
        assert_eq!(contacts, [&[4, 5][..], &[3, 4, 5], &[3, 4, 5]]);
        // Clusters go by net, then by their first items.
        let clusters = search_clusters(
            &c.algo.nodes,
            Follow::Copper {
                exclude_zones: true,
            },
        );
        let items: Vec<&[u32]> = clusters.iter().map(|c| &*c.items).collect();
        assert_eq!(items, [&[2][..], &[1], &[0], &[3, 4, 5]]);
    }
}

#[cfg(test)]
mod connected_tests {
    use super::*;

    /// Following contacts out from an item finds what forming every cluster finds, with zones
    /// and without, on boards with zones, jumpers and islands.
    #[test]
    fn connected_follows_the_clusters() {
        let mut checked = 0;
        for name in [
            "issue22267",
            "issue17429",
            "issue16182",
            "issue14559",
            "issue8909",
        ] {
            let path = format!(
                "{}/../../vendor/kicad/qa/data/pcbnew/{name}.kicad_pcb",
                env!("CARGO_MANIFEST_DIR")
            );
            let text = std::fs::read_to_string(&path).expect("the board is in vendor/kicad");
            let mut board = lf_pcb_io::read_board(&text).expect("the board reads");
            let (c, _) = Connectivity::load(&mut board);
            for (id, _) in board.items() {
                for exclude_zones in [false, true] {
                    let opts = ConnectedOptions {
                        direct: false,
                        exclude_zones,
                    };
                    assert_eq!(
                        c.connected(id, opts),
                        c.connected_by_clusters(id, exclude_zones),
                        "{name}: {id}, zones left out: {exclude_zones}"
                    );
                    checked += 1;
                }
            }
        }
        assert!(checked > 1000, "only {checked} items");
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod connected_on_net_tests {
    use super::*;

    /// What joins an item on its own net is on that net, is joined to it whatever the nets,
    /// and holds no zone; an item on no net is joined to nothing.
    #[test]
    fn connected_on_net_keeps_to_the_net() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../vendor/kicad/qa/data/pcbnew/issue16182.kicad_pcb"
        );
        let text = std::fs::read_to_string(path).expect("the board is in vendor/kicad");
        let mut board = lf_pcb_io::read_board(&text).expect("the board reads");
        let (c, _) = Connectivity::load(&mut board);
        let mut found = 0;
        for (id, item) in board.items() {
            let on_net = c.connected_on_net(id);
            if item.net().is_none() {
                assert!(on_net.is_empty(), "{id}");
                continue;
            }
            let any = c.connected(
                id,
                ConnectedOptions {
                    direct: false,
                    exclude_zones: true,
                },
            );
            for other in &on_net {
                let other_item = board.item(other).expect("an item");
                assert_eq!(other_item.net(), item.net(), "{id} -> {other}");
                assert!(!matches!(other_item, BoardItem::Zone(_)), "{id} -> {other}");
                assert!(any.contains(other), "{id} -> {other}");
            }
            found += on_net.len();
        }
        assert!(found > 0);
    }
}
