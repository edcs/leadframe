// Ported from KiCad: pcbnew/pcb_painter.cpp (PCB_PAINTER::draw for PCB_TRACK, PCB_ARC, PCB_VIA, PAD, PCB_SHAPE and ZONE; getLineThickness), pcbnew/pad.cpp (PAD::ViewGetLayers, PAD::FlashLayer), pcbnew/pcb_track.cpp (PCB_VIA::ViewGetLayers, PCB_TRACK::ViewGetLayers), pcbnew/zone.cpp (ZONE::ViewGetLayers), include/advanced_config.h and common/advanced_config.cpp (m_HoleWallThickness, m_HoleWallPaintingMultiplier) @ 2608f6001b
// Deliberate differences: the scene holds triangles, one mesh per drawing layer, rather than GAL calls, so curves are cut into straight pieces at the board's maximum error. Text, fields, text boxes, table cells and dimension text are drawn by the `text` module. Targets, barcodes, reference images, drill charts and maps, points and generators aren't drawn either. Line styles other than solid draw solid; hatch fills and line endings aren't drawn; a line of zero width draws nothing where KiCad draws a one-pixel hairline. Blind and buried via holes draw in one colour rather than KiCad's two half circles, and via solder-mask openings aren't drawn. FlashLayer has no connectivity: a pad or via whose unconnected layers are removed keeps its outer layers and drops the inner ones. A footprint's drawings are tessellated in its library frame and then moved, so a footprint scaled differently along its axes stretches its line widths too. Bezier curves and ellipses are cut into even steps. A removed item's triangles are blanked in place and compacted later, rather than the layer being rebuilt.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The scene: a triangle mesh per drawing layer, built from the board model, with a record
//! of which item drew which triangles so an edit rebuilds only those.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};

use lf_board::padstack::{
    DrillShape, PadShape, UnconnectedLayerMode, is_back_layer, is_front_layer,
};
use lf_board::{
    Board, BoardChild, BoardItem, FillMode, Footprint, ItemId, LayerSet, Pad, PadAttrib,
    PcbLayerId, Shape, ShapeKind, TitleBlock, Track, Via, Zone,
};
#[cfg(test)]
mod tests;
mod text;

use lf_geom::{ShapeLineChain, ShapePolySet, TransformTrs, Vector2I};

use crate::convert_basic_shapes_to_polygon::{
    RectPlacement, transform_round_chamfered_rect_to_polygon,
};
use crate::layers::{PAD_TECH_LAYERS, RenderLayer, draw_order};
use crate::pad_shape::{
    PadPolygon, effective_hole_shape, round_rect_radius, solder_paste_margin,
    transform_shape_to_polygon,
};
use crate::tessellate::{ArcGeom, Mesh, Point, bounds_of};
use crate::text_vars::TextReads;

/// `ADVANCED_CFG::m_HoleWallThickness`: 0.020 mm, the plating drawn around a hole.
const HOLE_WALL_THICKNESS: f64 = 20_000.0;
/// `ADVANCED_CFG::m_HoleWallPaintingMultiplier`.
const HOLE_WALL_PAINTING_MULTIPLIER: f64 = 1.5;

/// Hands out stamps that are unique across every scene, so a renderer can tell a rebuilt mesh
/// from the one it uploaded.
static NEXT_STAMP: AtomicU64 = AtomicU64::new(1);

fn next_stamp() -> u64 {
    NEXT_STAMP.fetch_add(1, Ordering::Relaxed)
}

/// The run of a layer mesh's vertices and indices that one top-level item drew.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Span {
    owner: ItemId,
    /// The item that drew it was removed: its triangles are blanked and wait for compaction.
    dead: bool,
    vertices: (u32, u32),
    indices: (u32, u32),
}

/// One drawing layer's triangles, in board units.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LayerMesh {
    mesh: Mesh,
    spans: Vec<Span>,
    stamp: u64,
    /// How many indices belong to dead spans.
    dead_indices: usize,
}

impl LayerMesh {
    /// Vertex positions in board units.
    pub fn vertices(&self) -> &[[f32; 2]] {
        &self.mesh.vertices
    }

    /// Three indices per triangle. After an update some triangles are blanked (all three
    /// corners the same vertex); they draw nothing and go at the next compaction.
    pub fn indices(&self) -> &[u32] {
        &self.mesh.indices
    }

    /// Changes whenever the mesh does; unique across scenes.
    pub fn stamp(&self) -> u64 {
        self.stamp
    }

    /// `[x_min, y_min, x_max, y_max]` in board units, or `None` with no triangles.
    pub fn bounds(&self) -> Option<[f64; 4]> {
        self.mesh.bounds()
    }

    /// The total area of the triangles, in square board units.
    pub fn area(&self) -> f64 {
        self.mesh.area()
    }

    /// Drops the triangles of `owners`. Their spans are blanked in place (each triangle made
    /// of one vertex, which draws nothing) so the cost is the size of what was removed, not of
    /// the layer; the layer is compacted when a quarter of its indices are dead.
    fn remove_owners(&mut self, owners: &BTreeSet<ItemId>) {
        let mut any = false;
        for span in &mut self.spans {
            if span.dead || !owners.contains(&span.owner) {
                continue;
            }
            any = true;
            span.dead = true;
            let (i0, i1) = (span.indices.0 as usize, span.indices.1 as usize);
            self.mesh.indices[i0..i1].fill(span.vertices.0);
            self.dead_indices += i1 - i0;
        }
        if !any {
            return;
        }
        self.stamp = next_stamp();
        if self.dead_indices * 4 > self.mesh.indices.len() {
            self.compact();
        }
    }

    /// Drops the dead spans and closes the gaps, rebasing the indices.
    fn compact(&mut self) {
        let old = std::mem::take(&mut self.mesh);
        let mut spans = Vec::with_capacity(self.spans.len());
        for span in self.spans.drain(..) {
            if span.dead {
                continue;
            }
            let (v0, v1) = span.vertices;
            let (i0, i1) = span.indices;
            let base = self.mesh.vertices.len() as u32;
            let first = self.mesh.indices.len() as u32;
            self.mesh
                .vertices
                .extend_from_slice(&old.vertices[v0 as usize..v1 as usize]);
            self.mesh.indices.extend(
                old.indices[i0 as usize..i1 as usize]
                    .iter()
                    .map(|i| i - v0 + base),
            );
            spans.push(Span {
                owner: span.owner,
                dead: false,
                vertices: (base, self.mesh.vertices.len() as u32),
                indices: (first, self.mesh.indices.len() as u32),
            });
        }
        self.spans = spans;
        self.dead_indices = 0;
    }
}

/// What picking needs to know about a footprint.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FootprintPick {
    /// On the front: `F.Cu` is its layer.
    pub front: bool,
    /// The edges of its courtyard on its own side (or the other side when its own has none),
    /// when they close.
    pub courtyard: Option<Vec<(Point, Point)>>,
    /// The bounds of everything it drew.
    pub bounds: Option<[f64; 4]>,
}

#[derive(Debug, Clone, Default)]
struct OwnerInfo {
    layers: BTreeSet<RenderLayer>,
    footprint: Option<FootprintPick>,
    /// How many polygon fills the tessellator refused while drawing it.
    dropped_polygons: u32,
    /// What its texts read from other footprints and from the board.
    reads: TextReads,
    /// What other footprints' `${REF:TOKEN}` can read of a footprint.
    readable: Option<Vec<(String, String)>>,
}

/// The triangles of a board, a mesh per drawing layer, and the order to draw them in.
#[derive(Debug, Clone)]
pub struct Scene {
    layers: BTreeMap<RenderLayer, LayerMesh>,
    owners: HashMap<ItemId, OwnerInfo>,
    /// Each footprint child's footprint.
    parents: HashMap<ItemId, ItemId>,
    order: Vec<RenderLayer>,
    /// The project's text variables, which `${NAME}` in a text resolves against.
    text_variables: BTreeMap<String, String>,
    /// The title block and board properties the scene's text last resolved against.
    board_vars: (TitleBlock, BTreeMap<String, String>),
}

impl Scene {
    /// Tessellates every item on the board. Text shows the board's own variables (its title
    /// block, fields and properties); see [`Scene::build_with_variables`] for the project's.
    pub fn build(board: &Board) -> Scene {
        Scene::build_with_variables(board, &BTreeMap::new())
    }

    /// [`Scene::build`] with the project's `text_variables` (from its `.kicad_pro`, as the
    /// server's snapshot carries them), so `${REVISION}` and the like resolve in text.
    pub fn build_with_variables(board: &Board, text_variables: &BTreeMap<String, String>) -> Scene {
        let mut scene = Scene {
            layers: BTreeMap::new(),
            owners: HashMap::new(),
            parents: HashMap::new(),
            order: draw_order(PcbLayerId::F_CU),
            text_variables: text_variables.clone(),
            board_vars: (board.title_block.clone(), board.properties.clone()),
        };
        let vars = scene.text_variables.clone();
        let ctx = Context::new(board, &vars);
        for child in &board.children {
            if let BoardChild::Item(id) = child {
                scene.add_owner(&ctx, *id);
            }
        }
        for mesh in scene.layers.values_mut() {
            mesh.stamp = next_stamp();
        }
        scene
    }

    /// The project text variables the scene resolves text with.
    pub fn text_variables(&self) -> &BTreeMap<String, String> {
        &self.text_variables
    }

    /// Replaces the project's text variables and redraws the board's text with them. The
    /// scene is rebuilt whole when they changed, so every layer gets a fresh stamp.
    pub fn set_text_variables(&mut self, board: &Board, text_variables: &BTreeMap<String, String>) {
        if *text_variables != self.text_variables {
            *self = Scene::build_with_variables(board, text_variables);
        }
    }

    /// How many polygon fills the tessellator refused, which draw nothing. A zone fill or a
    /// shape's polygon that comes out empty may be one of them.
    pub fn dropped_polygons(&self) -> u32 {
        self.owners.values().map(|o| o.dropped_polygons).sum()
    }

    /// Rebuilds what `ids` drew. An update costs what the changed items cost, not the size of
    /// their layers: the old triangles are blanked and the layer compacts once a quarter of it is
    /// blank. Text that reads outside its own item is drawn again as well, as KiCad resolves
    /// text when it draws it:
    /// - `${REF:TOKEN}` when footprint `REF` (or a footprint that was `REF` before) changed a
    ///   field's name or text, its layer, library nickname, name or attribute flags. A footprint
    ///   added or removed counts. `${REF:NET_NAME(n)}` and other pad lookups are not followed.
    /// - `${TITLE}`, `${REVISION}` and other tokens a footprint doesn't answer itself, when the
    ///   board's title block or properties differ from the last call. (Project variables go
    ///   through [`Scene::set_text_variables`], which rebuilds.)
    ///
    /// A text that reads its own footprint (`${REFERENCE}`, `${VALUE}`) is drawn again with that
    /// footprint only. An id may be a top-level item or a footprint's child (which rebuilds the
    /// whole footprint), and may name an item that is new or has gone.
    pub fn update_items(&mut self, board: &Board, ids: &[ItemId]) {
        let mut owners = BTreeSet::new();
        let mut unknown = Vec::new();
        for id in ids {
            match (board.item(id), self.parents.get(id)) {
                (Some(BoardItem::Footprint(_)), _) => {
                    owners.insert(*id);
                }
                (_, Some(parent)) => {
                    owners.insert(*parent);
                }
                (_, None) => {
                    owners.insert(*id);
                    if !self.owners.contains_key(id) {
                        unknown.push(*id);
                    }
                }
            }
        }
        // An id the scene hasn't seen may be a footprint's new child.
        if !unknown.is_empty() {
            let parents = footprint_children(board);
            for id in &unknown {
                if let Some(owner) = parents.get(id) {
                    owners.insert(*owner);
                }
            }
        }
        // Text that reads what changed is drawn again: other footprints' `REF:TOKEN` texts for
        // the references of footprints whose readable values changed, and board-level tokens
        // for a changed title block or board property.
        let mut changed_refs = BTreeSet::new();
        for owner in &owners {
            let drawn = self.owners.get(owner).and_then(|o| o.readable.as_ref());
            let now = readable_values(board, owner);
            if drawn != now.as_ref() {
                for values in [drawn, now.as_ref()].into_iter().flatten() {
                    changed_refs.insert(reference_of(values));
                }
            }
        }
        let board_vars = (board.title_block.clone(), board.properties.clone());
        let board_changed = board_vars != self.board_vars;
        self.board_vars = board_vars;
        if board_changed || !changed_refs.is_empty() {
            owners.extend(self.owners.iter().filter_map(|(id, info)| {
                let board_hit = board_changed && !info.reads.is_empty();
                let ref_hit = info
                    .reads
                    .cross
                    .iter()
                    .any(|r| r == "*" || changed_refs.contains(r));
                (board_hit || ref_hit).then_some(*id)
            }));
        }

        let mut touched = BTreeSet::new();
        let mut top_level = BTreeSet::new();
        for owner in &owners {
            if let Some(info) = self.owners.remove(owner) {
                touched.extend(info.layers);
                top_level.insert(*owner);
            }
        }
        self.parents.retain(|_, parent| !owners.contains(parent));
        for layer in &touched {
            if let Some(mesh) = self.layers.get_mut(layer) {
                mesh.remove_owners(&owners);
            }
        }

        // Owners the scene drew before are top-level items; new ones are if the board lists
        // them.
        if top_level.len() < owners.len() {
            top_level.extend(board.children.iter().filter_map(|c| match c {
                BoardChild::Item(id) if owners.contains(id) => Some(*id),
                _ => None,
            }));
        }
        let vars = self.text_variables.clone();
        let ctx = Context::new(board, &vars);
        for owner in top_level {
            let drawn = self.add_owner(&ctx, owner);
            touched.extend(drawn);
        }
        for layer in touched {
            if let Some(mesh) = self.layers.get_mut(&layer) {
                mesh.stamp = next_stamp();
            }
        }
    }

    /// The mesh of one drawing layer, if anything has drawn on it.
    pub fn mesh(&self, layer: RenderLayer) -> Option<&LayerMesh> {
        self.layers.get(&layer)
    }

    /// Every drawing layer, back to front: KiCad's order with `F.Cu` the active layer.
    pub fn draw_order(&self) -> &[RenderLayer] {
        &self.order
    }

    /// What picking knows about a footprint the scene drew.
    pub(crate) fn footprint_pick(&self, id: &ItemId) -> Option<&FootprintPick> {
        self.owners.get(id).and_then(|o| o.footprint.as_ref())
    }

    /// The layers a top-level item drew on.
    pub(crate) fn drawn_layers(&self, id: &ItemId) -> Option<&BTreeSet<RenderLayer>> {
        self.owners.get(id).map(|o| &o.layers)
    }

    /// Draws one top-level item and returns the layers it drew on.
    fn add_owner(&mut self, ctx: &Context, owner: ItemId) -> BTreeSet<RenderLayer> {
        let Some(item) = ctx.board.item(&owner) else {
            return BTreeSet::new();
        };
        let mut sink = Sink {
            layers: &mut self.layers,
            owner,
            drawn: BTreeSet::new(),
            transform: None,
            bounds: None,
            dropped: 0,
            reads: TextReads::default(),
        };
        let mut footprint = None;
        match item {
            BoardItem::Footprint(fp) => {
                for child in fp.pads.iter().chain(&fp.drawings).chain(&fp.zones) {
                    self.parents.insert(*child, owner);
                }
                for child in &fp.fields {
                    self.parents.insert(*child, owner);
                }
                draw_footprint(ctx, &mut sink, fp);
                footprint = Some(FootprintPick {
                    front: !fp.is_flipped(),
                    courtyard: courtyard_edges(ctx, fp),
                    // `GetBoundingBox` starts from the footprint's position.
                    bounds: Some(merge_point(sink.bounds, point(fp.position()))),
                });
            }
            other => draw_item(ctx, &mut sink, other, None),
        }
        let (drawn, dropped_polygons, reads) = (sink.drawn, sink.dropped, sink.reads);
        self.owners.insert(
            owner,
            OwnerInfo {
                layers: drawn.clone(),
                footprint,
                dropped_polygons,
                reads,
                readable: readable_values(ctx.board, &owner),
            },
        );
        drawn
    }
}

/// Each footprint child's footprint, from one scan of the board.
fn footprint_children(board: &Board) -> HashMap<ItemId, ItemId> {
    let mut parents = HashMap::new();
    for (fp_id, item) in board.items() {
        if let BoardItem::Footprint(fp) = item {
            for child in fp
                .pads
                .iter()
                .chain(&fp.drawings)
                .chain(&fp.zones)
                .chain(&fp.fields)
            {
                parents.insert(*child, *fp_id);
            }
        }
    }
    parents
}

/// What another footprint's `${REF:TOKEN}` reads of footprint `id` (`FOOTPRINT::ResolveTextVar`
/// without pad lookups): each field's name and text, then its layer, library nickname, name and
/// attribute flags, under names no field can have.
fn readable_values(board: &Board, id: &ItemId) -> Option<Vec<(String, String)>> {
    let Some(BoardItem::Footprint(fp)) = board.item(id) else {
        return None;
    };
    let mut values: Vec<(String, String)> = fp
        .fields
        .iter()
        .filter_map(|f| match board.item(f) {
            Some(BoardItem::Field(field)) => Some((field.name(), field.text.text.text.clone())),
            _ => None,
        })
        .collect();
    values.extend([
        ("\0layer".to_string(), fp.layer.0.to_string()),
        ("\0library".to_string(), fp.fpid.nickname.clone()),
        ("\0name".to_string(), fp.fpid.item_name.clone()),
        ("\0attributes".to_string(), fp.attributes.to_string()),
    ]);
    Some(values)
}

/// The lower-cased reference designator in `readable_values`.
fn reference_of(values: &[(String, String)]) -> String {
    values
        .iter()
        .find(|(name, _)| name == "Reference")
        .map(|(_, text)| text.to_lowercase())
        .unwrap_or_default()
}

/// Board-wide values the painter reads.
struct Context<'a> {
    board: &'a Board,
    /// The project's text variables.
    variables: &'a BTreeMap<String, String>,
    max_error: i32,
    enabled: LayerSet,
    copper_count: usize,
}

impl<'a> Context<'a> {
    fn new(board: &'a Board, variables: &'a BTreeMap<String, String>) -> Context<'a> {
        let mut enabled = LayerSet::new();
        for (layer, _) in board.layers.iter() {
            enabled.set(layer);
        }
        Context {
            board,
            variables,
            max_error: board.design_settings.legacy.max_error.max(1),
            enabled,
            copper_count: board.layers.copper_layer_count().max(2),
        }
    }

    fn mask_expansion(&self, local: Option<i32>) -> i32 {
        local.unwrap_or(self.board.design_settings.solder_mask_expansion)
    }
}

/// Where an item's triangles go while it is drawn.
struct Sink<'a> {
    layers: &'a mut BTreeMap<RenderLayer, LayerMesh>,
    owner: ItemId,
    drawn: BTreeSet<RenderLayer>,
    /// The footprint transform the primitives are drawn through, if any.
    transform: Option<TransformTrs>,
    bounds: Option<[f64; 4]>,
    /// Polygon fills the tessellator refused while this item drew.
    dropped: u32,
    /// What the texts this item drew read from outside it.
    reads: TextReads,
}

impl Sink<'_> {
    /// Runs `draw` on `layer`'s mesh and files what it added under the owner.
    fn draw(&mut self, layer: RenderLayer, draw: impl FnOnce(&mut Mesh)) {
        let target = self.layers.entry(layer).or_default();
        let v0 = target.mesh.vertices.len();
        let i0 = target.mesh.indices.len();
        let d0 = target.mesh.dropped_polygons;
        draw(&mut target.mesh);
        self.dropped += target.mesh.dropped_polygons - d0;
        let (v1, i1) = (target.mesh.vertices.len(), target.mesh.indices.len());
        if i1 == i0 {
            target.mesh.vertices.truncate(v0);
            return;
        }
        if let Some(t) = &self.transform {
            for v in &mut target.mesh.vertices[v0..v1] {
                let (x, y) = t.apply_f64(f64::from(v[0]), f64::from(v[1]));
                *v = [x as f32, y as f32];
            }
        }
        if let Some([x0, y0, x1, y1]) =
            bounds_of(&target.mesh.vertices, &target.mesh.indices[i0..i1])
        {
            self.bounds = Some(match self.bounds {
                None => [x0, y0, x1, y1],
                Some(b) => [b[0].min(x0), b[1].min(y0), b[2].max(x1), b[3].max(y1)],
            });
        }
        match target.spans.last_mut() {
            Some(last)
                if !last.dead && last.owner == self.owner && last.vertices.1 as usize == v0 =>
            {
                last.vertices.1 = v1 as u32;
                last.indices.1 = i1 as u32;
            }
            _ => target.spans.push(Span {
                owner: self.owner,
                dead: false,
                vertices: (v0 as u32, v1 as u32),
                indices: (i0 as u32, i1 as u32),
            }),
        }
        self.drawn.insert(layer);
    }
}

/// Bounds grown to take in a point.
fn merge_point(bounds: Option<[f64; 4]>, p: Point) -> [f64; 4] {
    match bounds {
        None => [p.0, p.1, p.0, p.1],
        Some(b) => [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)],
    }
}

fn point(v: Vector2I) -> Point {
    (f64::from(v.x), f64::from(v.y))
}

/// Draws an item. `fp` is the footprint a child belongs to.
fn draw_item(ctx: &Context, sink: &mut Sink, item: &BoardItem, fp: Option<&Footprint>) {
    match item {
        BoardItem::Track(track) => draw_track(ctx, sink, track, None),
        BoardItem::Arc(arc) => draw_track(ctx, sink, &arc.track, Some(arc.mid)),
        BoardItem::Via(via) => draw_via(ctx, sink, via),
        BoardItem::Pad(pad) => draw_pad(ctx, sink, pad, fp),
        BoardItem::Shape(shape) => draw_shape(ctx, sink, shape, fp.map(|f| f.transform)),
        BoardItem::Zone(zone) => draw_zone(ctx, sink, zone),
        BoardItem::Text(_)
        | BoardItem::Field(_)
        | BoardItem::TextBox(_)
        | BoardItem::Table(_)
        | BoardItem::Dimension(_) => text::draw_text(ctx, sink, item, fp),
        BoardItem::Footprint(fp) => draw_footprint(ctx, sink, fp),
        BoardItem::Point(_)
        | BoardItem::Target(_)
        | BoardItem::Group(_)
        | BoardItem::Generator(_)
        | BoardItem::Constraint(_)
        | BoardItem::DrillChart(_)
        | BoardItem::DrillMap(_)
        | BoardItem::Barcode(_)
        | BoardItem::ReferenceImage(_) => {}
    }
}

fn draw_footprint(ctx: &Context, sink: &mut Sink, fp: &Footprint) {
    for id in &fp.zones {
        if let Some(item) = ctx.board.item(id) {
            draw_item(ctx, sink, item, Some(fp));
        }
    }
    for id in &fp.drawings {
        if let Some(item) = ctx.board.item(id) {
            draw_item(ctx, sink, item, Some(fp));
        }
    }
    for id in &fp.pads {
        if let Some(item) = ctx.board.item(id) {
            draw_item(ctx, sink, item, Some(fp));
        }
    }
    for id in &fp.fields {
        if let Some(item) = ctx.board.item(id) {
            draw_item(ctx, sink, item, Some(fp));
        }
    }
}

/// `draw( const PCB_TRACK* )` and `draw( const PCB_ARC* )`: the track on its layer, and on
/// the mask layer as well when it has a solder-mask opening.
fn draw_track(ctx: &Context, sink: &mut Sink, track: &Track, mid: Option<Vector2I>) {
    let width = f64::from(track.width);
    let shape = |m: &mut Mesh, w: f64| {
        let (s, e) = (point(track.start), point(track.end));
        match mid.and_then(|mid| ArcGeom::through(s, point(mid), e)) {
            Some(arc) => m.add_arc(&arc, w, ctx.max_error),
            None => m.add_segment(s, e, w, ctx.max_error),
        }
    };
    sink.draw(RenderLayer::Board(track.layer), |m| shape(m, width));
    if let Some(mask) = mask_layer(track.layer, track.has_solder_mask) {
        let w = width + 2.0 * f64::from(ctx.mask_expansion(track.solder_mask_margin));
        sink.draw(RenderLayer::Board(mask), |m| shape(m, w));
    }
}

/// The mask layer over a copper layer, for an item with a solder-mask opening.
fn mask_layer(layer: PcbLayerId, has_solder_mask: bool) -> Option<PcbLayerId> {
    match (has_solder_mask, layer) {
        (true, PcbLayerId::F_CU) => Some(PcbLayerId::F_MASK),
        (true, PcbLayerId::B_CU) => Some(PcbLayerId::B_MASK),
        _ => None,
    }
}

/// `PCB_VIA::FlashLayer` without connectivity.
fn via_flashes(via: &Via, layer: PcbLayerId) -> bool {
    let (top, bottom) = via.layer_pair();
    match via.padstack.unconnected_layer_mode {
        UnconnectedLayerMode::KeepAll => true,
        UnconnectedLayerMode::StartEndOnly => layer == top || layer == bottom,
        UnconnectedLayerMode::RemoveAll | UnconnectedLayerMode::RemoveExceptStartAndEnd => {
            layer == top
                || layer == bottom
                || layer == PcbLayerId::F_CU
                || layer == PcbLayerId::B_CU
        }
    }
}

/// `draw( const PCB_VIA* )`: the annular ring on each copper layer it flashes, the hole wall
/// and the hole.
fn draw_via(ctx: &Context, sink: &mut Sink, via: &Via) {
    let center = point(via.position);
    // As `PCB_VIA::GetDrillValue` reads it, the net class is the board's default one: the
    // project file's class assignments aren't part of the board model.
    let netclass = &ctx.board.design_settings.net_settings.default_netclass;
    let drill = f64::from(via.drill_value((netclass.via_drill, netclass.microvia_drill)));
    for layer in via.copper_layers(ctx.copper_count) {
        if !ctx.enabled.contains(layer) || !via_flashes(via, layer) {
            continue;
        }
        let width = f64::from(via.width(layer));
        // `annular_width = KiROUND( ( width - drill ) / 2.0 )`, drawn as a ring out to the
        // via's edge.
        let annular = ((width - drill) / 2.0).round();
        let outer = width / 2.0;
        sink.draw(RenderLayer::ViaCopper(layer), |m| {
            m.add_ring(center, outer - annular, outer, ctx.max_error)
        });
    }
    if drill <= 0.0 {
        return;
    }
    // `draw( const PCB_VIA* )` clamps the wall to `GetWidth( layerTop )`, the top of the via's
    // layer pair.
    let width = f64::from(via.width(via.layer_pair().0));
    let radius = drill / 2.0;
    let wall = (radius + HOLE_WALL_THICKNESS * HOLE_WALL_PAINTING_MULTIPLIER).min(width / 2.0);
    if wall > radius {
        sink.draw(RenderLayer::ViaHoleWalls, |m| {
            m.add_ring(center, radius, wall, ctx.max_error)
        });
    }
    sink.draw(RenderLayer::ViaHoles, |m| {
        m.add_circle(center, radius, ctx.max_error)
    });
}

/// `PAD::FlashLayer` without connectivity, for a copper layer.
fn pad_flashes_copper(pad: &Pad, layer: PcbLayerId, t: Option<&TransformTrs>) -> bool {
    match pad.attribute() {
        PadAttrib::Npth => {
            let shape = pad.shape(layer);
            let size = pad.size(layer, t);
            let drill = pad.drill_size(t);
            let centred = pad.offset(layer, t) == Vector2I::new(0, 0);
            let hole = pad.padstack.drill.shape;
            !(centred
                && ((shape == PadShape::Circle && hole == DrillShape::Circle && drill.x >= size.x)
                    || (shape == PadShape::Oval
                        && hole == DrillShape::Oblong
                        && drill.x >= size.x
                        && drill.y >= size.y)))
        }
        PadAttrib::Pth => match pad.padstack.unconnected_layer_mode {
            UnconnectedLayerMode::KeepAll => true,
            UnconnectedLayerMode::StartEndOnly => {
                layer == pad.padstack.drill.start || layer == pad.padstack.drill.end
            }
            UnconnectedLayerMode::RemoveAll | UnconnectedLayerMode::RemoveExceptStartAndEnd => {
                layer == PcbLayerId::F_CU || layer == PcbLayerId::B_CU
            }
        },
        _ => true,
    }
}

/// `draw( const PAD* )`: the hole and its wall, the shape on each copper layer it flashes,
/// and the shape on its technical layers, grown by the paste margin on paste layers.
fn draw_pad(ctx: &Context, sink: &mut Sink, pad: &Pad, fp: Option<&Footprint>) {
    let t = fp.map(|f| f.transform);
    let t = t.as_ref();
    let layers = pad.layer_set();

    // Holes.
    if let Some((a, b, width)) = effective_hole_shape(pad, t) {
        let (a, b, w) = (point(a), point(b), f64::from(width));
        if pad.attribute() == PadAttrib::Pth {
            let size = pad.size(PcbLayerId::F_CU, t);
            let lw = (HOLE_WALL_THICKNESS * HOLE_WALL_PAINTING_MULTIPLIER)
                .min(f64::from(size.x) / 2.0)
                .min(f64::from(size.y) / 2.0);
            if lw > 0.0 {
                sink.draw(RenderLayer::PadHoleWalls, |m| {
                    if a == b {
                        m.add_ring(a, w / 2.0, w / 2.0 + lw, ctx.max_error);
                    } else {
                        m.add_segment(a, b, w + 2.0 * lw, ctx.max_error);
                    }
                });
            }
            sink.draw(RenderLayer::PadPlatedHoles, |m| {
                m.add_segment(a, b, w, ctx.max_error)
            });
        } else if pad.attribute() == PadAttrib::Npth {
            sink.draw(RenderLayer::NonPlatedHoles, |m| {
                m.add_segment(a, b, w, ctx.max_error)
            });
        }
    }

    // Copper.
    for layer in (LayerSet(layers.0 & LayerSet::all_cu_mask().0 & ctx.enabled.0)).seq() {
        if pad_flashes_copper(pad, layer, t) {
            draw_pad_shape(
                ctx,
                sink,
                pad,
                t,
                PadTarget {
                    layer,
                    target: RenderLayer::PadCopper(layer),
                    margin: (0, 0),
                },
            );
        }
    }

    // Technical layers.
    for layer in PAD_TECH_LAYERS {
        if !layers.contains(layer) || !ctx.enabled.contains(layer) {
            continue;
        }
        // `FlashLayer`: a plated pad always opens the mask; on its other technical layers it
        // follows its copper on that side.
        let side = if is_front_layer(layer) {
            Some(PcbLayerId::F_CU)
        } else if is_back_layer(layer) {
            Some(PcbLayerId::B_CU)
        } else {
            None
        };
        if let Some(cu) = side
            && pad.attribute() == PadAttrib::Pth
            && layer != PcbLayerId::F_MASK
            && layer != PcbLayerId::B_MASK
            && !pad_flashes_copper(pad, cu, t)
        {
            continue;
        }
        // The mask opening draws at the pad's size in filled mode; paste shrinks or grows.
        let margin = if layer == PcbLayerId::F_PASTE || layer == PcbLayerId::B_PASTE {
            let m = solder_paste_margin(pad, layer, fp.map(|f| (f, &f.transform)), ctx.board);
            (m.x, m.y)
        } else {
            (0, 0)
        };
        draw_pad_shape(
            ctx,
            sink,
            pad,
            t,
            PadTarget {
                layer,
                target: RenderLayer::PadTech(layer),
                margin,
            },
        );
    }
}

/// Where one pad shape goes: the pad's layer, the drawing layer, and the margin it grows by
/// on each side.
struct PadTarget {
    layer: PcbLayerId,
    target: RenderLayer,
    margin: (i32, i32),
}

/// One pad shape on one layer. `fp_t` is its footprint's transform.
fn draw_pad_shape(
    ctx: &Context,
    sink: &mut Sink,
    pad: &Pad,
    fp_t: Option<&TransformTrs>,
    to: PadTarget,
) {
    let PadTarget {
        layer,
        target,
        margin,
    } = to;
    // A pad reads its board-frame geometry through the pad API, so nothing else moves it.
    let t = sink.transform.take();
    let size = pad.size(layer, fp_t);
    let shape = pad.shape(layer);
    let radius = round_rect_radius(pad, layer, size);
    let (mx, my) = margin;
    let (size, radius, clearance) = if (mx != my && shape != PadShape::Custom)
        || (shape == PadShape::RoundRect && (mx < 0 || my < 0))
    {
        let grown = Vector2I::new(size.x.saturating_add(2 * mx), size.y.saturating_add(2 * my));
        if grown.x <= 0 || grown.y <= 0 {
            sink.transform = t;
            return;
        }
        let radius = if shape == PadShape::RoundRect {
            (radius + mx.max(my)).max(0)
        } else {
            radius
        };
        (grown, radius, 0)
    } else if shape == PadShape::Custom {
        (size, radius, 0)
    } else {
        (size, radius, mx)
    };
    if size.x <= 0 && size.y <= 0 && shape != PadShape::Custom {
        sink.transform = t;
        return;
    }
    let poly = transform_shape_to_polygon(pad, layer, fp_t, size, radius, clearance, ctx.max_error);
    match poly {
        PadPolygon::Convex(points) => {
            let pts: Vec<Point> = points.into_iter().map(point).collect();
            sink.draw(target, |m| m.add_convex(&pts));
        }
        PadPolygon::Custom {
            anchor,
            angle,
            origin,
        } => {
            let pts: Vec<Point> = anchor.into_iter().map(point).collect();
            sink.draw(target, |m| m.add_convex(&pts));
            let frame = TransformTrs {
                translate: origin,
                rotate: angle,
                ..TransformTrs::default()
            };
            sink.transform = Some(frame);
            for primitive in pad.padstack.primitives(layer) {
                if primitive.is_proxy_item {
                    continue;
                }
                let mut shape = primitive.shape.clone();
                // Primitives fill whatever their own fill says and draw on the pad's layer.
                shape.layer = layer;
                draw_shape_on(ctx, sink, &shape, target);
            }
        }
    }
    sink.transform = t;
}

/// `draw( const PCB_SHAPE* )`: the shape on its layer, and on the mask layer as well when it
/// has a solder-mask opening. A footprint's shapes are in its library frame and drawn through
/// its transform.
fn draw_shape(ctx: &Context, sink: &mut Sink, shape: &Shape, t: Option<TransformTrs>) {
    let previous = std::mem::replace(&mut sink.transform, t);
    draw_shape_on(ctx, sink, shape, RenderLayer::Board(shape.layer));
    if let Some(mask) = mask_layer(shape.layer, shape.has_solder_mask) {
        let mut grown = shape.clone();
        grown.stroke.width = grown
            .stroke
            .width
            .saturating_add(2 * ctx.mask_expansion(shape.solder_mask_margin));
        draw_shape_on(ctx, sink, &grown, RenderLayer::Board(mask));
    }
    sink.transform = previous;
}

/// The points of a chain with its arcs cut into pieces.
fn chain_points(chain: &ShapeLineChain, max_error: i32) -> Vec<Point> {
    debug_assert!(chain.check().is_ok(), "{:?}", chain.check());
    let pts = &chain.points;
    let n = pts.len();
    let mut out = Vec::with_capacity(n);
    let mut i = 0;
    while i < n {
        let arc = chain.shapes.get(i).and_then(|&(a, b)| {
            [b, a].into_iter().find_map(|k| {
                let arc = chain.arcs.get(usize::try_from(k).ok()?)?;
                let (m, e) = (pts.get(i + 1)?, pts.get(i + 2)?);
                (pts[i] == arc.start && *m == arc.mid && *e == arc.end).then_some(*arc)
            })
        });
        match arc.and_then(|a| ArcGeom::through(point(a.start), point(a.mid), point(a.end))) {
            Some(geom) => {
                let flat = geom.flatten(max_error);
                out.extend_from_slice(&flat[..flat.len() - 1]);
                i += 2;
            }
            None => {
                out.push(point(pts[i]));
                i += 1;
            }
        }
    }
    out
}

/// A polygon set's outlines and holes, flattened.
fn poly_contours(set: &ShapePolySet, max_error: i32) -> Vec<Vec<Point>> {
    set.polys
        .iter()
        .flat_map(|poly| poly.iter())
        .map(|chain| chain_points(chain, max_error))
        .collect()
}

/// A cubic Bezier as points, in even steps fine enough for `max_error`.
fn bezier_points(p: [Point; 4], max_error: i32) -> Vec<Point> {
    let hull: f64 = p
        .windows(2)
        .map(|w| (w[1].0 - w[0].0).hypot(w[1].1 - w[0].1))
        .sum();
    let steps = ((hull / f64::from(max_error.max(1))).sqrt().ceil() as usize).clamp(2, 512);
    (0..=steps)
        .map(|k| {
            let t = k as f64 / steps as f64;
            let u = 1.0 - t;
            let (a, b, c, d) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            (
                a * p[0].0 + b * p[1].0 + c * p[2].0 + d * p[3].0,
                a * p[0].1 + b * p[1].1 + c * p[2].1 + d * p[3].1,
            )
        })
        .collect()
}

/// An ellipse or an elliptical arc as points: `C + R(rotation) (a cos t, b sin t)`.
fn ellipse_points(shape: &Shape, arc: bool, max_error: i32) -> Vec<Point> {
    let e = &shape.ellipse;
    let (a, b) = (f64::from(e.major_radius), f64::from(e.minor_radius));
    let (t0, mut t1) = if arc {
        (e.start_angle.0, e.end_angle.0)
    } else {
        (0.0, 360.0)
    };
    if t1 <= t0 {
        t1 += 360.0;
    }
    let segs = crate::convert_basic_shapes_to_polygon::get_arc_to_segment_count(
        lf_geom::ki_round(a.max(b)),
        max_error,
        t1 - t0,
    )
    .max(8) as usize;
    let c = point(e.center);
    let (cr, sr) = {
        // `RotatePoint` turns counter-clockwise on a Y-down screen.
        let r = -e.rotation.0.to_radians();
        (r.cos(), r.sin())
    };
    let count = if arc { segs + 1 } else { segs };
    (0..count)
        .map(|k| {
            let t = (t0 + (t1 - t0) * k as f64 / segs as f64).to_radians();
            let (x, y) = (a * t.cos(), b * t.sin());
            (c.0 + x * cr - y * sr, c.1 + x * sr + y * cr)
        })
        .collect()
}

/// Draws a shape's outline and fill on `target`, through the sink's transform.
fn draw_shape_on(ctx: &Context, sink: &mut Sink, shape: &Shape, target: RenderLayer) {
    let err = ctx.max_error;
    let width = f64::from(shape.stroke.width.max(0));
    let filled = shape.fill == FillMode::FilledShape;
    let (s, e) = (point(shape.start), point(shape.end));
    match shape.kind {
        ShapeKind::Segment => sink.draw(target, |m| m.add_segment(s, e, width, err)),
        ShapeKind::Rectangle => {
            let corners: Vec<Point> = if shape.corner_radius > 0 {
                let (x0, x1) = (
                    shape.start.x.min(shape.end.x),
                    shape.start.x.max(shape.end.x),
                );
                let (y0, y1) = (
                    shape.start.y.min(shape.end.y),
                    shape.start.y.max(shape.end.y),
                );
                let size = Vector2I::new(x1.wrapping_sub(x0), y1.wrapping_sub(y0));
                let centre = Vector2I::new(x0 + size.x / 2, y0 + size.y / 2);
                transform_round_chamfered_rect_to_polygon(
                    RectPlacement {
                        position: centre,
                        size,
                        rotation: lf_geom::EdaAngle(0.0),
                    },
                    shape.corner_radius.min(size.x.min(size.y) / 2),
                    (0.0, 0),
                    0,
                    err,
                )
                .into_iter()
                .map(point)
                .collect()
            } else {
                vec![s, (e.0, s.1), e, (s.0, e.1)]
            };
            sink.draw(target, |m| {
                if filled {
                    m.add_polygons(std::slice::from_ref(&corners));
                }
                m.add_polyline(&corners, true, width, err);
            });
        }
        ShapeKind::Arc => {
            let mid = point(shape.arc_mid);
            sink.draw(target, |m| match ArcGeom::through(s, mid, e) {
                Some(arc) => m.add_arc(&arc, width, err),
                None => m.add_segment(s, e, width, err),
            });
        }
        ShapeKind::Circle => {
            let r = (e.0 - s.0).hypot(e.1 - s.1);
            sink.draw(target, |m| {
                if filled {
                    m.add_circle(s, r, err);
                }
                if width > 0.0 {
                    m.add_ring(s, (r - width / 2.0).max(0.0), r + width / 2.0, err);
                }
            });
        }
        ShapeKind::Poly => {
            let contours = poly_contours(&shape.poly, err);
            sink.draw(target, |m| {
                if filled {
                    m.add_polygons(&contours);
                }
                for c in &contours {
                    m.add_polyline(c, true, width, err);
                }
            });
        }
        ShapeKind::Bezier => {
            let pts = bezier_points([s, point(shape.bezier_c1), point(shape.bezier_c2), e], err);
            sink.draw(target, |m| m.add_polyline(&pts, false, width, err));
        }
        ShapeKind::Ellipse | ShapeKind::EllipseArc => {
            let arc = shape.kind == ShapeKind::EllipseArc;
            let pts = ellipse_points(shape, arc, err);
            sink.draw(target, |m| {
                if filled && !arc {
                    m.add_polygons(std::slice::from_ref(&pts));
                }
                m.add_polyline(&pts, !arc, width, err);
            });
        }
    }
}

/// `draw( const ZONE* )`: the stored fill of each layer, on that layer's zone layer. A
/// footprint's zone fills are already in the board frame.
fn draw_zone(ctx: &Context, sink: &mut Sink, zone: &Zone) {
    let previous = sink.transform.take();
    for (layer, fill) in &zone.filled {
        // Zone fills are already approximated; flattening is only for stored arcs.
        let contours = poly_contours(fill, ctx.max_error);
        sink.draw(RenderLayer::Zone(*layer), |m| m.add_polygons(&contours));
    }
    sink.transform = previous;
}

/// The edges of a footprint's courtyard, in board units, when they close: its own side's
/// courtyard, or the other side's when its own has none.
fn courtyard_edges(ctx: &Context, fp: &Footprint) -> Option<Vec<(Point, Point)>> {
    let (own, other) = if fp.is_flipped() {
        (PcbLayerId::B_CRTYD, PcbLayerId::F_CRTYD)
    } else {
        (PcbLayerId::F_CRTYD, PcbLayerId::B_CRTYD)
    };
    [own, other]
        .into_iter()
        .map(|layer| courtyard_on(ctx, fp, layer))
        .find(|edges| !edges.is_empty())
        .filter(|edges| closes(edges))
}

fn courtyard_on(ctx: &Context, fp: &Footprint, layer: PcbLayerId) -> Vec<(Point, Point)> {
    let err = ctx.max_error;
    let t = &fp.transform;
    let map = |p: Point| t.apply_f64(p.0, p.1);
    let mut edges = Vec::new();
    let ring = |pts: &[Point], closed: bool, edges: &mut Vec<(Point, Point)>| {
        for w in pts.windows(2) {
            edges.push((map(w[0]), map(w[1])));
        }
        if closed && pts.len() > 2 {
            edges.push((map(pts[pts.len() - 1]), map(pts[0])));
        }
    };
    for id in &fp.drawings {
        let Some(BoardItem::Shape(shape)) = ctx.board.item(id) else {
            continue;
        };
        if shape.layer != layer {
            continue;
        }
        let (s, e) = (point(shape.start), point(shape.end));
        match shape.kind {
            ShapeKind::Segment => ring(&[s, e], false, &mut edges),
            ShapeKind::Rectangle => ring(&[s, (e.0, s.1), e, (s.0, e.1)], true, &mut edges),
            ShapeKind::Arc => match ArcGeom::through(s, point(shape.arc_mid), e) {
                Some(arc) => {
                    let mut pts = arc.flatten(err);
                    // Keep the exact ends so neighbouring edges meet.
                    if let Some(first) = pts.first_mut() {
                        *first = s;
                    }
                    if let Some(last) = pts.last_mut() {
                        *last = e;
                    }
                    ring(&pts, false, &mut edges);
                }
                None => ring(&[s, e], false, &mut edges),
            },
            ShapeKind::Circle => {
                let r = (e.0 - s.0).hypot(e.1 - s.1);
                if let Some(arc) =
                    ArcGeom::around(s, (s.0 + r, s.1), (s.0 - r, s.1), (s.0 + r, s.1))
                {
                    let mut pts = arc.flatten(err);
                    pts.pop();
                    ring(&pts, true, &mut edges);
                }
            }
            ShapeKind::Poly => {
                for c in poly_contours(&shape.poly, err) {
                    ring(&c, true, &mut edges);
                }
            }
            ShapeKind::Bezier => {
                let pts =
                    bezier_points([s, point(shape.bezier_c1), point(shape.bezier_c2), e], err);
                ring(&pts, false, &mut edges);
            }
            ShapeKind::Ellipse | ShapeKind::EllipseArc => {
                let arc = shape.kind == ShapeKind::EllipseArc;
                ring(&ellipse_points(shape, arc, err), !arc, &mut edges);
            }
        }
    }
    edges.retain(|(a, b)| a != b);
    edges
}

/// Whether edges close: every end is shared by an even number of edges, to within a
/// nanometre.
fn closes(edges: &[(Point, Point)]) -> bool {
    let key = |p: Point| (p.0.round() as i64, p.1.round() as i64);
    let mut ends: HashMap<(i64, i64), usize> = HashMap::new();
    for (a, b) in edges {
        *ends.entry(key(*a)).or_default() += 1;
        *ends.entry(key(*b)).or_default() += 1;
    }
    !edges.is_empty() && ends.values().all(|n| n % 2 == 0)
}
