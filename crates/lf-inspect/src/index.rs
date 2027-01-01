// Ported from KiCad: pcbnew/board.cpp (BOARD::Visit), pcbnew/footprint.cpp (FOOTPRINT::Visit, FOOTPRINT::GetBoundingBox, FOOTPRINT::GetBoundingHull, FOOTPRINT::IsOnLayer), pcbnew/collectors.cpp (GENERAL_COLLECTOR::AllBoardItems), pcbnew/pcb_drill_map.cpp (PCB_DRILL_MAP::GetBoundingBox, for the grid), pcbnew/pcb_track.cpp and pcbnew/pad.cpp (ViewBBox's drill symbols) @ 97647cd
// Deliberate differences: KiCad walks the whole board for every hit test; here an `Inspector` keeps each item's bounding box in a uniform grid, and the order `BOARD::Visit` reaches items in with `AllBoardItems`, and both are updated by the IDs a change touched. Constraints, which `AllBoardItems` doesn't scan, come last in their footprint's and the board's lists, for `find`. A footprint's bounding box includes every visible field, since the viewer's layer visibility isn't known here. Its hull is built from each child's shape points, a stroke's width added as eight points around each point and a circle as sixteen, rather than from `TransformShapeToPolygon` at `ARC_LOW_DEF`; text contributes its box. A child edit rebuilds its whole footprint, except that a footprint of 128 children or more keeps each child's shape, so an edit that only adds, removes or changes pads computes those pads and the footprint's texts (which can read a pad's net or pin) again and gathers the hull and coverage from the kept shapes, giving what a rebuild gives. Text that reads another footprint (`${REF:TOKEN}`) or the board's title block keeps its old box until it, or its footprint, changes. Groups and generators have no box of their own here: `find` takes the box around their members when it reports them. A drill map is held in the grid over its outline and its marks, and placed again when a via or a footprint changes rather than when the board's drill generation does. A view box is a via's or pad's box grown over its drill marks, without the clearance KiCad adds.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The `Inspector`: the query core's index of a board. It keeps each item's bounding box in a
//! grid, the order KiCad's collector visits items in, each footprint's hull, and the project's
//! net settings and text variables.

use std::collections::BTreeMap;

use rustc_hash::{FxHashMap, FxHashSet};

use lf_board::net_settings::{CompiledNetSettings, EffectiveClass, NetSettings};
use lf_board::threads::{map_in_blocks, sort_in_runs, threads};
use lf_board::{
    Board, BoardChild, BoardItem, Flashing, Footprint, ItemId, LayerSet, PadAttrib, PcbLayerId,
};
use lf_geom::flatten::chain_points;
use lf_geom::{IU_PER_MM, Vector2I};

use crate::frame::{Frame, ResolvedFrame};
use crate::geometry::{
    Geometry, GeometryOptions, footprint_owners, geometry_with_flashing,
    is_approximate_with_variables,
};
use crate::hit::{P, Prim, item_prims};
use crate::query::{item_net, kind_name};
use crate::select::{CoverGrid, rings_area};

/// An axis-aligned box in board units: `[x_min, y_min, x_max, y_max]`.
pub(crate) type Bbox = [f64; 4];

pub(crate) fn bbox_union(a: Option<Bbox>, b: Option<Bbox>) -> Option<Bbox> {
    match (a, b) {
        (Some(a), Some(b)) => Some([
            a[0].min(b[0]),
            a[1].min(b[1]),
            a[2].max(b[2]),
            a[3].max(b[3]),
        ]),
        (a, None) => a,
        (None, b) => b,
    }
}

pub(crate) fn bbox_around(c: P, half: f64) -> Bbox {
    [c.0 - half, c.1 - half, c.0 + half, c.1 + half]
}

pub(crate) fn bbox_contains(b: &Bbox, p: P) -> bool {
    p.0 >= b[0] && p.0 <= b[2] && p.1 >= b[1] && p.1 <= b[3]
}

pub(crate) fn bbox_intersects(a: &Bbox, b: &Bbox) -> bool {
    a[0] <= b[2] && b[0] <= a[2] && a[1] <= b[3] && b[1] <= a[3]
}

pub(crate) fn bbox_inflate(b: &Bbox, by: f64) -> Bbox {
    [b[0] - by, b[1] - by, b[2] + by, b[3] + by]
}

/// What the index knows about one item.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Entry {
    /// `GetBoundingBox()`, in board units, rounded to the nanometre.
    pub bbox: Option<Bbox>,
    /// The box the grid holds it under: for a footprint, its bounding box and its hull's.
    pub reach: Option<Bbox>,
    /// `GetLayerSet()`.
    pub layers: LayerSet,
    /// Its kind, as `find` names it.
    pub kind: &'static str,
    /// The net it carries, if it carries one.
    pub net: Option<String>,
}

/// What hit testing a footprint needs, built with its children.
#[derive(Debug, Clone)]
pub(crate) struct FootprintCache {
    /// `GetBoundingBox( false )`: without its text.
    pub bbox_no_text: Bbox,
    /// `GetBoundingHull`: a convex ring, or one or two points when it is degenerate.
    pub hull: Vec<P>,
    /// The layers its pads, zones, fields and drawings are on (`FOOTPRINT::IsOnLayer`).
    pub layers: LayerSet,
    /// Its hull's coverage samples and those its pads cover, for `CoverageRatio`.
    pub cover: CoverGrid,
    /// For a footprint of many children, their shapes, so a change to a few of them computes
    /// only those again.
    pub kept: Option<Box<KeptShapes>>,
}

/// A footprint's children's shapes, kept for a change to a few of them.
#[derive(Debug, Clone)]
pub(crate) struct KeptShapes {
    /// The footprint as its children were computed for, without its lists of children: a
    /// change to any of its own values computes every child again.
    own: Footprint,
    /// The board's `max_error` the shapes were computed with.
    max_error: i32,
    /// Each child's shape, by key.
    shapes: FxHashMap<ItemId, ChildShape>,
    /// The hull's points of every child, sorted as [`convex_hull`] sorts them, repeats kept.
    points: Vec<P>,
    /// For each coverage sample, how many pads cover it, so pads that come and go are
    /// counted in and out while the hull stays. Empty when they weren't counted.
    pad_counts: Vec<u32>,
}

/// What a footprint's child adds to the footprint's hull and coverage.
#[derive(Debug, Clone, Default)]
pub(crate) struct ChildShape {
    /// The points it adds to the hull.
    hull: Vec<P>,
    /// Its prims, when coverage reads them: a pad's, a text's and a visible field's.
    prims: Vec<Prim>,
    /// Whether it is a pad, whose prims count in the coverage samples.
    pad: bool,
}

/// From this many children on, a footprint keeps their shapes.
const KEEP_SHAPES_FROM: usize = 128;

/// A zone's shapes, flattened once: hit tests read them on every click.
#[derive(Debug, Clone)]
pub(crate) struct ZoneCache {
    /// Its outline, as `crate::hit` reads it.
    pub outline: Vec<Prim>,
    /// Each filled layer's polygons, indexed for point tests.
    pub fills: Vec<(PcbLayerId, Vec<BandedPolygon>)>,
    /// The largest filled layer's area, or `None` when no layer is filled.
    pub largest_fill_area: Option<f64>,
}

/// A polygon (closed rings, read even-odd) with its edges sorted into horizontal bands, so a
/// point test reads only the edges level with the point. Zone fills can have many thousands.
#[derive(Debug, Clone)]
pub(crate) struct BandedPolygon {
    bbox: Bbox,
    band: f64,
    bands: Vec<Vec<(P, P)>>,
}

impl BandedPolygon {
    pub fn new(rings: &[Vec<P>]) -> BandedPolygon {
        let mut edges = Vec::new();
        let mut bbox = None;
        for ring in rings.iter().filter(|r| r.len() >= 3) {
            for k in 0..ring.len() {
                edges.push((ring[k], ring[(k + 1) % ring.len()]));
                bbox = bbox_union(bbox, Some(bbox_around(ring[k], 0.0)));
            }
        }
        let Some(bbox) = bbox else {
            return BandedPolygon {
                bbox: [0.0, 0.0, -1.0, -1.0],
                band: 1.0,
                bands: Vec::new(),
            };
        };
        let count = (edges.len() / 8).clamp(1, 8192);
        let band = ((bbox[3] - bbox[1]) / count as f64).max(1.0);
        let index = |y: f64| (((y - bbox[1]) / band) as usize).min(count - 1);
        let mut bands = vec![Vec::new(); count];
        for (a, b) in edges {
            for list in &mut bands[index(a.1.min(b.1))..=index(a.1.max(b.1))] {
                list.push((a, b));
            }
        }
        BandedPolygon { bbox, band, bands }
    }

    /// Even-odd point in polygon; a point on an edge counts as inside.
    pub fn contains(&self, p: P) -> bool {
        if self.bands.is_empty() || !bbox_contains(&self.bbox, p) {
            return false;
        }
        let k = (((p.1 - self.bbox[1]) / self.band) as usize).min(self.bands.len() - 1);
        let mut odd = false;
        for &(a, b) in &self.bands[k] {
            if crate::hit::segment_distance(a, b, p) == 0.0 {
                return true;
            }
            if (a.1 > p.1) != (b.1 > p.1) {
                let x = a.0 + (p.1 - a.1) * (b.0 - a.0) / (b.1 - a.1);
                if p.0 < x {
                    odd = !odd;
                }
            }
        }
        odd
    }
}

/// A uniform grid of item boxes. An item that spans too many cells is kept in one list that
/// every query reads.
#[derive(Debug, Clone)]
struct Grid {
    cell: f64,
    cells: FxHashMap<(i32, i32), Vec<ItemId>>,
    big: FxHashSet<ItemId>,
    placed: FxHashMap<ItemId, Placement>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Placement {
    Cells([i32; 4]),
    Big,
}

/// The most cells an item may cover before it goes in the shared list.
const MAX_CELLS: i64 = 256;

impl Grid {
    fn new(cell: f64) -> Grid {
        Grid {
            cell,
            cells: FxHashMap::default(),
            big: FxHashSet::default(),
            placed: FxHashMap::default(),
        }
    }

    fn span(&self, b: &Bbox) -> [i32; 4] {
        let c = |v: f64| (v / self.cell).floor().clamp(-1e9, 1e9) as i32;
        [c(b[0]), c(b[1]), c(b[2]), c(b[3])]
    }

    fn insert(&mut self, id: ItemId, b: &Bbox) {
        let s = self.span(b);
        if self.cells_spanned(b) > MAX_CELLS {
            self.big.insert(id);
            self.placed.insert(id, Placement::Big);
            return;
        }
        for x in s[0]..=s[2] {
            for y in s[1]..=s[3] {
                self.cells.entry((x, y)).or_default().push(id);
            }
        }
        self.placed.insert(id, Placement::Cells(s));
    }

    fn remove(&mut self, id: &ItemId) {
        match self.placed.remove(id) {
            Some(Placement::Big) => {
                self.big.remove(id);
            }
            Some(Placement::Cells(s)) => {
                for x in s[0]..=s[2] {
                    for y in s[1]..=s[3] {
                        if let Some(list) = self.cells.get_mut(&(x, y)) {
                            list.retain(|i| i != id);
                            if list.is_empty() {
                                self.cells.remove(&(x, y));
                            }
                        }
                    }
                }
            }
            None => {}
        }
    }

    /// How many cells `b` spans.
    fn cells_spanned(&self, b: &Bbox) -> i64 {
        let s = self.span(b);
        (i64::from(s[2]) - i64::from(s[0]) + 1) * (i64::from(s[3]) - i64::from(s[1]) + 1)
    }

    /// Whether `b` spans more cells than a quarter of those in use.
    fn spans_most(&self, b: &Bbox) -> bool {
        self.cells_spanned(b) > (self.cells.len() / 4).max(64) as i64
    }

    /// Every item whose cell overlaps `b`, possibly more than once, in no order.
    fn query(&self, b: &Bbox, out: &mut Vec<ItemId>) {
        out.extend(self.big.iter().copied());
        let s = self.span(b);
        if self.cells_spanned(b) > self.cells.len() as i64 {
            for ((x, y), list) in &self.cells {
                if *x >= s[0] && *x <= s[2] && *y >= s[1] && *y <= s[3] {
                    out.extend(list.iter().copied());
                }
            }
            return;
        }
        for x in s[0]..=s[2] {
            for y in s[1]..=s[3] {
                if let Some(list) = self.cells.get(&(x, y)) {
                    out.extend(list.iter().copied());
                }
            }
        }
    }
}

/// The query core's view of a board: a spatial index of its items, the order KiCad's collector
/// reaches them in, the project's net settings and text variables. Build it once with
/// [`Inspector::new`] and keep it current with [`Inspector::update`] after every change.
#[derive(Debug, Clone)]
pub struct Inspector {
    nets: CompiledNetSettings,
    variables: BTreeMap<String, String>,
    /// The copper layers of the pads and vias whose copper depends on what connects to them,
    /// as the connectivity engine had them when each was last indexed.
    flashing: Flashing,
    /// Each footprint child's footprint.
    owners: FxHashMap<ItemId, ItemId>,
    /// Each footprint's children, as the index last saw them.
    children: FxHashMap<ItemId, Vec<ItemId>>,
    entries: FxHashMap<ItemId, Entry>,
    /// The drill maps among `entries`, so a footprint's move needn't search them all.
    drill_maps: FxHashSet<ItemId>,
    footprints: FxHashMap<ItemId, FootprintCache>,
    zones: FxHashMap<ItemId, ZoneCache>,
    grid: Grid,
    /// Every item in the order `BOARD::Visit` reaches it with `AllBoardItems`.
    visit: Vec<ItemId>,
    /// Each item's place in `visit`, as a number that orders them: ranks rise along `visit`
    /// with gaps between them, so an item can come or go without the others' changing.
    rank: FxHashMap<ItemId, u64>,
    /// Each group's and generator's members, as the index last saw them.
    group_members: FxHashMap<ItemId, Vec<ItemId>>,
    /// Each member's group (`GetParentGroup`), so the selection tool finds an item's group
    /// without walking the board.
    group_parent: FxHashMap<ItemId, ItemId>,
}

impl Inspector {
    /// Indexes every item on the board. Every pad and via has copper on each layer it may have
    /// it on: see [`Inspector::with_text_variables`] for the connectivity engine's answer.
    pub fn new(board: &Board, nets: NetSettings) -> Inspector {
        Inspector::with_text_variables(board, &Flashing::default(), nets, BTreeMap::new())
    }

    /// [`Inspector::new`] with the connectivity engine's copper layers of the pads and vias
    /// (`Connectivity::flashing`), which hit testing, geometry and measurements follow, and the
    /// project's text variables, which text resolves `${NAME}` against before it is measured.
    pub fn with_text_variables(
        board: &Board,
        flashing: &Flashing,
        nets: NetSettings,
        variables: BTreeMap<String, String>,
    ) -> Inspector {
        let mut inspector = Inspector {
            nets: CompiledNetSettings::new(nets),
            variables,
            flashing: flashing.clone(),
            owners: FxHashMap::default(),
            children: FxHashMap::default(),
            entries: FxHashMap::default(),
            drill_maps: FxHashSet::default(),
            footprints: FxHashMap::default(),
            zones: FxHashMap::default(),
            grid: Grid::new(IU_PER_MM),
            visit: Vec::new(),
            rank: FxHashMap::default(),
            group_members: FxHashMap::default(),
            group_parent: FxHashMap::default(),
        };
        inspector.rebuild(board);
        inspector
    }

    fn rebuild(&mut self, board: &Board) {
        self.owners = footprint_owners(board).into_iter().collect();
        self.children.clear();
        self.entries.clear();
        self.drill_maps.clear();
        self.footprints.clear();
        self.zones.clear();
        self.group_members.clear();
        self.group_parent.clear();
        self.rebuild_order(board);
        let page = page_frame(board);
        for child in &board.children {
            let BoardChild::Item(id) = child else {
                continue;
            };
            match board.item(id) {
                Some(BoardItem::Footprint(fp)) => {
                    self.compute_footprint(board, &page, id, fp, None);
                }
                Some(_) => {
                    self.compute_entry(board, &page, id, None);
                }
                None => {}
            }
        }
        // A cell about twice the mean spacing of the items, from a millimetre... to ten
        // centimetres.
        let mut extent: Option<Bbox> = None;
        let mut count = 0usize;
        for entry in self.entries.values() {
            if let Some(r) = entry.reach {
                extent = bbox_union(extent, Some(r));
                count += 1;
            }
        }
        let cell = match extent {
            Some(e) if count > 0 => {
                let area = ((e[2] - e[0]) * (e[3] - e[1])).max(1.0);
                (2.0 * (area / count as f64).sqrt()).clamp(0.05 * IU_PER_MM, 100.0 * IU_PER_MM)
            }
            _ => IU_PER_MM,
        };
        self.grid = Grid::new(cell);
        for (id, entry) in &self.entries {
            if let Some(r) = entry.reach {
                self.grid.insert(*id, &r);
            }
        }
    }

    /// Brings the index up to date with the board after the items `ids` changed: added,
    /// edited or removed. A footprint's ID covers its children; a child's ID rebuilds its
    /// footprint. `flashing` is the connectivity engine's after the change: `ids` should name
    /// the pads and vias whose copper layers it changed (`Connectivity::take_flash_changes`)
    /// as well.
    pub fn update(&mut self, board: &Board, flashing: &Flashing, ids: &[ItemId]) {
        // The pads of the footprints named whose copper layers changed are indexed again too.
        let mut changed = ids.to_vec();
        let mut seen: FxHashSet<ItemId> = FxHashSet::default();
        for id in ids {
            self.flashing.copy_from(flashing, id);
            let fp = match board.item(id) {
                Some(BoardItem::Footprint(_)) => Some(*id),
                _ => self.owners.get(id).copied(),
            };
            if let Some(fp_id) = fp
                && seen.insert(fp_id)
                && let Some(BoardItem::Footprint(fp)) = board.item(&fp_id)
            {
                for pad in &fp.pads {
                    if self.flashing.get(pad) != flashing.get(pad) {
                        self.flashing.copy_from(flashing, pad);
                        changed.push(*pad);
                    }
                }
            }
        }
        self.reindex(board, &changed);
    }

    /// Indexes the items `ids` again, as [`Inspector::update`] does, with the copper layers
    /// the index has.
    fn reindex(&mut self, board: &Board, ids: &[ItemId]) {
        let mut footprints: FxHashSet<ItemId> = FxHashSet::default();
        let mut top_level: FxHashSet<ItemId> = FxHashSet::default();
        // The footprints that keep their place but gain or lose children, each with the
        // children it had: their blocks of the visit order are put together again in place.
        // Items that come or go on their own are put in or taken out of it where they belong.
        let mut regrown: Vec<(ItemId, Vec<ItemId>)> = Vec::new();
        let mut unknown = Vec::new();
        // The children of footprints that left the board.
        let mut gone_children = Vec::new();
        for id in ids {
            let now = board.item(id);
            if matches!(now, Some(BoardItem::Footprint(_))) || self.children.contains_key(id) {
                // A footprint moved, turned or edited keeps its place in the visit order; only
                // a change to its children (checked below) or to the footprint's presence
                // reorders.
                footprints.insert(*id);
            } else if let Some(owner) = self.owners.get(id) {
                footprints.insert(*owner);
            } else if now.is_some() && !self.entries.contains_key(id) {
                unknown.push(*id);
            } else {
                top_level.insert(*id);
            }
        }
        // An item the index hasn't seen may be a footprint's new child: the board's own index
        // names the footprint that lists it.
        for id in unknown {
            match board.index().listed_by(&id).first() {
                Some(owner) => {
                    footprints.insert(*owner);
                }
                None => {
                    top_level.insert(id);
                }
            }
        }

        // A group's or generator's layers are its members' (`PCB_GROUP::GetLayerSet`), so a
        // member that changed, flipped to the other side say, changes the entries of the
        // groups that hold it, up to the top one. A footprint's own groups go with it.
        let mut holders = Vec::new();
        for id in ids.iter().chain(&footprints).chain(&top_level) {
            let mut at = *id;
            for _ in 0..MAX_GROUP_DEPTH {
                let Some(group) = self.group_parent.get(&at).copied() else {
                    break;
                };
                if !self.owners.contains_key(&group) {
                    holders.push(group);
                }
                at = group;
            }
        }
        top_level.extend(holders);

        // A drill map's shape is the board outline, so it is measured again when Edge.Cuts
        // change: when what changed was or is on Edge.Cuts. Its marks sit on the holes, so it
        // is placed again when a hole may have changed: a footprint's pads, or a via.
        let mut edges = !footprints.is_empty()
            || self.touches_edge_cuts(&footprints, &top_level)
            || top_level.iter().any(|id| {
                matches!(board.item(id), Some(BoardItem::Via(_)))
                    || self.entries.get(id).is_some_and(|e| e.kind == "via")
            });

        let page = page_frame(board);
        for fp_id in &footprints {
            if let Some(Redo {
                redo,
                went,
                came,
                kept_in_order,
            }) = self.children_to_redo(board, fp_id, ids)
                && let Some(BoardItem::Footprint(fp)) = board.item(fp_id)
            {
                let before = self.children.get(fp_id).cloned().unwrap_or_default();
                for child in &went {
                    self.owners.remove(child);
                    self.remove_entry(child);
                }
                for child in &redo {
                    self.owners.insert(*child, *fp_id);
                    self.remove_entry(child);
                }
                self.remove_entry(fp_id);
                self.compute_footprint(board, &page, fp_id, fp, Some((&redo, &went)));
                self.place(fp_id);
                for child in &redo {
                    self.place(child);
                }
                if self.rank.contains_key(fp_id)
                    && self.children.get(fp_id) != Some(&before)
                    && !self.splice_block(board, fp_id, fp, kept_in_order, &came, &went)
                {
                    regrown.push((*fp_id, before));
                }
                continue;
            }
            let before = self.children.remove(fp_id).unwrap_or_default();
            for child in &before {
                self.owners.remove(child);
                self.remove_entry(child);
            }
            self.remove_entry(fp_id);
            self.footprints.remove(fp_id);
            if let Some(BoardItem::Footprint(fp)) = board.item(fp_id) {
                for child in footprint_children(fp) {
                    self.owners.insert(child, *fp_id);
                }
                self.compute_footprint(board, &page, fp_id, fp, None);
                // A new footprint is put in the order whole, below.
                let now = self.children.get(fp_id).cloned().unwrap_or_default();
                self.place(fp_id);
                for child in &now {
                    self.place(child);
                }
                if self.rank.contains_key(fp_id) && now != before {
                    regrown.push((*fp_id, before));
                }
            } else {
                gone_children.extend(before);
            }
        }
        for id in &top_level {
            self.remove_entry(id);
            if board.item(id).is_some() {
                self.compute_entry(board, &page, id, None);
                self.place(id);
            }
        }
        edges = edges || self.touches_edge_cuts(&footprints, &top_level);
        if edges {
            let maps: Vec<ItemId> = self
                .drill_maps
                .iter()
                .filter(|id| !top_level.contains(*id))
                .copied()
                .collect();
            for id in maps {
                self.remove_entry(&id);
                self.compute_entry(board, &page, &id, None);
                self.place(&id);
            }
        }
        let in_place = regrown
            .iter()
            .all(|(fp, before)| self.regrow_block(board, fp, before));
        if !in_place || !self.follow_order(board, ids, &gone_children) {
            self.rebuild_order(board);
        }
    }

    /// The children of the footprint `fp_id` to compute again after the items `ids` changed,
    /// and those that left it, when only those need computing: the footprint keeps its
    /// children's shapes, its own values are those they were computed for, and every child
    /// that changed, came or went is a pad, whose shape reads only itself, its copper layers
    /// and the footprint's placement. `None` when the whole footprint is computed again.
    fn children_to_redo(&self, board: &Board, fp_id: &ItemId, ids: &[ItemId]) -> Option<Redo> {
        let Some(BoardItem::Footprint(fp)) = board.item(fp_id) else {
            return None;
        };
        let kept = self.footprints.get(fp_id)?.kept.as_ref()?;
        if kept.max_error != max_error(board) || !kept.own.same_apart_from_children(fp) {
            return None;
        }
        let before = self.children.get(fp_id)?;
        let now = footprint_children(fp);
        let (went, came, kept_in_order) = came_and_went(before, &now);
        let mut redo: FxHashSet<ItemId> = came.iter().copied().collect();
        // The items named that the footprint lists, or listed: looked for in the lists
        // themselves when they are few, which is cheaper than hashing every child.
        if ids.len() <= FEW {
            for id in ids {
                if (before.contains(id) || now.contains(id)) && board.item(id).is_some() {
                    redo.insert(*id);
                }
            }
        } else {
            let listed: FxHashSet<&ItemId> = before.iter().chain(&now).collect();
            for id in ids {
                if listed.contains(id) && board.item(id).is_some() {
                    redo.insert(*id);
                }
            }
        }
        let is_pad = |id: &ItemId| match board.item(id) {
            Some(item) => matches!(item, BoardItem::Pad(_)),
            None => self.entries.get(id).is_some_and(|e| e.kind == "pad"),
        };
        if !(redo.iter().all(is_pad) && went.iter().all(is_pad)) {
            return None;
        }
        // A text can read a pad (`${NET_NAME(n)}`, `${SHORT_NET_NAME(n)}`, `${PIN_NAME(n)}`),
        // so every child that shows text is laid out again with the pads: a footprint has few.
        redo.extend(now.iter().filter(|id| {
            matches!(
                board.item(id),
                Some(
                    BoardItem::Text(_)
                        | BoardItem::Field(_)
                        | BoardItem::TextBox(_)
                        | BoardItem::Table(_)
                        | BoardItem::Dimension(_)
                        | BoardItem::Barcode(_)
                )
            )
        }));
        Some(Redo {
            redo,
            went,
            came,
            kept_in_order,
        })
    }

    /// Takes the children `went` out of the visit order and puts those the footprint gained in
    /// where [`Inspector::rebuild_order`] would, when the children it kept are in the order
    /// they were, its block keeping its place. False when it can't, and the block must be put
    /// together again: the kept children were reordered, many came, or there is no room
    /// between two ranks.
    fn splice_block(
        &mut self,
        board: &Board,
        fp_id: &ItemId,
        fp: &Footprint,
        kept_in_order: bool,
        came: &[ItemId],
        went: &[ItemId],
    ) -> bool {
        if came.len() > FEW || went.len() > FEW || !kept_in_order {
            return false;
        }
        for id in went {
            if self.rank.contains_key(id) {
                let at = self.place_of(id);
                self.visit.remove(at);
                self.rank.remove(id);
            }
        }
        let block = visit_block(fp_id, fp);
        for id in came {
            if board.item(id).is_none() || self.rank.contains_key(id) {
                continue;
            }
            let Some(at) = block.iter().position(|k| k == id) else {
                return false;
            };
            let place = match block[..at]
                .iter()
                .rev()
                .find(|k| self.rank.contains_key(*k))
            {
                Some(k) => self.place_of(k) + 1,
                None => match block[at + 1..].iter().find(|k| self.rank.contains_key(*k)) {
                    Some(k) => self.place_of(k),
                    None => return false,
                },
            };
            if !self.insert_in_order(place, &[*id]) {
                return false;
            }
        }
        true
    }

    /// Puts the block of a footprint that keeps its place, whose children were `before`,
    /// together again in the visit order as [`Inspector::rebuild_order`] would: in place of
    /// its old block, ranked between that block's neighbours. False when it can't, and the
    /// order must be worked out again: the old block isn't one run of the order, an item of
    /// the new block has a place elsewhere, or there is no room between the ranks.
    fn regrow_block(&mut self, board: &Board, fp_id: &ItemId, before: &[ItemId]) -> bool {
        let Some(BoardItem::Footprint(fp)) = board.item(fp_id) else {
            return false;
        };
        let old: FxHashSet<ItemId> = before
            .iter()
            .chain(std::iter::once(fp_id))
            .filter(|k| self.rank.contains_key(*k))
            .copied()
            .collect();
        let Some(start) = old.iter().map(|k| self.place_of(k)).min() else {
            return false;
        };
        let end = start + old.len();
        if self.visit.len() < end || !self.visit[start..end].iter().all(|k| old.contains(k)) {
            return false;
        }
        let mut seen = FxHashSet::default();
        let block: Vec<ItemId> = visit_block(fp_id, fp)
            .into_iter()
            .filter(|k| board.item(k).is_some() && seen.insert(*k))
            .collect();
        if block
            .iter()
            .any(|k| self.rank.contains_key(k) && !old.contains(k))
        {
            return false;
        }
        let count = block.len() as u64 + 1;
        let low = start
            .checked_sub(1)
            .and_then(|at| self.rank.get(&self.visit[at]).copied())
            .unwrap_or(0);
        let high = match self.visit.get(end) {
            Some(k) => self.rank.get(k).copied().unwrap_or(0),
            None => low.saturating_add(RANK_GAP.saturating_mul(count)),
        };
        let step = high.saturating_sub(low) / count;
        if step == 0 {
            return false;
        }
        for k in &old {
            self.rank.remove(k);
        }
        for (n, k) in block.iter().enumerate() {
            self.rank.insert(*k, low + step * (n as u64 + 1));
        }
        self.visit.splice(start..end, block);
        true
    }

    /// Takes the items that left the board out of the visit order, and puts those that came
    /// onto it in, each where [`Inspector::rebuild_order`] would: a new top-level item before
    /// the next top-level item of its list in `children`, or at the end of its list, and a new
    /// footprint with its children. Only the items `ids` and `gone` are looked at, and the
    /// part of `children` after a new item. False when there is no room between two ranks, or
    /// more than [`MANY`] items came, and the order must be worked out again.
    fn follow_order(&mut self, board: &Board, ids: &[ItemId], gone: &[ItemId]) -> bool {
        // Each once: `ids` may name an item more than once (the changes made while the index
        // was building pile up), and a footprint's child may be in both lists.
        let mut seen = FxHashSet::default();
        let leaving: Vec<ItemId> = ids
            .iter()
            .chain(gone)
            .filter(|id| {
                board.item(id).is_none() && self.rank.contains_key(*id) && seen.insert(**id)
            })
            .copied()
            .collect();
        if leaving.len() <= FEW {
            for id in &leaving {
                let at = self.place_of(id);
                if self.visit.get(at) != Some(id) {
                    return false;
                }
                self.visit.remove(at);
            }
        } else {
            let leaving: FxHashSet<ItemId> = leaving.iter().copied().collect();
            self.visit.retain(|id| !leaving.contains(id));
        }
        for id in &leaving {
            self.rank.remove(id);
        }

        let came: Vec<&ItemId> = ids
            .iter()
            .filter(|id| {
                board.item(id).is_some()
                    && !self.rank.contains_key(*id)
                    && board.index().listed_by(id).is_empty()
            })
            .collect();
        // Each one is looked for in `children`, and moves the order after it where it goes in:
        // for many, working the order out again is cheaper.
        if came.len() > MANY {
            return false;
        }
        let mut arriving: Vec<(usize, ItemId)> = came
            .into_iter()
            .filter_map(|id| board.child_position(id).map(|at| (at, *id)))
            .collect();
        arriving.sort_unstable();
        arriving.dedup();
        for (at, id) in arriving {
            let list = self.list_of(board, &id);
            let block: Vec<ItemId> = match board.item(&id) {
                Some(BoardItem::Footprint(fp)) => {
                    let mut seen = FxHashSet::default();
                    visit_block(&id, fp)
                        .into_iter()
                        .filter(|k| {
                            board.item(k).is_some() && !self.rank.contains_key(k) && seen.insert(*k)
                        })
                        .collect()
                }
                _ => vec![id],
            };
            // The next top-level item of the same list that the order has already.
            let next = board.children[at + 1..].iter().find_map(|c| match c {
                BoardChild::Item(k)
                    if self.rank.contains_key(k) && self.list_of(board, k) == list =>
                {
                    Some(*k)
                }
                _ => None,
            });
            let place = match next {
                Some(k) => match board.item(&k) {
                    Some(BoardItem::Footprint(fp)) => visit_block(&k, fp)
                        .iter()
                        .filter(|c| self.rank.contains_key(*c))
                        .map(|c| self.place_of(c))
                        .min()
                        .unwrap_or_else(|| self.place_of(&k)),
                    _ => self.place_of(&k),
                },
                None => self
                    .visit
                    .partition_point(|k| self.list_of(board, k) <= list),
            };
            if !self.insert_in_order(place, &block) {
                return false;
            }
        }
        true
    }

    /// Where `id`, which the order has, sits in `visit`.
    fn place_of(&self, id: &ItemId) -> usize {
        let rank = self.rank.get(id).copied().unwrap_or(0);
        self.visit
            .partition_point(|k| self.rank.get(k).copied().unwrap_or(0) < rank)
    }

    /// Which of `BOARD::Visit`'s lists an item of the order falls in: 0 for a footprint and
    /// its children, then the board's drawings, tracks, groups, zones, points, generators and
    /// constraints, as [`Inspector::rebuild_order`] lists them.
    fn list_of(&self, board: &Board, id: &ItemId) -> u8 {
        if self.owners.contains_key(id) {
            return 0;
        }
        match board.item(id) {
            Some(BoardItem::Footprint(_)) | None => 0,
            Some(BoardItem::Track(_) | BoardItem::Arc(_) | BoardItem::Via(_)) => 2,
            Some(BoardItem::Group(_)) => 3,
            Some(BoardItem::Zone(_)) => 4,
            Some(BoardItem::Point(_)) => 5,
            Some(BoardItem::Generator(_)) => 6,
            Some(BoardItem::Constraint(_)) => 7,
            Some(_) => 1,
        }
    }

    /// Puts `block` into `visit` at `place`, ranked between its neighbours. False when there
    /// is no room between their ranks.
    fn insert_in_order(&mut self, place: usize, block: &[ItemId]) -> bool {
        if block.is_empty() {
            return true;
        }
        let count = block.len() as u64 + 1;
        let low = place
            .checked_sub(1)
            .and_then(|at| self.rank.get(&self.visit[at]).copied())
            .unwrap_or(0);
        let high = match self.visit.get(place) {
            Some(k) => self.rank.get(k).copied().unwrap_or(0),
            None => low.saturating_add(RANK_GAP.saturating_mul(count)),
        };
        let step = high.saturating_sub(low) / count;
        if step == 0 {
            return false;
        }
        for (n, id) in block.iter().enumerate() {
            self.rank.insert(*id, low + step * (n as u64 + 1));
        }
        self.visit.splice(place..place, block.iter().copied());
        true
    }

    /// Whether any of `top_level`, or any child of `footprints`, is in the index on Edge.Cuts.
    fn touches_edge_cuts(
        &self,
        footprints: &FxHashSet<ItemId>,
        top_level: &FxHashSet<ItemId>,
    ) -> bool {
        let on_edge = |id: &ItemId| {
            self.entries
                .get(id)
                .is_some_and(|e| e.layers.contains(PcbLayerId::EDGE_CUTS))
        };
        top_level.iter().any(on_edge)
            || footprints
                .iter()
                .filter_map(|fp| self.children.get(fp))
                .any(|children| children.iter().any(on_edge))
    }

    /// What differs between this index and `other`, one line each: its entries, footprint and
    /// zone shapes, grid, visit order, owners and groups. Ranks, which only order the visit,
    /// the shapes a footprint keeps for its next change and, when the grids' cells differ in
    /// size, where in the grid each item is are left out. Tests compare an
    /// index kept up to date with a fresh one with it.
    #[doc(hidden)]
    pub fn differences(&self, other: &Inspector) -> Vec<String> {
        fn sorted<K: Ord + Copy, V>(map: &FxHashMap<K, V>) -> Vec<(K, &V)> {
            let mut v: Vec<(K, &V)> = map.iter().map(|(k, v)| (*k, v)).collect();
            v.sort_by_key(|(k, _)| *k);
            v
        }
        fn diff<K: Ord + Copy + std::hash::Hash + std::fmt::Debug, V>(
            out: &mut Vec<String>,
            what: &str,
            a: &FxHashMap<K, V>,
            b: &FxHashMap<K, V>,
            same: impl Fn(&V, &V) -> bool,
        ) {
            for (k, v) in sorted(a) {
                match b.get(&k) {
                    None => out.push(format!("{what} {k:?}: only in this one")),
                    Some(w) if !same(v, w) => out.push(format!("{what} {k:?}: differs")),
                    _ => {}
                }
            }
            for (k, _) in sorted(b) {
                if !a.contains_key(&k) {
                    out.push(format!("{what} {k:?}: only in the other"));
                }
            }
        }
        let mut out = Vec::new();
        if self.flashing != other.flashing {
            out.push("flashing differs".into());
        }
        diff(&mut out, "owner", &self.owners, &other.owners, |a, b| {
            a == b
        });
        diff(
            &mut out,
            "children",
            &self.children,
            &other.children,
            |a, b| a == b,
        );
        diff(&mut out, "entry", &self.entries, &other.entries, |a, b| {
            a == b
        });
        let fp_same = |a: &FootprintCache, b: &FootprintCache| {
            a.bbox_no_text == b.bbox_no_text
                && a.hull == b.hull
                && a.layers == b.layers
                && a.cover == b.cover
        };
        diff(
            &mut out,
            "footprint",
            &self.footprints,
            &other.footprints,
            fp_same,
        );
        let zone_same = |a: &ZoneCache, b: &ZoneCache| format!("{a:?}") == format!("{b:?}");
        diff(&mut out, "zone", &self.zones, &other.zones, zone_same);
        let mut drill: Vec<_> = self.drill_maps.iter().collect();
        let mut other_drill: Vec<_> = other.drill_maps.iter().collect();
        drill.sort();
        other_drill.sort();
        if drill != other_drill {
            out.push("drill maps differ".into());
        }
        // The grid's cell size is chosen when an index is built, so one kept up to date can
        // have another; it holds the same items, each under its entry's reach.
        diff(
            &mut out,
            "placed",
            &self.grid.placed,
            &other.grid.placed,
            |_, _| true,
        );
        if self.grid.cell == other.grid.cell {
            diff(
                &mut out,
                "placed",
                &self.grid.placed,
                &other.grid.placed,
                |a, b| a == b,
            );
            let cells = |g: &Grid| {
                let mut v: Vec<((i32, i32), Vec<ItemId>)> = g
                    .cells
                    .iter()
                    .map(|(k, l)| {
                        let mut l = l.clone();
                        l.sort();
                        (*k, l)
                    })
                    .collect();
                v.sort();
                v
            };
            if cells(&self.grid) != cells(&other.grid) {
                out.push("grid cells differ".into());
            }
        }
        if self.visit != other.visit {
            out.push("visit order differs".into());
        }
        let ranked = |i: &Inspector| {
            i.visit.iter().all(|k| i.rank.contains_key(k))
                && i.rank.len() == i.visit.len()
                && i.visit.windows(2).all(|w| i.rank[&w[0]] < i.rank[&w[1]])
        };
        if !ranked(self) {
            out.push("ranks don't follow the visit order".into());
        }
        diff(
            &mut out,
            "group members",
            &self.group_members,
            &other.group_members,
            |a, b| a == b,
        );
        diff(
            &mut out,
            "group parent",
            &self.group_parent,
            &other.group_parent,
            |a, b| a == b,
        );
        out
    }

    /// Replaces the project's net settings.
    pub fn set_net_settings(&mut self, nets: NetSettings) {
        self.nets = CompiledNetSettings::new(nets);
    }

    /// The project's net settings.
    pub fn net_settings(&self) -> &NetSettings {
        self.nets.settings()
    }

    /// The project's net settings, with their patterns compiled.
    pub fn compiled_net_settings(&self) -> &CompiledNetSettings {
        &self.nets
    }

    /// `GetEffectiveNetClass` for a net, with the patterns compiled once.
    pub fn effective_class(&self, net: &str) -> EffectiveClass {
        self.nets.effective_class(net)
    }

    /// The names of a net's classes: its effective class's constituents.
    pub fn net_classes(&self, net: &str) -> Vec<String> {
        self.nets.effective_class(net).constituents
    }

    /// Replaces the project's text variables and measures the board's text again with them.
    /// Only the items whose shape is measured from text (texts, fields and dimensions) are
    /// measured again, with their footprints; the rest of the index and the net settings stay.
    pub fn set_text_variables(&mut self, board: &Board, variables: BTreeMap<String, String>) {
        if variables != self.variables {
            self.remeasure_text(board, variables);
        }
    }

    /// [`Inspector::set_text_variables`], measuring the text again even when the variables are
    /// the same, as after a change to the board's properties, which text reads too.
    pub fn remeasure_text(&mut self, board: &Board, variables: BTreeMap<String, String>) {
        self.variables = variables;
        let ids: Vec<ItemId> = self
            .entries
            .iter()
            .filter(|(_, e)| matches!(e.kind, "text" | "field" | "dimension"))
            .map(|(id, _)| *id)
            .collect();
        self.reindex(board, &ids);
    }

    /// The project's text variables.
    pub fn text_variables(&self) -> &BTreeMap<String, String> {
        &self.variables
    }

    /// The items whose reach (their box, a footprint's hull and anchor too) comes within
    /// `radius_iu` of `at`, in the order KiCad visits the board: the candidates for a snap,
    /// which then keeps the ones with an anchor close enough.
    pub fn near(&self, at: Vector2I, radius_iu: i32) -> Vec<ItemId> {
        let p = (f64::from(at.x), f64::from(at.y));
        self.candidates(&bbox_around(p, f64::from(radius_iu.max(0))))
    }

    /// `GetBoundingBox()` of a top-level item as `board` has it now, worked out afresh rather
    /// than read from the index, so it holds in the middle of a batch whose steps the index
    /// hasn't followed: `[x_min, y_min, x_max, y_max]` in board units. A footprint's box holds
    /// its visible text, as [`Inspector`]'s does. A group's box is its members', grown by
    /// 0.25 mm (`PCB_GROUP::GetBoundingBox`); a generator and a constraint have none. A
    /// footprint's child has its place on the board.
    pub fn fresh_bounding_box(&self, board: &Board, id: &ItemId) -> Option<[f64; 4]> {
        let mut scratch = self.scratch();
        let page = page_frame(board);
        let mut seen = FxHashSet::default();
        scratch.fresh_box(board, &page, id, &mut seen)
    }

    /// An empty index sharing this one's settings, to work boxes out in.
    fn scratch(&self) -> Inspector {
        Inspector {
            nets: CompiledNetSettings::default(),
            variables: self.variables.clone(),
            flashing: self.flashing.clone(),
            owners: FxHashMap::default(),
            children: FxHashMap::default(),
            entries: FxHashMap::default(),
            drill_maps: FxHashSet::default(),
            footprints: FxHashMap::default(),
            zones: FxHashMap::default(),
            grid: Grid::new(IU_PER_MM),
            visit: Vec::new(),
            rank: FxHashMap::default(),
            group_members: FxHashMap::default(),
            group_parent: FxHashMap::default(),
        }
    }

    fn fresh_box(
        &mut self,
        board: &Board,
        page: &ResolvedFrame,
        id: &ItemId,
        seen: &mut FxHashSet<ItemId>,
    ) -> Option<Bbox> {
        if !seen.insert(*id) {
            return None;
        }
        match board.item(id)? {
            BoardItem::Group(g) => {
                let mut bbox = None;
                for member in &g.members {
                    bbox = bbox_union(bbox, self.fresh_box(board, page, member, seen));
                }
                bbox.map(|b| bbox_inflate(&b, 0.25 * IU_PER_MM))
            }
            BoardItem::Generator(_) | BoardItem::Constraint(_) => None,
            BoardItem::Footprint(fp) => {
                self.compute_footprint(board, page, id, fp, None);
                self.entries.get(id)?.bbox
            }
            _ => {
                // A footprint's child is laid out by its footprint.
                let owner = board.index().listed_by(id).first().copied();
                self.compute_entry(board, page, id, owner.as_ref());
                self.entries.get(id)?.bbox
            }
        }
    }

    /// The footprint that owns an item, if one does.
    pub fn owner(&self, id: &ItemId) -> Option<&ItemId> {
        self.owners.get(id)
    }

    /// The copper layers of the pads and vias, as the index has them.
    pub fn flashing(&self) -> &Flashing {
        &self.flashing
    }

    /// `layers` less the copper layers `id` has no copper on, when it is a plated pad or a via:
    /// where `GetEffectiveShape` asks `FlashLayer`. Any other pad keeps its shape on every
    /// layer it is on.
    pub(crate) fn with_copper(&self, board: &Board, id: &ItemId, layers: LayerSet) -> LayerSet {
        let keep = |has_copper: &dyn Fn(PcbLayerId) -> bool| {
            let mut out = LayerSet(layers.0 & !LayerSet::all_cu_mask().0);
            for layer in LayerSet(layers.0 & LayerSet::all_cu_mask().0).seq() {
                if has_copper(layer) {
                    out.set(layer);
                }
            }
            out
        };
        match board.item(id) {
            Some(BoardItem::Pad(pad)) if pad.attribute() == PadAttrib::Pth => {
                let t = self.owner(id).and_then(|o| match board.item(o) {
                    Some(BoardItem::Footprint(fp)) => Some(&fp.transform),
                    _ => None,
                });
                keep(&self.flashing.pad_copper(id, pad, t))
            }
            Some(BoardItem::Via(via)) => keep(&self.flashing.via_copper(id, via)),
            _ => layers,
        }
    }

    /// [`crate::item_geometry`], with the owner from the index and the project's text
    /// variables.
    pub fn geometry(
        &self,
        board: &Board,
        id: &ItemId,
        frame: &ResolvedFrame,
        opts: &GeometryOptions,
    ) -> Option<Geometry> {
        geometry_with_flashing(
            board,
            id,
            self.owner(id),
            frame,
            opts,
            &self.variables,
            &self.flashing,
        )
    }

    /// [`crate::is_approximate`], with the owner from the index and the project's text
    /// variables.
    pub fn is_approximate(&self, board: &Board, id: &ItemId) -> bool {
        is_approximate_with_variables(board, id, self.owner(id), &self.variables)
    }

    pub(crate) fn entry(&self, id: &ItemId) -> Option<&Entry> {
        self.entries.get(id)
    }

    /// The drill-symbol part of `PCB_TRACK::ViewBBox` and `PAD::ViewBBox`: a via's or a
    /// drilled pad's box, `[x_min, y_min, x_max, y_max]` in board units, grown over the marks
    /// every drill map draws for it (`ExpandBoundingBoxForDrillSymbols`), so they aren't culled
    /// where they are drawn. Any other item's box is its own. The clearance KiCad adds is left
    /// out: this index has no view to cull with it.
    pub fn view_bbox(&self, board: &Board, id: &ItemId) -> Option<[f64; 4]> {
        let bbox = self.entries.get(id)?.bbox?;
        let has_hole = match board.item(id)? {
            BoardItem::Via(_) => true,
            BoardItem::Pad(pad) => {
                let drill = pad.padstack.drill.size;
                drill.x > 0 && drill.y > 0
            }
            _ => false,
        };
        if !has_hole {
            return Some(bbox);
        }
        let b = board.expand_bounding_box_for_drill_symbols(bbox.map(|v| v as i32));
        Some(b.map(f64::from))
    }

    pub(crate) fn footprint_cache(&self, id: &ItemId) -> Option<&FootprintCache> {
        self.footprints.get(id)
    }

    pub(crate) fn visit_order(&self) -> &[ItemId] {
        &self.visit
    }

    /// The items whose box may overlap `b`, each once, in visit order.
    pub(crate) fn candidates(&self, b: &Bbox) -> Vec<ItemId> {
        let overlaps = |id: &ItemId| {
            self.entries
                .get(id)
                .and_then(|e| e.reach)
                .is_some_and(|r| bbox_intersects(&r, b))
        };
        // Over much of the board, one pass in order beats gathering and sorting.
        if self.grid.spans_most(b) {
            return self
                .visit
                .iter()
                .filter(|id| overlaps(id))
                .copied()
                .collect();
        }
        let mut found = Vec::new();
        self.grid.query(b, &mut found);
        let mut ranked: Vec<(u64, ItemId)> = found
            .into_iter()
            .filter(overlaps)
            .filter_map(|id| self.rank.get(&id).map(|r| (*r, id)))
            .collect();
        ranked.sort_unstable_by_key(|(r, _)| *r);
        ranked.dedup_by_key(|(r, _)| *r);
        ranked.into_iter().map(|(_, id)| id).collect()
    }

    fn remove_entry(&mut self, id: &ItemId) {
        self.entries.remove(id);
        self.drill_maps.remove(id);
        for member in self.group_members.remove(id).unwrap_or_default() {
            if self.group_parent.get(&member) == Some(id) {
                self.group_parent.remove(&member);
            }
        }
        self.zones.remove(id);
        self.grid.remove(id);
    }

    /// A footprint's children, as the index has them.
    pub(crate) fn children_of(&self, id: &ItemId) -> &[ItemId] {
        self.children.get(id).map_or(&[], Vec::as_slice)
    }

    /// A group's or a generator's members, as the index has them.
    pub(crate) fn members_of(&self, id: &ItemId) -> &[ItemId] {
        self.group_members.get(id).map_or(&[], Vec::as_slice)
    }

    /// Every group and generator with its members, in no order.
    pub(crate) fn all_members(&self) -> impl Iterator<Item = (&ItemId, &Vec<ItemId>)> {
        self.group_members.iter()
    }

    /// An item's place in the order KiCad visits the board.
    pub(crate) fn rank_of(&self, id: &ItemId) -> u64 {
        self.rank.get(id).copied().unwrap_or(u64::MAX)
    }

    /// The group or generator an item is a member of.
    pub(crate) fn group_of(&self, id: &ItemId) -> Option<&ItemId> {
        self.group_parent.get(id)
    }

    fn place(&mut self, id: &ItemId) {
        if let Some(r) = self.entries.get(id).and_then(|e| e.reach) {
            self.grid.insert(*id, &r);
        }
    }

    /// An item's shape, as hit testing and `find` read it.
    pub(crate) fn zone_cache(&self, id: &ItemId) -> Option<&ZoneCache> {
        self.zones.get(id)
    }

    pub(crate) fn prims(&self, board: &Board, id: &ItemId) -> Vec<Prim> {
        if let Some(cache) = self.zones.get(id) {
            return cache.outline.clone();
        }
        if let Some(cache) = self.footprints.get(id) {
            return vec![Prim::Fill {
                rings: vec![cache.hull.clone()],
                half: 0.0,
            }];
        }
        item_prims(
            board,
            id,
            self.owner(id),
            &page_frame(board),
            &self.variables,
        )
    }

    /// Computes a top-level item's entry, or a footprint child's (`owner`); returns its
    /// shape.
    fn compute_entry(
        &mut self,
        board: &Board,
        page: &ResolvedFrame,
        id: &ItemId,
        owner: Option<&ItemId>,
    ) -> Vec<Prim> {
        let prims = entry_prims(board, page, &self.variables, id, owner);
        self.compute_entry_from(board, id, owner, prims)
    }

    /// [`Inspector::compute_entry`] with the item's prims, as [`entry_prims`] gives them.
    fn compute_entry_from(
        &mut self,
        board: &Board,
        id: &ItemId,
        owner: Option<&ItemId>,
        prims: Vec<Prim>,
    ) -> Vec<Prim> {
        let max_error = max_error(board);
        let members = match board.item(id) {
            Some(BoardItem::Group(g)) => Some(&g.members),
            Some(BoardItem::Generator(g)) => Some(&g.members),
            _ => None,
        };
        if let Some(members) = members {
            for m in members {
                self.group_parent.insert(*m, *id);
            }
            self.group_members.insert(*id, members.clone());
        }
        let mut bbox = None;
        for prim in &prims {
            bbox = bbox_union(bbox, prim.bbox(max_error));
        }
        if let Some(BoardItem::Dimension(dim)) = board.item(id) {
            let t = owner.and_then(|o| match board.item(o) {
                Some(BoardItem::Footprint(fp)) => Some(&fp.transform),
                _ => None,
            });
            for p in [dim.board_start(t), dim.board_end(t)] {
                bbox = bbox_union(
                    bbox,
                    Some(bbox_around((f64::from(p.x), f64::from(p.y)), 0.0)),
                );
            }
        }
        if let Some(BoardItem::Zone(zone)) = board.item(id) {
            // The largest filled layer's area, which `GetCoverageArea` ranks a zone by.
            let mut largest_fill_area: Option<f64> = None;
            let fills = zone
                .filled
                .iter()
                .map(|(layer, set)| {
                    let mut area = 0.0;
                    let polys = set
                        .polys
                        .iter()
                        .map(|poly| {
                            let rings: Vec<Vec<P>> =
                                poly.iter().map(|c| chain_points(c, max_error)).collect();
                            area += rings_area(&rings);
                            BandedPolygon::new(&rings)
                        })
                        .collect();
                    if !set.polys.is_empty() {
                        largest_fill_area = Some(largest_fill_area.map_or(area, |a| a.max(area)));
                    }
                    (*layer, polys)
                })
                .collect();
            self.zones.insert(
                *id,
                ZoneCache {
                    outline: prims.clone(),
                    fills,
                    largest_fill_area,
                },
            );
        }
        let bbox = bbox.map(round_out);
        // `PCB_DRILL_MAP::GetBoundingBox`: a map answers for its marks too, which sit at every
        // hole displaced by its offset, so the grid holds it over them as well as its outline.
        let reach = match board.item(id) {
            Some(BoardItem::DrillMap(map)) => bbox_union(bbox, drill_map_marks_box(board, map)),
            _ => bbox,
        };
        if matches!(board.item(id), Some(BoardItem::DrillMap(_))) {
            self.drill_maps.insert(*id);
        }
        self.entries.insert(
            *id,
            Entry {
                bbox,
                reach,
                layers: board.item_layer_set(id),
                kind: board.item(id).map_or("", kind_name),
                net: board.item(id).and_then(item_net).map(str::to_string),
            },
        );
        prims
    }

    /// Computes a footprint's children, then the footprint: `GetBoundingBox`,
    /// `GetBoundingBox( false )` and `GetBoundingHull`. With `redo`, only those children are
    /// computed again, when the footprint keeps its children's shapes; the others' shapes and
    /// entries are the ones kept. The caller makes sure only those changed.
    fn compute_footprint(
        &mut self,
        board: &Board,
        page: &ResolvedFrame,
        fp_id: &ItemId,
        fp: &Footprint,
        redo: Option<(&FxHashSet<ItemId>, &[ItemId])>,
    ) {
        let max_error = max_error(board);
        let anchor = (f64::from(fp.position().x), f64::from(fp.position().y));
        // `bbox.Inflate( pcbIUScale.mmToIU( 0.25 ) )`: a minimum size.
        let mut bbox = Some(bbox_around(anchor, 0.25 * IU_PER_MM));
        let mut no_text = bbox;
        let mut texts: Option<Bbox> = None;
        let mut layers = LayerSet::new();
        let children = footprint_children(fp);

        // Each child's shape: what it adds to the hull, and the prims coverage reads. With
        // shapes kept, only the children to redo and those that came are computed, and the
        // hull's points follow: those of the children that went or are redone come out.
        let mut kept = match redo {
            Some(_) => self.footprints.get_mut(fp_id).and_then(|c| c.kept.take()),
            None => None,
        };
        let mut computed: FxHashMap<ItemId, ChildShape> = FxHashMap::default();
        let mut points: Vec<P> = Vec::new();
        // The prims of the pads that went or are redone, and the pads that came or are.
        let mut gone_pads: Vec<Prim> = Vec::new();
        let mut came_pads: Vec<ItemId> = Vec::new();
        match (&mut kept, redo) {
            (Some(kept), Some((redo, went))) => {
                let mut gone: Vec<P> = Vec::new();
                let mut came: Vec<P> = Vec::new();
                // The shapes of the children that went or are redone come out, and those of
                // the children without one are computed. Should the shapes then not be one for
                // each child, as when a child is listed twice, those of children no longer
                // listed come out too.
                let mut take_out = |shape: &mut ChildShape| {
                    gone.extend(&shape.hull);
                    if shape.pad {
                        gone_pads.append(&mut shape.prims);
                    }
                };
                for id in went.iter().chain(redo) {
                    if let Some(mut shape) = kept.shapes.remove(id) {
                        take_out(&mut shape);
                    }
                }
                for id in &children {
                    if !kept.shapes.contains_key(id) {
                        let shape = self.child_shape(board, page, fp_id, fp, id, max_error);
                        came.extend(&shape.hull);
                        if shape.pad {
                            came_pads.push(*id);
                        }
                        kept.shapes.insert(*id, shape);
                    }
                }
                if kept.shapes.len() != children.len() {
                    let listed: FxHashSet<&ItemId> = children.iter().collect();
                    kept.shapes.retain(|id, shape| {
                        let stays = listed.contains(id);
                        if !stays {
                            take_out(shape);
                        }
                        stays
                    });
                }
                let old = std::mem::take(&mut kept.points);
                kept.points = merge_sorted(
                    without_sorted(old, sorted_points(gone)),
                    sorted_points(came),
                );
            }
            _ => {
                kept = None;
                computed.reserve(children.len());
                // The children's prims and hull points, the bulk of the work, on as many
                // threads as a footprint this large is worth; their entries in order after.
                let variables = &self.variables;
                let made = map_in_blocks(threads(), children.len(), SHARED_BLOCK, |k| {
                    let id = &children[k];
                    let prims = entry_prims(board, page, variables, id, Some(fp_id));
                    let hull = child_hull(board, fp, id, &prims, max_error);
                    (prims, hull)
                });
                for (id, (prims, hull)) in children.iter().zip(made) {
                    let shape = self.child_shape_from(board, fp_id, id, prims, hull);
                    computed.insert(*id, shape);
                }
                // The drawings', pads' and zones' points; sorted, their order doesn't count.
                // Points that sort equal are the same bit for bit, so sorting them in runs on
                // several threads gives what one thread gives.
                points = fp
                    .drawings
                    .iter()
                    .chain(&fp.pads)
                    .chain(&fp.zones)
                    .filter_map(|id| computed.get(id))
                    .flat_map(|shape| shape.hull.iter().copied())
                    .collect();
                sort_in_runs(threads(), SORTED_RUN, &mut points, point_order);
            }
        }
        let mut pad_counts = kept
            .as_mut()
            .map(|k| std::mem::take(&mut k.pad_counts))
            .unwrap_or_default();
        let shapes = kept.as_ref().map_or(&computed, |k| &k.shapes);
        let empty = ChildShape::default();
        let shape = |id: &ItemId| shapes.get(id).unwrap_or(&empty);
        // Each child's entry, just computed or kept, holds its layer set.
        let layer_set = |id: &ItemId| {
            self.entries
                .get(id)
                .map_or_else(|| board.item_layer_set(id), |e| e.layers)
        };

        // Its texts, for `CoverageRatio`.
        let mut text_prims: Vec<Prim> = Vec::new();
        for id in &fp.drawings {
            let Some(item) = board.item(id) else {
                continue;
            };
            layers.0 |= layer_set(id).0;
            let item_box = self.entries.get(id).and_then(|e| e.bbox);
            if matches!(item, BoardItem::Text(_) | BoardItem::TextBox(_)) {
                text_prims.extend(shape(id).prims.iter().cloned());
            }
            match item {
                // The reference image's box only counts in the footprint editor.
                BoardItem::ReferenceImage(_) => continue,
                BoardItem::Text(_) => texts = bbox_union(texts, item_box),
                BoardItem::Dimension(_) => bbox = bbox_union(bbox, item_box),
                _ => {
                    bbox = bbox_union(bbox, item_box);
                    let annotation = matches!(
                        layer_set(id).seq().first(),
                        Some(&PcbLayerId::CMTS_USER)
                            | Some(&PcbLayerId::DWGS_USER)
                            | Some(&PcbLayerId::ECO1_USER)
                            | Some(&PcbLayerId::ECO2_USER)
                    );
                    if !annotation {
                        no_text = bbox_union(no_text, item_box);
                    }
                }
            }
        }
        let mut pad_prims: Vec<&Prim> = Vec::new();
        // Pads are counted in the coverage samples by their shapes, so each of the footprint's
        // pads must have its own: no key listed twice, and no other child a pad.
        let mut listed_pads = 0;
        for id in &fp.pads {
            layers.0 |= layer_set(id).0;
            let item_box = self.entries.get(id).and_then(|e| e.bbox);
            bbox = bbox_union(bbox, item_box);
            no_text = bbox_union(no_text, item_box);
            let shape = shape(id);
            pad_prims.extend(&shape.prims);
            listed_pads += usize::from(shape.pad);
        }
        let countable = listed_pads == fp.pads.len()
            && shapes.values().filter(|s| s.pad).count() == fp.pads.len();
        for id in &fp.zones {
            layers.0 |= layer_set(id).0;
            let item_box = self.entries.get(id).and_then(|e| e.bbox);
            bbox = bbox_union(bbox, item_box);
            no_text = bbox_union(no_text, item_box);
        }
        for id in &fp.points {
            let item_box = self.entries.get(id).and_then(|e| e.bbox);
            bbox = bbox_union(bbox, item_box);
            no_text = bbox_union(no_text, item_box);
        }
        for id in &fp.fields {
            layers.0 |= layer_set(id).0;
            if let Some(BoardItem::Field(field)) = board.item(id)
                && field.text.text.visible
            {
                texts = bbox_union(texts, self.entries.get(id).and_then(|e| e.bbox));
                text_prims.extend(shape(id).prims.iter().cloned());
            }
        }
        bbox = bbox_union(bbox, texts);
        if fp.drawings.is_empty() && fp.pads.is_empty() && fp.zones.is_empty() {
            no_text = bbox_union(no_text, texts);
        }

        // `GetBoundingHull`: with fewer than three points, a 2 mm square around the anchor.
        let hull_points = kept.as_ref().map_or(&points, |k| &k.points);
        let hull = if hull_points.len() < 3 {
            convex_hull(vec![
                (anchor.0 - IU_PER_MM, anchor.1 - IU_PER_MM),
                (anchor.0 + IU_PER_MM, anchor.1 - IU_PER_MM),
                (anchor.0 + IU_PER_MM, anchor.1 + IU_PER_MM),
                (anchor.0 - IU_PER_MM, anchor.1 + IU_PER_MM),
            ])
        } else {
            hull_of_sorted(hull_points)
        };
        let mut hull_box = None;
        for p in &hull {
            hull_box = bbox_union(hull_box, Some(bbox_around(*p, 0.0)));
        }
        let bbox = bbox.map(round_out);
        let no_text = no_text.map(round_out).unwrap_or(bbox_around(anchor, 0.0));
        // With the hull as it was, the pads that came and went are counted in and out of the
        // samples; otherwise, for a footprint that keeps its children's shapes, every pad is
        // counted again.
        let keeps = kept.is_some() || children.len() >= KEEP_SHAPES_FROM;
        let old_cover = self
            .footprints
            .get(fp_id)
            .filter(|c| same_points(&c.hull, &hull))
            .map(|c| &c.cover);
        let cover = match old_cover {
            Some(old) if kept.is_some() && countable && !pad_counts.is_empty() => {
                for prim in &gone_pads {
                    old.count(&mut pad_counts, prim, false, max_error);
                }
                for prim in came_pads.iter().flat_map(|id| &shape(id).prims) {
                    old.count(&mut pad_counts, prim, true, max_error);
                }
                old.with_counts(&pad_counts, text_prims)
            }
            _ if keeps && countable => {
                let (cover, counts) =
                    CoverGrid::new_counted(&hull, pad_prims, text_prims, max_error);
                pad_counts = counts;
                cover
            }
            _ => {
                pad_counts = Vec::new();
                CoverGrid::new(&hull, pad_prims, text_prims, max_error)
            }
        };
        // A large footprint keeps its children's shapes, so a change to a few of them needn't
        // compute the others again.
        let kept = match kept {
            Some(mut kept) => {
                kept.pad_counts = pad_counts;
                Some(kept)
            }
            None if children.len() >= KEEP_SHAPES_FROM => Some(Box::new(KeptShapes {
                own: without_children(fp),
                max_error,
                shapes: computed,
                points,
                pad_counts,
            })),
            None => None,
        };
        self.entries.insert(
            *fp_id,
            Entry {
                bbox,
                // The anchor too, which can lie away from the body: a snap finds it by this box.
                reach: bbox_union(
                    bbox_union(bbox, hull_box.map(round_out)),
                    Some(bbox_around(anchor, 0.0)),
                ),
                layers: board.item_layer_set(fp_id),
                kind: "footprint",
                net: None,
            },
        );
        self.footprints.insert(
            *fp_id,
            FootprintCache {
                bbox_no_text: no_text,
                cover,
                hull,
                layers,
                kept,
            },
        );
        self.children.insert(*fp_id, children);
    }

    /// Computes the entry of a footprint's child and gives its shape: the points it adds to
    /// the footprint's hull, and the prims coverage reads of a pad, a text or a visible field.
    fn child_shape(
        &mut self,
        board: &Board,
        page: &ResolvedFrame,
        fp_id: &ItemId,
        fp: &Footprint,
        id: &ItemId,
        max_error: i32,
    ) -> ChildShape {
        let prims = self.compute_entry(board, page, id, Some(fp_id));
        let hull = child_hull(board, fp, id, &prims, max_error);
        self.child_shape_from(board, fp_id, id, prims, hull)
    }

    /// [`Inspector::child_shape`] with the child's prims, as [`entry_prims`] gives them, and
    /// its hull points, as [`child_hull`] gives them.
    fn child_shape_from(
        &mut self,
        board: &Board,
        fp_id: &ItemId,
        id: &ItemId,
        prims: Vec<Prim>,
        hull: Vec<P>,
    ) -> ChildShape {
        let prims = self.compute_entry_from(board, id, Some(fp_id), prims);
        let covers = match board.item(id) {
            Some(BoardItem::Pad(_) | BoardItem::Text(_) | BoardItem::TextBox(_)) => true,
            Some(BoardItem::Field(field)) => field.text.text.visible,
            _ => false,
        };
        ChildShape {
            hull,
            prims: if covers { prims } else { Vec::new() },
            pad: matches!(board.item(id), Some(BoardItem::Pad(_))),
        }
    }

    /// `BOARD::Visit` and `FOOTPRINT::Visit` with `GENERAL_COLLECTOR::AllBoardItems`: each
    /// footprint (its drawings, pads, fields, itself, its groups, zones and points), then the
    /// board's drawings, tracks, groups, zones, points and generators. Constraints, which
    /// that list doesn't scan, follow their footprint's points and end the board's list.
    fn rebuild_order(&mut self, board: &Board) {
        let mut footprints = Vec::new();
        let mut drawings = Vec::new();
        let mut tracks = Vec::new();
        let mut groups = Vec::new();
        let mut zones = Vec::new();
        let mut points = Vec::new();
        let mut generators = Vec::new();
        let mut constraints = Vec::new();
        for child in &board.children {
            let BoardChild::Item(id) = child else {
                continue;
            };
            let Some(item) = board.item(id) else {
                continue;
            };
            match item {
                BoardItem::Footprint(fp) => footprints.push((*id, &**fp)),
                BoardItem::Track(_) | BoardItem::Arc(_) | BoardItem::Via(_) => tracks.push(*id),
                BoardItem::Group(_) => groups.push(*id),
                BoardItem::Zone(_) => zones.push(*id),
                BoardItem::Point(_) => points.push(*id),
                BoardItem::Generator(_) => generators.push(*id),
                BoardItem::Constraint(_) => constraints.push(*id),
                BoardItem::Pad(_) | BoardItem::Field(_) => drawings.push(*id),
                BoardItem::Shape(_)
                | BoardItem::Text(_)
                | BoardItem::TextBox(_)
                | BoardItem::Table(_)
                | BoardItem::DrillChart(_)
                | BoardItem::DrillMap(_)
                | BoardItem::Dimension(_)
                | BoardItem::Target(_)
                | BoardItem::Barcode(_)
                | BoardItem::ReferenceImage(_) => drawings.push(*id),
            }
        }
        let mut visit = Vec::with_capacity(self.entries.len().max(board.children.len()));
        for (id, fp) in footprints {
            visit.extend(visit_block(&id, fp));
        }
        for list in [
            drawings,
            tracks,
            groups,
            zones,
            points,
            generators,
            constraints,
        ] {
            visit.extend(list);
        }
        let mut rank = FxHashMap::with_capacity_and_hasher(visit.len(), Default::default());
        visit.retain(|id| {
            let next = (rank.len() as u64 + 1) * RANK_GAP;
            board.item(id).is_some() && rank.insert(*id, next).is_none()
        });
        self.visit = visit;
        self.rank = rank;
    }
}

/// The space between neighbouring ranks when the order is worked out from the board, so that
/// items can be put between them.
const RANK_GAP: u64 = 1 << 24;

/// Up to this many items leave the order one by one; more are taken out in one pass.
const FEW: usize = 8;

/// Up to this many new top-level items are put into the order one by one; with more, the
/// order is worked out again from the board.
const MANY: usize = 64;

/// How deep groups nest before the walk up from a member stops, as `item_layers` stops.
const MAX_GROUP_DEPTH: usize = 64;

/// `FOOTPRINT::Visit`'s order: the footprint's drawings, pads and fields, the footprint, then
/// The points a footprint's child adds to the footprint's hull, from its prims as
/// [`entry_prims`] gives them: a pad's and a drawing's outline, and a zone's fill.
fn child_hull(
    board: &Board,
    fp: &Footprint,
    id: &ItemId,
    prims: &[Prim],
    max_error: i32,
) -> Vec<P> {
    let mut hull = Vec::with_capacity(32);
    let hull_from_prims = match board.item(id) {
        Some(BoardItem::Pad(_)) => true,
        Some(BoardItem::ReferenceImage(_)) => false,
        Some(BoardItem::Zone(zone)) => {
            // The hull takes a zone's fill, not its outline.
            for set in zone.filled.values() {
                for poly in &set.polys {
                    if let Some(outline) = poly.first() {
                        hull.extend(
                            outline
                                .points
                                .iter()
                                .map(|p| (f64::from(p.x), f64::from(p.y))),
                        );
                    }
                }
            }
            false
        }
        Some(_) => fp.drawings.contains(id),
        None => false,
    };
    if hull_from_prims {
        for prim in prims {
            prim.hull_points(&mut hull, max_error);
        }
    }
    hull
}

/// What a change to a few of a large footprint's children computes again: see
/// [`Inspector::children_to_redo`].
struct Redo {
    /// The children to compute again: those that came, those named, and those showing text.
    redo: FxHashSet<ItemId>,
    /// The children it no longer lists, in the order it listed them.
    went: Vec<ItemId>,
    /// The children it lists that it didn't, in its order.
    came: Vec<ItemId>,
    /// Whether the children it kept are listed in the order they were.
    kept_in_order: bool,
}

/// The children `before` lists and `now` doesn't, those `now` lists and `before` didn't, each
/// in its list's order, and whether the children in both are in the same order in each. Only
/// what lies between the start and end the lists share is looked through, unless a child
/// there is also listed at the ends.
fn came_and_went(before: &[ItemId], now: &[ItemId]) -> (Vec<ItemId>, Vec<ItemId>, bool) {
    if before == now {
        return (Vec::new(), Vec::new(), true);
    }
    let head = before.iter().zip(now).take_while(|(b, n)| b == n).count();
    let tail = before[head..]
        .iter()
        .rev()
        .zip(now[head..].iter().rev())
        .take_while(|(b, n)| b == n)
        .count();
    let (mid_b, mid_n) = (
        &before[head..before.len() - tail],
        &now[head..now.len() - tail],
    );
    let at_ends =
        |id: &ItemId| before[..head].contains(id) || before[before.len() - tail..].contains(id);
    if mid_b.len() + mid_n.len() > 2 * FEW || mid_b.iter().chain(mid_n).any(at_ends) {
        let had: FxHashSet<&ItemId> = before.iter().collect();
        let has: FxHashSet<&ItemId> = now.iter().collect();
        let went: Vec<ItemId> = before
            .iter()
            .filter(|id| !has.contains(id))
            .copied()
            .collect();
        let came: Vec<ItemId> = now.iter().filter(|id| !had.contains(id)).copied().collect();
        let in_order = before
            .iter()
            .filter(|id| has.contains(id))
            .eq(now.iter().filter(|id| had.contains(id)));
        return (went, came, in_order);
    }
    let went: Vec<ItemId> = mid_b
        .iter()
        .filter(|id| !mid_n.contains(id))
        .copied()
        .collect();
    let came: Vec<ItemId> = mid_n
        .iter()
        .filter(|id| !mid_b.contains(id))
        .copied()
        .collect();
    let in_order = mid_b
        .iter()
        .filter(|id| mid_n.contains(id))
        .eq(mid_n.iter().filter(|id| mid_b.contains(id)));
    (went, came, in_order)
}

/// Whether two runs of points are the same, bit for bit.
fn same_points(a: &[P], b: &[P]) -> bool {
    a.len() == b.len()
        && a.iter()
            .zip(b)
            .all(|(p, q)| p.0.to_bits() == q.0.to_bits() && p.1.to_bits() == q.1.to_bits())
}

/// An item's prims, as its entry computes them: none for a group, a generator or a
/// constraint.
fn entry_prims(
    board: &Board,
    page: &ResolvedFrame,
    variables: &BTreeMap<String, String>,
    id: &ItemId,
    owner: Option<&ItemId>,
) -> Vec<Prim> {
    match board.item(id) {
        Some(BoardItem::Group(_) | BoardItem::Generator(_) | BoardItem::Constraint(_)) | None => {
            Vec::new()
        }
        Some(_) => item_prims(board, id, owner, page, variables),
    }
}

/// The fewest children a thread takes when a footprint's children are shared out.
const SHARED_BLOCK: usize = 64;

/// The fewest hull points a thread sorts when a footprint's points are shared out.
const SORTED_RUN: usize = 4096;

/// its groups, zones and points, with its constraints last.
fn visit_block(id: &ItemId, fp: &Footprint) -> Vec<ItemId> {
    let mut block = Vec::new();
    block.extend(&fp.drawings);
    block.extend(&fp.pads);
    block.extend(&fp.fields);
    block.push(*id);
    block.extend(&fp.groups);
    block.extend(&fp.zones);
    block.extend(&fp.points);
    block.extend(&fp.constraints);
    block
}

/// The footprint without its lists of children, as [`KeptShapes`] keeps it.
fn without_children(fp: &Footprint) -> Footprint {
    Footprint {
        fields: Vec::new(),
        drawings: Vec::new(),
        pads: Vec::new(),
        zones: Vec::new(),
        points: Vec::new(),
        groups: Vec::new(),
        constraints: Vec::new(),
        ..fp.clone()
    }
}

/// Every child a footprint lists.
fn footprint_children(fp: &Footprint) -> Vec<ItemId> {
    [
        &fp.drawings,
        &fp.pads,
        &fp.fields,
        &fp.groups,
        &fp.zones,
        &fp.points,
        &fp.constraints,
    ]
    .into_iter()
    .flatten()
    .copied()
    .collect()
}

pub(crate) fn page_frame(board: &Board) -> ResolvedFrame {
    Frame::default().resolve(board)
}

pub(crate) fn max_error(board: &Board) -> i32 {
    board.design_settings.legacy.max_error.max(1)
}

/// A box with its edges moved out to whole nanometres.
fn round_out(b: Bbox) -> Bbox {
    // The shapes come back through millimetres, so allow for the rounding on the way.
    let snap = |v: f64| {
        let r = v.round();
        if (v - r).abs() < 1e-6 { r } else { v }
    };
    [
        snap(b[0]).floor(),
        snap(b[1]).floor(),
        snap(b[2]).ceil(),
        snap(b[3]).ceil(),
    ]
}

/// `BuildConvexHull`: Andrew's monotone chain, anticlockwise on a Y-up page. Duplicate points
/// collapse, so a degenerate set gives one or two points.
pub(crate) fn convex_hull(points: Vec<P>) -> Vec<P> {
    hull_of_sorted(&sorted_points(points))
}

/// How [`convex_hull`] sorts its points.
fn point_order(a: &P, b: &P) -> std::cmp::Ordering {
    a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
}

/// The points sorted as [`convex_hull`] sorts them. Points that sort the same are the same to
/// the bit, so the order they came in doesn't show, and an unstable sort gives what a stable
/// one does.
fn sorted_points(mut points: Vec<P>) -> Vec<P> {
    points.sort_unstable_by(point_order);
    points
}

/// Sorted `a` and `b` as one sorted list, `b`'s points after `a`'s equal ones.
fn merge_sorted(mut a: Vec<P>, b: Vec<P>) -> Vec<P> {
    if b.is_empty() {
        return a;
    }
    // Merged from the back into the room `b` makes at the end of `a`.
    let (mut i, mut j) = (a.len(), b.len());
    a.resize(a.len() + b.len(), (0.0, 0.0));
    let mut k = a.len();
    while j > 0 {
        k -= 1;
        if i > 0 && point_order(&b[j - 1], &a[i - 1]).is_lt() {
            a[k] = a[i - 1];
            i -= 1;
        } else {
            a[k] = b[j - 1];
            j -= 1;
        }
    }
    a
}

/// Sorted `a` with one of its points taken out for each point of sorted `b`.
fn without_sorted(mut a: Vec<P>, b: Vec<P>) -> Vec<P> {
    if b.is_empty() {
        return a;
    }
    let mut kept = 0;
    let mut j = 0;
    for i in 0..a.len() {
        let p = a[i];
        while j < b.len() && point_order(&b[j], &p).is_lt() {
            j += 1;
        }
        if j < b.len() && point_order(&b[j], &p).is_eq() {
            j += 1;
            continue;
        }
        a[kept] = p;
        kept += 1;
    }
    a.truncate(kept);
    a
}

/// [`convex_hull`] of points already sorted as it sorts them: Andrew's monotone chain over
/// the finite points, each once.
fn hull_of_sorted(sorted: &[P]) -> Vec<P> {
    // A point counts when it is finite and not the same as the one before it (points the
    // same sort next to each other), so the first of each run of equal points stands for it.
    let counts = |i: usize| {
        sorted[i].0.is_finite() && sorted[i].1.is_finite() && (i == 0 || sorted[i - 1] != sorted[i])
    };
    let usable = (0..sorted.len()).filter(|i| counts(*i)).take(3).count();
    if usable < 3 {
        return (0..sorted.len())
            .filter(|i| counts(*i))
            .map(|i| sorted[i])
            .collect();
    }
    let cross = |o: P, a: P, b: P| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
    let mut hull: Vec<P> = Vec::new();
    let add = |hull: &mut Vec<P>, start: usize, p: P| {
        while hull.len() >= start + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0
        {
            hull.pop();
        }
        hull.push(p);
    };
    for i in (0..sorted.len()).filter(|i| counts(*i)) {
        add(&mut hull, 0, sorted[i]);
    }
    hull.pop();
    let start = hull.len();
    for i in (0..sorted.len()).rev().filter(|i| counts(*i)) {
        add(&mut hull, start, sorted[i]);
    }
    hull.pop();
    hull
}

/// Where a drill map's marks can reach: every marked hole, grown by the map's symbol extent and
/// moved by its offset (`PCB_DRILL_MAP::GetBoundingBox` without the board edges, which its
/// outline already covers).
fn drill_map_marks_box(board: &Board, map: &lf_board::DrillMap) -> Option<Bbox> {
    let [x0, y0, x1, y1] = lf_board::drill_symbol_assigner::drill_symbol_cache(board).hole_extent?;
    let extent = f64::from(map.symbol_extent(Some(board)));
    let (dx, dy) = (f64::from(map.offset.x), f64::from(map.offset.y));
    Some([
        f64::from(x0) - extent + dx,
        f64::from(y0) - extent + dy,
        f64::from(x1) + extent + dx,
        f64::from(y1) + extent + dy,
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hull_of_a_square_and_its_centre() {
        let hull = convex_hull(vec![
            (0.0, 0.0),
            (2.0, 0.0),
            (1.0, 1.0),
            (2.0, 2.0),
            (0.0, 2.0),
        ]);
        assert_eq!(hull.len(), 4);
        assert!(!hull.contains(&(1.0, 1.0)));
    }

    #[test]
    fn banded_polygon_agrees_with_even_odd() {
        // A square with a square hole, and a long thin ring of many points.
        let square = |x0: f64, s: f64| vec![(x0, x0), (x0 + s, x0), (x0 + s, x0 + s), (x0, x0 + s)];
        let circle: Vec<P> = (0..400)
            .map(|k| {
                let a = std::f64::consts::TAU * k as f64 / 400.0;
                (50.0 + 20.0 * a.cos(), 50.0 + 20.0 * a.sin())
            })
            .collect();
        for rings in [vec![square(0.0, 10.0), square(4.0, 2.0)], vec![circle]] {
            let banded = BandedPolygon::new(&rings);
            for i in 0..80 {
                for j in 0..80 {
                    let p = (i as f64 + 0.37, j as f64 + 0.61);
                    assert_eq!(
                        banded.contains(p),
                        crate::hit::inside_rings(&rings, p),
                        "{p:?}"
                    );
                }
            }
            assert!(banded.contains(rings[0][0]));
        }
    }

    /// The footprints' coverage grids on VCU118, the largest board in the KiCad tree. Run it
    /// in a release build with `--ignored --nocapture` to see the figure.
    #[test]
    #[ignore = "a measurement on a large board"]
    fn cover_grid_memory_on_vcu118() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../vendor/kicad/qa/data/pcbnew/plugins/allegro/boards/VCU118_REV2-0/",
            "8851_HW-U1-VCU118_REV2-0_071417.kicad_pcb"
        );
        let Ok(text) = std::fs::read_to_string(path) else {
            eprintln!("skipped: no VCU118 board at {path}");
            return;
        };
        let board = lf_pcb_io::read_board(&text).expect("VCU118 reads");
        let inspector = Inspector::new(&board, lf_board::net_settings::NetSettings::default());
        let grids = inspector.footprints.len();
        let bytes: usize = inspector
            .footprints
            .values()
            .map(|f| size_of::<CoverGrid>() + f.cover.heap_bytes())
            .sum();
        eprintln!(
            "cover grids on VCU118: {grids} footprints, {bytes} bytes ({:.2} MB)",
            bytes as f64 / 1e6
        );
        assert!(bytes < 64_000_000, "{bytes} bytes");
    }

    #[test]
    fn degenerate_hull_keeps_its_points() {
        assert_eq!(convex_hull(vec![(1.0, 1.0); 5]), vec![(1.0, 1.0)]);
    }

    #[test]
    fn round_out_snaps_millimetre_noise() {
        assert_eq!(
            round_out([-100000.00000000001, 0.4, 10100000.000000002, 5.5]),
            [-100000.0, 0.0, 10100000.0, 6.0]
        );
    }

    /// The monotone chain as first written: a copy of the finite points, deduplicated, then
    /// both passes over it.
    fn reference_hull(sorted: &[P]) -> Vec<P> {
        let mut points: Vec<P> = sorted
            .iter()
            .filter(|p| p.0.is_finite() && p.1.is_finite())
            .copied()
            .collect();
        points.dedup();
        if points.len() < 3 {
            return points;
        }
        let cross = |o: P, a: P, b: P| (a.0 - o.0) * (b.1 - o.1) - (a.1 - o.1) * (b.0 - o.0);
        let mut hull: Vec<P> = Vec::new();
        for pass in 0..2 {
            let start = hull.len();
            let order: Vec<P> = if pass == 0 {
                points.clone()
            } else {
                points.iter().rev().copied().collect()
            };
            for p in order {
                while hull.len() >= start + 2
                    && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0
                {
                    hull.pop();
                }
                hull.push(p);
            }
            hull.pop();
        }
        hull
    }

    /// Bits, so that -0.0 and 0.0, or two NaNs, compare as they are.
    fn bits(points: &[P]) -> Vec<(u64, u64)> {
        points
            .iter()
            .map(|p| (p.0.to_bits(), p.1.to_bits()))
            .collect()
    }

    /// Point sets of every awkward kind, from a fixed seed: repeats, signed zeros, points not
    /// finite, runs along a line, and grids like a ball grid array's pads.
    fn awkward_point_sets() -> Vec<Vec<P>> {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        let odd = [
            0.0,
            -0.0,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
            1e300,
            -1e-300,
        ];
        let mut sets = Vec::new();
        for n in [0usize, 1, 2, 3, 4, 7, 50, 400] {
            for _ in 0..40 {
                let mut set = Vec::new();
                for _ in 0..n {
                    let pick = |r: u64| match r % 10 {
                        0 => odd[(r / 10) as usize % odd.len()],
                        1..=4 => ((r / 10) % 5) as f64,
                        _ => {
                            ((r / 10) % 2_000_001) as f64 - 1_000_000.0
                                + 0.5 * ((r >> 40) % 2) as f64
                        }
                    };
                    set.push((pick(next()), pick(next())));
                }
                if n > 2 && next() % 2 == 0 {
                    let p = set[0];
                    set.push(p);
                    set.push((p.0 + 1.0, p.1 + 1.0));
                    set.push((p.0 + 2.0, p.1 + 2.0));
                }
                sets.push(set);
            }
        }
        let mut grid = Vec::new();
        for x in 0..30 {
            for y in 0..30 {
                for k in 0..8 {
                    let a = f64::from(k) * std::f64::consts::FRAC_PI_4;
                    let c = (f64::from(x) * 1e6, f64::from(y) * 1e6);
                    grid.push((c.0 + 2e5 * a.cos(), c.1 + 2e5 * a.sin()));
                }
            }
        }
        sets.push(grid);
        sets
    }

    /// [`came_and_went`] of whole lists, hashing every child.
    fn came_and_went_whole(before: &[ItemId], now: &[ItemId]) -> (Vec<ItemId>, Vec<ItemId>, bool) {
        let had: FxHashSet<&ItemId> = before.iter().collect();
        let has: FxHashSet<&ItemId> = now.iter().collect();
        (
            before
                .iter()
                .filter(|id| !has.contains(id))
                .copied()
                .collect(),
            now.iter().filter(|id| !had.contains(id)).copied().collect(),
            before
                .iter()
                .filter(|id| has.contains(id))
                .eq(now.iter().filter(|id| had.contains(id))),
        )
    }

    /// Lists that share a start and an end, differ in the middle, are reordered or list a
    /// child twice give what whole lists give.
    #[test]
    fn the_children_that_came_and_went_are_those_whole_lists_give() {
        let k = |n: u16| {
            let mut bytes = [0u8; 16];
            bytes[..2].copy_from_slice(&n.to_le_bytes());
            ItemId::from_bytes(bytes)
        };
        let run = |r: std::ops::Range<u16>| r.map(k).collect::<Vec<ItemId>>();
        let base = run(0..100);
        let mut cases: Vec<Vec<ItemId>> = vec![base.clone(), Vec::new(), run(0..1)];
        // One out at the start, in the middle and at the end; one in at each.
        for at in [0, 50, 99] {
            let mut out = base.clone();
            out.remove(at);
            cases.push(out);
            let mut came = base.clone();
            came.insert(at, k(500));
            cases.push(came);
        }
        // Several out and in at once, few and many.
        cases.push(
            base.iter()
                .filter(|id| ![10, 11, 40].contains(&id.as_bytes()[0]))
                .copied()
                .collect(),
        );
        cases.push([run(0..30), run(600..640), run(30..100)].concat());
        // Two swapped, near and far apart.
        let mut swapped = base.clone();
        swapped.swap(20, 21);
        cases.push(swapped);
        let mut far = base.clone();
        far.swap(1, 98);
        cases.push(far);
        // A child listed twice: once at the ends and once in the middle.
        let mut twice = base.clone();
        twice[50] = k(0);
        cases.push(twice);
        let mut twice_end = base.clone();
        twice_end.insert(60, k(99));
        cases.push(twice_end);
        for before in &cases {
            for now in &cases {
                assert_eq!(
                    came_and_went(before, now),
                    came_and_went_whole(before, now),
                    "{} children before, {} now",
                    before.len(),
                    now.len()
                );
            }
        }
    }

    #[test]
    fn the_hull_is_the_one_first_written() {
        for set in awkward_point_sets() {
            let mut stable = set.clone();
            stable.sort_by(point_order);
            let sorted = sorted_points(set);
            assert_eq!(bits(&sorted), bits(&stable));
            assert_eq!(
                bits(&hull_of_sorted(&sorted)),
                bits(&reference_hull(&sorted)),
                "{sorted:?}"
            );
        }
    }

    #[test]
    fn sorted_points_merged_and_taken_out_are_those_sorted_afresh() {
        let sets = awkward_point_sets();
        for pair in sets.windows(2) {
            let (a, b) = (
                sorted_points(pair[0].clone()),
                sorted_points(pair[1].clone()),
            );
            let mut both = pair[0].clone();
            both.extend(&pair[1]);
            let merged = merge_sorted(a.clone(), b.clone());
            assert_eq!(bits(&merged), bits(&sorted_points(both)));
            assert_eq!(bits(&without_sorted(merged, b)), bits(&a));
            let some: Vec<P> = a.iter().step_by(3).copied().collect();
            let rest: Vec<P> = a
                .iter()
                .enumerate()
                .filter(|(i, _)| i % 3 != 0)
                .map(|(_, p)| *p)
                .collect();
            assert_eq!(bits(&without_sorted(a.clone(), some)), bits(&rest));
        }
    }
}
