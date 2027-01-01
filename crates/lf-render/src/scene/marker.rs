// Ported from KiCad: pcbnew/pcb_painter.cpp (PCB_PAINTER::draw( const PCB_POINT* ), draw( const PCB_TARGET* ), draw( const PCB_DRILL_MAP* ), drawDrillSymbol, drawDrillMarks), pcbnew/pcb_drill_map.cpp (GetBoardOutlines), pcbnew/pad.cpp and pcbnew/pcb_track.cpp (the drill symbol layers in PAD::ViewGetLayers and PCB_VIA::ViewGetLayers), common/render_settings.cpp (m_outlineWidth) @ 97647cd
// Deliberate differences: a point's colours aren't dimmed with a faded board layer, and the locked shadow isn't drawn. The marks a dragged drill map draws itself, and a map's selection box, aren't drawn. The board outline comes from `lf_inspect::board_polygon_rings`, cut at the board's maximum error. A slot's outline is its oval stroked as a closed polyline with round joins, where the GAL strokes the oval's two sides and two arcs. The drill marks are resolved when the scene is built and again, for the holes a change touches, when it updates, rather than kept on the board between edits.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Drawing markers: points, targets, drill maps and the marks holes draw for them.

use std::collections::{BTreeMap, BTreeSet};

use lf_board::design_settings::{
    BoardDesignSettings, DrillGroupKey, DrillMarkMode, DrillSymbolAssignment,
};
use lf_board::drill_markers::{MarkerPart, build_marker, curated_shape};
use lf_board::drill_symbol_assigner::{
    DrillSymbolEntry, assign_symbols_for_keys, drill_maps, resolve_drill_symbols,
    resolve_drill_symbols_by_item, resolve_hole_entries,
};
use lf_board::{
    Board, BoardItem, DrillMap, Footprint, HorizAlign, ItemId, ItemTransform, Point as PcbPoint,
    Target, TextAttributes, VertAlign, font,
};
use lf_geom::shape_polygon::transform_oval_to_polygon;
use lf_geom::{EdaAngle, Vector2I};
use lf_inspect::board_polygon_rings;

use super::{Context, Sink, point};
use crate::layers::RenderLayer;
use crate::tessellate::{Mesh, Point};

/// `RENDER_SETTINGS::m_outlineWidth`: the width of a point's lines.
const OUTLINE_WIDTH: f64 = 1.0;

/// The multiple of the board's maximum error that a mark's text is cut to, as for other text.
const TEXT_ERROR_FACTOR: i32 = 4;

/// `draw( const PCB_POINT* )` on `POINT_LAYER_FOR( layer )`: an X across the point's size in
/// the points colour, then a ring of a quarter of the size in the board layer's colour.
pub(super) fn draw_point(ctx: &Context, sink: &mut Sink, p: &PcbPoint, fp: Option<&Footprint>) {
    let size = f64::from(p.size) / 2.0;
    let c = point(p.position(fp.map(|f| &f.transform)));
    // The position is already in the board frame.
    let previous = sink.transform.take();
    sink.draw(RenderLayer::Point(p.layer), |m| {
        m.add_line(
            (c.0 - size, c.1 - size),
            (c.0 + size, c.1 + size),
            OUTLINE_WIDTH,
        );
        m.add_line(
            (c.0 + size, c.1 - size),
            (c.0 - size, c.1 + size),
            OUTLINE_WIDTH,
        );
    });
    sink.draw(RenderLayer::PointRing(p.layer), |m| {
        let r = size / 2.0;
        m.add_stroke_ring(c, r, OUTLINE_WIDTH, ctx.max_error);
    });
    sink.transform = previous;
}

/// `draw( const PCB_TARGET* )`: a plus (shape 0) with arms of half its size and a circle of a
/// third of it, or an X (any other shape) with arms of two thirds and a circle of a half.
pub(super) fn draw_target(ctx: &Context, sink: &mut Sink, target: &Target) {
    let width = f64::from(target.width);
    let c = point(target.pos);
    let s = f64::from(target.size);
    let (size, radius, turn) = if target.shape != 0 {
        (2.0 * s / 3.0, s / 2.0, std::f64::consts::FRAC_PI_4)
    } else {
        (s / 2.0, s / 3.0, 0.0)
    };
    let (sin, cos) = turn.sin_cos();
    let at = |x: f64, y: f64| -> Point { (c.0 + x * cos - y * sin, c.1 + x * sin + y * cos) };
    let previous = sink.transform.take();
    sink.draw(RenderLayer::Board(target.layer), |m| {
        m.add_line(at(-size, 0.0), at(size, 0.0), width);
        m.add_line(at(0.0, -size), at(0.0, size), width);
        m.add_stroke_ring(c, radius, width, ctx.max_error);
    });
    sink.transform = previous;
}

/// `draw( const PCB_DRILL_MAP* )`: the board's outline moved by the map's offset, drawn as
/// segment chains of the drill symbol profile's width. The holes draw the marks.
pub(super) fn draw_drill_map(ctx: &Context, sink: &mut Sink, map: &DrillMap) {
    let width = f64::from(
        ctx.board
            .design_settings
            .drill_symbol_profile
            .symbol_width
            .max(1),
    );
    let rings = board_outline_rings(ctx, map.offset);
    let previous = sink.transform.take();
    sink.draw(RenderLayer::Board(map.layer), |m| {
        for ring in &rings {
            m.add_polyline(ring, true, width, ctx.max_error);
        }
    });
    sink.transform = previous;
}

/// `PCB_DRILL_MAP::GetBoardOutlines`: the board polygon's rings moved by `offset`.
fn board_outline_rings(ctx: &Context, offset: Vector2I) -> Vec<Vec<Point>> {
    let (dx, dy) = (f64::from(offset.x), f64::from(offset.y));
    board_polygon_rings(ctx.board, ctx.max_error)
        .into_iter()
        .map(|ring| ring.into_iter().map(|p| (p.0 + dx, p.1 + dy)).collect())
        .collect()
}

/// What the holes draw for the board's drill maps: the maps, the profile's line width and
/// each hole's marks (`BOARD::DrillSymbolCache()->m_ByItem`). Empty on a board without maps,
/// where nothing is resolved.
///
/// An update resolves only the holes it names, plus the holes whose group's mark moved when
/// the set of groups (hole sizes and kinds) changed, as the marks are given out in the
/// groups' order.
#[derive(Debug, Clone, Default)]
pub(super) struct DrillMarks {
    /// The drill maps, in board order.
    maps: Vec<DrillMap>,
    map_ids: Vec<ItemId>,
    symbol_width: i32,
    by_item: BTreeMap<ItemId, Vec<DrillSymbolEntry>>,
    /// The settings the marks were resolved under.
    settings: Option<BoardDesignSettings>,
    /// The holes in each group, with what orders the groups.
    groups: BTreeMap<String, Group>,
    /// The mark each group carries.
    assignments: BTreeMap<String, DrillSymbolAssignment>,
    /// The footprint of each pad that has a hole, and the pads with holes of each footprint.
    owners: BTreeMap<ItemId, ItemId>,
    owned: BTreeMap<ItemId, BTreeSet<ItemId>>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Group {
    count: usize,
    not_plated: bool,
    diameter: i32,
}

impl PartialEq for DrillMarks {
    fn eq(&self, other: &DrillMarks) -> bool {
        self.maps == other.maps
            && self.symbol_width == other.symbol_width
            && self.by_item == other.by_item
    }
}

impl DrillMarks {
    pub(super) fn of(board: &Board) -> DrillMarks {
        let found: Vec<(ItemId, DrillMap)> =
            drill_maps(board).map(|(id, m)| (id, m.clone())).collect();
        if found.is_empty() {
            return DrillMarks::default();
        }
        let resolved = resolve_drill_symbols(board);
        let by_item = resolve_drill_symbols_by_item(board, &resolved);
        let mut groups: BTreeMap<String, Group> = BTreeMap::new();
        for entry in by_item.values().flatten() {
            groups
                .entry(entry.group_key.clone())
                .or_insert(Group {
                    count: 0,
                    not_plated: entry.not_plated,
                    diameter: entry.diameter,
                })
                .count += 1;
        }
        let mut owners = BTreeMap::new();
        let mut owned: BTreeMap<ItemId, BTreeSet<ItemId>> = BTreeMap::new();
        for (fp_id, item) in board.items() {
            if let BoardItem::Footprint(fp) = item {
                for pad in fp.pads.iter().filter(|p| by_item.contains_key(p)) {
                    owners.insert(*pad, *fp_id);
                    owned.entry(*fp_id).or_default().insert(*pad);
                }
            }
        }
        DrillMarks {
            map_ids: found.iter().map(|(id, _)| *id).collect(),
            maps: found.into_iter().map(|(_, m)| m).collect(),
            symbol_width: board.design_settings.drill_symbol_profile.symbol_width,
            by_item,
            settings: Some(board.design_settings.clone()),
            groups,
            assignments: resolved,
            owners,
            owned,
        }
    }

    /// The marks a hole carries.
    #[cfg(test)]
    pub(super) fn entries(&self, hole: &ItemId) -> &[DrillSymbolEntry] {
        self.by_item.get(hole).map_or(&[], Vec::as_slice)
    }

    /// Whether every field, bookkeeping included, matches `other`'s: what an update must leave
    /// the same as a rebuild does.
    #[cfg(test)]
    pub(super) fn same_state(&self, other: &DrillMarks) -> bool {
        self == other
            && self.map_ids == other.map_ids
            && self.settings == other.settings
            && self.groups == other.groups
            && self.assignments == other.assignments
            && self.owners == other.owners
            && self.owned == other.owned
    }

    /// How many pads carry marks.
    #[cfg(test)]
    pub(super) fn pad_hole_count(&self) -> usize {
        self.owners.len()
    }

    /// Whether the board had no drill maps, so no hole draws marks.
    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.maps.is_empty()
    }

    /// The holes whose marks differ from `other`'s: every hole when the maps or the width
    /// changed, else those whose entries did.
    fn changed(&self, other: &DrillMarks) -> BTreeSet<ItemId> {
        let keys = self.by_item.keys().chain(other.by_item.keys());
        if self.maps != other.maps || self.symbol_width != other.symbol_width {
            return keys.copied().collect();
        }
        keys.filter(|id| self.by_item.get(id) != other.by_item.get(id))
            .copied()
            .collect()
    }

    /// Brings the marks up to date with `board` after a change to `ids`, and returns the holes
    /// whose marks changed. Only the holes `ids` name (a footprint's pads, or a pad or via) are
    /// resolved again, and the holes of a group whose mark moved. A change to a drill map, the
    /// board's settings, or a board that groups holes in a way that doesn't fix their size and
    /// plating resolves every hole again.
    pub(super) fn update(&mut self, board: &Board, ids: &[ItemId]) -> BTreeSet<ItemId> {
        // A board without maps resolves nothing: only a map in `ids` can add the first.
        let maps_touched = ids.iter().any(|id| {
            self.map_ids.contains(id) || matches!(board.item(id), Some(BoardItem::DrillMap(_)))
        });
        if self.maps.is_empty() && !maps_touched {
            return BTreeSet::new();
        }
        let profile = &board.design_settings.drill_symbol_profile;
        let exact = profile.is_grouped_by(DrillGroupKey::Size)
            && profile.is_grouped_by(DrillGroupKey::Plating);
        if maps_touched || !exact || self.settings.as_ref() != Some(&board.design_settings) {
            let fresh = DrillMarks::of(board);
            let changed = self.changed(&fresh);
            *self = fresh;
            return changed;
        }

        // The holes to resolve again, with their footprints, and those that are gone.
        let mut resolve: BTreeMap<ItemId, Option<ItemId>> = BTreeMap::new();
        let mut gone: BTreeSet<ItemId> = BTreeSet::new();
        let mut orphans: Vec<ItemId> = Vec::new();
        for id in ids {
            match board.item(id) {
                Some(BoardItem::Footprint(fp)) => {
                    resolve.extend(fp.pads.iter().map(|p| (*p, Some(*id))));
                    if let Some(old) = self.owned.get(id) {
                        let now: BTreeSet<&ItemId> = fp.pads.iter().collect();
                        gone.extend(old.iter().filter(|p| !now.contains(p)).copied());
                    }
                }
                Some(BoardItem::Via(_)) => {
                    resolve.insert(*id, None);
                }
                Some(BoardItem::Pad(_)) => match self.owners.get(id) {
                    Some(fp) => {
                        resolve.insert(*id, Some(*fp));
                    }
                    None => orphans.push(*id),
                },
                _ => {
                    if self.by_item.contains_key(id) {
                        gone.insert(*id);
                    }
                    if let Some(pads) = self.owned.get(id) {
                        gone.extend(pads.iter().copied());
                    }
                }
            }
        }
        // A pad the marks don't know may be a new one, or have no hole yet.
        if !orphans.is_empty() {
            for (fp_id, item) in board.items() {
                if let BoardItem::Footprint(fp) = item {
                    for pad in fp.pads.iter().filter(|p| orphans.contains(p)) {
                        resolve.insert(*pad, Some(*fp_id));
                    }
                }
            }
        }
        for hole in &gone {
            resolve.remove(hole);
        }

        // Take the old marks out, then put the new ones in.
        let mut before: BTreeMap<ItemId, Vec<DrillSymbolEntry>> = BTreeMap::new();
        let mut groups_moved = false;
        for hole in gone.iter().chain(resolve.keys()) {
            if let Some(old) = self.by_item.remove(hole) {
                for entry in &old {
                    if let Some(group) = self.groups.get_mut(&entry.group_key) {
                        group.count -= 1;
                        if group.count == 0 {
                            self.groups.remove(&entry.group_key);
                            groups_moved = true;
                        }
                    }
                }
                before.insert(*hole, old);
            }
            if let Some(fp) = self.owners.remove(hole)
                && let Some(pads) = self.owned.get_mut(&fp)
            {
                pads.remove(hole);
                if pads.is_empty() {
                    self.owned.remove(&fp);
                }
            }
        }
        for (hole, fp_id) in &resolve {
            let fp = fp_id.and_then(|f| match board.item(&f) {
                Some(BoardItem::Footprint(fp)) => Some(fp.as_ref()),
                _ => None,
            });
            let entries = resolve_hole_entries(board, hole, fp);
            if entries.is_empty() {
                continue;
            }
            for entry in &entries {
                let group = self
                    .groups
                    .entry(entry.group_key.clone())
                    .or_insert_with(|| {
                        groups_moved = true;
                        Group {
                            count: 0,
                            not_plated: entry.not_plated,
                            diameter: entry.diameter,
                        }
                    });
                group.count += 1;
            }
            if let Some(fp) = fp_id {
                self.owners.insert(*hole, *fp);
                self.owned.entry(*fp).or_default().insert(*hole);
            }
            self.by_item.insert(*hole, entries);
        }

        // A group gained or lost moves the marks given out after it.
        let mut moved: BTreeSet<String> = BTreeSet::new();
        if groups_moved {
            let mut order: Vec<(&String, &Group)> = self.groups.iter().collect();
            order.sort_by(|a, b| {
                (a.1.not_plated, a.1.diameter, a.0).cmp(&(b.1.not_plated, b.1.diameter, b.0))
            });
            let assigned =
                assign_symbols_for_keys(order.iter().map(|(key, _)| key.as_str()), profile);
            for (key, mark) in &assigned {
                if self.assignments.get(key) != Some(mark) {
                    moved.insert(key.clone());
                }
            }
            self.assignments = assigned;
        }
        for hole in resolve.keys() {
            if let Some(entries) = self.by_item.get_mut(hole) {
                for entry in entries {
                    if let Some(mark) = self.assignments.get(&entry.group_key) {
                        entry.symbol = mark.clone();
                    }
                }
            }
        }
        let mut changed: BTreeSet<ItemId> = before
            .iter()
            .filter(|(hole, old)| self.by_item.get(hole) != Some(old))
            .map(|(hole, _)| *hole)
            .collect();
        changed.extend(
            resolve
                .keys()
                .filter(|hole| !before.contains_key(hole) && self.by_item.contains_key(hole))
                .copied(),
        );
        if !moved.is_empty() {
            // The deliberate worst case: a change to the set of hole sizes walks every hole's
            // marks, as the groups' order decides which mark each group carries.
            for (hole, entries) in &mut self.by_item {
                let mut touched = false;
                for entry in entries {
                    if moved.contains(&entry.group_key) {
                        if let Some(mark) = self.assignments.get(&entry.group_key) {
                            entry.symbol = mark.clone();
                        }
                        touched = true;
                    }
                }
                if touched {
                    changed.insert(*hole);
                }
            }
        }
        changed
    }
}

/// `drawDrillSymbol`: a pad's or via's marks on the drill symbol layer of each map, from the
/// board's resolved marks. A drag preview's moved hole draws them moved with it.
pub(super) fn draw_drill_symbols(ctx: &Context, sink: &mut Sink, hole: &ItemId) {
    let Some(entries) = ctx.drill.by_item.get(hole) else {
        return;
    };
    // The marks were resolved where the hole stands on the board.
    let (turns, moved_by) = match ctx.moved {
        Some(moved) if moved.contains_key(hole) => (ctx.turns, ctx.moved_by),
        _ => (&[][..], Vector2I::default()),
    };
    // The marks are placed in the board frame.
    let previous = sink.transform.take();
    for map in &ctx.drill.maps {
        sink.draw(RenderLayer::DrillSymbol(map.layer), |m| {
            draw_drill_marks(ctx, m, map, entries, turns, moved_by)
        });
    }
    sink.transform = previous;
}

/// `drawDrillMarks`: each entry's mark that `map` covers, moved by the map's offset and, for a
/// hole a drag preview moves, turned by `turns` and moved by `moved_by`.
fn draw_drill_marks(
    ctx: &Context,
    m: &mut Mesh,
    map: &DrillMap,
    entries: &[DrillSymbolEntry],
    turns: &[ItemTransform],
    moved_by: Vector2I,
) {
    let width = f64::from(ctx.drill.symbol_width);
    let symbol_size = map.symbol_size;
    let radius = symbol_size / 2;
    for entry in entries {
        if !map.all_spans && entry.span != map.span {
            continue;
        }
        // The mark is displaced from the hole it reports.
        let at = turns.iter().fold(entry.position, |p, t| t.point(p));
        let pos = at + map.offset + moved_by;
        let p = point(pos);
        if entry.symbol.mark_mode == DrillMarkMode::Shape {
            let shape = curated_shape(entry.symbol.shape_index);
            for part in build_marker(pos, radius, shape) {
                match part {
                    MarkerPart::Segment(a, b) => m.add_line(point(a), point(b), width),
                    MarkerPart::Polyline(points) => {
                        for pair in points.windows(2) {
                            m.add_line(point(pair[0]), point(pair[1]), width);
                        }
                    }
                    MarkerPart::Circle(r) => {
                        let r = f64::from(r);
                        m.add_stroke_ring(p, r, width, ctx.max_error);
                    }
                }
            }
        } else {
            // The hole's own diameter, not the glyph size.
            let text = if entry.symbol.mark_mode == DrillMarkMode::Letter {
                entry.symbol.letter.clone()
            } else {
                format!("{:.2}", f64::from(entry.diameter) / 1e6)
            };
            let attrs = TextAttributes {
                size: Vector2I::new(symbol_size, symbol_size),
                stroke_width: ctx.drill.symbol_width,
                h_align: HorizAlign::Center,
                v_align: VertAlign::Center,
                ..TextAttributes::default()
            };
            let text_error = ctx.max_error.saturating_mul(TEXT_ERROR_FACTOR);
            for line in font::stroke_polylines(&text, &attrs, pos, EdaAngle::ANGLE_0) {
                m.add_stroke(&line, width, text_error);
            }
        }
        if map.guide_cross {
            let reach = f64::from(symbol_size);
            m.add_line((p.0 - reach, p.1), (p.0 + reach, p.1), width);
            m.add_line((p.0, p.1 - reach), (p.0, p.1 + reach), width);
        }
        // A slot's true extent is outlined as well as marked.
        if map.outline_slots && entry.is_slot {
            let mut size = entry.size_xy;
            let mut orientation = entry.orientation;
            if size.x > size.y {
                std::mem::swap(&mut size.x, &mut size.y);
                orientation = orientation + EdaAngle(90.0);
            }
            let half = (size.y - size.x) / 2;
            let start = Vector2I::new(0, half).rotate(orientation);
            let end = Vector2I::new(0, -half).rotate(orientation);
            // `DrawSegment` with fill off strokes the oval's outline.
            let oval = transform_oval_to_polygon(pos + start, pos + end, size.x, ctx.max_error, 0);
            let ring: Vec<Point> = oval.into_iter().map(point).collect();
            m.add_polyline(&ring, true, width, ctx.max_error);
        }
    }
}
