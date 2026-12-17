// Ported from KiCad: pcbnew/tools/pcb_selection_tool.cpp (collectAtPoint, FilterCollectorForHierarchy with aMultiselect false, GuessSelectionCandidates, hitTestDistance), pcbnew/pcb_group.cpp (getClosestGroup, getNestedGroup), and the GetCoverageArea overrides: pcbnew/board_item.cpp, pcbnew/footprint.cpp (GetCoverageArea, CoverageRatio), pcbnew/pad.cpp, pcbnew/pcb_shape.cpp, pcbnew/pcb_text.cpp, pcbnew/pcb_textbox.cpp, pcbnew/pcb_track.cpp, pcbnew/zone.cpp, pcbnew/pcb_group.cpp @ 2608f6001b
// Deliberate differences: no group is ever entered, and nothing is filtered by the selection filter, locks or `FilterCollectorForFootprints` (the hit test already skips what is on no shown layer). `pruneObscuredSelectionCandidates` is left out, as KiCad's default visibility ratio of 1 leaves it out. Table cells aren't separate items, so a table is measured on its box. Distances and areas are taken on `crate::hit`'s shapes: a text is its box (grown by the margin for its area) rather than its glyphs, a pad's area is its largest layer's, a shape's area adds its pieces without removing their overlaps, and a stroke's is its length times its width plus its round ends. A footprint's coverage ratio is sampled on a 48 by 48 grid over its hull rather than computed by polygon booleans. Markers don't exist here.
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a click selects. The hit test gives every item under the point; the selection tool
//! then promotes items to their groups and narrows the list with KiCad's heuristics, and only
//! asks with a menu when more than one item is left.

use std::collections::{BTreeMap, BTreeSet};

use lf_board::{Board, BoardItem, Footprint, GeneratorKind, ItemId, Kiid, PcbLayerId, ShapeKind};
use lf_geom::flatten::{arc_points, chain_points};
use lf_geom::{Vector2I, ki_round};

use crate::hit::{HitOptions, P, Prim, dist, inside_rings, stroke_distance};
use crate::index::{Inspector, max_error};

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
        self.filter_collector_for_hierarchy(board, &mut items);
        let mut more = Vec::new();
        if items.len() > 1 {
            self.guess_selection_candidates(board, at, opts, &mut items, &mut more);
        }
        Candidates { items, more }
    }

    /// `FilterCollectorForHierarchy( aCollector, false )` with no group entered: an item in a
    /// group (an item in a footprint by its footprint's group) gives way to the top-level
    /// group, unless it is a via stitching area's via, which is selected alone.
    fn filter_collector_for_hierarchy(&self, board: &Board, items: &mut Vec<ItemId>) {
        let parents = group_parents(board);
        let mut groups: Vec<ItemId> = Vec::new();
        items.retain(|id| {
            let start = self.owner(id).copied().unwrap_or(*id);
            if let Some(g) = parents.get(id)
                && matches!(board.item(g), Some(BoardItem::Generator(generator)) if generator.kind == GeneratorKind::ViaStitch)
            {
                return true;
            }
            let Some(mut top) = parents.get(&start).copied() else {
                return true;
            };
            let mut seen = BTreeSet::new();
            while let Some(up) = parents.get(&top) {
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
            false
        });
        for g in groups {
            if !items.contains(&g) {
                items.push(g);
            }
        }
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
            !matches!(board.item(id), Some(BoardItem::Footprint(fp))
                if self.coverage_ratio(board, id, fp, &collected, opts) > MAX_COVER_RATIO)
        });

        // Never set aside everything.
        if items.len() > rejected.len() {
            transfer(items, more, &rejected);
        }

        // Of items of a similar size, those on the active layer win.
        if items.len() > 1 {
            let off: Vec<ItemId> = items
                .iter()
                .filter(|id| !self.is_on_layer(id, active))
                .copied()
                .collect();
            if off.len() < items.len() {
                transfer(items, more, &off);
            }
        }
    }

    /// `IsOnLayer`: a footprint by its children's layers, anything else by its layer set.
    fn is_on_layer(&self, id: &ItemId, layer: PcbLayerId) -> bool {
        if let Some(cache) = self.footprint_cache(id) {
            return cache.layers.contains(layer);
        }
        self.entry(id).is_some_and(|e| e.layers.contains(layer))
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
                if !zone.is_rule_area {
                    let largest = zone
                        .filled
                        .values()
                        .filter(|set| !set.polys.is_empty())
                        .map(|set| {
                            set.polys
                                .iter()
                                .map(|poly| {
                                    let rings: Vec<Vec<P>> =
                                        poly.iter().map(|c| chain_points(c, max_error)).collect();
                                    rings_area(&rings)
                                })
                                .sum::<f64>()
                        })
                        .fold(None, |m: Option<f64>, a| Some(m.map_or(a, |m| m.max(a))));
                    if let Some(largest) = largest {
                        return largest;
                    }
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
            BoardItem::Table(_) | BoardItem::DrillChart(_) => self
                .entry(id)
                .and_then(|e| e.bbox)
                .map_or(0.0, |b| (b[2] - b[0]) * (b[3] - b[1])),
            _ => prims_area(&self.prims(board, id)),
        }
    }

    /// `FOOTPRINT::CoverageRatio`: how much of the footprint's hull its pads and texts, and
    /// the other hits, cover.
    fn coverage_ratio(
        &self,
        board: &Board,
        fp_id: &ItemId,
        fp: &Footprint,
        collected: &[ItemId],
        opts: &SelectOptions,
    ) -> f64 {
        let Some(cache) = self.footprint_cache(fp_id) else {
            return 1.0;
        };
        let hull = &cache.hull;
        if hull.len() < 3 {
            return 1.0;
        }
        let margin = f64::from(opts.hit.tolerance_iu.max(0));
        // What covers it: its pads; its texts grown by the margin; the hits of the covering
        // kinds that aren't its own; and the other footprints' hulls.
        let mut cover: Vec<(Vec<Prim>, f64)> = Vec::new();
        for pad in &fp.pads {
            cover.push((self.prims(board, pad), 0.0));
        }
        for id in fp.fields.iter().chain(&fp.drawings) {
            match board.item(id) {
                Some(BoardItem::Field(f)) if f.text.text.visible => {
                    cover.push((self.prims(board, id), margin));
                }
                Some(BoardItem::Text(_) | BoardItem::TextBox(_)) => {
                    cover.push((self.prims(board, id), margin));
                }
                _ => {}
            }
        }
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
                ) if self.owner(id) != Some(fp_id) => cover.push((self.prims(board, id), 0.0)),
                Some(BoardItem::Footprint(_)) => {
                    if let Some(other) = self.footprint_cache(id) {
                        cover.push((
                            vec![Prim::Fill {
                                rings: vec![other.hull.clone()],
                                half: 0.0,
                            }],
                            0.0,
                        ));
                    }
                }
                _ => {}
            }
        }
        let b = cache.hull.iter().fold(
            [
                f64::INFINITY,
                f64::INFINITY,
                f64::NEG_INFINITY,
                f64::NEG_INFINITY,
            ],
            |b, q| [b[0].min(q.0), b[1].min(q.1), b[2].max(q.0), b[3].max(q.1)],
        );
        let rings = vec![hull.clone()];
        let (mut inside, mut covered) = (0usize, 0usize);
        for i in 0..COVER_SAMPLES {
            for j in 0..COVER_SAMPLES {
                let q = (
                    b[0] + (b[2] - b[0]) * (i as f64 + 0.5) / COVER_SAMPLES as f64,
                    b[1] + (b[3] - b[1]) * (j as f64 + 0.5) / COVER_SAMPLES as f64,
                );
                if !inside_rings(&rings, q) {
                    continue;
                }
                inside += 1;
                if cover
                    .iter()
                    .any(|(prims, grow)| prims.iter().any(|prim| prim.hit(q, *grow)))
                {
                    covered += 1;
                }
            }
        }
        if inside == 0 {
            return 1.0;
        }
        (covered as f64 / inside as f64).min(1.0)
    }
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

/// Each group's and generator's members, by member: `GetParentGroup`.
fn group_parents(board: &Board) -> BTreeMap<ItemId, ItemId> {
    let mut parents = BTreeMap::new();
    for (id, item) in board.items() {
        for m in members(board, item) {
            parents.insert(m, *id);
        }
    }
    parents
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
fn rings_area(rings: &[Vec<P>]) -> f64 {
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
