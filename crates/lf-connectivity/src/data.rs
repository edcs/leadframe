// Ported from KiCad: pcbnew/connectivity/connectivity_data.cpp (CONNECTIVITY_DATA::Build, IsConnectedOnLayer) @ 2608f6001b
// Deliberate differences: (1) `IsConnectedOnLayer` is always asked about the types `PAD::FlashLayer` and `PCB_VIA::FlashLayer` give it: tracks, arcs, vias and pads, not zones or shapes, so its zone branches aren't here. (2) The layers each pad and via has copper on are worked out once, at the end of a build, where KiCad asks each time it draws one. (3) Nets aren't spread, clusters formed or missing connections found here.
// SPDX-License-Identifier: GPL-3.0-or-later

//! What KiCad's connectivity answers about a board.

use rustc_hash::FxHashMap;

use lf_board::{
    Board, BoardItem, Flash, Flashing, ItemId, LayerSet, PcbLayerId, UnconnectedLayerMode,
    effective_shape, pad_flashes, via_flashes,
};
use lf_geom::Shape;

use crate::algo::{Build, flashes_conditionally, in_blocks};
use crate::items::{Node, NodeKind, layers_of, ordinal};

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
        /// More than this gains nothing on the largest boards.
        const MAX_THREADS: usize = 16;
        let cores = std::thread::available_parallelism().map_or(1, usize::from);
        Connectivity::build_on(board, cores.min(MAX_THREADS))
    }

    /// [`Connectivity::build`] on up to `threads` threads. The answer is the same for any
    /// number. A wasm32 build always uses one.
    pub fn build_on(board: &Board, threads: usize) -> Connectivity {
        let build = Build::new(board, threads);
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

    fn nodes_of(&self, id: &ItemId) -> &[u32] {
        self.index.get(id).map_or(&[], Vec::as_slice)
    }

    /// The items whose copper touches the item's, each once, in the engine's order.
    pub fn touching(&self, id: &ItemId) -> Vec<ItemId> {
        let contacts = |n: &u32| self.nodes[*n as usize].contacts.iter();
        let mut found: Vec<&Node> = self
            .nodes_of(id)
            .iter()
            .flat_map(contacts)
            .map(|n| &self.nodes[*n as usize])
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
    let fp = node.footprint.and_then(|id| match board.item(&id) {
        Some(BoardItem::Footprint(fp)) => Some(&**fp),
        _ => None,
    });
    let conditional = match item {
        BoardItem::Pad(pad) => pad.conditionally_flashed(layer),
        BoardItem::Via(via) => via.conditionally_flashed(layer),
        _ => true,
    };
    let flash = if conditional {
        Flash::Never
    } else {
        Flash::Always
    };
    effective_shape(board, item, fp, layer, flash)
}

/// The layers each pad and via that drops copper from unconnected layers has copper on.
fn flashing(build: &Build, threads: usize) -> Flashing {
    let found = in_blocks(threads, build.nodes.len(), |range, out| {
        for n in range {
            let source = &build.sources[n];
            if !flashes_conditionally(source.item) {
                continue;
            }
            let connected = |layer| {
                connected_on_layer(build.board, &build.nodes, n as u32, layer, |a, b| {
                    let shape = |n: u32| build.copper[n as usize].certain(layer);
                    match (shape(a), shape(b)) {
                        (Some(a), Some(b)) => a.collides(b),
                        // A pad the layer isn't one of still has a shape there.
                        _ => {
                            let node = |n: u32| &build.nodes[n as usize];
                            touch_on_layer(build.board, node(a), node(b), layer)
                        }
                    }
                })
            };
            let mut on = LayerSet::new();
            for layer in layers_of(build.nodes[n].copper) {
                let flashes = match source.item {
                    BoardItem::Pad(pad) => {
                        let transform = source.footprint.map(|(_, fp)| &fp.transform);
                        pad_flashes(pad, transform, layer, || connected(layer))
                    }
                    BoardItem::Via(via) => via_flashes(via, layer, || connected(layer)),
                    _ => false,
                };
                if flashes {
                    on.set(layer);
                }
            }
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
}
