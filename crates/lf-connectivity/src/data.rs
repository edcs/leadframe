// Ported from KiCad: pcbnew/connectivity/connectivity_data.cpp (CONNECTIVITY_DATA::Build, IsConnectedOnLayer, GetConnectedItems) @ 2608f6001b
// Deliberate differences: (1) `IsConnectedOnLayer` is always asked about the types `PAD::FlashLayer` and `PCB_VIA::FlashLayer` give it: tracks, arcs, vias and pads, not zones or shapes, so its zone branches aren't here. (2) The layers each pad and via has copper on are worked out once, at the end of a build, where KiCad asks each time it draws one. (3) `Build` always spreads nets in KiCad; here `build` leaves the board as it is and `load` spreads them. As in KiCad, `load` finds the contacts before it spreads nets and doesn't look again, so a via that takes its drill from its net class keeps those of its old drill. Missing connections aren't found. (4) `GetConnectedItems` always ignores the nets (`IGNORE_NETS`). It leaves out the item asked about, names an item once, and keeps the engine's order over all the clusters an item is in, where KiCad goes by the clusters' nets first.
// SPDX-License-Identifier: GPL-3.0-or-later

//! What KiCad's connectivity answers about a board.

use rustc_hash::FxHashMap;

use lf_board::{
    Board, BoardItem, Flashing, Footprint, ItemId, LayerSet, PcbLayerId, UnconnectedLayerMode,
    effective_shape, pad_flashes, via_flashes,
};
use lf_geom::Shape;

use crate::algo::{Build, flashes_conditionally, in_blocks, propagate_nets, search_clusters};
use crate::items::{Node, NodeKind, flashing_for, layers_of, ordinal};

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

/// The copper contacts of a board's items. It names them by ID and holds no part of the board.
#[derive(Debug, Clone)]
pub struct Connectivity {
    nodes: Vec<Node>,
    /// `m_itemMap`: the nodes of each item, in order of rank. A zone has one for each island.
    index: FxHashMap<ItemId, Vec<u32>>,
    flashing: Flashing,
}

impl Connectivity {
    /// The contacts of `board`. Nothing on the board changes.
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
        Connectivity {
            nodes: build.nodes,
            index,
            flashing,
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
        let joined = search_clusters(&self.nodes, opts.exclude_zones)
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
        let clusters = search_clusters(&c.nodes, true);
        let items: Vec<&[u32]> = clusters.iter().map(|c| &*c.items).collect();
        assert_eq!(items, [&[2][..], &[1], &[0], &[3, 4, 5]]);
    }
}
