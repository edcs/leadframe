// Ported from KiCad: pcbnew/tools/pcb_selection_tool.cpp (PCB_SELECTION_TOOL::expandConnection, selectAllConnectedTracks, itemIsSelectableAsConnected), pcbnew/tools/pcb_selection_tool.h (STOP_CONDITION), pcbnew/board_connected_item.h (BOARD_CONNECTED_ITEM::ClassOf, IsConnected), pcbnew/pcb_shape.cpp (PCB_SHAPE::IsConnected), pcbnew/zone.h (ZONE::IsConnected) @ 97647cd
// Deliberate differences: (1) Graphic shapes off copper aren't followed (`selectAllConnectedShapes`): `U` on a selected line, arc, curve or open polygon off copper leaves the selection as it is, where KiCad would add the shapes joined to it; a selection with nothing connected in it and no such shape gives nothing, and the browser then takes the copper under the pointer. (2) The selection is a list of IDs, given and returned, and KiCad's `SKIP_STRUCT` flags are a set kept for one walk. The items a press adds come after those given, in the engine's order, then the generators members were promoted to; KiCad adds them in the order it walks. (3) KiCad's selection filter (`itemPassesFilter`) is the caller's `passes`, and no group is ever entered. (4) With nothing connected selected, KiCad selects under the cursor as a click would, with its narrowing and its menu; here the caller gives the items under the pointer, and the first connected one that isn't a zone is taken. It starts the selection even when a group holds it. (5) `GetConnectedItems` keeps the engine's order, as `Connectivity::connected` does. Each cluster is found once a press, and its maps are not built over all its items for each start item: its pads are listed once, and its tracks, vias and shapes at a point are found through the engine's spatial index, in the order KiCad's maps give them. The search for a via off its centre looks only at the vias whose box holds the point, as a via's box holds its copper on every layer it reaches. `STOP_AT_SEGMENT` isn't here: only Unroute Segment uses it.
// SPDX-License-Identifier: GPL-3.0-or-later

//! KiCad's Select Connection (`U`): each press widens the selection along the copper, first
//! up to the next junctions, then up to the pads, then over everything connected.

use std::collections::{HashMap, HashSet};

use lf_board::{Board, BoardItem, GeneratorKind, ItemId, LayerSet, PcbLayerId, ShapeKind};
use lf_geom::Vector2I;

use crate::data::Connectivity;
use crate::items::{NodeKind, Rank, layers_of};
use crate::rtree::Bounds;

/// `STOP_CONDITION`: where a walk stops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopCondition {
    /// `STOP_AT_JUNCTION`: where more than two tracks meet, at a via and at a pad.
    AtJunction,
    /// `STOP_AT_PAD`: at a pad.
    AtPad,
    /// `STOP_NEVER`: the whole connection.
    Never,
}

/// What `U` selects: `ids` and what each press adds. Stops at junctions first, then at pads, then
/// nowhere, taking the first that adds something.
///
/// With none of `ids` a footprint, a generator or a connected item, KiCad follows the graphic
/// shapes off copper among them, which isn't ported, so `ids` come back as they are; with none of
/// those either it gives nothing, and KiCad then selects under the cursor instead
/// ([`select_connection`]).
///
/// `passes` is KiCad's selection filter (`itemPassesFilter` for a multiple selection): a
/// track, arc, via or copper shape it refuses isn't taken, and the walk stops at a pad or via
/// it refuses.
pub fn expand_connection(
    board: &Board,
    c: &Connectivity,
    ids: &[ItemId],
    passes: &dyn Fn(&ItemId) -> bool,
) -> Vec<ItemId> {
    let initial = ids.iter().filter(|id| counts(board, c, id)).count();
    if initial == 0 {
        if ids.iter().any(|id| is_expandable_graphic_shape(board, id)) {
            return ids.to_vec();
        }
        return Vec::new();
    }
    press(board, c, ids, initial, passes)
}

/// `U` with nothing connected selected: the first connected item of `under_pointer`, the items
/// under the pointer in the order the hit test gives, zones aside, and what the press adds to
/// it, with `passes` as [`expand_connection`] takes it. The item comes first. Empty when there
/// is none.
pub fn select_connection(
    board: &Board,
    c: &Connectivity,
    under_pointer: &[ItemId],
    passes: &dyn Fn(&ItemId) -> bool,
) -> Vec<ItemId> {
    let picked = under_pointer.iter().find(|id| match board.item(id) {
        Some(BoardItem::Zone(_)) | None => false,
        Some(item) => is_connected(c, id, item),
    });
    match picked {
        Some(id) => {
            let mut out = press(board, c, &[*id], 0, passes);
            // The picked item stays the selection, even where its generator joined it.
            if !out.contains(id) {
                out.insert(0, *id);
            }
            out
        }
        None => Vec::new(),
    }
}

/// The selection `initialCount` counts: footprints, generators and connected items.
fn counts(board: &Board, c: &Connectivity, id: &ItemId) -> bool {
    match board.item(id) {
        Some(BoardItem::Footprint(_) | BoardItem::Generator(_)) => true,
        Some(item) => is_connected(c, id, item),
        None => false,
    }
}

/// `BOARD_ITEM::IsConnected`.
fn is_connected(c: &Connectivity, id: &ItemId, item: &BoardItem) -> bool {
    match item {
        BoardItem::Pad(_) | BoardItem::Track(_) | BoardItem::Arc(_) | BoardItem::Via(_) => true,
        BoardItem::Zone(zone) => !zone.is_rule_area,
        // Only board-level copper shapes are connectable: those the engine holds, as it holds
        // no footprint's shapes.
        BoardItem::Shape(shape) => shape.layer.is_copper() && !c.nodes_of(id).is_empty(),
        _ => false,
    }
}

/// `isExpandableGraphicShape`: a line, arc, curve or open polygon off copper.
fn is_expandable_graphic_shape(board: &Board, id: &ItemId) -> bool {
    let Some(BoardItem::Shape(shape)) = board.item(id) else {
        return false;
    };
    match shape.kind {
        ShapeKind::Segment | ShapeKind::Arc | ShapeKind::Bezier => !shape.layer.is_copper(),
        ShapeKind::Poly => !shape.layer.is_copper() && !shape.is_closed(),
        _ => false,
    }
}

/// `BOARD_CONNECTED_ITEM::ClassOf`.
fn class_of_connected(item: &BoardItem) -> bool {
    matches!(
        item,
        BoardItem::Pad(_)
            | BoardItem::Track(_)
            | BoardItem::Arc(_)
            | BoardItem::Via(_)
            | BoardItem::Zone(_)
            | BoardItem::Shape(_)
    )
}

/// The body of `expandConnection` after the cursor: each stop condition in turn until the
/// selection holds more than `initial` items.
fn press(
    board: &Board,
    c: &Connectivity,
    ids: &[ItemId],
    initial: usize,
    passes: &dyn Fn(&ItemId) -> bool,
) -> Vec<ItemId> {
    let scope = Scope {
        groups: parent_groups(board),
        passes,
    };
    let mut selection = Selection::new(ids);
    let mut clusters = Clusters::new(c);
    for stop in [
        StopCondition::AtJunction,
        StopCondition::AtPad,
        StopCondition::Never,
    ] {
        let start = start_items(board, &selection.items);
        select_all_connected_tracks(
            board,
            c,
            &scope,
            &start,
            stop,
            &mut selection,
            &mut clusters,
        );
        if selection.items.len() > initial {
            break;
        }
    }
    selection.finish(c, ids)
}

/// The items a walk starts from: a footprint's pads, a generator's connected items, and every
/// connected item.
fn start_items(board: &Board, selected: &[ItemId]) -> Vec<ItemId> {
    let mut start = Vec::new();
    for id in selected {
        match board.item(id) {
            Some(BoardItem::Footprint(fp)) => start.extend(fp.pads.iter().copied()),
            Some(BoardItem::Generator(g)) => start.extend(
                g.members
                    .iter()
                    .filter(|m| board.member(m).is_some_and(class_of_connected)),
            ),
            Some(item) if class_of_connected(item) => start.push(*id),
            _ => {}
        }
    }
    start
}

/// The group or generator each item is a member of (`GetParentGroup`).
fn parent_groups(board: &Board) -> HashMap<ItemId, ItemId> {
    // The groups and generators, found without looking up every item in ID order and then put
    // in ID order: an item two of them list goes to the later, as a walk in ID order gives.
    let mut owners: Vec<(&ItemId, &BoardItem)> = board
        .items_unordered()
        .filter(|(_, item)| matches!(item, BoardItem::Group(_) | BoardItem::Generator(_)))
        .collect();
    owners.sort_unstable_by_key(|(id, _)| **id);
    let mut parents = HashMap::new();
    for (id, item) in owners {
        let members = match item {
            BoardItem::Group(g) => &g.members,
            BoardItem::Generator(g) => &g.members,
            _ => continue,
        };
        for m in members {
            parents.insert(*m, *id);
        }
    }
    parents
}

/// `itemIsSelectableAsConnected` with no group entered: an item outside any group, or in a
/// generator that opts in (`IsSelectableAsConnected`: tuning patterns and via stacks).
fn in_scope(board: &Board, groups: &HashMap<ItemId, ItemId>, id: &ItemId) -> bool {
    let Some(parent) = groups.get(id) else {
        return true;
    };
    matches!(
        board.item(parent),
        Some(BoardItem::Generator(g))
            if matches!(g.kind, GeneratorKind::TuningPattern | GeneratorKind::ViaStack)
    )
}

/// What a walk may select: the items `in_scope` with these groups that the selection filter
/// `passes`.
struct Scope<'a> {
    groups: HashMap<ItemId, ItemId>,
    passes: &'a dyn Fn(&ItemId) -> bool,
}

/// The selection as KiCad's `m_selection` holds it, in the order items joined it.
struct Selection {
    items: Vec<ItemId>,
    set: HashSet<ItemId>,
}

impl Selection {
    fn new(ids: &[ItemId]) -> Selection {
        let mut s = Selection {
            items: Vec::new(),
            set: HashSet::new(),
        };
        for id in ids {
            s.select(*id);
        }
        s
    }

    fn select(&mut self, id: ItemId) {
        if self.set.insert(id) {
            self.items.push(id);
        }
    }

    fn unselect(&mut self, id: &ItemId) {
        if self.set.remove(id) {
            self.items.retain(|i| i != id);
        }
    }

    fn contains(&self, id: &ItemId) -> bool {
        self.set.contains(id)
    }

    /// The items given that are still selected, then those added, in the engine's order.
    fn finish(self, c: &Connectivity, given: &[ItemId]) -> Vec<ItemId> {
        let given_set: HashSet<&ItemId> = given.iter().collect();
        let mut out: Vec<ItemId> = Vec::new();
        let mut taken: HashSet<&ItemId> = HashSet::new();
        for id in given {
            if self.set.contains(id) && taken.insert(id) {
                out.push(*id);
            }
        }
        let mut added: Vec<(Option<Rank>, usize, ItemId)> = self
            .items
            .iter()
            .enumerate()
            .filter(|(_, id)| !given_set.contains(id))
            .map(|(place, id)| (rank(c, id), place, *id))
            .collect();
        // Items the engine has come in its order; generators, which it hasn't, after them.
        added.sort_by(|a, b| match (a.0, b.0) {
            (Some(x), Some(y)) => x.cmp(&y),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            (None, None) => a.1.cmp(&b.1),
        });
        out.extend(added.into_iter().map(|(_, _, id)| id));
        out
    }
}

fn rank(c: &Connectivity, id: &ItemId) -> Option<Rank> {
    c.nodes_of(id).first().map(|n| c.nodes()[*n as usize].rank)
}

/// A point as `std::map< VECTOR2I, ... >` orders it: by X, then by Y.
type Key = (i32, i32);

fn key(p: Vector2I) -> Key {
    (p.x, p.y)
}

fn copper(set: LayerSet) -> LayerSet {
    LayerSet(set.0 & LayerSet::all_cu_mask().0)
}

fn any(a: LayerSet, b: LayerSet) -> bool {
    a.0 & b.0 != 0
}

/// `LSET::CuStack`: the copper layers of a set, front to back.
fn cu_stack(set: LayerSet) -> Vec<PcbLayerId> {
    let mut layers: Vec<PcbLayerId> = layers_of(copper(set)).collect();
    // B.Cu is numbered 2, between F.Cu and In1.Cu, but comes last.
    if let Some(place) = layers.iter().position(|l| *l == PcbLayerId::B_CU) {
        let back = layers.remove(place);
        layers.push(back);
    }
    layers
}

fn dist_sq(a: Vector2I, b: Vector2I) -> i64 {
    let dx = i64::from(a.x) - i64::from(b.x);
    let dy = i64::from(a.y) - i64::from(b.y);
    dx * dx + dy * dy
}

/// A track or arc: its ends and its layer.
#[derive(Clone, Copy)]
struct TrackEnds {
    start: Vector2I,
    end: Vector2I,
    layer: PcbLayerId,
}

fn track_ends(board: &Board, id: &ItemId) -> Option<TrackEnds> {
    let t = match board.item(id)? {
        BoardItem::Track(t) => t,
        BoardItem::Arc(a) => &a.track,
        _ => return None,
    };
    Some(TrackEnds {
        start: t.start,
        end: t.end,
        layer: t.layer,
    })
}

/// `PAD::GetPosition`, through the footprint the engine knows the pad by.
fn pad_position(board: &Board, c: &Connectivity, id: &ItemId) -> Option<Vector2I> {
    let BoardItem::Pad(pad) = board.item(id)? else {
        return None;
    };
    let node = c.nodes_of(id).first().map(|n| &c.nodes()[*n as usize]);
    let fp = node
        .and_then(|n| n.footprint)
        .and_then(|fp| match board.item(&fp) {
            Some(BoardItem::Footprint(fp)) => Some(&fp.transform),
            _ => None,
        });
    Some(pad.position(fp))
}

/// Not in a cluster yet.
const NONE: u32 = u32::MAX;

/// The clusters `GetConnectedItems( item, EXCLUDE_ZONES | IGNORE_NETS )` gives during one press,
/// as the board doesn't change in between, and the maps `selectAllConnectedTracks` builds from
/// each. KiCad builds the maps again for every start item, from every item of its cluster; here
/// the pads of a cluster are listed once, and its tracks, vias and shapes are found where they
/// are asked for, through the engine's spatial index. The lists come in the order KiCad's maps
/// give: by position, then in the engine's order.
struct Clusters {
    /// The cluster of each node.
    of: Vec<u32>,
    found: Vec<Cluster>,
}

/// The pads of one cluster.
struct Cluster {
    /// `padMap`: the last pad at each position, in the engine's order.
    pads: HashMap<Key, (Rank, ItemId)>,
}

impl Clusters {
    fn new(c: &Connectivity) -> Clusters {
        Clusters {
            of: vec![NONE; c.nodes().len()],
            found: Vec::new(),
        }
    }

    /// The cluster of an item, found the first time it is asked for. None for an item the
    /// engine doesn't have, and for a zone, which `EXCLUDE_ZONES` leaves out.
    fn of_item(&mut self, board: &Board, c: &Connectivity, id: &ItemId) -> Option<u32> {
        let n = *c.nodes_of(id).first()?;
        if matches!(c.nodes()[n as usize].kind, NodeKind::Zone { .. }) {
            return None;
        }
        if self.of[n as usize] != NONE {
            return Some(self.of[n as usize]);
        }
        let cluster = self.found.len() as u32;
        let of = &mut self.of;
        let members = c.spread(&[n], true, |m| {
            let taken = of[m as usize] == NONE;
            if taken {
                of[m as usize] = cluster;
            }
            taken
        });
        let mut found = Cluster {
            pads: HashMap::new(),
        };
        for m in members {
            let node = &c.nodes()[m as usize];
            // Most of a cluster is tracks, which are found where they are asked for, as are its
            // vias.
            if !matches!(node.kind, NodeKind::Pad) {
                continue;
            }
            let Some(BoardItem::Pad(pad)) = board.item(&node.id) else {
                continue;
            };
            let fp = node.footprint.and_then(|fp| match board.item(&fp) {
                Some(BoardItem::Footprint(fp)) => Some(&fp.transform),
                _ => None,
            });
            let at = found
                .pads
                .entry(key(pad.position(fp)))
                .or_insert((node.rank, node.id));
            if node.rank > at.0 {
                *at = (node.rank, node.id);
            }
        }
        self.found.push(found);
        Some(cluster)
    }

    /// The nodes of the cluster whose box meets `bounds`, each once.
    fn nodes_in(&self, c: &Connectivity, cluster: u32, bounds: &Bounds) -> Vec<u32> {
        let mut nodes = Vec::new();
        c.nodes_in(bounds, &mut |n| {
            if self.of[n as usize] == cluster {
                nodes.push(n);
            }
        });
        nodes.sort_unstable();
        nodes.dedup();
        nodes
    }

    /// `trackMap[pt]`: the tracks and arcs of the cluster that end at `pt`, in the engine's
    /// order, one that starts and ends there twice.
    fn tracks_at(
        &self,
        board: &Board,
        c: &Connectivity,
        cluster: Option<u32>,
        pt: Vector2I,
    ) -> Vec<ItemId> {
        let Some(cluster) = cluster else {
            return Vec::new();
        };
        let mut found: Vec<(Rank, ItemId)> = Vec::new();
        for n in self.nodes_in(c, cluster, &Bounds::of_point(pt)) {
            let node = &c.nodes()[n as usize];
            if !matches!(node.kind, NodeKind::Track | NodeKind::Arc) {
                continue;
            }
            if let Some(t) = track_ends(board, &node.id) {
                for end in [t.start, t.end] {
                    if end == pt {
                        found.push((node.rank, node.id));
                    }
                }
            }
        }
        found.sort_by_key(|f| f.0);
        found.into_iter().map(|f| f.1).collect()
    }

    /// `shapeMap[pt]`: the shapes of the cluster with a connection point at `pt`, in the
    /// engine's order, once for each such point.
    fn shapes_at(&self, c: &Connectivity, cluster: Option<u32>, pt: Vector2I) -> Vec<ItemId> {
        let Some(cluster) = cluster else {
            return Vec::new();
        };
        let mut found: Vec<(Rank, ItemId)> = Vec::new();
        for n in self.nodes_in(c, cluster, &Bounds::of_point(pt)) {
            let node = &c.nodes()[n as usize];
            if matches!(node.kind, NodeKind::Shape) {
                for p in &node.anchors {
                    if *p == pt {
                        found.push((node.rank, node.id));
                    }
                }
            }
        }
        found.sort_by_key(|f| f.0);
        found.into_iter().map(|f| f.1).collect()
    }

    /// The keys of `trackMap` within `reach` of `at` along both axes, in the map's order.
    fn track_points_near(
        &self,
        board: &Board,
        c: &Connectivity,
        cluster: Option<u32>,
        at: Vector2I,
        reach: i32,
    ) -> Vec<Vector2I> {
        let Some(cluster) = cluster else {
            return Vec::new();
        };
        let reach = reach.max(0);
        let bounds = Bounds {
            x0: at.x.saturating_sub(reach),
            y0: at.y.saturating_sub(reach),
            x1: at.x.saturating_add(reach),
            y1: at.y.saturating_add(reach),
        };
        let mut keys: Vec<Key> = Vec::new();
        for n in self.nodes_in(c, cluster, &bounds) {
            let node = &c.nodes()[n as usize];
            if !matches!(node.kind, NodeKind::Track | NodeKind::Arc) {
                continue;
            }
            if let Some(t) = track_ends(board, &node.id) {
                keys.extend(
                    [t.start, t.end]
                        .into_iter()
                        .filter(|p| bounds.contains(*p))
                        .map(key),
                );
            }
        }
        keys.sort_unstable();
        keys.dedup();
        keys.into_iter().map(|k| Vector2I::new(k.0, k.1)).collect()
    }

    fn cluster(&self, cluster: Option<u32>) -> Option<&Cluster> {
        cluster.map(|i| &self.found[i as usize])
    }

    /// The vias of the cluster whose box holds `pt`, by position, then in the engine's order:
    /// those `viaMap` holds at `pt`, and every one off it whose copper on some layer can
    /// cover it, as a via's box holds its copper on every layer it reaches.
    fn vias_over(
        &self,
        board: &Board,
        c: &Connectivity,
        cluster: Option<u32>,
        pt: Vector2I,
    ) -> Vec<(Key, ItemId)> {
        let Some(cluster) = cluster else {
            return Vec::new();
        };
        let mut found: Vec<(Key, Rank, ItemId)> = Vec::new();
        for n in self.nodes_in(c, cluster, &Bounds::of_point(pt)) {
            let node = &c.nodes()[n as usize];
            if matches!(node.kind, NodeKind::Via)
                && let Some(BoardItem::Via(via)) = board.item(&node.id)
            {
                found.push((key(via.position), node.rank, node.id));
            }
        }
        found.sort_unstable_by_key(|v| (v.0, v.1));
        found.into_iter().map(|v| (v.0, v.2)).collect()
    }

    /// `padMap[pt]`.
    fn pad_at(&self, cluster: Option<u32>, pt: Vector2I) -> Option<ItemId> {
        self.cluster(cluster)?.pads.get(&key(pt)).map(|p| p.1)
    }
}

/// `selectAllConnectedTracks`: selects the tracks, arcs, vias and copper shapes joined to the
/// start items, as far as `stop` lets the walk go.
fn select_all_connected_tracks(
    board: &Board,
    c: &Connectivity,
    scope: &Scope,
    start_items: &[ItemId],
    stop: StopCondition,
    selection: &mut Selection,
    clusters: &mut Clusters,
) {
    let (groups, passes) = (&scope.groups, scope.passes);
    let layers = |id: &ItemId| board.item_layer_set(id);
    // `SKIP_STRUCT`, for this walk.
    let mut visited: HashSet<ItemId> = HashSet::new();
    let mut start_pads: HashSet<ItemId> = HashSet::new();

    for id in start_items {
        match board.item(id) {
            // Register starting pads.
            Some(BoardItem::Pad(_)) => {
                start_pads.insert(*id);
            }
            // Select any starting track items.
            Some(BoardItem::Track(_) | BoardItem::Arc(_) | BoardItem::Via(_))
                if passes(id) && in_scope(board, groups, id) =>
            {
                selection.select(*id);
            }
            _ => {}
        }
    }

    for start in start_items {
        // Skip already visited items.
        if visited.contains(start) {
            continue;
        }
        let Some(start_item) = board.item(start) else {
            continue;
        };

        // `GetConnectedItems( startItem, EXCLUDE_ZONES | IGNORE_NETS )`, and the maps of what
        // it gives.
        let cluster = clusters.of_item(board, c, start);

        // Set up the initial active points.
        let mut active: Vec<(Vector2I, LayerSet)> = Vec::new();
        match start_item {
            BoardItem::Track(_) | BoardItem::Arc(_) => {
                let t = track_ends(board, start).expect("a track");
                active.push((t.start, layers(start)));
                active.push((t.end, layers(start)));
            }
            BoardItem::Via(via) => active.push((via.position, layers(start))),
            BoardItem::Pad(_) => {
                if let Some(p) = pad_position(board, c, start) {
                    active.push((p, layers(start)));
                }
            }
            BoardItem::Shape(_) => {
                for p in c.anchors(start) {
                    active.push((*p, layers(start)));
                }
            }
            _ => {}
        }

        let mut expand = true;
        let mut fail_safe = 0;

        // Iterative push from all active points.
        while expand && fail_safe < 100_000 {
            fail_safe += 1;
            expand = false;

            let mut i = active.len();
            while i > 0 {
                i -= 1;
                let (pt, set) = active[i];
                let layer_set_cu = copper(set);

                let mut hit_via: Option<ItemId> = None;
                // Prefer an unvisited via so a stack is walked hop by hop.
                let better = |hit: Option<ItemId>, candidate: &ItemId| match hit {
                    None => true,
                    Some(h) => visited.contains(&h) && !visited.contains(candidate),
                };
                // An unvisited hit is the best there is, so stop looking for one.
                let settled = |hit: Option<ItemId>| hit.is_some_and(|h| !visited.contains(&h));

                // Exact position match (common case).
                let over = clusters.vias_over(board, c, cluster, pt);
                {
                    for (_, via) in over.iter().filter(|v| v.0 == key(pt)) {
                        if any(layers(via), layer_set_cu) && better(hit_via, via) {
                            hit_via = Some(*via);
                        }
                        if settled(hit_via) {
                            break;
                        }
                    }
                }

                if hit_via.is_none() {
                    // Off-centre via connection, among the vias that can cover the point.
                    let near = &over;
                    let mut group = 0;
                    while group < near.len() {
                        let pos = near[group].0;
                        let end = group + near[group..].partition_point(|v| v.0 == pos);
                        let pos = Vector2I::new(pos.0, pos.1);
                        for (_, via) in &near[group..end] {
                            let via_layers = layers(via);
                            if !any(via_layers, layer_set_cu) || !better(hit_via, via) {
                                continue;
                            }
                            let Some(BoardItem::Via(v)) = board.item(via) else {
                                continue;
                            };
                            for layer in cu_stack(LayerSet(via_layers.0 & layer_set_cu.0)) {
                                let radius = i64::from(v.width(layer) / 2);
                                if dist_sq(pt, pos) <= radius * radius {
                                    hit_via = Some(*via);
                                    break;
                                }
                            }
                            if settled(hit_via) {
                                break;
                            }
                        }
                        // The walk reaches the next hop by re-opening this position, so there
                        // is no reason to keep scanning once something covers the point.
                        if hit_via.is_some() {
                            break;
                        }
                        group = end;
                    }
                }

                let pad_hit = clusters.pad_at(cluster, pt);
                let tracks_here = clusters.tracks_at(board, c, cluster, pt);
                let got_via = hit_via.is_some();
                let got_pad = pad_hit.is_some_and(|p| any(layers(&p), layer_set_cu));
                let got_non_start_pad =
                    got_pad && pad_hit.is_some_and(|p| !start_pads.contains(&p));

                // The walk stops at a pad or via the selection filter refuses.
                if got_pad && pad_hit.is_some_and(|p| !passes(&p))
                    || hit_via.is_some_and(|v| !passes(&v))
                {
                    active.remove(i);
                    continue;
                }

                match stop {
                    StopCondition::AtJunction => {
                        let pt_count = tracks_here
                            .iter()
                            .filter_map(|t| track_ends(board, t))
                            .filter(|t| t.start != t.end && layer_set_cu.contains(t.layer))
                            .count();
                        if pt_count > 2 || got_via || got_non_start_pad {
                            active.remove(i);
                            continue;
                        }
                    }
                    StopCondition::AtPad => {
                        if got_non_start_pad {
                            active.remove(i);
                            continue;
                        }
                    }
                    StopCondition::Never => {}
                }

                if got_pad {
                    let pad = pad_hit.expect("a pad");
                    if visited.insert(pad)
                        && let Some(p) = pad_position(board, c, &pad)
                    {
                        active.push((p, layers(&pad)));
                        expand = true;
                    }
                }

                for track in &tracks_here {
                    let Some(t) = track_ends(board, track) else {
                        continue;
                    };
                    if !layer_set_cu.contains(t.layer) || !passes(track) {
                        continue;
                    }
                    if !selection.contains(track) && in_scope(board, groups, track) {
                        selection.select(*track);
                    }
                    if visited.insert(*track) {
                        let other = if t.start == pt { t.end } else { t.start };
                        active.push((other, layers(track)));
                        expand = true;
                    }
                }

                for shape in &clusters.shapes_at(c, cluster, pt) {
                    let Some(BoardItem::Shape(s)) = board.item(shape) else {
                        continue;
                    };
                    if !layer_set_cu.contains(s.layer) || !passes(shape) {
                        continue;
                    }
                    if !selection.contains(shape) && in_scope(board, groups, shape) {
                        selection.select(*shape);
                    }
                    if visited.insert(*shape) {
                        for p in c.anchors(shape) {
                            if *p != pt {
                                active.push((*p, layers(shape)));
                            }
                        }
                        expand = true;
                    }
                }

                if let Some(via) = hit_via {
                    if !selection.contains(&via) && in_scope(board, groups, &via) {
                        selection.select(via);
                    }
                    if visited.insert(via)
                        && let Some(BoardItem::Via(v)) = board.item(&via)
                    {
                        let via_pos = v.position;
                        let via_layers = layers(&via);
                        let max_radius = cu_stack(via_layers)
                            .into_iter()
                            .map(|l| v.width(l) / 2)
                            .fold(0, i32::max);
                        let max_radius_sq = i64::from(max_radius) * i64::from(max_radius);

                        for trk_pt in
                            clusters.track_points_near(board, c, cluster, via_pos, max_radius)
                        {
                            if dist_sq(trk_pt, via_pos) > max_radius_sq {
                                continue;
                            }
                            let tracks = clusters.tracks_at(board, c, cluster, trk_pt);
                            // Verify the point is inside the via's pad on at least one track
                            // layer.
                            let inside =
                                tracks.iter().filter_map(|t| track_ends(board, t)).any(|t| {
                                    if !via_layers.contains(t.layer) {
                                        return false;
                                    }
                                    let r = i64::from(v.width(t.layer) / 2);
                                    dist_sq(trk_pt, via_pos) <= r * r
                                });
                            if inside {
                                active.push((trk_pt, via_layers));
                            }
                        }

                        // Re-open this position so the next hop of a stack is found.
                        active.push((via_pos, via_layers));
                        expand = true;
                    }
                }

                active.remove(i);
            }
        }
    }

    // Promote generated members to their generators, unless the generator lets its members
    // be selected one by one.
    let mut to_deselect = Vec::new();
    let mut to_select = Vec::new();
    for id in &selection.items {
        let Some(parent) = groups.get(id) else {
            continue;
        };
        let Some(BoardItem::Generator(g)) = board.item(parent) else {
            continue;
        };
        // `ChildrenAreIndividuallySelectable`: via stitching areas.
        if g.kind == GeneratorKind::ViaStitch {
            continue;
        }
        to_deselect.push(*id);
        if !selection.contains(parent) && !to_select.contains(parent) {
            to_select.push(*parent);
        }
    }
    for id in &to_deselect {
        selection.unselect(id);
    }
    for id in to_select {
        selection.select(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lf_board::Group;

    /// [`parent_groups`] walking every item in ID order.
    fn parent_groups_in_order(board: &Board) -> HashMap<ItemId, ItemId> {
        let mut parents = HashMap::new();
        for (id, item) in board.items() {
            let members = match item {
                BoardItem::Group(g) => &g.members,
                BoardItem::Generator(g) => &g.members,
                _ => continue,
            };
            for m in members {
                parents.insert(*m, *id);
            }
        }
        parents
    }

    /// Groups added out of ID order, one of them listing an item another lists too, give the
    /// parents a walk in ID order gives.
    #[test]
    fn the_parent_groups_are_those_a_walk_in_id_order_gives() {
        let k = |n: u8| ItemId::from_bytes([n; 16]);
        let mut board = Board::new(lf_board::Header {
            version: 20_260_206,
            generator: "test".to_string(),
            generator_version: None,
        });
        for (group, members) in [
            (90, vec![1, 2, 3]),
            (10, vec![3, 4]),
            (50, vec![4, 5, 90]),
            (70, vec![]),
            (30, vec![2, 6, 6]),
        ] {
            let g = Group {
                members: members.into_iter().map(k).collect(),
                ..Group::default()
            };
            board
                .add_item(k(group), BoardItem::Group(Box::new(g)))
                .unwrap();
        }
        assert_eq!(parent_groups(&board), parent_groups_in_order(&board));
        assert_eq!(parent_groups(&board)[&k(3)], k(90));
    }
}
