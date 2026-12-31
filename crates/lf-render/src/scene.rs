// Ported from KiCad: pcbnew/pcb_painter.cpp (PCB_PAINTER::draw for PCB_TRACK, PCB_ARC, PCB_VIA, PAD, PCB_SHAPE and ZONE; getLineThickness), pcbnew/pad.cpp (PAD::ViewGetLayers, PAD::FlashLayer), pcbnew/pcb_track.cpp (PCB_VIA::ViewGetLayers, PCB_TRACK::ViewGetLayers), pcbnew/zone.cpp (ZONE::ViewGetLayers), include/advanced_config.h and common/advanced_config.cpp (m_HoleWallThickness, m_HoleWallPaintingMultiplier) @ 97647cd
// Deliberate differences: the scene holds triangles, one mesh per drawing layer, rather than GAL calls, so curves are cut into straight pieces at the board's maximum error. Text, fields and dimension text are drawn by the `text` module, a dimension's shapes by the `dimension` module, text boxes, tables and drill charts by the `table` module, and points, targets, drill maps and the drill marks pads and vias draw for them by the `marker` module. Every update resolves the drill marks of the holes it touches again (when the board has a drill map) and draws again the pads and vias whose marks changed, where KiCad rebuilds its cache when the board's drill generation moves. Pad numbers and the net names of pads, vias and tracks are drawn by the `netname` module for the view `Scene::set_view` gives, each item's tagged with its level of detail. Reference images are drawn by the `image` module, each decode kept by a hash of the image's bytes until no image on the board uses it, and barcodes by the `barcode` module; of the generators, only a via-stitching area draws anything of its own (its outline). A drill map is drawn again whenever what an update rebuilds drew on Edge.Cuts, where KiCad watches the board outline's generation. Dashed and dotted lines are cut by the `dashes` module, hatch fills aren't drawn, and line endings are drawn by the `line_ending` module. A zone's outline is stroked on a layer of its own (a rule area's on another), and a teardrop's fill too, so the zone display mode can move or hide them without a rebuild; zone hatch lines aren't drawn. Each footprint child's triangles are filed under its own id as well as the footprint's, and the scene keeps the net of each item on copper, so a selection or net highlight picks them out without a rebuild. Blind and buried via holes draw in one colour rather than KiCad's two half circles, and a via's solder-mask opening takes the board's mask expansion, as no DRC rules are evaluated. A pad's or via's copper layers (`FlashLayer`) are the connectivity engine's answer the scene is given (`SceneOptions::flashing`); what an update doesn't draw again keeps the layers it was drawn with, so a dragged item keeps its own until the drop. A footprint's drawings are tessellated in its library frame and then moved, so a footprint scaled differently along its axes stretches its line widths too. Bezier curves and ellipses are cut into even steps. A removed item's triangles are blanked in place and compacted later, rather than the layer being rebuilt. A drag preview draws moved copies of the dragged items into meshes of its own (the `preview` module), leaving the scene's as they are, where KiCad's move tool moves the items themselves.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The scene: a triangle mesh per drawing layer, built from the board model, with a record
//! of which item drew which triangles so an edit rebuilds only those.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use lf_board::padstack::{PadShape, is_back_layer, is_front_layer};
use lf_board::{
    Board, BoardChild, BoardItem, FillMode, Flashing, Footprint, ItemId, ItemTransform, LayerSet,
    Pad, PadAttrib, PcbLayerId, Shape, ShapeKind, TitleBlock, Track, Via, Zone,
    ZoneBorderDisplayStyle,
};
mod barcode;
mod dashes;
mod dimension;
mod image;
mod line_ending;
mod marker;
mod netname;
mod preview;
pub use netname::StepResult;
pub(crate) use netname::printable_char_count;
pub(crate) use preview::IndexOrder;
pub use preview::{PREVIEW_SETTLE_MS, Preview};
mod table;
#[cfg(test)]
mod tests;
mod text;

use lf_board::net_settings::NetSettings;
use lf_geom::{TransformTrs, Vector2I};
use lf_inspect::Inspector;
use lf_inspect::image_decode::Decoded;

use crate::layers::{PAD_TECH_LAYERS, RenderLayer, draw_order};
use crate::tessellate::{ArcGeom, Mesh, NO_OFFSET, Offset, Point, pack_offset, unpack_offset};
use lf_board::pad_shape::{
    PadPolygon, effective_hole_shape, round_rect_radius, solder_mask_expansion,
    solder_paste_margin, transform_shape_to_polygon,
};
use lf_board::solder_mask::mask_over;
use lf_board::text_vars::TextReads;
use lf_geom::flatten::{bezier_points, poly_contours};
use lf_geom::shape_polygon::{RectPlacement, transform_round_chamfered_rect_to_polygon};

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
#[derive(Debug, Clone, Copy, PartialEq)]
struct Span {
    owner: ItemId,
    /// The item that drew it: the owner, or the footprint child being drawn.
    item: ItemId,
    /// The item that drew it was removed: its triangles are blanked and wait for compaction.
    dead: bool,
    /// `ViewGetLOD` of what drew it: the view scale it shows above. 0 is `LOD_SHOW`.
    lod: f64,
    /// For a text on a layer of neither side: how it is reflected to read on a flipped view.
    flip: Option<FlipAxis>,
    vertices: (u32, u32),
    indices: (u32, u32),
}

/// The line a text is reflected across to read on a flipped view: through `at`, across the
/// text's baseline direction `dir` (a unit vector). `draw( const PCB_TEXT* )` and its kin draw
/// a text that isn't side-specific on a flipped view mirrored (`attrs.m_Mirrored` toggled) at
/// a moved anchor; the stroke font mirrors a text about its anchor, so that is the text as it
/// was, reflected across the line through the midpoint of the two anchors.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FlipAxis {
    pub at: (f64, f64),
    pub dir: (f64, f64),
}

impl FlipAxis {
    /// A point reflected across the axis.
    fn point(&self, p: (f64, f64)) -> (f64, f64) {
        let (dx, dy) = (p.0 - self.at.0, p.1 - self.at.1);
        let along = dx * self.dir.0 + dy * self.dir.1;
        (
            p.0 - 2.0 * along * self.dir.0,
            p.1 - 2.0 * along * self.dir.1,
        )
    }

    /// A direction reflected: an offset.
    fn vector(&self, v: (f64, f64)) -> (f64, f64) {
        let along = v.0 * self.dir.0 + v.1 * self.dir.1;
        (
            v.0 - 2.0 * along * self.dir.0,
            v.1 - 2.0 * along * self.dir.1,
        )
    }
}

/// Appends a span's triangles from `from` to `out`, reflected by its flip axis when `flip` is
/// set, and gives the indices' end in `out`.
fn copy_span(out: &mut Mesh, from: &Mesh, span: &Span, flip: bool) -> u32 {
    let (v0, v1) = (span.vertices.0 as usize, span.vertices.1 as usize);
    let base = out.vertices.len() as u32;
    let axis = span.flip.filter(|_| flip);
    match axis {
        Some(a) => out.vertices.extend(from.vertices[v0..v1].iter().map(|v| {
            let p = a.point((f64::from(v[0]), f64::from(v[1])));
            [p.0 as f32, p.1 as f32]
        })),
        None => out.vertices.extend_from_slice(&from.vertices[v0..v1]),
    }
    if !from.offsets.is_empty() {
        match axis {
            Some(a) => out.offsets.extend(from.offsets[v0..v1].iter().map(|o| {
                if *o == NO_OFFSET {
                    NO_OFFSET
                } else {
                    pack_offset(a.vector(unpack_offset(*o)))
                }
            })),
            None => out.offsets.extend_from_slice(&from.offsets[v0..v1]),
        }
    }
    // A reflection turns the triangles over; the pipeline culls neither face.
    let (i0, i1) = (span.indices.0 as usize, span.indices.1 as usize);
    out.indices.extend(
        from.indices[i0..i1]
            .iter()
            .map(|i| i - span.vertices.0 + base),
    );
    out.indices.len() as u32
}

/// A layer mesh's indices in level-of-detail order: see [`LayerMesh::lod_runs`].
#[derive(Debug, Clone, PartialEq)]
pub struct LodRuns {
    /// The live indices, the lowest level's first.
    pub indices: Vec<u32>,
    /// Each level, lowest first, with the number of indices up to the end of its run.
    pub runs: Vec<(f64, u32)>,
}

/// One drawing layer's triangles, in board units.
#[derive(Debug, Clone, Default)]
pub struct LayerMesh {
    mesh: Mesh,
    spans: Vec<Span>,
    stamp: u64,
    /// How many indices belong to dead spans.
    dead_indices: usize,
    /// While it stays the same (and isn't 0), the mesh has changed only by triangles added at
    /// the end and the runs in `blanked`, so a renderer that holds it from earlier can write
    /// just those. 0 for a mesh that doesn't keep track (one built whole, as net names are).
    base: u64,
    /// The runs of indices blanked since `base` was taken, in the order they were.
    blanked: Vec<(u32, u32)>,
}

/// Equal when they hold the same triangles at the same stamp: what a renderer was told of
/// their changes doesn't count.
impl PartialEq for LayerMesh {
    fn eq(&self, other: &LayerMesh) -> bool {
        self.mesh == other.mesh
            && self.spans == other.spans
            && self.stamp == other.stamp
            && self.dead_indices == other.dead_indices
    }
}

impl LayerMesh {
    /// Vertex positions in board units.
    pub fn vertices(&self) -> &[[f32; 2]] {
        &self.mesh.vertices
    }

    /// Each vertex's offset from its stroke's centre line, packed (see
    /// [`crate::tessellate::pack_offset`]); zero for fills, and empty for a layer of fills
    /// alone. The renderer widens strokes thinner than a pixel with them.
    pub fn offsets(&self) -> &[Offset] {
        &self.mesh.offsets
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

    /// What has changed since the mesh was held with `base`: the runs of indices blanked since,
    /// in order, the earlier `seen` of them left out. `None` when the mesh changed in another
    /// way, so it must be taken whole (see [`LayerMesh::base`]). Whatever it gives, triangles
    /// may also have been added after the vertices and indices held.
    pub(crate) fn blanked_since(&self, base: u64, seen: usize) -> Option<&[(u32, u32)]> {
        (base != 0 && base == self.base).then(|| self.blanked.get(seen..).unwrap_or_default())
    }

    /// Stays the same, and isn't 0, while the mesh changes only by triangles added at its end
    /// and runs of indices blanked in place.
    pub(crate) fn base(&self) -> u64 {
        self.base
    }

    /// Whether some of its triangles show only when zoomed in: see [`LayerMesh::lod_runs`].
    pub(crate) fn has_lods(&self) -> bool {
        self.spans.iter().any(|s| !s.dead && s.lod != 0.0)
    }

    /// How many runs of indices have been blanked since [`LayerMesh::base`] was taken.
    pub(crate) fn blanked_count(&self) -> usize {
        self.blanked.len()
    }

    /// `[x_min, y_min, x_max, y_max]` in board units, or `None` with no triangles.
    pub fn bounds(&self) -> Option<[f64; 4]> {
        self.mesh.bounds()
    }

    /// The total area of the triangles, in square board units.
    pub fn area(&self) -> f64 {
        self.mesh.area()
    }

    /// For a mesh some of whose triangles show only when zoomed in (net names): its live
    /// indices ordered by level of detail, lowest first, and for each level the number of
    /// indices up to the end of its run. A view at scale `s` draws the indices of the runs
    /// whose level is below `s` (`VIEW::IsShownAtScale`), which is a prefix. `None` when every
    /// triangle always shows.
    pub fn lod_runs(&self) -> Option<LodRuns> {
        if self.spans.iter().all(|s| s.dead || s.lod == 0.0) {
            return None;
        }
        let mut live: Vec<&Span> = self.spans.iter().filter(|s| !s.dead).collect();
        live.sort_by(|a, b| a.lod.total_cmp(&b.lod));
        let mut indices = Vec::with_capacity(self.mesh.indices.len() - self.dead_indices);
        let mut runs: Vec<(f64, u32)> = Vec::new();
        for span in live {
            let (i0, i1) = (span.indices.0 as usize, span.indices.1 as usize);
            indices.extend_from_slice(&self.mesh.indices[i0..i1]);
            let end = indices.len() as u32;
            match runs.last_mut() {
                Some((lod, n)) if *lod == span.lod => *n = end,
                _ => runs.push((span.lod, end)),
            }
        }
        Some(LodRuns { indices, runs })
    }

    /// Drops the triangles of `owners`. Their spans are blanked in place (each triangle made
    /// of one vertex, which draws nothing) so the cost is the size of what was removed, not of
    /// the layer; the layer is compacted when a quarter of its indices are dead. Gives whether it
    /// was, which moves the spans.
    fn remove_owners(&mut self, owners: &BTreeSet<ItemId>) -> bool {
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
            if self.base != 0 {
                self.blanked.push(span.indices);
            }
        }
        if !any {
            return false;
        }
        self.stamp = next_stamp();
        if self.dead_indices * 4 > self.mesh.indices.len() {
            self.compact();
            return true;
        }
        false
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
            if !old.offsets.is_empty() {
                self.mesh
                    .offsets
                    .extend_from_slice(&old.offsets[v0 as usize..v1 as usize]);
            }
            self.mesh.indices.extend(
                old.indices[i0 as usize..i1 as usize]
                    .iter()
                    .map(|i| i - v0 + base),
            );
            spans.push(Span {
                owner: span.owner,
                item: span.item,
                dead: false,
                lod: span.lod,
                flip: span.flip,
                vertices: (base, self.mesh.vertices.len() as u32),
                indices: (first, self.mesh.indices.len() as u32),
            });
        }
        self.spans = spans;
        self.dead_indices = 0;
        // Every triangle moved.
        self.blanked.clear();
        if self.base != 0 {
            self.base = next_stamp();
        }
    }
}

#[derive(Debug, Clone, Default)]
struct OwnerInfo {
    layers: BTreeSet<RenderLayer>,
    /// How many polygon fills the tessellator refused while drawing it.
    dropped_polygons: u32,
    /// What its texts read from other footprints and from the board.
    reads: TextReads,
    /// What other footprints' `${REF:TOKEN}` can read of a footprint.
    readable: Option<Vec<(String, String)>>,
    /// The keys of the reference images it drew, in the scene's decode cache.
    image_keys: Vec<u64>,
    /// It and its children that are on a net on copper, whose nets the scene keeps.
    net_items: Vec<ItemId>,
    /// A footprint's children that `parents` maps to it, and those of its groups in
    /// `fp_groups`, so that drawing it again drops just those.
    children: Vec<ItemId>,
    /// For a group or generator: what selecting it draws.
    group: Option<GroupInfo>,
}

/// The triangles a class of emphasised items drew on a layer, and their levels of detail
/// (see [`Scene::emphasised`]).
pub(crate) type Emphasised<C> = (C, Mesh, Vec<(f64, u32)>);

/// A group or generator, as a selection draws it.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct GroupInfo {
    /// `PCB_GROUP::GetName`; empty for a generator.
    pub name: String,
    /// The members, by arena key.
    pub members: Vec<ItemId>,
}

/// A reference image to draw: its pixels and where they go on the board.
#[derive(Debug, Clone, PartialEq)]
pub struct SceneImage {
    /// The top-level item that drew it: the image, or the footprint that holds it.
    pub owner: ItemId,
    /// The board layer it is on; it draws on [`RenderLayer::Bitmap`] of that layer.
    pub layer: PcbLayerId,
    /// The board positions of the image's top-left, top-right, bottom-right and bottom-left
    /// corners, in board units.
    pub quad: [(f64, f64); 4],
    /// The pixels, row by row from the top, four bytes each (RGBA, not premultiplied).
    pub rgba: Arc<[u8]>,
    /// Its width and height in pixels.
    pub size: (u32, u32),
    /// `REFERENCE_IMAGE::GetOpacity`, in `[0, 1]`.
    pub opacity: f64,
    /// Changes whenever the image is drawn again; unique across scenes, so a renderer uploads
    /// each image once per stamp.
    pub stamp: u64,
}

/// The triangles of a board, a mesh per drawing layer, and the order to draw them in.
#[derive(Debug, Clone)]
pub struct Scene {
    layers: BTreeMap<RenderLayer, LayerMesh>,
    /// The reference images drawn, in the order they were drawn.
    images: Vec<SceneImage>,
    /// What each reference image's bytes decoded to, by `image_key`, for the images on the
    /// board.
    decoded: HashMap<u64, Arc<Decoded>>,
    owners: HashMap<ItemId, OwnerInfo>,
    /// Each footprint child's footprint.
    parents: HashMap<ItemId, ItemId>,
    /// The groups and generators inside footprints, which a selection of their own draws.
    fp_groups: HashMap<ItemId, GroupInfo>,
    order: Vec<RenderLayer>,
    /// The project's text variables, which `${NAME}` in a text resolves against.
    text_variables: BTreeMap<String, String>,
    /// The title block and board properties the scene's text last resolved against.
    board_vars: (TitleBlock, BTreeMap<String, String>),
    /// The query core's index of the same board, for picking, built the first time it is
    /// asked for: a scene drawn once for a picture never needs it.
    inspector: OnceLock<Inspector>,
    /// The marks pads and vias drew for the board's drill maps.
    drill: Arc<marker::DrillMarks>,
    /// Pad numbers and net names, drawn for the view: see [`Scene::set_view`].
    names: netname::Names,
    /// The net of each item on a net on copper (`IsConnected() && IsOnCopperLayer()`), which a
    /// net highlight brightens.
    nets: HashMap<ItemId, Arc<str>>,
    /// A stamp taken whenever the scene may have changed, from the same counter as the mesh
    /// stamps, so no two scenes or states share one.
    generation: u64,
    /// Shared with the contexts that draw, so they needn't copy the flashing.
    options: Arc<SceneOptions>,
    /// The drag preview, if one is set.
    preview: Option<Preview>,
    /// How many times preview copies have been drawn.
    preview_draws: u64,
}

/// Ways a scene may draw other than as KiCad's view does, and the connectivity it draws with.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SceneOptions {
    /// Draw as KiCad's plotter does where it differs from the view, for comparing with a plot;
    /// the editor never sets it. The plot opens the solder mask over a pad by its mask margin
    /// (`PlotStandardLayer`'s `GetSolderMaskExpansion`), where the view draws the opening at
    /// the pad's size; and it places text where `FONT::Draw` does (`PLOTTER::Text`), where the
    /// view shifts left- and right-aligned text by 0.16 pen widths
    /// (`PCB_PAINTER::strokeText`).
    pub as_plotted: bool,
    /// Leave pad numbers out of the pads' names (`m_DisplayPadNumbers` off). Change it on a
    /// built scene with [`Scene::set_pad_text`].
    pub hide_pad_numbers: bool,
    /// Leave net names out of the pads' names (`m_NetNames` without pads).
    pub hide_pad_net_names: bool,
    /// Leave net names out of the vias' names (`m_NetNames` off); a blind, buried or micro
    /// via still shows the copper layers it spans. Change it with
    /// [`Scene::set_via_net_names`].
    pub hide_via_net_names: bool,
    /// The copper layers of the pads and vias whose copper depends on what connects to them,
    /// from the connectivity engine (`Connectivity::flashing`). A pad or via it doesn't hold
    /// has copper on every layer it may have it on. [`Scene::update_items`] keeps it current.
    pub flashing: Flashing,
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
        Scene::build_with_options(board, text_variables, SceneOptions::default())
    }

    /// [`Scene::build_with_variables`] with `options`, which change what is drawn from what
    /// the view draws (see [`SceneOptions`]).
    pub fn build_with_options(
        board: &Board,
        text_variables: &BTreeMap<String, String>,
        options: SceneOptions,
    ) -> Scene {
        Scene::build_with_cache(board, text_variables, HashMap::new(), Arc::new(options))
    }

    /// Builds the scene, reusing the decoded images in `decoded`; those no image on the board
    /// uses are dropped.
    fn build_with_cache(
        board: &Board,
        text_variables: &BTreeMap<String, String>,
        decoded: HashMap<u64, Arc<Decoded>>,
        options: Arc<SceneOptions>,
    ) -> Scene {
        let mut scene = Scene {
            generation: next_stamp(),
            layers: BTreeMap::new(),
            images: Vec::new(),
            decoded,
            owners: HashMap::new(),
            parents: HashMap::new(),
            fp_groups: HashMap::new(),
            order: draw_order(PcbLayerId::F_CU),
            text_variables: text_variables.clone(),
            board_vars: (board.title_block.clone(), board.properties.clone()),
            inspector: OnceLock::new(),
            drill: Arc::new(marker::DrillMarks::of(board)),
            names: netname::Names::default(),
            nets: HashMap::new(),
            options,
            preview: None,
            preview_draws: 0,
        };
        let vars = scene.text_variables.clone();
        let drill = scene.drill.clone();
        let options = scene.options.clone();
        let ctx = Context::new(board, &vars, &drill, &options);
        for child in &board.children {
            if let BoardChild::Item(id) = child {
                scene.add_owner(&ctx, *id);
            }
        }
        for mesh in scene.layers.values_mut() {
            mesh.stamp = next_stamp();
        }
        scene.names.settle();
        scene.evict_decoded();
        scene
    }

    /// Drops the decoded images no drawn image uses.
    fn evict_decoded(&mut self) {
        let live: BTreeSet<u64> = self
            .owners
            .values()
            .flat_map(|o| o.image_keys.iter().copied())
            .collect();
        self.decoded.retain(|key, _| live.contains(key));
    }

    /// The project text variables the scene resolves text with.
    pub fn text_variables(&self) -> &BTreeMap<String, String> {
        &self.text_variables
    }

    /// Replaces the project's text variables and redraws the board's text with them. The
    /// scene is rebuilt whole when they changed, so every layer gets a fresh stamp.
    pub fn set_text_variables(&mut self, board: &Board, text_variables: &BTreeMap<String, String>) {
        if *text_variables != self.text_variables {
            // The index survives, with its net settings; only its text is measured again.
            let inspector = self.inspector.take();
            let decoded = std::mem::take(&mut self.decoded);
            let view = self.names.view();
            let preview = self.preview.take();
            *self = Scene::build_with_cache(board, text_variables, decoded, self.options.clone());
            self.preview = preview;
            if let Some(mut inspector) = inspector {
                inspector.set_text_variables(board, text_variables.clone());
                let _ = self.inspector.set(inspector);
            }
            if let Some((viewport, scale)) = view {
                self.lay_out_now(board, viewport, scale);
            }
            self.refresh_preview(board);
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
    /// Drill maps are drawn again when what changed drew on Edge.Cuts before or after, since a
    /// map outlines the board. (An Edge.Cuts shape of zero width draws nothing and goes unseen.)
    /// Pads and vias are drawn again when the marks they draw for the drill maps changed: every
    /// hole's when a map changed, else those whose resolved marks differ. Only the holes `ids`
    /// touch are resolved again, and those of a group whose mark moved when the set of hole
    /// sizes changed.
    ///
    /// A text that reads its own footprint (`${REFERENCE}`, `${VALUE}`) is drawn again with that
    /// footprint only. An id may be a top-level item or a footprint's child (which rebuilds the
    /// whole footprint), and may name an item that is new or has gone.
    ///
    /// `flashing` is the connectivity engine's after the change: `ids` should name the pads
    /// and vias whose copper layers it changed (`Connectivity::take_flash_changes`) as well.
    /// What is drawn again takes its copper layers from it; the rest, a preview's copies
    /// included, keeps those it was drawn with.
    ///
    /// When the update commits a previewed move, call [`Scene::clear_preview`] first: a
    /// preview left set reads its copies again from the moved board and moves the items twice.
    pub fn update_items(&mut self, board: &Board, flashing: &Flashing, ids: &[ItemId]) {
        self.generation = next_stamp();
        if let Some(inspector) = self.inspector.get_mut() {
            inspector.update(board, flashing, ids);
        }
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
        for id in &unknown {
            if let Some(owner) = footprint_of(board, id) {
                owners.insert(owner);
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

        // Pads and vias draw the drill maps' marks: those whose marks changed are drawn again.
        // Only the holes `ids` name are resolved again (see `DrillMarks::update`).
        let holes = Arc::make_mut(&mut self.drill).update(board, ids);
        for hole in holes {
            let owner = match self.parents.get(&hole) {
                Some(parent) => *parent,
                None => footprint_of(board, &hole).unwrap_or(hole),
            };
            owners.insert(owner);
        }

        // What is drawn again takes its copper layers from the engine.
        let options = Arc::make_mut(&mut self.options);
        for id in ids {
            options.flashing.copy_from(flashing, id);
        }
        for owner in &owners {
            options.flashing.copy_from(flashing, owner);
            if let Some(BoardItem::Footprint(fp)) = board.item(owner) {
                for pad in &fp.pads {
                    options.flashing.copy_from(flashing, pad);
                }
            }
        }

        let mut touched = self.redraw(board, &owners);
        // A drill map draws the board outline, so it is drawn again when Edge.Cuts change.
        if touched.contains(&RenderLayer::Board(PcbLayerId::EDGE_CUTS)) {
            let maps: BTreeSet<ItemId> = self
                .owners
                .keys()
                .filter(|id| {
                    !owners.contains(id) && matches!(board.item(id), Some(BoardItem::DrillMap(_)))
                })
                .copied()
                .collect();
            if !maps.is_empty() {
                touched.extend(self.redraw(board, &maps));
            }
        }
        for layer in touched {
            if let Some(mesh) = self.layers.get_mut(&layer) {
                mesh.stamp = next_stamp();
            }
        }
        // The names of what changed, if the view shows them.
        self.names.check_display(board);
        let vars = self.text_variables.clone();
        let drill = self.drill.clone();
        self.names
            .refresh(&Context::new(board, &vars, &drill, &self.options));
        self.refresh_preview(board);
    }

    /// Asks for the pad numbers and net names of a view of `viewport`
    /// (`[x_min, y_min, x_max, y_max]` in board units, as [`crate::Camera::viewport`] gives
    /// it) at view scale `scale` ([`crate::Camera::view_scale`]), as KiCad's `VIEW` draws an
    /// item's net-name layer only once a viewport query finds it and its `ViewGetLOD` passes.
    /// Call it whenever the view changes. It costs a comparison: it starts a layout, or
    /// replaces the one pending, only when the view leaves the region the names shown cover or
    /// its scale leaves their band, and [`Scene::step`] does the work. Gives whether a layout
    /// is pending. Until a layout is swapped in the scene has no names;
    /// [`Scene::update_items`] keeps them up to date with their view.
    pub fn set_view(&mut self, _board: &Board, viewport: [f64; 4], scale: f64) -> bool {
        if !viewport.iter().all(|v| v.is_finite()) || !(scale > 0.0 && scale.is_finite()) {
            return self.names.pending();
        }
        self.names.request(viewport, scale)
    }

    /// Works on the pending net-name layout for about `budget`, doing at least a little, and
    /// swaps it in whole once it is done: until then the names drawn stay as they were.
    /// [`StepResult::Swapped`] says the names changed, and so did [`Scene::generation`].
    ///
    /// A drag preview shifted from where it was drawn counts as work pending: once its drag
    /// has rested [`PREVIEW_SETTLE_MS`], it is drawn again where it is (see
    /// [`Scene::set_preview`]), which reports [`StepResult::Swapped`].
    pub fn step(&mut self, board: &Board, budget: std::time::Duration) -> StepResult {
        let preview = self.step_preview(board);
        if !self.names.pending() {
            return preview;
        }
        let deadline = crate::clock::now_ms() + budget.as_secs_f64() * 1e3;
        let names = self.step_until(board, &crate::clock::now_ms, deadline);
        match (names, preview) {
            (StepResult::Swapped, _) | (_, StepResult::Swapped) => StepResult::Swapped,
            (StepResult::Working, _) | (_, StepResult::Working) => StepResult::Working,
            _ => StepResult::Idle,
        }
    }

    /// [`Scene::set_view`] and the layout done at once, as a picture of one view wants. Gives
    /// whether the names changed.
    pub fn lay_out_now(&mut self, board: &Board, viewport: [f64; 4], scale: f64) -> bool {
        if !self.set_view(board, viewport, scale) {
            return false;
        }
        let mut swapped = false;
        loop {
            match self.step_until(board, &|| 0.0, f64::INFINITY) {
                StepResult::Idle => return swapped,
                StepResult::Working => {}
                StepResult::Swapped => swapped = true,
            }
        }
    }

    fn step_until(&mut self, board: &Board, now: &dyn Fn() -> f64, deadline: f64) -> StepResult {
        let ctx = Context::new(board, &self.text_variables, &self.drill, &self.options);
        if let Some(display) = self.names.take_display() {
            let _ = ctx.display_names.set(display);
        }
        let result = self.names.step(&ctx, now, deadline);
        if let Some(display) = ctx.display_names.into_inner() {
            self.names.keep_display(display);
        }
        if result == StepResult::Swapped {
            self.generation = next_stamp();
            self.refresh_preview(board);
        }
        result
    }

    /// How many items' names have been drawn rather than copied.
    #[cfg(test)]
    pub(crate) fn names_built(&self) -> usize {
        self.names.drawn()
    }

    /// [`Scene::step`] with a clock that runs out after `pieces` pieces of work (a scan chunk,
    /// a drawn item or sixteen copied ones), whatever the machine's speed.
    #[cfg(test)]
    pub(crate) fn step_pieces(&mut self, board: &Board, pieces: usize) -> StepResult {
        // The clock is read after each piece: it reads how many have been done.
        let done = std::cell::Cell::new(0.0);
        let now = || {
            done.set(done.get() + 1.0);
            done.get()
        };
        self.step_until(board, &now, pieces as f64)
    }

    /// How many of the items that draw names are below the top of `scale`'s band, and how many
    /// of them a scan goes through in one piece.
    #[cfg(test)]
    pub(crate) fn name_items_below(&mut self, scale: f64) -> (usize, usize) {
        self.names.items_below(scale)
    }

    /// Shows or hides the pad numbers and the net names the pads carry, which KiCad switches
    /// apart (`m_DisplayPadNumbers`, `m_NetNames`). The pads' names are laid out again for the
    /// last view, so what is left of them takes the room of both. Gives whether anything
    /// changed.
    pub fn set_pad_text(&mut self, board: &Board, numbers: bool, net_names: bool) -> bool {
        let (hide_numbers, hide_names) = (!numbers, !net_names);
        if self.options.hide_pad_numbers == hide_numbers
            && self.options.hide_pad_net_names == hide_names
        {
            return false;
        }
        let options = Arc::make_mut(&mut self.options);
        options.hide_pad_numbers = hide_numbers;
        options.hide_pad_net_names = hide_names;
        self.names.forget_pads();
        let vars = self.text_variables.clone();
        let drill = self.drill.clone();
        self.names
            .refresh(&Context::new(board, &vars, &drill, &self.options));
        self.generation = next_stamp();
        self.refresh_preview(board);
        true
    }

    /// Shows or hides the net names the vias carry (`m_NetNames`); a blind, buried or micro
    /// via keeps its layer pair either way, as KiCad's does. Gives whether anything changed.
    pub fn set_via_net_names(&mut self, board: &Board, net_names: bool) -> bool {
        if self.options.hide_via_net_names == !net_names {
            return false;
        }
        Arc::make_mut(&mut self.options).hide_via_net_names = !net_names;
        // Vias note themselves as pads do, so this lays their names out again too.
        self.names.forget_pads();
        let vars = self.text_variables.clone();
        let drill = self.drill.clone();
        self.names
            .refresh(&Context::new(board, &vars, &drill, &self.options));
        self.generation = next_stamp();
        self.refresh_preview(board);
        true
    }

    /// Changes whenever the scene's meshes or images may have: a renderer that saw this
    /// generation last frame has nothing to upload.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Drops what `owners` drew and draws again those of them the board lists, returning the
    /// layers they drew on before and after.
    fn redraw(&mut self, board: &Board, owners: &BTreeSet<ItemId>) -> BTreeSet<RenderLayer> {
        let mut touched = BTreeSet::new();
        let mut top_level = BTreeSet::new();
        let mut had_images = false;
        for owner in owners {
            if let Some(info) = self.owners.remove(owner) {
                for item in &info.net_items {
                    self.nets.remove(item);
                }
                for child in &info.children {
                    // A child another footprint has taken since stays with that one.
                    if self.parents.get(child) == Some(owner) {
                        self.parents.remove(child);
                        self.fp_groups.remove(child);
                    }
                }
                had_images |= !info.image_keys.is_empty();
                touched.extend(info.layers);
                top_level.insert(*owner);
            }
        }
        self.names.forget(owners);
        self.images.retain(|image| !owners.contains(&image.owner));
        for layer in &touched {
            if let Some(mesh) = self.layers.get_mut(layer) {
                let _ = mesh.remove_owners(owners);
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
        let drill = self.drill.clone();
        let options = self.options.clone();
        let ctx = Context::new(board, &vars, &drill, &options);
        for owner in top_level {
            let drawn = self.add_owner(&ctx, owner);
            touched.extend(drawn);
        }
        // An image that left the board takes its decode with it.
        if had_images {
            self.evict_decoded();
        }
        touched
    }

    /// The query core's index of the board the scene drew, with the scene's text variables,
    /// kept up to date by [`Scene::update_items`]. The first call builds it from `board`, which
    /// must be the board the scene drew. Its net settings start empty.
    pub fn inspector(&self, board: &Board) -> &Inspector {
        self.inspector.get_or_init(|| {
            Inspector::with_text_variables(
                board,
                &self.options.flashing,
                NetSettings::default(),
                self.text_variables.clone(),
            )
        })
    }

    /// [`Scene::inspector`], to give it the project's net settings.
    pub fn inspector_mut(&mut self, board: &Board) -> &mut Inspector {
        self.inspector(board);
        self.inspector
            .get_mut()
            .expect("`inspector` has just built it")
    }

    /// The mesh of one drawing layer, if anything has drawn on it.
    pub fn mesh(&self, layer: RenderLayer) -> Option<&LayerMesh> {
        if layer.is_netname() {
            self.names.layers().get(&layer)
        } else {
            self.layers.get(&layer)
        }
    }

    /// The reference images to draw, each on [`RenderLayer::Bitmap`] of its layer. An image
    /// that can't be decoded isn't here: it draws as a labelled outline on that layer's mesh.
    pub fn images(&self) -> &[SceneImage] {
        &self.images
    }

    /// Every drawing layer, back to front: KiCad's order with `F.Cu` the active layer.
    pub fn draw_order(&self) -> &[RenderLayer] {
        &self.order
    }

    /// Every layer with a mesh, net-name layers included, in no particular order.
    pub fn mesh_layers(&self) -> impl Iterator<Item = RenderLayer> + '_ {
        self.layers
            .keys()
            .chain(self.names.layers().keys())
            .copied()
    }

    /// Every item with triangles in the scene, net-name layers included: the top-level items
    /// that drew, the footprint children that drew for them, and the owners of the images.
    pub fn drawn_items(&self) -> std::collections::HashSet<ItemId> {
        let mut out = std::collections::HashSet::new();
        for mesh in self.layers.values().chain(self.names.layers().values()) {
            for span in mesh
                .spans
                .iter()
                .filter(|s| !s.dead && s.indices.1 > s.indices.0)
            {
                out.insert(span.owner);
                out.insert(span.item);
            }
        }
        out.extend(self.images.iter().map(|i| i.owner));
        out
    }

    /// The footprint a footprint child belongs to.
    pub(crate) fn parent(&self, id: &ItemId) -> Option<ItemId> {
        self.parents.get(id).copied()
    }

    /// The net of an item on a net on copper.
    pub(crate) fn net(&self, id: &ItemId) -> Option<&str> {
        self.nets.get(id).map(|n| &**n)
    }

    /// A group or generator the scene drew.
    pub(crate) fn group(&self, id: &ItemId) -> Option<&GroupInfo> {
        self.owners
            .get(id)
            .and_then(|o| o.group.as_ref())
            .or_else(|| self.fp_groups.get(id))
    }

    /// The triangles of `layer` drawn by the items `class` picks out, a mesh per class, each
    /// with its levels of detail as [`LayerMesh::lod_runs`] gives them (empty when every
    /// triangle always shows). `class` is given each span's owner and the item that drew it.
    pub(crate) fn emphasised<C: Copy + Ord>(
        &self,
        layer: RenderLayer,
        class: &dyn Fn(&ItemId, &ItemId) -> Option<C>,
        flip: bool,
    ) -> Vec<Emphasised<C>> {
        match self.mesh(layer) {
            Some(mesh) => mesh.emphasised(class, flip),
            None => Vec::new(),
        }
    }

    /// A layer's triangles with each text reflected across its flip axis, to read on a
    /// flipped view; `None` when the layer has no mesh.
    pub(crate) fn flipped(&self, layer: RenderLayer) -> Option<Mesh> {
        self.mesh(layer).map(LayerMesh::flipped)
    }

    /// The box around what the items `ids` draw, on every layer but the net-name ones, as
    /// `[x_min, y_min, x_max, y_max]` in board units: a footprint with its children, a group
    /// or generator with its members. `None` when they draw nothing.
    pub fn items_bounds(&self, ids: &[ItemId]) -> Option<[f64; 4]> {
        let mut all = std::collections::HashSet::new();
        let mut stack: Vec<(ItemId, usize)> = ids.iter().map(|id| (*id, 0)).collect();
        while let Some((id, depth)) = stack.pop() {
            if all.insert(id)
                && depth < crate::emphasis::MAX_GROUP_DEPTH
                && let Some(group) = self.group(&id)
            {
                stack.extend(group.members.iter().map(|m| (*m, depth + 1)));
            }
        }
        self.bounds_of(&all)
    }

    /// The box around what `ids` drew (as owners or as the footprint children drawing), on
    /// every layer but the net-name ones: `[x_min, y_min, x_max, y_max]` in board units.
    pub(crate) fn bounds_of(&self, ids: &std::collections::HashSet<ItemId>) -> Option<[f64; 4]> {
        let mut out: Option<[f64; 4]> = None;
        // A preview's items are where it draws them.
        let preview = self.preview.as_ref();
        let moved =
            |span: &Span| preview.is_some_and(|p| p.moves(&span.owner) || p.moves(&span.item));
        let shown = self.layers.values().map(|m| (m, true));
        let shift = preview.map_or((0.0, 0.0), |p| {
            let s = p.shift();
            (f64::from(s.x), f64::from(s.y))
        });
        let previewed = preview
            .into_iter()
            .flat_map(|p| p.layers().iter())
            .filter(|(l, _)| !l.is_netname())
            .map(|(_, m)| (m, false));
        for (mesh, scene) in shown.chain(previewed) {
            let (dx, dy) = if scene { (0.0, 0.0) } else { shift };
            for span in &mesh.spans {
                if span.dead
                    || (scene && moved(span))
                    || !(ids.contains(&span.owner) || ids.contains(&span.item))
                {
                    continue;
                }
                let (i0, i1) = (span.indices.0 as usize, span.indices.1 as usize);
                if let Some([x0, y0, x1, y1]) =
                    crate::tessellate::bounds_of(&mesh.mesh.vertices, &mesh.mesh.indices[i0..i1])
                {
                    let (x0, y0, x1, y1) = (x0 + dx, y0 + dy, x1 + dx, y1 + dy);
                    out = Some(match out {
                        None => [x0, y0, x1, y1],
                        Some(b) => [b[0].min(x0), b[1].min(y0), b[2].max(x1), b[3].max(y1)],
                    });
                }
            }
        }
        out
    }

    /// Draws one top-level item and returns the layers it drew on.
    fn add_owner(&mut self, ctx: &Context, owner: ItemId) -> BTreeSet<RenderLayer> {
        let Some(item) = ctx.board.item(&owner) else {
            return BTreeSet::new();
        };
        let mut sink = Sink::new(&mut self.layers, &mut self.images, &mut self.decoded, owner);
        let mut kept = Vec::new();
        match item {
            BoardItem::Footprint(fp) => {
                for child in fp
                    .pads
                    .iter()
                    .chain(&fp.drawings)
                    .chain(&fp.zones)
                    .chain(&fp.fields)
                    .chain(&fp.points)
                {
                    self.parents.insert(*child, owner);
                    kept.push(*child);
                }
                for child in &fp.groups {
                    if let Some(group) = ctx.board.item(child).and_then(group_info) {
                        self.parents.insert(*child, owner);
                        self.fp_groups.insert(*child, group);
                        kept.push(*child);
                    }
                }
                draw_footprint(ctx, &mut sink, fp);
            }
            other => {
                draw_item(ctx, &mut sink, other, None);
                // `PCB_VIA::ViewGetLayers` adds a drill symbol layer for each map's layer.
                if matches!(other, BoardItem::Via(_)) {
                    marker::draw_drill_symbols(ctx, &mut sink, &owner);
                }
            }
        }
        let (drawn, dropped_polygons, reads, image_keys) =
            (sink.drawn, sink.dropped, sink.reads, sink.image_keys);
        self.names.add(sink.names);
        let mut net_items = Vec::new();
        let children: Vec<ItemId> = match item {
            BoardItem::Footprint(fp) => fp
                .pads
                .iter()
                .chain(&fp.drawings)
                .chain(&fp.zones)
                .copied()
                .collect(),
            _ => vec![owner],
        };
        for id in children {
            if let Some(net) = ctx
                .board
                .item(&id)
                .and_then(|i| copper_net(ctx.board, &id, i))
            {
                self.nets.insert(id, net);
                net_items.push(id);
            }
        }
        let group = group_info(item);
        self.owners.insert(
            owner,
            OwnerInfo {
                layers: drawn.clone(),
                dropped_polygons,
                reads,
                readable: readable_values(ctx.board, &owner),
                image_keys,
                net_items,
                children: kept,
                group,
            },
        );
        drawn
    }
}

/// What selecting a group or generator draws; `None` for any other item.
fn group_info(item: &BoardItem) -> Option<GroupInfo> {
    match item {
        BoardItem::Group(g) => Some(GroupInfo {
            name: g.name.clone(),
            members: g.members.clone(),
        }),
        BoardItem::Generator(g) => Some(GroupInfo {
            name: String::new(),
            members: g.members.clone(),
        }),
        _ => None,
    }
}

/// The net of an item that `GetColor` treats as connected: `IsConnected() &&
/// IsOnCopperLayer()`, with a net that has a name.
fn copper_net(board: &Board, id: &ItemId, item: &BoardItem) -> Option<Arc<str>> {
    let net = match item {
        BoardItem::Track(t) => t.net.as_deref(),
        BoardItem::Arc(a) => a.track.net.as_deref(),
        BoardItem::Via(v) => v.net.as_deref(),
        BoardItem::Pad(p) => p.net.as_deref(),
        BoardItem::Zone(z) => z.net.as_deref(),
        BoardItem::Shape(s) => s.net.as_deref(),
        _ => None,
    }?;
    let on_copper = board.item_layer_set(id).0 & LayerSet::all_cu_mask().0 != 0;
    (on_copper && !net.is_empty()).then(|| Arc::from(net))
}

/// The footprint that holds `id` among its pads, drawings, zones, fields or points, found
/// through the board's index rather than by going over every footprint.
fn footprint_of(board: &Board, id: &ItemId) -> Option<ItemId> {
    board.index().listed_by(id).iter().copied().find(|owner| {
        matches!(board.item(owner), Some(BoardItem::Footprint(fp)) if fp
            .pads
            .iter()
            .chain(&fp.drawings)
            .chain(&fp.zones)
            .chain(&fp.fields)
            .chain(&fp.points)
            .any(|child| child == id))
    })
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
    /// The marks pads and vias draw for the drill maps.
    drill: &'a marker::DrillMarks,
    /// The nets' display names, worked out the first time a net name is drawn.
    display_names: std::cell::OnceCell<netname::DisplayNames>,
    options: &'a SceneOptions,
    /// Items drawn in place of the board's: a drag preview's moved copies.
    moved: Option<&'a HashMap<ItemId, BoardItem>>,
    /// The offset the moved copies are drawn at, which their holes' drill marks, resolved on
    /// the board where it stands, are moved by.
    moved_by: Vector2I,
    /// The turns and flips the moved copies were made with, before that offset.
    turns: &'a [ItemTransform],
}

impl<'a> Context<'a> {
    fn new(
        board: &'a Board,
        variables: &'a BTreeMap<String, String>,
        drill: &'a marker::DrillMarks,
        options: &'a SceneOptions,
    ) -> Context<'a> {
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
            drill,
            display_names: std::cell::OnceCell::new(),
            options,
            moved: None,
            moved_by: Vector2I::default(),
            turns: &[],
        }
    }

    /// An item as it is drawn: a preview's moved copy, else the board's.
    fn item(&self, id: &ItemId) -> Option<&'a BoardItem> {
        match self.moved.and_then(|m| m.get(id)) {
            Some(item) => Some(item),
            None => self.board.item(id),
        }
    }
}

/// Where an item's triangles go while it is drawn.
struct Sink<'a> {
    layers: &'a mut BTreeMap<RenderLayer, LayerMesh>,
    /// The scene's images, which a reference image adds to.
    images: &'a mut Vec<SceneImage>,
    /// The scene's decoded images, by `image_key`.
    decoded: &'a mut HashMap<u64, Arc<Decoded>>,
    /// The keys of the images this item drew.
    image_keys: Vec<u64>,
    owner: ItemId,
    drawn: BTreeSet<RenderLayer>,
    /// The footprint transform the primitives are drawn through, if any.
    transform: Option<TransformTrs>,
    /// Polygon fills the tessellator refused while this item drew.
    dropped: u32,
    /// What the texts this item drew read from outside it.
    reads: TextReads,
    /// The level of detail what is drawn now shows above; 0 always shows.
    lod: f64,
    /// While set, grows to take in every vertex drawn, in board units.
    extent: Option<[f64; 4]>,
    /// The item being drawn: the owner, or the footprint pad being drawn.
    item: ItemId,
    /// The items drawn that have names to draw when a view needs them.
    names: Vec<netname::NameItem>,
    /// While set, how what is drawn now reflects on a flipped view.
    flip: Option<FlipAxis>,
}

impl<'a> Sink<'a> {
    fn new(
        layers: &'a mut BTreeMap<RenderLayer, LayerMesh>,
        images: &'a mut Vec<SceneImage>,
        decoded: &'a mut HashMap<u64, Arc<Decoded>>,
        owner: ItemId,
    ) -> Sink<'a> {
        Sink {
            layers,
            images,
            decoded,
            image_keys: Vec::new(),
            owner,
            drawn: BTreeSet::new(),
            transform: None,
            dropped: 0,
            reads: TextReads::default(),
            lod: 0.0,
            extent: None,
            item: owner,
            names: Vec::new(),
            flip: None,
        }
    }

    /// Runs `draw` on `layer`'s mesh and files what it added under the owner.
    fn draw(&mut self, layer: RenderLayer, draw: impl FnOnce(&mut Mesh)) {
        let created = !self.layers.contains_key(&layer);
        let target = self.layers.entry(layer).or_insert_with(|| LayerMesh {
            base: next_stamp(),
            ..LayerMesh::default()
        });
        let v0 = target.mesh.vertices.len();
        // A layer keeps offsets only once something on it is a stroke.
        let had_offsets = !target.mesh.offsets.is_empty();
        let i0 = target.mesh.indices.len();
        let d0 = target.mesh.dropped_polygons;
        draw(&mut target.mesh);
        self.dropped += target.mesh.dropped_polygons - d0;
        let (v1, i1) = (target.mesh.vertices.len(), target.mesh.indices.len());
        if i1 == i0 {
            target.mesh.vertices.truncate(v0);
            if had_offsets {
                target.mesh.offsets.truncate(v0);
            } else {
                target.mesh.offsets.clear();
            }
            // A layer nothing has drawn on stays out of the scene.
            if created {
                self.layers.remove(&layer);
            }
            return;
        }
        if !had_offsets {
            // The new vertices' offsets are all there is: dropped when they are fills too,
            // else put after the earlier fills' zeros.
            if target.mesh.offsets.iter().all(|o| *o == NO_OFFSET) {
                target.mesh.offsets.clear();
            } else if v0 > 0 {
                let fresh = std::mem::take(&mut target.mesh.offsets);
                target.mesh.offsets = vec![NO_OFFSET; v0];
                target.mesh.offsets.extend(fresh);
                // The earlier vertices have offsets now, which a renderer may not hold.
                if target.base != 0 {
                    target.base = next_stamp();
                    target.blanked.clear();
                }
            }
        }
        if let Some(t) = &self.transform {
            for v in &mut target.mesh.vertices[v0..v1] {
                let (x, y) = t.apply_f64(f64::from(v[0]), f64::from(v[1]));
                *v = [x as f32, y as f32];
            }
            // Offsets are directions: they take the transform without its move.
            let origin = t.apply_f64(0.0, 0.0);
            let end = v1.min(target.mesh.offsets.len());
            for o in &mut target.mesh.offsets[v0.min(end)..end] {
                if *o != NO_OFFSET {
                    let (x, y) = unpack_offset(*o);
                    let (x, y) = t.apply_f64(x, y);
                    *o = pack_offset((x - origin.0, y - origin.1));
                }
            }
        }
        if let Some(e) = &mut self.extent {
            for v in &target.mesh.vertices[v0..v1] {
                let (x, y) = (f64::from(v[0]), f64::from(v[1]));
                *e = [e[0].min(x), e[1].min(y), e[2].max(x), e[3].max(y)];
            }
        }
        match target.spans.last_mut() {
            Some(last)
                if !last.dead
                    && last.owner == self.owner
                    && last.item == self.item
                    && last.lod == self.lod
                    && last.flip == self.flip
                    && last.vertices.1 as usize == v0 =>
            {
                last.vertices.1 = v1 as u32;
                last.indices.1 = i1 as u32;
            }
            _ => target.spans.push(Span {
                owner: self.owner,
                item: self.item,
                dead: false,
                lod: self.lod,
                flip: self.flip,
                vertices: (v0 as u32, v1 as u32),
                indices: (i0 as u32, i1 as u32),
            }),
        }
        self.drawn.insert(layer);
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
        BoardItem::Text(_) | BoardItem::Field(_) => text::draw_text(ctx, sink, item, fp),
        BoardItem::TextBox(_) | BoardItem::Table(_) | BoardItem::DrillChart(_) => {
            table::draw(ctx, sink, item, fp)
        }
        BoardItem::Dimension(dim) => dimension::draw_dimension(ctx, sink, item, dim, fp),
        BoardItem::Footprint(fp) => draw_footprint(ctx, sink, fp),
        BoardItem::Point(p) => marker::draw_point(ctx, sink, p, fp),
        BoardItem::Target(target) => marker::draw_target(ctx, sink, target),
        BoardItem::DrillMap(map) => marker::draw_drill_map(ctx, sink, map),
        BoardItem::Barcode(b) => barcode::draw_barcode(ctx, sink, b, fp),
        BoardItem::ReferenceImage(i) => image::draw_image(ctx, sink, i),
        BoardItem::Generator(g) => draw_via_stitch(ctx, sink, g),
        BoardItem::Group(_) | BoardItem::Constraint(_) => {}
    }
}

/// `PCB_VIA_STITCH::ViewDraw`: the area's outline, 0.1 mm wide, with hairline ticks every
/// 2 mm along each edge, 0.5 mm long and pointing towards the outline's centroid. Other
/// generators draw nothing of their own.
fn draw_via_stitch(ctx: &Context, sink: &mut Sink, g: &lf_board::Generator) {
    if g.kind != lf_board::pcb_generator::GeneratorKind::ViaStitch {
        return;
    }
    let Some(lf_board::pcb_generator::GeneratorValue::Chain(outline)) = g.properties.get("outline")
    else {
        return;
    };
    let pts: Vec<Point> = outline.points.iter().map(|p| point(*p)).collect();
    let n = pts.len();
    if n == 0 {
        return;
    }
    let err = ctx.max_error;
    let (tick_spacing, tick_length) = (2_000_000.0, 500_000.0);
    let centroid = (
        pts.iter().map(|p| p.0).sum::<f64>() / n as f64,
        pts.iter().map(|p| p.1).sum::<f64>() / n as f64,
    );
    sink.draw(RenderLayer::ViaStitching, |m| {
        m.add_polyline(&pts, outline.is_closed(), 100_000.0, err);
        for i in 0..n {
            let (p1, p2) = (pts[i], pts[(i + 1) % n]);
            let edge = (p2.0 - p1.0, p2.1 - p1.1);
            let len = edge.0.hypot(edge.1);
            if len < 1.0 {
                continue;
            }
            let dir = (edge.0 / len, edge.1 / len);
            let mid = ((p1.0 + p2.0) / 2.0, (p1.1 + p2.1) / 2.0);
            let perp = (-dir.1, dir.0);
            let to_centre = (centroid.0 - mid.0, centroid.1 - mid.1);
            let inward = if perp.0 * to_centre.0 + perp.1 * to_centre.1 >= 0.0 {
                perp
            } else {
                (-perp.0, -perp.1)
            };
            let mut t = tick_spacing;
            while t < len {
                let base = (p1.0 + dir.0 * t, p1.1 + dir.1 * t);
                let tip = (
                    base.0 + inward.0 * tick_length,
                    base.1 + inward.1 * tick_length,
                );
                m.add_segment(base, tip, f64::from(OUTLINE_WIDTH), err);
                t += tick_spacing;
            }
        }
    });
}

/// Draws a footprint's children, each filed under its own id as well as the footprint's, so
/// one child can be selected.
fn draw_footprint(ctx: &Context, sink: &mut Sink, fp: &Footprint) {
    let child = |sink: &mut Sink, id: &ItemId, item: &BoardItem| {
        let owner_item = std::mem::replace(&mut sink.item, *id);
        draw_item(ctx, sink, item, Some(fp));
        sink.item = owner_item;
    };
    for id in &fp.zones {
        if let Some(item) = ctx.item(id) {
            child(sink, id, item);
        }
    }
    for id in &fp.drawings {
        if let Some(item) = ctx.item(id) {
            child(sink, id, item);
        }
    }
    for id in &fp.pads {
        if let Some(item) = ctx.item(id) {
            let owner_item = std::mem::replace(&mut sink.item, *id);
            draw_item(ctx, sink, item, Some(fp));
            sink.item = owner_item;
            // `PAD::ViewGetLayers` adds the drill symbol layers for plated and unplated holes.
            if let BoardItem::Pad(pad) = item
                && matches!(pad.attribute(), PadAttrib::Pth | PadAttrib::Npth)
            {
                marker::draw_drill_symbols(ctx, sink, id);
            }
        }
    }
    for id in &fp.fields {
        if let Some(item) = ctx.item(id) {
            child(sink, id, item);
        }
    }
    for id in &fp.points {
        if let Some(item) = ctx.item(id) {
            child(sink, id, item);
        }
    }
}

/// `draw( const PCB_TRACK* )` and `draw( const PCB_ARC* )`: the track on its layer, and on
/// the mask layer as well when it has a solder-mask opening.
fn draw_track(ctx: &Context, sink: &mut Sink, track: &Track, mid: Option<Vector2I>) {
    let width = f64::from(track.width);
    let shape = |m: &mut Mesh, w: f64| {
        let (s, e) = (point(track.start), point(track.end));
        match mid.and_then(|mid| ArcGeom::track(s, point(mid), e)) {
            Some(arc) => m.add_arc(&arc, w, ctx.max_error),
            None => m.add_segment(s, e, w, ctx.max_error),
        }
    };
    sink.draw(RenderLayer::Board(track.layer), |m| shape(m, width));
    if let Some(mask) = mask_over(track.layer, track.has_solder_mask) {
        let w = width + 2.0 * f64::from(track.solder_mask_expansion(ctx.board));
        sink.draw(RenderLayer::Board(mask), |m| shape(m, w));
    }
    netname::note_track(sink, track, mid);
}

/// `draw( const PCB_VIA* )`: the annular ring on each copper layer it flashes, the mask
/// opening on each side it isn't tented, the hole wall and the hole.
fn draw_via(ctx: &Context, sink: &mut Sink, via: &Via) {
    let center = point(via.position);
    // As `PCB_VIA::GetDrillValue` reads it: a via without its own drill takes its net's class's.
    let drill = f64::from(lf_board::effective_shape::via_drill_value(
        ctx.board,
        via,
        via.net.as_deref(),
    ));
    let has_copper = ctx.options.flashing.via_copper(&sink.item, via);
    for layer in via.copper_layers(ctx.copper_count) {
        if !ctx.enabled.contains(layer) || !has_copper(layer) {
            continue;
        }
        let width = f64::from(via.width(layer));
        // `annular_width = KiROUND( ( width - drill ) / 2.0 )`, stroked as a circle that
        // wide out to the via's edge, so a ring thinner than a pixel is drawn a pixel wide.
        let annular = ((width - drill) / 2.0).round();
        let outer = width / 2.0;
        sink.draw(RenderLayer::ViaCopper(layer), |m| {
            m.add_stroke_ring(center, outer - annular / 2.0, annular, ctx.max_error)
        });
    }
    // On a mask layer it is on, `PCB_VIA::IsOnLayer`: reaching that side's copper and not
    // tented there. The opening is the via's width and `GetSolderMaskExpansion`, the board's.
    let margin = f64::from(via.solder_mask_expansion(ctx.board));
    let sides = [
        (
            PcbLayerId::F_MASK,
            PcbLayerId::F_CU,
            via.padstack.drill.start == PcbLayerId::F_CU,
        ),
        (
            PcbLayerId::B_MASK,
            PcbLayerId::B_CU,
            via.padstack.drill.end == PcbLayerId::B_CU,
        ),
    ];
    for (mask, copper, reaches) in sides {
        if !reaches || via.is_tented(ctx.board, mask) {
            continue;
        }
        let width = via.width(copper);
        let radius = f64::from(width) / 2.0 + margin;
        sink.draw(RenderLayer::Board(mask), |m| {
            m.add_circle(center, radius, ctx.max_error)
        });
    }
    netname::note_via(sink, via);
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

/// `draw( const PAD* )`: the hole and its wall, the shape on each copper layer it flashes,
/// and the shape on its technical layers, grown by the paste margin on paste layers.
fn draw_pad(ctx: &Context, sink: &mut Sink, pad: &Pad, fp: Option<&Footprint>) {
    let t = fp.map(|f| f.transform);
    let t = t.as_ref();
    let layers = pad.layer_set();
    let has_copper = ctx.options.flashing.pad_copper(&sink.item, pad, t);
    // The holes and copper drawn make the pad's box, which places its number and net name.
    let outer = sink
        .extent
        .replace([f64::INFINITY, f64::INFINITY, -f64::INFINITY, -f64::INFINITY]);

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
        if has_copper(layer) {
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

    let extent = std::mem::replace(&mut sink.extent, outer);
    netname::note_pad(sink, pad, extent);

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
            && !has_copper(cu)
        {
            continue;
        }
        // The mask opening draws at the pad's size in filled mode (unless drawn as plotted);
        // paste shrinks or grows.
        let margin = if layer == PcbLayerId::F_PASTE || layer == PcbLayerId::B_PASTE {
            let m = solder_paste_margin(pad, layer, fp.map(|f| (f, &f.transform)), ctx.board);
            (m.x, m.y)
        } else if ctx.options.as_plotted
            && (layer == PcbLayerId::F_MASK || layer == PcbLayerId::B_MASK)
        {
            let m = solder_mask_expansion(pad, layer, fp.map(|f| (f, &f.transform)), ctx.board);
            (m, m)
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
            let scale = pad.primitive_lib_scale(fp_t);
            for primitive in pad.padstack.primitives(layer) {
                if primitive.is_proxy_item {
                    continue;
                }
                let mut shape =
                    lf_board::pad_shape::rebake_primitive(&primitive.shape, scale, ctx.max_error);
                // Primitives fill whatever their own fill says and draw on the pad's layer.
                shape.layer = layer;
                draw_shape_on(ctx, sink, &shape, target);
            }
        }
    }
    sink.transform = t;
}

/// `RENDER_SETTINGS::m_outlineWidth`: the width a zero-width line draws at, one nanometre,
/// which the renderer widens to a pixel.
const OUTLINE_WIDTH: i32 = 1;

/// `getLineThickness`: a line of zero width draws at the outline width.
fn line_thickness(width: i32) -> i32 {
    if width == 0 { OUTLINE_WIDTH } else { width }
}

/// `draw( const PCB_SHAPE* )`: the shape on its layer, and on the mask layer as well when it
/// has a solder-mask opening. A footprint's shapes are in its library frame and drawn through
/// its transform.
fn draw_shape(ctx: &Context, sink: &mut Sink, shape: &Shape, t: Option<TransformTrs>) {
    let previous = std::mem::replace(&mut sink.transform, t);
    draw_shape_on(ctx, sink, shape, RenderLayer::Board(shape.layer));
    if let Some(mask) = mask_over(shape.layer, shape.has_solder_mask) {
        let mut grown = shape.clone();
        // A mask opening is solid whatever the line's style.
        grown.stroke.style = lf_board::stroke_params::LineStyle::Solid;
        grown.stroke.width = grown
            .stroke
            .width
            .saturating_add(2 * shape.solder_mask_expansion(ctx.board));
        draw_shape_on(ctx, sink, &grown, RenderLayer::Board(mask));
    }
    sink.transform = previous;
}

/// Draws a shape's outline and fill on `target`, through the sink's transform.
fn draw_shape_on(ctx: &Context, sink: &mut Sink, shape: &Shape, target: RenderLayer) {
    let err = ctx.max_error;
    let thickness = line_thickness(shape.stroke.width).max(0);
    let width = f64::from(thickness);
    let filled = shape.fill == FillMode::FilledShape;
    let (s, e) = (point(shape.start), point(shape.end));
    let plot = &ctx.board.design_settings.plot_params;
    let pattern = dashes::Pattern::new(
        shape.stroke.style,
        width,
        plot.dashed_line_dash_ratio,
        plot.dashed_line_gap_ratio,
    );
    if line_ending::has_endings(shape) {
        use line_ending::{Body, ShapePoints};
        let pts = match shape.kind {
            ShapeKind::Segment => Some(ShapePoints::Two(s, e)),
            ShapeKind::Arc => Some(ShapePoints::Three(s, point(shape.arc_mid), e)),
            ShapeKind::Bezier => Some(ShapePoints::Four([
                s,
                point(shape.bezier_c1),
                point(shape.bezier_c2),
                e,
            ])),
            ShapeKind::Poly if shape.poly.outline_count() > 0 => {
                let chain = shape.poly.outline(0);
                let closed = chain.is_closed();
                poly_contours(&shape.poly, err)
                    .into_iter()
                    .next()
                    .map(|c| ShapePoints::Chain(c, closed))
            }
            _ => None,
        };
        if let Some(ended) = pts.and_then(|p| line_ending::ended(shape, p, thickness, err)) {
            let rest = if shape.kind == ShapeKind::Poly {
                poly_contours(&shape.poly, err)
                    .into_iter()
                    .skip(1)
                    .collect()
            } else {
                Vec::new()
            };
            let closed = shape.kind == ShapeKind::Poly && shape.is_closed();
            sink.draw(target, |m| {
                if filled && shape.kind == ShapeKind::Poly {
                    m.add_polygons(&poly_contours(&shape.poly, err));
                }
                if let Some(p) = &pattern {
                    // `makeShortenedBodyShapes`: a segment, an arc, a bezier's chain, or a
                    // polygon's sides.
                    let mut pieces = Vec::new();
                    match &ended.body {
                        Some(Body::Line(pts)) => match shape.kind {
                            ShapeKind::Bezier => p.chain(pts, false, &mut pieces),
                            ShapeKind::Poly => {
                                for w in pts.windows(2) {
                                    p.segment(w[0], w[1], &mut pieces);
                                }
                                if let (true, Some(a), Some(b)) = (closed, pts.last(), pts.first())
                                {
                                    p.segment(*a, *b, &mut pieces);
                                }
                            }
                            _ => {
                                if let (Some(a), Some(b)) = (pts.first(), pts.last()) {
                                    p.segment(*a, *b, &mut pieces);
                                }
                            }
                        },
                        Some(Body::Arc(arc)) => p.arc(arc, &mut pieces),
                        None => {}
                    }
                    for c in &rest {
                        p.sides(c, &mut pieces);
                    }
                    for (a, b) in pieces {
                        m.add_segment(a, b, width, err);
                    }
                } else {
                    match &ended.body {
                        Some(Body::Line(pts)) => m.add_polyline(pts, closed, width, err),
                        Some(Body::Arc(arc)) => m.add_arc(arc, width, err),
                        None => {}
                    }
                    for c in &rest {
                        m.add_polyline(c, true, width, err);
                    }
                }
                line_ending::draw_ends(m, &ended, thickness, err);
            });
            return;
        }
    }
    if let Some(p) = &pattern {
        draw_dashed(ctx, sink, shape, target, p, width);
        return;
    }
    match shape.kind {
        ShapeKind::Segment => sink.draw(target, |m| m.add_segment(s, e, width, err)),
        ShapeKind::Rectangle => {
            let corners = rect_corners(shape, err);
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
                m.add_stroke_ring(s, r, width, err);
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
            let pts = shape.ellipse.points(arc, err);
            sink.draw(target, |m| {
                if filled && !arc {
                    m.add_polygons(std::slice::from_ref(&pts));
                }
                m.add_polyline(&pts, !arc, width, err);
            });
        }
    }
}

/// A rectangle's outline: its corners, or the points round its rounded corners.
fn rect_corners(shape: &Shape, err: i32) -> Vec<Point> {
    let (s, e) = (point(shape.start), point(shape.end));
    if shape.corner_radius > 0 {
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
    }
}

/// `draw( const PCB_SHAPE* )` for a dashed or dotted line: the fill if the shape has one, and
/// the pattern along each of `MakeEffectiveShapesForStroking`'s edges, each piece a segment
/// the line's width.
fn draw_dashed(
    ctx: &Context,
    sink: &mut Sink,
    shape: &Shape,
    target: RenderLayer,
    p: &dashes::Pattern,
    width: f64,
) {
    let err = ctx.max_error;
    let filled = shape.fill == FillMode::FilledShape;
    let (s, e) = (point(shape.start), point(shape.end));
    let mut pieces = Vec::new();
    let mut fill: Vec<Vec<Point>> = Vec::new();
    match shape.kind {
        ShapeKind::Segment => p.segment(s, e, &mut pieces),
        ShapeKind::Rectangle => {
            let corners = rect_corners(shape, err);
            if filled {
                fill.push(corners.clone());
            }
            if shape.corner_radius > 0 {
                // `ROUNDRECT`'s outline: its sides and its corners' arcs, each starting afresh.
                let (x0, x1) = (s.0.min(e.0), s.0.max(e.0));
                let (y0, y1) = (s.1.min(e.1), s.1.max(e.1));
                let r = f64::from(shape.corner_radius).min((x1 - x0).min(y1 - y0) / 2.0);
                use std::f64::consts::FRAC_PI_2;
                let corner = |cx: f64, cy: f64, start: f64| ArcGeom {
                    center: (cx, cy),
                    radius: r,
                    start,
                    sweep: FRAC_PI_2,
                };
                p.segment((x0 + r, y0), (x1 - r, y0), &mut pieces);
                p.arc(&corner(x1 - r, y0 + r, -FRAC_PI_2), &mut pieces);
                p.segment((x1, y0 + r), (x1, y1 - r), &mut pieces);
                p.arc(&corner(x1 - r, y1 - r, 0.0), &mut pieces);
                p.segment((x1 - r, y1), (x0 + r, y1), &mut pieces);
                p.arc(&corner(x0 + r, y1 - r, FRAC_PI_2), &mut pieces);
                p.segment((x0, y1 - r), (x0, y0 + r), &mut pieces);
                p.arc(&corner(x0 + r, y0 + r, std::f64::consts::PI), &mut pieces);
            } else {
                p.sides(&corners, &mut pieces);
            }
        }
        ShapeKind::Arc => match ArcGeom::through(s, point(shape.arc_mid), e) {
            Some(arc) => p.arc(&arc, &mut pieces),
            None => p.segment(s, e, &mut pieces),
        },
        ShapeKind::Circle => {
            let r = (e.0 - s.0).hypot(e.1 - s.1);
            if filled {
                sink.draw(target, |m| m.add_circle(s, r, err));
            }
            // `SHAPE_ARC( centre, GetEnd(), ANGLE_360 )`: a ring from the end point.
            let ring = ArcGeom {
                center: s,
                radius: r,
                start: (e.1 - s.1).atan2(e.0 - s.0),
                sweep: std::f64::consts::TAU,
            };
            p.arc(&ring, &mut pieces);
        }
        ShapeKind::Poly => {
            let contours = poly_contours(&shape.poly, err);
            for c in &contours {
                p.sides(c, &mut pieces);
            }
            if filled {
                fill = contours;
            }
        }
        ShapeKind::Bezier => {
            let pts = bezier_points([s, point(shape.bezier_c1), point(shape.bezier_c2), e], err);
            p.chain(&pts, false, &mut pieces);
        }
        ShapeKind::Ellipse | ShapeKind::EllipseArc => {
            let arc = shape.kind == ShapeKind::EllipseArc;
            let pts = shape.ellipse.points(arc, err);
            if filled && !arc {
                fill.push(pts.clone());
            }
            p.chain(&pts, !arc, &mut pieces);
        }
    }
    sink.draw(target, |m| {
        if !fill.is_empty() {
            m.add_polygons(&fill);
        }
        for (a, b) in pieces {
            m.add_segment(a, b, width, err);
        }
    });
}

/// `draw( const ZONE* )`: the stored fill of each layer, on that layer's zone layer (a
/// teardrop's on its own, since KiCad fills it whatever the display mode), and the outline,
/// stroked at `m_outlineWidth` unless the border is invisible, on each of the zone's layers. A
/// footprint's zone fills are already in the board frame; its outline is in the footprint's
/// (`GetBoardOutline`).
fn draw_zone(ctx: &Context, sink: &mut Sink, zone: &Zone) {
    let previous = sink.transform.take();
    for (layer, fill) in &zone.filled {
        // Zone fills are already approximated; flattening is only for stored arcs.
        let contours = poly_contours(fill, ctx.max_error);
        let target = if zone.is_teardrop_area() {
            RenderLayer::TeardropFill(*layer)
        } else {
            RenderLayer::Zone(*layer)
        };
        sink.draw(target, |m| m.add_polygons(&contours));
    }
    sink.transform = previous;
    if zone.border_style == ZoneBorderDisplayStyle::InvisibleBorder {
        return;
    }
    let outline = poly_contours(&zone.outline, ctx.max_error);
    if outline.is_empty() {
        return;
    }
    let width = f64::from(OUTLINE_WIDTH);
    for layer in zone.layer_set().seq() {
        let target = if zone.is_rule_area {
            RenderLayer::RuleAreaOutline(layer)
        } else {
            RenderLayer::ZoneOutline(layer)
        };
        sink.draw(target, |m| {
            for c in &outline {
                m.add_polyline(c, true, width, ctx.max_error);
            }
        });
    }
}
