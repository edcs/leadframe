// Ported from KiCad: pcbnew/connectivity/connectivity_algo.cpp (CN_CONNECTIVITY_ALGO::Build, Add, searchConnections, CN_VISITOR, ItemsTouchOnLayer, flashingFor) @ 2608f6001b
// Deliberate differences: (1) `searchConnections` finds the contacts only. The vias that may take a zone's net aren't collected. (2) KiCad lets each of two items look for the other and skips one of the searches by address and by a flag the search itself clears, so either of the pair can be `aItemA`, or both in turn. Here the later item in rank looks for the earlier one, whose shape is `shapeA`, which is the search KiCad always makes on one thread. (3) An item's contacts are kept in order of rank, where KiCad keeps them by address. (4) KiCad goes through the layers two items share in order of number and stops at the first they touch on. Here the copper ones come first, as the shapes on the others are built only when they are needed; the answer is the same in any order. As in KiCad every shared layer counts, not only copper: two items whose copper is apart are joined where their solder mask openings meet, as long as their boxes, which leave the openings out, overlap too. (5) The threads are scoped ones that take blocks of items in turn, and their results are put in order at the end; a wasm32 build uses none. (6) No progress reports, and no `FP_JUST_ADDED`, which only an edit sets.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Building the node list from a board, and finding what touches what.

use std::ops::Range;

use rustc_hash::FxHashMap;

use lf_board::{
    Board, BoardChild, BoardItem, ItemId, LayerSet, PadAttrib, PcbLayerId, ZoneLayerOverride,
};

use crate::items::{Copper, NetCode, Node, NodeKind, Rank, Source, layers_of, ordinal};
use crate::rtree::{CnRtree, Entry};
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
struct NetCodes<'a>(FxHashMap<&'a str, u32>, u32);

impl<'a> NetCodes<'a> {
    fn new(board: &'a Board) -> NetCodes<'a> {
        let mut codes = FxHashMap::default();
        for (i, net) in board.nets.iter().enumerate() {
            codes.entry(net.name.as_str()).or_insert(i as u32 + 1);
        }
        NetCodes(codes, board.nets.len() as u32)
    }

    fn of(&mut self, item: &'a BoardItem) -> NetCode {
        match item.net() {
            None | Some("") => NetCode(0),
            Some(name) => NetCode(*self.0.entry(name).or_insert_with(|| {
                self.1 += 1;
                self.1
            })),
        }
    }
}

/// `Build`: the items of `board` that become nodes, in order of rank.
fn sources(board: &Board) -> Vec<Source<'_>> {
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
                    item: place as u32,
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
    groups.into_iter().flatten().collect()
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
}

impl<'a> Build<'a> {
    /// `Build` and `searchConnections`.
    pub fn new(board: &'a Board, threads: usize) -> Build<'a> {
        let sources = sources(board);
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
            .map(|(i, n)| Entry {
                start: n.start_layer,
                end: n.end_layer,
                bounds: n.bounds,
                node: i as u32,
            })
            .collect();
        let tree = CnRtree::bulk_load(entries);

        // The nodes are in order of rank here, so a place in the list stands for the rank.
        let pairs = in_blocks(threads, self.nodes.len(), |range, out| {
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
            self.nodes[b as usize].contacts.push(a);
        }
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
            (NodeKind::Zone { layer, fill }, _) => self.zone_connects(*layer, fill, item),
            (_, NodeKind::Zone { layer, fill }) => self.zone_connects(*layer, fill, candidate),
            _ => {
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
        }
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

/// `checkZoneZoneConnection` for two islands on one layer: an outline point of one inside the
/// other.
fn zones_connect(a: &ZoneFill, b: &ZoneFill) -> bool {
    let inside = |of: &ZoneFill, other: &ZoneFill| {
        of.outline
            .iter()
            .any(|p| other.bounds.contains(*p) && other.contains_point(*p))
    };
    !a.outline.is_empty()
        && !b.outline.is_empty()
        && a.bounds.intersects(&b.bounds)
        && (inside(a, b) || inside(b, a))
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
