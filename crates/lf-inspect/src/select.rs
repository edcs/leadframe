// Ported from KiCad: pcbnew/tools/pcb_selection_tool.cpp (collectAtPoint, selectCursor with the move's filter of pcbnew/tools/edit_tool_move_fct.cpp doMoveSelection, FilterCollectorForFreePads, FilterCollectorForLockedItems, itemPassesFilter's locked items, FilterCollectorForHierarchy, CollectMultiple for a box, GuessSelectionCandidates, hitTestDistance), pcbnew/pcb_group.cpp (getClosestGroup, getNestedGroup), and the GetCoverageArea overrides: pcbnew/board_item.cpp, pcbnew/footprint.cpp (GetCoverageArea, CoverageRatio), pcbnew/pad.cpp, pcbnew/pcb_shape.cpp, pcbnew/pcb_text.cpp, pcbnew/pcb_textbox.cpp, pcbnew/pcb_track.cpp, pcbnew/zone.cpp, pcbnew/pcb_group.cpp, pcbnew/pcb_drill_map.cpp @ 97647cd
// Deliberate differences: no group is ever entered, and the selection filter is KiCad's as it starts, which only leaves out locked items, and it can't be changed. `pruneObscuredSelectionCandidates` is left out, as KiCad's default visibility ratio of 1 leaves it out. Table cells aren't separate items, so a table is measured on its box. Distances and areas are taken on `crate::hit`'s shapes: a text is its box (grown by the margin for its area) rather than its glyphs, a pad's area is its largest layer's, a shape's area adds its pieces without removing their overlaps, a drill map's is a square per mark plus its outline strokes, overlaps counted twice, and a stroke's is its length times its width plus its round ends. A footprint's coverage ratio is sampled on a 48 by 48 grid over its hull rather than computed by polygon booleans: the index keeps each footprint's samples, those its pads cover and its texts' shapes, so a click only adds the texts (grown by its margin) and the other hits; and the count stops once it passes the 0.70 KiCad compares it with. `FilterCollectorForFootprints` isn't ported: it acts only on a footprint whose own layer is hidden, which the hit test already leaves out, or outside the high-contrast layers, which goes unfiltered here (its direct-hit rule applies only to such footprints too). The groups each hit was promoted to remember the hit the narrowing picks among their hits (`Candidates::promoted`), which KiCad doesn't need. A selected group moves and turns as a whole, as in KiCad. Where the narrowing leaves a group more than one hit, it remembers the one with the smallest coverage area, where KiCad would ask with a menu. Markers don't exist here. A box selection has no lasso, filters on the board layers shown and not on high contrast or the footprint, value and reference switches, and takes a via stitching area's vias one by one, not the area. The active-layer preference takes a plated pad's or via's layers less those it has no copper on, as hit testing does (`crate::hit`), where KiCad's `IsOnLayer` takes its whole span.
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a click or a box selects. The hit test gives every item under the point; the selection tool
//! then promotes items to their groups and narrows the list with KiCad's heuristics, and only
//! asks with a menu when more than one item is left.

use std::collections::{BTreeMap, BTreeSet};

use lf_board::{Board, BoardItem, GeneratorKind, ItemId, Kiid, PcbLayerId, ShapeKind};
use lf_geom::flatten::arc_points;
use lf_geom::{IU_PER_MM, Vector2I, ki_round};

use crate::hit::{HitOptions, P, Prim, dist, inside_rings, stroke_distance};
use crate::index::{Inspector, bbox_inflate, bbox_union, max_error};

/// What `selectPoint` reads besides the hit test's options: the size of a pixel, the view's
/// size for footprints larger than it, and whether high contrast is on.
#[derive(Debug, Clone, PartialEq)]
pub struct SelectOptions {
    pub hit: HitOptions,
    /// `GENERAL_COLLECTORS_GUIDE::OnePixelInIU`.
    pub one_pixel_iu: f64,
    /// The width and height of the view, in board units, when known.
    pub viewport: Option<(f64, f64)>,
    pub high_contrast: bool,
}

/// What a click selects: one item, or several to choose from with a menu, and the items the
/// heuristics set aside, which KiCad's menu offers under Show More Choices.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Candidates {
    pub items: Vec<ItemId>,
    pub more: Vec<ItemId>,
    /// For each group a hit was promoted to, the hit it stands for: what the click actually
    /// landed on, such as a footprint of the group. With several, the one the narrowing picks
    /// among them, or the smallest of those it leaves.
    pub promoted: BTreeMap<ItemId, ItemId>,
}

/// `MAX_SLOP`: hits further than this many pixels from the point count as sloppy.
const MAX_SLOP: f64 = 5.0;
/// An item more than this many times the area of the next smaller one is set aside.
const SIZE_RATIO: f64 = 1.5;
/// A footprint covered more than this by its pads, texts and the other hits stays.
const MAX_COVER_RATIO: f64 = 0.70;
/// The samples along each side of a footprint's hull for its coverage ratio.
const COVER_SAMPLES: usize = 48;
/// `INT_MAX`: no hit within the slop.
const FAR: i64 = i32::MAX as i64;

impl Inspector {
    /// `CollectMultiple` for a box: the items `SelectMultiple` takes, the box `area`
    /// (`[x_min, y_min, x_max, y_max]` in board units) taking what lies wholly inside it when
    /// `contained` (a box drawn left to right), else what it crosses. Only layers in
    /// `visible` count. Items of a group give way to the top group, a footprint's children to
    /// their footprint, and pads are taken only when nothing else is. In KiCad's order: by
    /// position, rows before columns.
    pub fn box_candidates(
        &self,
        board: &Board,
        area: [f64; 4],
        contained: bool,
        visible: &BTreeSet<PcbLayerId>,
    ) -> Vec<ItemId> {
        let mut items = Vec::new();
        let mut pads = Vec::new();
        let mut grouped: BTreeSet<ItemId> = BTreeSet::new();
        // A window around a whole group takes one of its members, promoted to the group below,
        // and no member on its own.
        let groups = self
            .all_members()
            .filter(|(id, _)| contained && matches!(board.item(id), Some(BoardItem::Group(_))));
        for (group, members) in groups {
            grouped.extend(members.iter().copied());
            let holds = self.group_box(board, group, 0).is_some_and(|b| {
                b[0] >= area[0] && b[1] >= area[1] && b[2] <= area[2] && b[3] <= area[3]
            });
            if holds
                && let Some(member) = members.iter().find(|m| {
                    self.selectable(board, m, visible, 0) && self.passes_lock_filter(board, m, true)
                })
            {
                items.push(*member);
            }
        }
        for id in self.candidates(&area) {
            // Of a footprint's children, only fields, pads and texts are selectable on the
            // board.
            if self.owner(&id).is_some()
                && !matches!(
                    board.item(&id),
                    Some(BoardItem::Field(_) | BoardItem::Pad(_) | BoardItem::Text(_))
                )
            {
                continue;
            }
            if grouped.contains(&id)
                || !self.selectable(board, &id, visible, 0)
                || !self.passes_lock_filter(board, &id, true)
                || !self.hit_box(board, &id, &area, contained)
            {
                continue;
            }
            if matches!(board.item(&id), Some(BoardItem::Pad(_))) {
                pads.push(id);
            } else {
                items.push(id);
            }
        }
        self.hierarchy_of_area(board, &mut items);
        if items.is_empty() {
            items = pads;
            self.hierarchy_of_area(board, &mut items);
        }
        let mut placed: Vec<((i32, i32, u64), ItemId)> = items
            .into_iter()
            .map(|id| {
                let at = self.area_position(board, &id);
                ((at.y, at.x, self.rank_of(&id)), id)
            })
            .collect();
        placed.sort_unstable_by_key(|(key, _)| *key);
        placed.dedup_by_key(|(_, id)| *id);
        placed.into_iter().map(|(_, id)| id).collect()
    }

    /// `FilterCollectorForHierarchy( aCollector, true )`: groups for their members, and no
    /// child beside its footprint.
    fn hierarchy_of_area(&self, board: &Board, items: &mut Vec<ItemId>) {
        let found: BTreeSet<ItemId> = items.iter().copied().collect();
        self.filter_collector_for_hierarchy(board, items);
        items.retain(|id| !self.owner(id).is_some_and(|fp| found.contains(fp)));
    }

    /// `PCB_GROUP::GetBoundingBox`: its members' boxes, grown by 0.25 mm.
    fn group_box(&self, board: &Board, id: &ItemId, depth: usize) -> Option<[f64; 4]> {
        let mut bbox = None;
        for member in self.members_of(id) {
            let b = match board.item(member) {
                Some(BoardItem::Group(_) | BoardItem::Generator(_)) if depth < 64 => {
                    self.group_box(board, member, depth + 1)
                }
                _ => self.entry(member).and_then(|e| e.bbox),
            };
            bbox = bbox_union(bbox, b);
        }
        bbox.map(|b| bbox_inflate(&b, 0.25 * IU_PER_MM))
    }

    /// `GetPosition()`, a group's being its box's centre.
    fn area_position(&self, board: &Board, id: &ItemId) -> Vector2I {
        board
            .item(id)
            .and_then(|item| self.position(board, id, item))
            .or_else(|| {
                self.group_box(board, id, 0).map(|b| {
                    Vector2I::new(
                        ((b[0] + b[2]) / 2.0).round() as i32,
                        ((b[1] + b[3]) / 2.0).round() as i32,
                    )
                })
            })
            .unwrap_or_default()
    }

    /// `collectAtPoint` for a plain click: the hits under `at`, each child of a group
    /// promoted to its top-level group, then `GuessSelectionCandidates` when more than one
    /// is left. KiCad selects `items` when there is one and asks with a menu otherwise.
    pub fn selection_candidates(
        &self,
        board: &Board,
        at: Vector2I,
        opts: &SelectOptions,
    ) -> Candidates {
        let mut items = self.hit_test(board, at, &opts.hit);
        items.retain(|id| self.clickable(board, id) && self.passes_lock_filter(board, id, false));
        let stands_for = self.filter_collector_for_hierarchy(board, &mut items);
        // Each group stands for the hit the narrowing picks among those it was promoted
        // from, so a drag or a turn acts on what the click landed on, not on the first hit
        // the index happened to give.
        let promoted = stands_for
            .into_iter()
            .map(|(group, mut hits)| {
                if hits.len() > 1 {
                    self.guess_selection_candidates(board, at, opts, &mut hits, &mut Vec::new());
                }
                // Where the narrowing would still ask, the smallest of what it leaves.
                let tolerance = opts.hit.tolerance_iu;
                let hit = hits
                    .iter()
                    .copied()
                    .map(|id| (self.coverage_area(board, &id, tolerance, 0), id))
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .map(|(_, id)| id)
                    .expect("a promoted group has hits");
                (group, hit)
            })
            .collect();
        let mut more = Vec::new();
        if items.len() > 1 {
            self.guess_selection_candidates(board, at, opts, &mut items, &mut more);
        }
        Candidates {
            items,
            more,
            promoted,
        }
    }

    /// `collectAtPoint` for an edit action with nothing selected, as `RequestSelection` makes
    /// it for a move (`SelectionCursor` with the move's filter): a click's hits, then, before
    /// the narrowing, items of a group given to the group, pads to their footprints and locked
    /// items left out. KiCad moves `items` when there is one and asks with a menu otherwise.
    pub fn move_candidates(&self, board: &Board, at: Vector2I, opts: &SelectOptions) -> Candidates {
        let mut items = self.hit_test(board, at, &opts.hit);
        items.retain(|id| self.clickable(board, id) && self.passes_lock_filter(board, id, false));
        self.filter_collector_for_hierarchy(board, &mut items);
        // Multiselect hierarchy: a footprint in the hits drops its own children.
        let whole: BTreeSet<ItemId> = items.iter().copied().collect();
        items.retain(|id| !self.owner(id).is_some_and(|fp| whole.contains(fp)));
        // `FilterCollectorForFreePads`: each pad's footprint joins the end.
        let mut footprints = Vec::new();
        items.retain(|id| {
            if matches!(board.item(id), Some(BoardItem::Pad(_)))
                && let Some(fp) = self.owner(id)
            {
                footprints.push(*fp);
                return false;
            }
            true
        });
        for fp in footprints {
            if !items.contains(&fp) {
                items.push(fp);
            }
        }
        items.retain(|id| !self.holds_locked(board, id));
        let mut more = Vec::new();
        if items.len() > 1 {
            self.guess_selection_candidates(board, at, opts, &mut items, &mut more);
        }
        Candidates {
            items,
            more,
            promoted: BTreeMap::new(),
        }
    }

    /// `itemPassesFilter` with KiCad's filter as it starts, which leaves out locked items: one
    /// locked itself or by a group, or a child of a locked footprint. A click, but not a box
    /// (`multi`), still takes a pad.
    pub fn passes_lock_filter(&self, board: &Board, id: &ItemId, multi: bool) -> bool {
        if !multi && matches!(board.item(id), Some(BoardItem::Pad(_))) {
            return true;
        }
        !self.is_locked(board, id) && !self.owner(id).is_some_and(|fp| self.is_locked(board, fp))
    }

    /// `FilterCollectorForLockedItems` for a selection a move takes: whether the item is
    /// locked ([`BOARD_ITEM::IsLocked`], a child of a locked footprint too), or is a group or
    /// generator holding a locked item at any depth (`HasLockedDescendant`, which leaves a
    /// footprint's children out).
    pub fn holds_locked(&self, board: &Board, id: &ItemId) -> bool {
        if self.is_locked(board, id) || self.owner(id).is_some_and(|fp| self.is_locked(board, fp)) {
            return true;
        }
        let mut seen = BTreeSet::from([*id]);
        let mut stack = match board.item(id) {
            Some(item @ (BoardItem::Group(_) | BoardItem::Generator(_))) => {
                Board::member_uuids(item)
            }
            _ => return false,
        };
        while let Some(member) = stack.pop() {
            if !seen.insert(member) {
                continue;
            }
            let Some(item) = board.item(&member) else {
                continue;
            };
            if item.own_lock() == Some(true) {
                return true;
            }
            if matches!(item, BoardItem::Group(_) | BoardItem::Generator(_)) {
                stack.extend(Board::member_uuids(item));
            }
        }
        false
    }

    /// `BOARD_ITEM::IsLocked`: the item's own lock, or a group's or generator's that holds it
    /// at any depth.
    fn is_locked(&self, board: &Board, id: &ItemId) -> bool {
        let mut at = *id;
        let mut seen = BTreeSet::new();
        loop {
            if board.item(&at).and_then(BoardItem::own_lock) == Some(true) {
                return true;
            }
            match self.group_of(&at) {
                Some(up) if seen.insert(at) => at = *up,
                _ => return false,
            }
        }
    }

    /// `FilterCollectorForHierarchy` with no group entered: an item in a
    /// group (an item in a footprint by its footprint's group) gives way to the top-level
    /// group, unless it is a via stitching area's via, which is selected alone. Gives each
    /// group's hits, in the order they were found.
    fn filter_collector_for_hierarchy(
        &self,
        board: &Board,
        items: &mut Vec<ItemId>,
    ) -> BTreeMap<ItemId, Vec<ItemId>> {
        let mut groups: Vec<ItemId> = Vec::new();
        let mut promoted = BTreeMap::new();
        items.retain(|id| {
            let start = self.owner(id).copied().unwrap_or(*id);
            if let Some(g) = self.group_of(id)
                && matches!(board.item(g), Some(BoardItem::Generator(generator)) if generator.kind == GeneratorKind::ViaStitch)
            {
                return true;
            }
            let Some(mut top) = self.group_of(&start).copied() else {
                return true;
            };
            let mut seen = BTreeSet::new();
            while let Some(up) = self.group_of(&top) {
                if !seen.insert(top) {
                    break;
                }
                top = *up;
            }
            if top == *id {
                return true;
            }
            if !groups.contains(&top) {
                groups.push(top);
            }
            promoted.entry(top).or_insert_with(Vec::new).push(*id);
            false
        });
        for g in groups {
            if !items.contains(&g) {
                items.push(g);
            }
        }
        promoted
    }

    fn guess_selection_candidates(
        &self,
        board: &Board,
        at: Vector2I,
        opts: &SelectOptions,
        items: &mut Vec<ItemId>,
        more: &mut Vec<ItemId>,
    ) {
        let active = opts.hit.active_layer;
        let p = (f64::from(at.x), f64::from(at.y));
        let mut preferred: Vec<ItemId> = Vec::new();

        // A drill map's marks sit on the holes they mark: a click falls through to the hole
        // unless the map is on the active layer.
        let mut i = items.len();
        while i > 0 {
            i -= 1;
            if let Some(BoardItem::DrillMap(map)) = board.item(&items[i]) {
                if map.layer == active {
                    preferred.push(items[i]);
                } else if items.len() > 1 {
                    items.remove(i);
                }
            }
        }

        let silk = [PcbLayerId::F_SILKS, PcbLayerId::B_SILKS];
        let courtyard = [PcbLayerId::F_CRTYD, PcbLayerId::B_CRTYD];
        if silk.contains(&active) {
            // Working on silkscreen: single-layer items on either silk layer come first.
            for id in items.iter() {
                if let Some(item) = board.item(id)
                    && let Some(layer) = single_layer_silk_type(item)
                    && silk.contains(&layer)
                    && !preferred.contains(id)
                {
                    preferred.push(*id);
                }
            }
        } else if courtyard.contains(&active) && opts.high_contrast {
            // Placing footprints: footprints on either side come first.
            for id in items.iter() {
                if matches!(board.item(id), Some(BoardItem::Footprint(_)))
                    && !preferred.contains(id)
                {
                    preferred.push(*id);
                }
            }
        }
        if !preferred.is_empty() {
            items.retain(|id| preferred.contains(id));
            if items.len() == 1 {
                return;
            }
        }

        // Exact hits win over sloppy ones.
        let single_pixel = i64::from(ki_round(opts.one_pixel_iu));
        let max_slop = i64::from(ki_round(MAX_SLOP * opts.one_pixel_iu));
        let slop: Vec<i64> = items
            .iter()
            .map(|id| self.hit_test_distance(board, p, id, max_slop, opts, 0))
            .collect();
        if let Some(&min_slop) = slop.iter().min()
            && min_slop < FAR
        {
            let mut k = 0;
            items.retain(|id| {
                let keep = slop[k] <= min_slop + single_pixel;
                k += 1;
                if !keep {
                    more.push(*id);
                }
                keep
            });
        }

        // A small item clicked inside a much larger one is the one wanted.
        let mut by_area: Vec<(ItemId, f64)> = items
            .iter()
            .map(|id| {
                let area = match board.item(id) {
                    Some(BoardItem::Zone(_))
                        if self.zone_edge_near(id, p, (max_slop / 2) as f64) =>
                    {
                        // Zone borders are very specific, so they count as small.
                        (single_pixel * single_pixel) as f64 * MAX_SLOP
                    }
                    Some(BoardItem::Via(via)) => {
                        // A via counts as r², not πr², so it never defers to a short track.
                        let r = f64::from(via.padstack.drill.size.x / 2);
                        r * r
                    }
                    Some(BoardItem::ReferenceImage(_)) => self
                        .entry(id)
                        .and_then(|e| e.bbox)
                        .map_or(0.0, |b| (b[2] - b[0]) * (b[3] - b[1])),
                    _ => self.coverage_area(board, id, opts.hit.tolerance_iu, 0),
                };
                (*id, area)
            })
            .collect();
        by_area.sort_by(|a, b| a.1.total_cmp(&b.1));
        let mut rejected: Vec<ItemId> = Vec::new();
        let mut rejecting = false;
        for w in 1..by_area.len() {
            if by_area[w].1 > by_area[w - 1].1 * SIZE_RATIO {
                rejecting = true;
            }
            if rejecting {
                rejected.push(by_area[w].0);
            }
        }

        // A footprint that other things cover almost entirely has nowhere left to click, so
        // it stays for the menu.
        let collected = items.clone();
        rejected.retain(|id| {
            !matches!(board.item(id), Some(BoardItem::Footprint(_))
                if self.coverage_ratio(board, id, &collected, opts) > MAX_COVER_RATIO)
        });

        // Never set aside everything.
        if items.len() > rejected.len() {
            transfer(items, more, &rejected);
        }

        // Of items of a similar size, those on the active layer win.
        if items.len() > 1 {
            let off: Vec<ItemId> = items
                .iter()
                .filter(|id| !self.is_on_layer(board, id, active))
                .copied()
                .collect();
            if off.len() < items.len() {
                transfer(items, more, &off);
            }
        }
    }

    /// `IsOnLayer`: a footprint by its children's layers, anything else by its layer set, less
    /// the copper layers a plated pad or a via has no copper on, as hit testing takes them.
    fn is_on_layer(&self, board: &Board, id: &ItemId, layer: PcbLayerId) -> bool {
        if let Some(cache) = self.footprint_cache(id) {
            return cache.layers.contains(layer);
        }
        self.entry(id)
            .is_some_and(|e| self.with_copper(board, id, e.layers).contains(layer))
    }

    /// `ZONE::HitTestForEdge`.
    fn zone_edge_near(&self, id: &ItemId, p: P, accuracy: f64) -> bool {
        self.zone_cache(id).is_some_and(|z| {
            z.outline.iter().any(|prim| match prim {
                Prim::Fill { rings, .. } => rings
                    .iter()
                    .any(|r| stroke_distance(r, true, p) <= accuracy),
                _ => false,
            })
        })
    }

    /// `hitTestDistance`: how far `p` is from the item, within `max` board units; `FAR`
    /// when further.
    fn hit_test_distance(
        &self,
        board: &Board,
        p: P,
        id: &ItemId,
        max: i64,
        opts: &SelectOptions,
        depth: usize,
    ) -> i64 {
        let Some(item) = board.item(id) else {
            return FAR;
        };
        let collide = |prims: &[Prim]| -> i64 {
            let d = prims
                .iter()
                .map(|prim| prim.distance(p))
                .fold(f64::INFINITY, f64::min);
            if d <= max as f64 { d as i64 } else { FAR }
        };
        match item {
            BoardItem::Field(_) | BoardItem::Text(_) | BoardItem::TextBox(_) => {
                // A bit of slop for text.
                let d = collide(&self.prims(board, id));
                if d < FAR {
                    (d - max / 2).clamp(0, d)
                } else {
                    d
                }
            }
            BoardItem::Table(_) | BoardItem::DrillChart(_) => {
                // Tables defer to their cells, so they are never exact.
                let d = collide(&self.prims(board, id)).min(max);
                (d + max / 4).clamp(0, max)
            }
            BoardItem::Zone(_) => {
                if self.zone_edge_near(id, p, (max / 2) as f64) {
                    0
                } else if self.zone_edge_near(id, p, max as f64) {
                    max / 2
                } else {
                    let filled = self.zone_cache(id).is_some_and(|z| {
                        z.fills.iter().any(|(layer, polys)| {
                            opts.hit.visible.contains(layer)
                                && polys.iter().any(|poly| poly.contains(p))
                        })
                    });
                    if filled { 0 } else { FAR }
                }
            }
            BoardItem::Footprint(_) => {
                let Some(cache) = self.footprint_cache(id) else {
                    return FAR;
                };
                let d = collide(&[Prim::Fill {
                    rings: vec![cache.hull.clone()],
                    half: 0.0,
                }]);
                // Footprints larger than the view are a last resort.
                let b = cache.bbox_no_text;
                match opts.viewport {
                    Some((w, h)) if b[3] - b[1] > h || b[2] - b[0] > w => FAR / 2,
                    _ => d,
                }
            }
            // `GetEffectiveShape`: a square for each mark and the displaced outline.
            BoardItem::DrillMap(map) => {
                let reach = f64::from(map.symbol_extent(Some(board)) / 2);
                let mut prims = self.prims(board, id);
                prims.extend(map.mark_positions(board).into_iter().map(|m| {
                    let (x, y) = (f64::from(m.x), f64::from(m.y));
                    Prim::Fill {
                        rings: vec![vec![
                            (x - reach, y - reach),
                            (x + reach, y - reach),
                            (x + reach, y + reach),
                            (x - reach, y + reach),
                        ]],
                        half: 0.0,
                    }
                }));
                collide(&prims)
            }
            BoardItem::Group(_) | BoardItem::Generator(_) => {
                if depth > 32 {
                    return FAR;
                }
                members(board, item)
                    .iter()
                    .map(|m| self.hit_test_distance(board, p, m, max, opts, depth + 1))
                    .min()
                    .unwrap_or(FAR)
            }
            _ => collide(&self.prims(board, id)),
        }
    }

    /// `GetCoverageArea( aTextMargin )`, in square board units.
    fn coverage_area(&self, board: &Board, id: &ItemId, margin: i32, depth: usize) -> f64 {
        let Some(item) = board.item(id) else {
            return 0.0;
        };
        let max_error = max_error(board);
        let prims_area =
            |prims: &[Prim]| prims.iter().map(|p| prim_area(p, max_error)).sum::<f64>();
        match item {
            BoardItem::Footprint(_) => self.footprint_cache(id).map_or(0.0, |c| ring_area(&c.hull)),
            BoardItem::Pad(_) => self
                .prims(board, id)
                .iter()
                .filter(|p| matches!(p, Prim::Fill { .. }))
                .map(|p| prim_area(p, max_error))
                .fold(0.0, f64::max),
            // Width squared, so a long track doesn't outrank a short one it crosses.
            BoardItem::Track(t) => f64::from(t.width).powi(2),
            BoardItem::Arc(a) => f64::from(a.track.width).powi(2),
            BoardItem::Shape(shape) => {
                let width = f64::from(shape.stroke.width);
                match shape.kind {
                    ShapeKind::Segment | ShapeKind::Arc | ShapeKind::Bezier => width * width,
                    ShapeKind::Rectangle | ShapeKind::Circle | ShapeKind::Poly
                        if !shape.is_any_fill() =>
                    {
                        width * width
                    }
                    _ => prims_area(&self.prims(board, id)),
                }
            }
            BoardItem::Text(_) | BoardItem::Field(_) | BoardItem::TextBox(_) => self
                .prims(board, id)
                .iter()
                .map(|prim| match prim {
                    Prim::Box { corners } => {
                        let w = dist(corners[0], corners[1]) + 2.0 * f64::from(margin);
                        let h = dist(corners[1], corners[2]) + 2.0 * f64::from(margin);
                        w * h
                    }
                    other => prim_area(other, max_error),
                })
                .sum(),
            BoardItem::Zone(zone) => {
                if !zone.is_rule_area
                    && let Some(largest) = self.zone_cache(id).and_then(|z| z.largest_fill_area)
                {
                    return largest;
                }
                // A rule area, or an unfilled zone, counts by its outline.
                self.zone_cache(id).map_or(0.0, |z| prims_area(&z.outline))
            }
            BoardItem::Group(_) | BoardItem::Generator(_) => {
                if depth > 32 {
                    return 0.0;
                }
                members(board, item)
                    .iter()
                    .map(|m| self.coverage_area(board, m, margin, depth + 1))
                    .sum()
            }
            // `PCB_DRILL_MAP::GetCoverageArea`: its marks and its displaced outline.
            BoardItem::DrillMap(map) => {
                let reach = f64::from(map.symbol_extent(Some(board)) / 2);
                let marks = map.mark_positions(board).len() as f64 * (2.0 * reach).powi(2);
                marks + prims_area(&self.prims(board, id))
            }
            BoardItem::Table(_) | BoardItem::DrillChart(_) => self
                .entry(id)
                .and_then(|e| e.bbox)
                .map_or(0.0, |b| (b[2] - b[0]) * (b[3] - b[1])),
            _ => prims_area(&self.prims(board, id)),
        }
    }

    /// `FOOTPRINT::CoverageRatio`: how much of the footprint's hull its pads and texts, and
    /// the other hits, cover. The pads' share is kept with the footprint (`CoverGrid`); the
    /// texts, which grow by the click's margin, and the hits are added here, each only over
    /// the samples its box reaches.
    fn coverage_ratio(
        &self,
        board: &Board,
        fp_id: &ItemId,
        collected: &[ItemId],
        opts: &SelectOptions,
    ) -> f64 {
        let Some(cache) = self.footprint_cache(fp_id) else {
            return 1.0;
        };
        let grid = &cache.cover;
        if grid.inside_count == 0 {
            return 1.0;
        }
        let max_error = max_error(board);
        let margin = f64::from(opts.hit.tolerance_iu.max(0));
        let ratio = |bits: &[u64]| {
            let count: u32 = bits.iter().map(|w| w.count_ones()).sum();
            (f64::from(count) / f64::from(grid.inside_count)).min(1.0)
        };
        // The caller only asks whether the ratio passes `MAX_COVER_RATIO`, so the count stops
        // once it does: the other footprints' hulls first, as they cover most at least cost.
        let mut covered = grid.pads.clone();
        for id in collected {
            if id != fp_id
                && matches!(board.item(id), Some(BoardItem::Footprint(_)))
                && let Some(other) = self.footprint_cache(id)
            {
                grid.mark_convex(&mut covered, &other.hull);
                if ratio(&covered) > MAX_COVER_RATIO {
                    return ratio(&covered);
                }
            }
        }
        // Its texts, grown by the margin.
        for prim in &grid.texts {
            grid.mark(&mut covered, prim, margin, max_error);
        }

        if ratio(&covered) > MAX_COVER_RATIO {
            return ratio(&covered);
        }
        // The hits of the covering kinds that aren't its own.
        for id in collected {
            if id == fp_id {
                continue;
            }
            match board.item(id) {
                Some(
                    BoardItem::Field(_)
                    | BoardItem::Text(_)
                    | BoardItem::TextBox(_)
                    | BoardItem::Shape(_)
                    | BoardItem::Barcode(_)
                    | BoardItem::Track(_)
                    | BoardItem::Arc(_)
                    | BoardItem::Via(_),
                ) if self.owner(id) != Some(fp_id) => {
                    for prim in self.prims(board, id) {
                        grid.mark(&mut covered, &prim, 0.0, max_error);
                    }
                }
                _ => {}
            }
        }
        ratio(&covered)
    }
}

/// A footprint's coverage samples: `COVER_SAMPLES` by `COVER_SAMPLES` cell centres over its
/// hull's box, those inside the hull, and those its pads cover. The index builds it with the
/// footprint, so a click only adds the texts and the other hits.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct CoverGrid {
    origin: P,
    step: P,
    /// One bit a sample, row by row: set when the sample is inside the hull.
    inside: Vec<u64>,
    pub inside_count: u32,
    /// The samples inside the hull that a pad covers.
    pub pads: Vec<u64>,
    /// Its texts' shapes, which a click grows by its margin.
    texts: Vec<Prim>,
}

impl CoverGrid {
    /// The bytes it holds on the heap, besides its own size.
    #[cfg(test)]
    pub(crate) fn heap_bytes(&self) -> usize {
        let prim = |p: &Prim| match p {
            Prim::Stroke { points, .. } => points.capacity() * size_of::<P>(),
            Prim::Fill { rings, .. } => {
                rings.capacity() * size_of::<Vec<P>>()
                    + rings
                        .iter()
                        .map(|r| r.capacity() * size_of::<P>())
                        .sum::<usize>()
            }
            _ => 0,
        };
        (self.inside.capacity() + self.pads.capacity()) * size_of::<u64>()
            + self.texts.capacity() * size_of::<Prim>()
            + self.texts.iter().map(prim).sum::<usize>()
    }

    /// The samples of `hull`, with `pads` marked.
    pub(crate) fn new<'a>(
        hull: &[P],
        pads: impl IntoIterator<Item = &'a Prim>,
        texts: Vec<Prim>,
        max_error: i32,
    ) -> CoverGrid {
        let words = (COVER_SAMPLES * COVER_SAMPLES).div_ceil(64);
        if hull.len() < 3 {
            return CoverGrid::default();
        }
        let b = hull.iter().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |b, q| [b[0].min(q.0), b[1].min(q.1), b[2].max(q.0), b[3].max(q.1)],
        );
        let n = COVER_SAMPLES as f64;
        let mut grid = CoverGrid {
            origin: (b[0], b[1]),
            step: ((b[2] - b[0]) / n, (b[3] - b[1]) / n),
            inside: vec![0; words],
            inside_count: 0,
            pads: vec![0; words],
            texts,
        };
        // The samples inside the hull, row by row.
        grid.inside = vec![u64::MAX; words];
        grid.inside = grid.fill(&[hull]);
        grid.inside_count = grid.inside.iter().map(|w| w.count_ones()).sum();
        let mut covered = std::mem::take(&mut grid.pads);
        for prim in pads {
            grid.mark(&mut covered, prim, 0.0, max_error);
        }
        grid.pads = covered;
        grid
    }

    /// Marks in `bits` the samples inside the hull that another footprint's convex hull
    /// covers: all of them at once when the hull holds the whole grid.
    pub(crate) fn mark_convex(&self, bits: &mut [u64], hull: &[P]) {
        if self.inside_count == 0 || hull.len() < 3 {
            return;
        }
        let n = COVER_SAMPLES as f64;
        let (x0, y0) = self.origin;
        let (x1, y1) = (x0 + self.step.0 * n, y0 + self.step.1 * n);
        let ring = [hull.to_vec()];
        if [(x0, y0), (x1, y0), (x1, y1), (x0, y1)]
            .iter()
            .all(|c| inside_rings(&ring, *c))
        {
            for (b, i) in bits.iter_mut().zip(&self.inside) {
                *b |= i;
            }
            return;
        }
        for (b, f) in bits.iter_mut().zip(self.fill(&[hull])) {
            *b |= f;
        }
    }

    /// The samples inside the hull that are inside `rings` (read even-odd, a sample on an
    /// edge counting as inside), found row by row from where the row crosses the edges.
    fn fill(&self, rings: &[&[P]]) -> Vec<u64> {
        let mut bits = vec![0u64; self.inside.len()];
        let last = COVER_SAMPLES as f64;
        let mut xs: Vec<f64> = Vec::new();
        for j in 0..COVER_SAMPLES {
            let y = self.origin.1 + self.step.1 * (j as f64 + 0.5);
            xs.clear();
            for ring in rings {
                for k in 0..ring.len() {
                    let (a, c) = (ring[k], ring[(k + 1) % ring.len()]);
                    if (a.1 > y) != (c.1 > y) {
                        xs.push(a.0 + (y - a.1) * (c.0 - a.0) / (c.1 - a.1));
                    }
                }
            }
            xs.sort_by(f64::total_cmp);
            for span in xs.as_chunks::<2>().0 {
                let (i0, i1) = if self.step.0 > 0.0 {
                    (
                        ((span[0] - self.origin.0) / self.step.0 - 0.5)
                            .ceil()
                            .clamp(0.0, last) as usize,
                        (((span[1] - self.origin.0) / self.step.0 - 0.5).floor() + 1.0)
                            .clamp(0.0, last) as usize,
                    )
                } else {
                    (0, COVER_SAMPLES)
                };
                for i in i0..i1 {
                    let bit = j * COVER_SAMPLES + i;
                    bits[bit / 64] |= 1 << (bit % 64);
                }
            }
        }
        for (b, i) in bits.iter_mut().zip(&self.inside) {
            *b &= i;
        }
        bits
    }

    /// [`CoverGrid::new`] with, for each sample, how many of `pads` cover it, so a footprint
    /// that keeps its pads' shapes can count pads in and out with
    /// [`CoverGrid::count`] and [`CoverGrid::with_counts`].
    pub(crate) fn new_counted<'a>(
        hull: &[P],
        pads: impl IntoIterator<Item = &'a Prim>,
        texts: Vec<Prim>,
        max_error: i32,
    ) -> (CoverGrid, Vec<u32>) {
        let mut grid = CoverGrid::new(hull, [], texts, max_error);
        let mut counts = vec![0; COVER_SAMPLES * COVER_SAMPLES];
        for prim in pads {
            grid.count(&mut counts, prim, true, max_error);
        }
        if !grid.inside.is_empty() {
            grid.pads = covered(&counts);
        }
        (grid, counts)
    }

    /// The grid of the same hull with `texts`, its pads covering the samples whose count in
    /// `counts` is above zero.
    pub(crate) fn with_counts(&self, counts: &[u32], texts: Vec<Prim>) -> CoverGrid {
        CoverGrid {
            origin: self.origin,
            step: self.step,
            inside: self.inside.clone(),
            inside_count: self.inside_count,
            pads: if self.inside.is_empty() {
                Vec::new()
            } else {
                covered(counts)
            },
            texts,
        }
    }

    /// Adds one to the count of each sample inside the hull that the pad's `prim` covers, or
    /// with `add` false takes one away.
    pub(crate) fn count(&self, counts: &mut [u32], prim: &Prim, add: bool, max_error: i32) {
        let Some(((i0, i1), (j0, j1))) = self.samples_within(prim, 0.0, max_error) else {
            return;
        };
        for j in j0..j1 {
            for i in i0..i1 {
                let bit = j * COVER_SAMPLES + i;
                let (w, m) = (bit / 64, 1u64 << (bit % 64));
                if self.inside[w] & m == 0 {
                    continue;
                }
                let q = (
                    self.origin.0 + self.step.0 * (i as f64 + 0.5),
                    self.origin.1 + self.step.1 * (j as f64 + 0.5),
                );
                if prim.hit(q, 0.0) {
                    counts[bit] = if add {
                        counts[bit] + 1
                    } else {
                        counts[bit].saturating_sub(1)
                    };
                }
            }
        }
    }

    /// The samples whose centres lie within `prim`'s box grown by `grow`, as half-open column
    /// and row ranges; `None` when there are none to test.
    fn samples_within(
        &self,
        prim: &Prim,
        grow: f64,
        max_error: i32,
    ) -> Option<((usize, usize), (usize, usize))> {
        if self.inside_count == 0 {
            return None;
        }
        let b = prim.bbox(max_error)?;
        // A text's box grows along its own axes, so its corners reach further than `grow`.
        let reach = grow * std::f64::consts::SQRT_2;
        let last = COVER_SAMPLES as f64;
        let range = |lo: f64, hi: f64, o: f64, d: f64| -> (usize, usize) {
            if d <= 0.0 {
                return (0, COVER_SAMPLES);
            }
            let a = ((lo - reach - o) / d - 0.5).ceil().clamp(0.0, last);
            let z = ((hi + reach - o) / d - 0.5).floor().clamp(-1.0, last - 1.0) + 1.0;
            (a as usize, z as usize)
        };
        Some((
            range(b[0], b[2], self.origin.0, self.step.0),
            range(b[1], b[3], self.origin.1, self.step.1),
        ))
    }

    /// Marks in `bits` the samples inside the hull that `prim` covers, grown by `grow`,
    /// testing only those within its box.
    pub(crate) fn mark(&self, bits: &mut [u64], prim: &Prim, grow: f64, max_error: i32) {
        let Some(((i0, i1), (j0, j1))) = self.samples_within(prim, grow, max_error) else {
            return;
        };
        for j in j0..j1 {
            for i in i0..i1 {
                let bit = j * COVER_SAMPLES + i;
                let (w, m) = (bit / 64, 1u64 << (bit % 64));
                if self.inside[w] & m == 0 || bits[w] & m != 0 {
                    continue;
                }
                let q = (
                    self.origin.0 + self.step.0 * (i as f64 + 0.5),
                    self.origin.1 + self.step.1 * (j as f64 + 0.5),
                );
                if prim.hit(q, grow) {
                    bits[w] |= m;
                }
            }
        }
    }
}

/// One bit a sample, row by row: set where `counts` is above zero.
fn covered(counts: &[u32]) -> Vec<u64> {
    let mut bits = vec![0u64; counts.len().div_ceil(64)];
    for (bit, _) in counts.iter().enumerate().filter(|(_, c)| **c > 0) {
        bits[bit / 64] |= 1 << (bit % 64);
    }
    bits
}

/// The silk layer of an item `GuessSelectionCandidates` prefers on silkscreen: text, a text
/// box, a table, a shape or a barcode.
fn single_layer_silk_type(item: &BoardItem) -> Option<PcbLayerId> {
    match item {
        BoardItem::Field(f) => Some(f.text.layer),
        BoardItem::Text(t) => Some(t.layer),
        BoardItem::TextBox(t) => Some(t.shape.layer),
        BoardItem::Table(t) => Some(t.layer),
        BoardItem::Shape(s) => Some(s.layer),
        BoardItem::Barcode(b) => Some(b.layer),
        _ => None,
    }
}

/// A group's or generator's members that are on the board.
fn members(board: &Board, item: &BoardItem) -> Vec<ItemId> {
    let list: &[Kiid] = match item {
        BoardItem::Group(g) => &g.members,
        BoardItem::Generator(g) => &g.members,
        _ => return Vec::new(),
    };
    list.iter()
        .filter(|m| board.item(m).is_some())
        .copied()
        .collect()
}

/// Moves `ids` from `items` to `more`, as `COLLECTOR::Transfer` does.
fn transfer(items: &mut Vec<ItemId>, more: &mut Vec<ItemId>, ids: &[ItemId]) {
    items.retain(|id| {
        let gone = ids.contains(id);
        if gone {
            more.push(*id);
        }
        !gone
    });
}

/// A ring's area, unsigned.
fn ring_area(ring: &[P]) -> f64 {
    if ring.len() < 3 {
        return 0.0;
    }
    let mut sum = 0.0;
    let mut j = ring.len() - 1;
    for i in 0..ring.len() {
        sum += (ring[j].0 + ring[i].0) * (ring[j].1 - ring[i].1);
        j = i;
    }
    (sum / 2.0).abs()
}

/// The area of rings read even-odd: a ring inside an odd number of others is a hole.
pub(crate) fn rings_area(rings: &[Vec<P>]) -> f64 {
    rings
        .iter()
        .enumerate()
        .map(|(k, ring)| {
            let Some(first) = ring.first() else {
                return 0.0;
            };
            let depth = rings
                .iter()
                .enumerate()
                .filter(|(o, other)| *o != k && inside_rings(std::slice::from_ref(*other), *first))
                .count();
            if depth % 2 == 0 {
                ring_area(ring)
            } else {
                -ring_area(ring)
            }
        })
        .sum::<f64>()
        .max(0.0)
}

fn polyline_length(points: &[P], closed: bool) -> f64 {
    let mut len: f64 = points.windows(2).map(|w| dist(w[0], w[1])).sum();
    if closed && points.len() > 2 {
        len += dist(points[points.len() - 1], points[0]);
    }
    len
}

/// The area a shape covers, its pen included.
fn prim_area(prim: &Prim, max_error: i32) -> f64 {
    use std::f64::consts::PI;
    match prim {
        Prim::Stroke {
            points,
            half,
            closed,
        } => {
            let caps = if *closed { 0.0 } else { PI * half * half };
            polyline_length(points, *closed) * 2.0 * half + caps
        }
        Prim::Arc {
            start,
            mid,
            end,
            half,
        } => {
            polyline_length(&arc_points(*start, *mid, *end, max_error), false) * 2.0 * half
                + PI * half * half
        }
        Prim::Disc { radius, .. } => PI * radius * radius,
        Prim::Ring { radius, half, .. } => {
            if radius > half {
                2.0 * PI * radius * 2.0 * half
            } else {
                PI * (radius + half).powi(2)
            }
        }
        Prim::Fill { rings, half } => {
            rings_area(rings) + rings.iter().map(|r| polyline_length(r, true)).sum::<f64>() * half
        }
        Prim::Box { corners } => ring_area(corners),
    }
}
