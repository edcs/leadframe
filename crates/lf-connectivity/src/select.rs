// Ported from KiCad: pcbnew/tools/pcb_selection_tool.cpp (PCB_SELECTION_TOOL::expandConnection, selectAllConnectedTracks, itemIsSelectableAsConnected), pcbnew/tools/pcb_selection_tool.h (STOP_CONDITION), pcbnew/board_connected_item.h (BOARD_CONNECTED_ITEM::ClassOf, IsConnected), pcbnew/pcb_shape.cpp (PCB_SHAPE::IsConnected), pcbnew/zone.h (ZONE::IsConnected) @ 2608f6001b
// Deliberate differences: (1) Graphic shapes off copper aren't followed (`selectAllConnectedShapes`): a selection with nothing connected in it gives nothing. (2) The selection is a list of IDs, given and returned, and KiCad's `SKIP_STRUCT` flags are a set kept for one walk. The items a press adds come after those given, in the engine's order, then the generators members were promoted to; KiCad adds them in the order it walks. (3) KiCad's selection filter isn't ported, so every item passes it, and no group is ever entered. (4) With nothing connected selected, KiCad selects under the cursor as a click would, with its narrowing and its menu; here the caller gives the items under the pointer, and the first connected one that isn't a zone is taken. It starts the selection even when a group holds it. (5) `GetConnectedItems` keeps the engine's order, as `Connectivity::connected` does. `STOP_AT_SEGMENT` isn't here: only Unroute Segment uses it.
// SPDX-License-Identifier: GPL-3.0-or-later

//! KiCad's Select Connection (`U`): each press widens the selection along the copper, first
//! up to the next junctions, then up to the pads, then over everything connected.

use std::collections::{BTreeMap, HashMap, HashSet};

use lf_board::{Board, BoardItem, GeneratorKind, ItemId, LayerSet, PcbLayerId};
use lf_geom::Vector2I;

use crate::data::{ConnectedOptions, Connectivity};
use crate::items::{Rank, layers_of};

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
/// Empty when none of `ids` is a footprint, a generator or a connected item: KiCad then selects
/// under the cursor instead ([`select_connection`]).
pub fn expand_connection(board: &Board, c: &Connectivity, ids: &[ItemId]) -> Vec<ItemId> {
    let initial = ids.iter().filter(|id| counts(board, id)).count();
    if initial == 0 {
        return Vec::new();
    }
    press(board, c, ids, initial)
}

/// `U` with nothing connected selected: the first connected item of `under_pointer`, the items
/// under the pointer in the order the hit test gives, zones aside, and what the press adds to
/// it. The item comes first. Empty when there is none.
pub fn select_connection(board: &Board, c: &Connectivity, under_pointer: &[ItemId]) -> Vec<ItemId> {
    let picked = under_pointer.iter().find(|id| match board.item(id) {
        Some(BoardItem::Zone(_)) | None => false,
        Some(item) => is_connected(board, id, item),
    });
    match picked {
        Some(id) => {
            let mut out = press(board, c, &[*id], 0);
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
fn counts(board: &Board, id: &ItemId) -> bool {
    match board.item(id) {
        Some(BoardItem::Footprint(_) | BoardItem::Generator(_)) => true,
        Some(item) => is_connected(board, id, item),
        None => false,
    }
}

/// `BOARD_ITEM::IsConnected`.
fn is_connected(board: &Board, id: &ItemId, item: &BoardItem) -> bool {
    match item {
        BoardItem::Pad(_) | BoardItem::Track(_) | BoardItem::Arc(_) | BoardItem::Via(_) => true,
        BoardItem::Zone(zone) => !zone.is_rule_area,
        // Only board-level copper shapes are connectable.
        BoardItem::Shape(shape) => shape.layer.is_copper() && !in_footprint(board, id),
        _ => false,
    }
}

fn in_footprint(board: &Board, id: &ItemId) -> bool {
    board
        .items()
        .any(|(_, item)| matches!(item, BoardItem::Footprint(fp) if fp.drawings.contains(id)))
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
fn press(board: &Board, c: &Connectivity, ids: &[ItemId], initial: usize) -> Vec<ItemId> {
    let groups = parent_groups(board);
    let mut selection = Selection::new(ids);
    for stop in [
        StopCondition::AtJunction,
        StopCondition::AtPad,
        StopCondition::Never,
    ] {
        let start = start_items(board, &selection.items);
        select_all_connected_tracks(board, c, &groups, &start, stop, &mut selection);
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
        for id in given {
            if self.set.contains(id) && !out.contains(id) {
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

/// `selectAllConnectedTracks`: selects the tracks, arcs, vias and copper shapes joined to the
/// start items, as far as `stop` lets the walk go.
fn select_all_connected_tracks(
    board: &Board,
    c: &Connectivity,
    groups: &HashMap<ItemId, ItemId>,
    start_items: &[ItemId],
    stop: StopCondition,
    selection: &mut Selection,
) {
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
                if in_scope(board, groups, id) =>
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

        // `GetConnectedItems( startItem, EXCLUDE_ZONES | IGNORE_NETS )`, which names the item
        // itself too when the engine has it.
        let mut connected = c.connected(
            start,
            ConnectedOptions {
                direct: false,
                exclude_zones: true,
            },
        );
        if let Some(r) = rank(c, start) {
            let place = connected
                .iter()
                .position(|id| rank(c, id).is_some_and(|other| other > r))
                .unwrap_or(connected.len());
            connected.insert(place, *start);
        }

        // Build maps of connected items.
        let mut track_map: BTreeMap<Key, Vec<ItemId>> = BTreeMap::new();
        let mut via_map: BTreeMap<Key, Vec<ItemId>> = BTreeMap::new();
        let mut pad_map: BTreeMap<Key, ItemId> = BTreeMap::new();
        let mut shape_map: BTreeMap<Key, Vec<ItemId>> = BTreeMap::new();
        for id in &connected {
            match board.item(id) {
                Some(BoardItem::Track(_) | BoardItem::Arc(_)) => {
                    let t = track_ends(board, id).expect("a track");
                    track_map.entry(key(t.start)).or_default().push(*id);
                    track_map.entry(key(t.end)).or_default().push(*id);
                }
                // The hops of a stacked microvia stack are coaxial, so one position can hold
                // several vias.
                Some(BoardItem::Via(via)) => {
                    via_map.entry(key(via.position)).or_default().push(*id)
                }
                Some(BoardItem::Pad(_)) => {
                    if let Some(p) = pad_position(board, c, id) {
                        pad_map.insert(key(p), *id);
                    }
                }
                Some(BoardItem::Shape(_)) => {
                    for p in c.anchors(id) {
                        shape_map.entry(key(*p)).or_default().push(*id);
                    }
                }
                _ => {}
            }
        }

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
                if let Some(vias) = via_map.get(&key(pt)) {
                    for via in vias {
                        if any(layers(via), layer_set_cu) && better(hit_via, via) {
                            hit_via = Some(*via);
                        }
                        if settled(hit_via) {
                            break;
                        }
                    }
                }

                if hit_via.is_none() {
                    // Off-centre via connection.
                    for (pos, vias) in &via_map {
                        let pos = Vector2I::new(pos.0, pos.1);
                        for via in vias {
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
                    }
                }

                let pad_hit = pad_map.get(&key(pt)).copied();
                let got_via = hit_via.is_some();
                let got_pad = pad_hit.is_some_and(|p| any(layers(&p), layer_set_cu));
                let got_non_start_pad =
                    got_pad && pad_hit.is_some_and(|p| !start_pads.contains(&p));

                match stop {
                    StopCondition::AtJunction => {
                        let pt_count = track_map.get(&key(pt)).map_or(0, |tracks| {
                            tracks
                                .iter()
                                .filter_map(|t| track_ends(board, t))
                                .filter(|t| t.start != t.end && layer_set_cu.contains(t.layer))
                                .count()
                        });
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

                for track in track_map.get(&key(pt)).into_iter().flatten() {
                    let Some(t) = track_ends(board, track) else {
                        continue;
                    };
                    if !layer_set_cu.contains(t.layer) {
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

                for shape in shape_map.get(&key(pt)).into_iter().flatten() {
                    let Some(BoardItem::Shape(s)) = board.item(shape) else {
                        continue;
                    };
                    if !layer_set_cu.contains(s.layer) {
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

                        for (trk_pt, tracks) in &track_map {
                            let trk_pt = Vector2I::new(trk_pt.0, trk_pt.1);
                            if dist_sq(trk_pt, via_pos) > max_radius_sq {
                                continue;
                            }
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
