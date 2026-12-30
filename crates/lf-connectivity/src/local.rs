// Ported from KiCad: pcbnew/connectivity/connectivity_data.cpp (CONNECTIVITY_DATA::ComputeLocalRatsnest, BlockRatsnestItems, Move, ClearLocalRatsnest, GetRatsnestForItems), pcbnew/connectivity/connectivity_algo.cpp (CN_CONNECTIVITY_ALGO::LocalBuild), pcbnew/ratsnest/ratsnest_data.cpp (RN_NET::NearestBicoloredPair), pcbnew/tools/board_inspection_tool.cpp (BOARD_INSPECTION_TOOL::calculateSelectionRatsnest) @ 97647cd
// Deliberate differences: (1) KiCad builds a second engine from the moving items (`LocalBuild`) and moves its anchors by each step of the drag (`Move`). Here the anchors of the moving items and of the rest of their nets are copied from the board's engine once, in order of position, and each call adds the whole offset to the moving ones. The moving items keep their nets, where the local build spreads nets among them, which changes nothing on a board whose nets have spread. (2) The moving items are those the move moves (`Board::items_to_move`): the members of groups, through nested groups, and of the generators that carry theirs; KiCad's tool goes through every generator's children. Every pad shows its lines, as the board model has no `GetLocalRatsnestVisible`. (3) Blocking marks nothing in the engine (`SetNoLine`): [`LocalRatsnest::blocked`] gives the items, and the caller leaves out the static lines with an end on one, so `ClearLocalRatsnest` is dropping the `LocalRatsnest`. A moving zone isn't blocked, as KiCad's zone islands have no anchors to mark, and a line whose end `OptimizeRNEdges` moved onto a zone still shows by that end, as KiCad's new anchor isn't marked. (4) The lines between moving items (`GetRatsnestForItems`) are the engine's lines from when the drag started, between the items' positions moved by the offset, where KiCad reads the positions of the items the move tool has moved. Their net is 0, as in KiCad. (5) KiCad works the nets out on its thread pool, so its lines come in no set order; here they come by net, then the lines between moving items in the engine's order. (6) Distances are worked out in 64 bits without overflow, where KiCad's overflow for points more than 2.1 m apart.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The lines that follow a drag: from the moving items to the nearest point of the rest of each
//! of their nets, and between the moving items themselves.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use rustc_hash::FxHashSet;

use lf_board::{Board, BoardItem, ItemId};
use lf_geom::arc::calc_arc_center;
use lf_geom::{Vector2I, pt_dist_sq};

use crate::data::Connectivity;
use crate::items::{NetCode, NodeKind, shape_position};

/// A line that follows a drag (`RN_DYNAMIC_LINE`), from `a` to `b`. `a` is on a moving item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalLine {
    pub net: NetCode,
    pub a: Vector2I,
    pub b: Vector2I,
}

/// A net that the moving items share with items that stay.
#[derive(Debug, Clone)]
struct LocalNet {
    net: NetCode,
    /// The moving items' anchors where the board has them, in order of position.
    moving: Vec<Vector2I>,
    /// The anchors of the items that stay, in order of position.
    rest: Vec<Vector2I>,
}

/// The ratsnest of a drag (KiCad's dynamic connectivity data): the moving items' anchors by net,
/// the rest of each of their nets, sorted once, and the lines between the moving items.
#[derive(Debug, Clone, Default)]
pub struct LocalRatsnest {
    nets: Vec<LocalNet>,
    /// The lines between moving items, where the board has their ends.
    within: Vec<(Vector2I, Vector2I)>,
    blocked: HashSet<ItemId>,
    lines: Vec<LocalLine>,
}

impl Connectivity {
    /// The ratsnest of a drag of `ids` (`calculateSelectionRatsnest`): a footprint moves its
    /// pads, and a group its members. `ids` may be footprints, groups and their members. An ID
    /// that names no item moves nothing.
    pub fn local(&self, board: &Board, ids: &[ItemId]) -> LocalRatsnest {
        let on_board: Vec<ItemId> = ids
            .iter()
            .copied()
            .filter(|id| board.item(id).is_some())
            .collect();
        let moved = board.items_to_move(&on_board).unwrap_or_default();
        // The connected items: a footprint gives its pads.
        let mut items: Vec<ItemId> = Vec::new();
        for id in &moved {
            match board.item(id) {
                Some(BoardItem::Footprint(fp)) => items.extend(fp.pads.iter().copied()),
                Some(_) if !self.nodes_of(id).is_empty() => items.push(*id),
                _ => {}
            }
        }
        let nodes = self.nodes();
        let item_set: HashSet<ItemId> = items.iter().copied().collect();

        // `LocalBuild` and `BlockRatsnestItems`: the anchors that move, by net. A zone island has
        // no anchors, in KiCad as here, so there is nothing to mark on a moving zone and it isn't
        // blocked: the line ends `OptimizeRNEdges` puts on a zone are new anchors, unmarked.
        let mut blocked = HashSet::new();
        let mut moving_nodes: FxHashSet<u32> = FxHashSet::default();
        let mut moving: BTreeMap<NetCode, Vec<Vector2I>> = BTreeMap::new();
        let mut nets: BTreeSet<NetCode> = BTreeSet::new();
        for id in &items {
            for n in self.nodes_of(id) {
                let node = &nodes[*n as usize];
                nets.insert(node.net);
                if !node.valid || matches!(node.kind, NodeKind::Zone { .. }) {
                    continue;
                }
                blocked.insert(*id);
                if node.net != NetCode(0) && moving_nodes.insert(*n) {
                    moving
                        .entry(node.net)
                        .or_default()
                        .extend(node.anchors.iter().copied());
                }
            }
        }

        // The rest of each net, sorted once for the sweep of `NearestBicoloredPair`.
        let key = |p: Vector2I| (p.x, p.y);
        let mut local_nets = Vec::new();
        for (net, mut on_moving) in moving {
            let mut rest = Vec::new();
            let mut count = 0;
            for n in self.net_members(net) {
                let node = &nodes[n as usize];
                if !node.valid {
                    continue;
                }
                count += node.anchors.len();
                if !moving_nodes.contains(&n) {
                    rest.extend(node.anchors.iter().copied());
                }
            }
            // Nothing moves on the net, or all of it does.
            if on_moving.is_empty() || on_moving.len() == count {
                continue;
            }
            on_moving.sort_by_key(|p| key(*p));
            rest.sort_by_key(|p| key(*p));
            local_nets.push(LocalNet {
                net,
                moving: on_moving,
                rest,
            });
        }

        // `GetRatsnestForItems`: the engine's lines with both ends on moving items.
        let mut within = Vec::new();
        for net in nets {
            for line in self.unconnected_of(net) {
                if item_set.contains(&line.from.id) && item_set.contains(&line.to.id) {
                    within.push((
                        self.item_position(board, &line.from.id),
                        self.item_position(board, &line.to.id),
                    ));
                }
            }
        }

        LocalRatsnest {
            nets: local_nets,
            within,
            blocked,
            lines: Vec::new(),
        }
    }

    /// `GetPosition` of an item the engine has.
    fn item_position(&self, board: &Board, id: &ItemId) -> Vector2I {
        match board.item(id) {
            Some(BoardItem::Pad(pad)) => {
                let fp = self
                    .nodes_of(id)
                    .first()
                    .and_then(|n| self.nodes()[*n as usize].footprint)
                    .and_then(|fp| match board.item(&fp) {
                        Some(BoardItem::Footprint(fp)) => Some(&fp.transform),
                        _ => None,
                    });
                pad.position(fp)
            }
            Some(BoardItem::Track(track)) => track.start,
            Some(BoardItem::Arc(arc)) => calc_arc_center(arc.track.start, arc.mid, arc.track.end),
            Some(BoardItem::Via(via)) => via.position,
            Some(BoardItem::Shape(shape)) => {
                shape_position(shape, board.design_settings.legacy.max_error)
            }
            // `ZONE::GetPosition`: its first corner.
            Some(BoardItem::Zone(zone)) if zone.outline.outline_count() > 0 => zone
                .outline
                .outline(0)
                .points
                .first()
                .copied()
                .unwrap_or_default(),
            _ => Vector2I::default(),
        }
    }
}

impl LocalRatsnest {
    /// The lines with the items moved by `offset` (`ComputeLocalRatsnest`): for each net that
    /// the moving items share with items that stay, the shortest line from one to the other,
    /// then the lines between the moving items. `_c` is the engine this was made from: the
    /// anchors were taken from it then, so the lines need nothing more from it.
    pub fn lines(&mut self, _c: &Connectivity, offset: Vector2I) -> &[LocalLine] {
        self.lines.clear();
        for net in &self.nets {
            if let Some((a, b)) = nearest_bicolored_pair(&net.moving, offset, &net.rest) {
                self.lines.push(LocalLine { net: net.net, a, b });
            }
        }
        self.lines
            .extend(self.within.iter().map(|(a, b)| LocalLine {
                net: NetCode(0),
                a: moved(*a, offset),
                b: moved(*b, offset),
            }));
        &self.lines
    }

    /// Puts every moving end where `map` does, as a drag that turns or flips what it holds
    /// has it before its offset.
    pub fn map_moving(&mut self, map: &dyn Fn(Vector2I) -> Vector2I) {
        for net in &mut self.nets {
            for p in &mut net.moving {
                *p = map(*p);
            }
        }
        for (a, b) in &mut self.within {
            (*a, *b) = (map(*a), map(*b));
        }
    }

    /// The items whose static lines are hidden meanwhile (`BlockRatsnestItems`).
    pub fn blocked(&self) -> &HashSet<ItemId> {
        &self.blocked
    }
}

/// A point moved by `offset` (`CN_ANCHOR::Move`).
fn moved(p: Vector2I, offset: Vector2I) -> Vector2I {
    Vector2I::new(p.x.saturating_add(offset.x), p.y.saturating_add(offset.y))
}

/// `NearestBicoloredPair`: the closest pair of a moving anchor, moved by `offset`, and an anchor
/// of `rest`, which is in order of position. For each moving anchor the sweep starts where it
/// would go in `rest` and goes each way until the gap in x alone is more than the best so far.
fn nearest_bicolored_pair(
    moving: &[Vector2I],
    offset: Vector2I,
    rest: &[Vector2I],
) -> Option<(Vector2I, Vector2I)> {
    let mut best = i64::MAX;
    let mut found = None;
    let gap_x = |a: Vector2I, b: Vector2I| {
        let dx = i64::from(a.x) - i64::from(b.x);
        dx.saturating_mul(dx)
    };
    for p in moving {
        let a = moved(*p, offset);
        let start = rest.partition_point(|b| (b.x, b.y) < (a.x, a.y));
        for b in rest[start..].iter().copied() {
            if gap_x(a, b) > best {
                break;
            }
            let d = pt_dist_sq(a, b);
            if d < best {
                best = d;
                found = Some((a, b));
            }
        }
        for b in rest[..start].iter().rev().copied() {
            if gap_x(a, b) > best {
                break;
            }
            let d = pt_dist_sq(a, b);
            if d < best {
                best = d;
                found = Some((a, b));
            }
        }
    }
    found
}
