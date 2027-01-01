// Ported from KiCad: none (Leadframe's drag preview; KiCad's move tool moves, turns and flips the items in its view and redraws them, a paste's before they are on the board too)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! A drag preview: copies of the dragged items, moved and drawn through the scene's own draw
//! functions into meshes of their own, and the runs of the scene's indices the items drew,
//! which the renderer blanks on the GPU while the preview lasts. The board and the scene's
//! meshes stay as they are. A drag of the same items only shifts the copies, which the renderer
//! does on the GPU, until it rests, when they are drawn again where they are. A ghost is the
//! same for items of another board, which are drawn over the scene and hide nothing.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ops::Range;
use std::sync::Arc;

use lf_board::{Board, BoardItem, ItemId, ItemTransform};
use lf_geom::Vector2I;

use super::{
    Context, LayerMesh, Scene, SceneImage, Sink, StepResult, copy_span, draw_footprint, draw_item,
    marker, netname, next_stamp,
};
use crate::layers::RenderLayer;
use crate::tessellate::Mesh;

/// How long a drag must rest before its shifted preview is drawn again where it is, in
/// milliseconds.
pub const PREVIEW_SETTLE_MS: f64 = 100.0;

/// The dragged items drawn where a move would put them, over a scene that still has them where
/// they are: see [`Scene::set_preview`].
#[derive(Debug, Clone)]
pub struct Preview {
    /// The moved copies' triangles, net names and pad numbers included, a mesh per layer.
    layers: BTreeMap<RenderLayer, LayerMesh>,
    /// The runs of the scene's layer meshes' indices (see [`LayerMesh::indices`]) that the
    /// dragged items drew, which a frame leaves out.
    hidden: Vec<(RenderLayer, Range<u32>)>,
    /// The moved copies' reference images.
    images: Vec<SceneImage>,
    /// The board a ghost's items are on; `None` when they are the scene's board's.
    source: Option<Arc<Board>>,
    /// The items asked for.
    ids: Vec<ItemId>,
    /// The turns and flips made before the move, in order.
    turns: Vec<ItemTransform>,
    offset: Vector2I,
    /// The offset the copies were drawn at: they draw shifted by the difference.
    drawn_offset: Vector2I,
    /// When the offset was last set, in [`crate::clock::now_ms`] milliseconds.
    set_at: f64,
    /// Every item the move changes, moved: groups' members and footprints' children too.
    copies: HashMap<ItemId, BoardItem>,
    /// The copies that are top-level items, which draw the rest, in the move's order.
    owners: Vec<ItemId>,
    /// The copies' items that draw net names or pad numbers.
    names: Vec<netname::NameItem>,
    stamp: u64,
    hidden_stamp: u64,
}

impl Preview {
    /// The moved copies' meshes, net-name layers included.
    pub fn layers(&self) -> &BTreeMap<RenderLayer, LayerMesh> {
        &self.layers
    }

    /// One layer's mesh of the moved copies.
    pub fn mesh(&self, layer: RenderLayer) -> Option<&LayerMesh> {
        self.layers.get(&layer)
    }

    /// The runs of the scene's layer meshes' indices the dragged items drew, by layer: a frame
    /// with the preview leaves them out.
    pub fn hidden(&self) -> &[(RenderLayer, Range<u32>)] {
        &self.hidden
    }

    /// The moved copies' reference images.
    pub fn images(&self) -> &[SceneImage] {
        &self.images
    }

    /// Whether the preview moves `id`: an item asked for, a member of a group asked for, or a
    /// child of a footprint that moves. A ghost moves none of the scene's items.
    pub fn moves(&self, id: &ItemId) -> bool {
        self.source.is_none() && self.copies.contains_key(id)
    }

    /// Whether these are another board's items ([`Scene::set_ghost`]).
    pub fn is_ghost(&self) -> bool {
        self.source.is_some()
    }

    /// The items asked for.
    pub fn ids(&self) -> &[ItemId] {
        &self.ids
    }

    /// The turns and flips made before the move, in order.
    pub fn turns(&self) -> &[ItemTransform] {
        &self.turns
    }

    /// The offset the items are moved by.
    pub fn offset(&self) -> Vector2I {
        self.offset
    }

    /// How far the copies are to be shifted from where they were drawn: a drag of the same
    /// items moves them without drawing them again until it settles (see
    /// [`Scene::set_preview`]). Zero once settled.
    pub fn shift(&self) -> Vector2I {
        Vector2I::new(
            self.offset.x.wrapping_sub(self.drawn_offset.x),
            self.offset.y.wrapping_sub(self.drawn_offset.y),
        )
    }

    /// Changes whenever the copies are drawn again.
    pub fn stamp(&self) -> u64 {
        self.stamp
    }

    /// Changes whenever [`Preview::hidden`] does; the same across a drag of the same items.
    pub fn hidden_stamp(&self) -> u64 {
        self.hidden_stamp
    }

    /// The copies' triangles on `layer` that `class` picks, as [`Scene::emphasised`] gives the
    /// scene's.
    pub(crate) fn emphasised<C: Copy + Ord>(
        &self,
        layer: RenderLayer,
        class: &dyn Fn(&ItemId, &ItemId) -> Option<C>,
        flip: bool,
    ) -> Vec<super::Emphasised<C>> {
        match self.layers.get(&layer) {
            Some(mesh) => mesh.emphasised(class, flip),
            None => Vec::new(),
        }
    }

    /// A layer's copies with each text reflected to read on a flipped view.
    pub(crate) fn flipped(&self, layer: RenderLayer) -> Option<Mesh> {
        self.layers.get(&layer).map(LayerMesh::flipped)
    }
}

/// How the renderer lays a layer mesh's indices out in its index buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IndexOrder {
    /// As [`LayerMesh::indices`] has them.
    Mesh,
    /// As [`LayerMesh::lod_runs`] orders them.
    Lod,
    /// The live spans in order, as [`Scene::flipped`] copies them.
    Live,
}

/// A run of a layer mesh's indices where the renderer has it: `from` in the mesh is at `at` in
/// the index buffer, each index there `shift` from its value in the mesh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Placed {
    pub from: Range<u32>,
    pub at: u32,
    pub shift: i64,
}

impl LayerMesh {
    /// Where the runs `ranges` of the mesh's indices are in an index buffer laid out in
    /// `order`. A run is made of whole live spans (as [`Preview::hidden`] gives them).
    pub(crate) fn placed(&self, ranges: &[Range<u32>], order: IndexOrder) -> Vec<Placed> {
        if order == IndexOrder::Mesh {
            return ranges
                .iter()
                .map(|r| Placed {
                    from: r.clone(),
                    at: r.start,
                    shift: 0,
                })
                .collect();
        }
        let live: Vec<usize> = (0..self.spans.len())
            .filter(|&k| !self.spans[k].dead)
            .collect();
        let len = |k: usize| self.spans[k].indices.1 - self.spans[k].indices.0;
        let mut at = vec![(0u32, 0i64); self.spans.len()];
        match order {
            IndexOrder::Lod => {
                let mut sorted = live.clone();
                sorted.sort_by(|a, b| self.spans[*a].lod.total_cmp(&self.spans[*b].lod));
                let mut n = 0;
                for k in sorted {
                    at[k] = (n, 0);
                    n += len(k);
                }
            }
            IndexOrder::Live | IndexOrder::Mesh => {
                let (mut n, mut v) = (0u32, 0i64);
                for k in live {
                    let span = &self.spans[k];
                    at[k] = (n, v - i64::from(span.vertices.0));
                    n += len(k);
                    v += i64::from(span.vertices.1 - span.vertices.0);
                }
            }
        }
        let mut out: Vec<Placed> = Vec::new();
        for r in ranges {
            let first = self.spans.partition_point(|s| s.indices.0 < r.start);
            for (span, &(pos, shift)) in self.spans[first..].iter().zip(&at[first..]) {
                if span.indices.0 >= r.end {
                    break;
                }
                if span.dead || span.indices.1 > r.end {
                    continue;
                }
                let from = span.indices.0..span.indices.1;
                match out.last_mut() {
                    Some(last)
                        if last.from.end == from.start
                            && last.at + (last.from.end - last.from.start) == pos
                            && last.shift == shift =>
                    {
                        last.from.end = from.end;
                    }
                    _ => out.push(Placed {
                        from,
                        at: pos,
                        shift,
                    }),
                }
            }
        }
        out
    }

    /// The runs of live spans drawn by any of `moved` (as owner or as the item drawing),
    /// adjoining spans joined.
    fn runs_of(&self, moved: &HashMap<ItemId, BoardItem>) -> Vec<Range<u32>> {
        let mut out: Vec<Range<u32>> = Vec::new();
        for span in &self.spans {
            if span.dead
                || span.indices.1 == span.indices.0
                || !(moved.contains_key(&span.owner) || moved.contains_key(&span.item))
            {
                continue;
            }
            match out.last_mut() {
                Some(last) if last.end == span.indices.0 => last.end = span.indices.1,
                _ => out.push(span.indices.0..span.indices.1),
            }
        }
        out
    }

    /// The triangles `class` picks out, a mesh per class: see [`Scene::emphasised`].
    pub(super) fn emphasised<C: Copy + Ord>(
        &self,
        class: &dyn Fn(&ItemId, &ItemId) -> Option<C>,
        flip: bool,
    ) -> Vec<super::Emphasised<C>> {
        let mut picked: BTreeMap<C, Vec<&super::Span>> = BTreeMap::new();
        for span in &self.spans {
            if span.dead {
                continue;
            }
            if let Some(c) = class(&span.owner, &span.item) {
                picked.entry(c).or_default().push(span);
            }
        }
        picked
            .into_iter()
            .map(|(c, mut spans)| {
                spans.sort_by(|a, b| a.lod.total_cmp(&b.lod));
                let mut out = Mesh::default();
                let mut runs: Vec<(f64, u32)> = Vec::new();
                for span in spans {
                    copy_span(&mut out, &self.mesh, span, flip);
                    let end = out.indices.len() as u32;
                    match runs.last_mut() {
                        Some((lod, n)) if *lod == span.lod => *n = end,
                        _ => runs.push((span.lod, end)),
                    }
                }
                if runs.iter().all(|(lod, _)| *lod == 0.0) {
                    runs.clear();
                }
                (c, out, runs)
            })
            .collect()
    }

    /// The outlines of the fill triangles ([`crate::view_options::fill_borders`]) of each live
    /// span on its own, in order, with each span's run of indices and where its outline's
    /// indices start in the result and how many there are. A span's outline is blanked with
    /// it, and spans of different items don't cancel each other's shared edges.
    pub(crate) fn borders_by_span(&self) -> (Mesh, Vec<(Range<u32>, u32, u32)>) {
        let mut out = Mesh::default();
        let mut spans = Vec::new();
        for span in self.spans.iter().filter(|s| !s.dead) {
            let (i0, i1) = (span.indices.0, span.indices.1);
            let piece = crate::view_options::fill_borders(
                &self.mesh.vertices,
                &self.mesh.indices[i0 as usize..i1 as usize],
            );
            let (base, at) = (out.vertices.len() as u32, out.indices.len() as u32);
            out.vertices.extend_from_slice(&piece.vertices);
            if !piece.offsets.is_empty() || !out.offsets.is_empty() {
                out.offsets
                    .resize(base as usize, crate::tessellate::NO_OFFSET);
                out.offsets.extend_from_slice(&piece.offsets);
                out.offsets
                    .resize(out.vertices.len(), crate::tessellate::NO_OFFSET);
            }
            out.indices.extend(piece.indices.iter().map(|i| i + base));
            spans.push((i0..i1, at, piece.indices.len() as u32));
        }
        (out, spans)
    }

    /// The triangles with each text reflected across its flip axis.
    pub(super) fn flipped(&self) -> Mesh {
        let mut out = Mesh::default();
        for span in self.spans.iter().filter(|s| !s.dead) {
            copy_span(&mut out, &self.mesh, span, true);
        }
        out
    }
}

impl Scene {
    /// Previews a move of `ids` by `offset`, as a drag shows it: the items a move would change
    /// ([`Board::moved_copies`]: groups' members, footprints with their children and their
    /// zones unfilled) are drawn moved, through the scene's draw functions, into meshes of their
    /// own, with their net names and pad numbers for the view the names shown were laid out
    /// for and their drill marks. The board and the scene's meshes don't change: the runs of
    /// the scene's indices the items drew are listed for the renderer to leave out.
    ///
    /// A call with the items of the preview set draws nothing: the copies drawn last are
    /// shifted to the new offset ([`Preview::shift`]), which the renderer does on the GPU, and
    /// the move isn't checked; [`Scene::generation`] doesn't change, so the caller redraws.
    /// Once no call has come for [`PREVIEW_SETTLE_MS`], the next
    /// [`Scene::step`] draws them again at the offset itself (as [`Scene::settle_preview`]
    /// does), so a drag that has stopped draws what the committed move would; until then
    /// `step` reports work pending.
    ///
    /// A zero offset clears the preview. A move the board would refuse (an item that isn't
    /// there or is a footprint's child, or a point out of range) leaves a new preview unset,
    /// and a settling one at the offset it was drawn at.
    ///
    /// To commit the move, call [`Scene::clear_preview`] before moving the items on the board
    /// and calling [`Scene::update_items`]: a preview left set reads its copies again from the
    /// moved board and moves the items twice.
    pub fn set_preview(&mut self, board: &Board, ids: &[ItemId], offset: Vector2I) {
        self.set_turned_preview(board, ids, &[], offset);
    }

    /// [`Scene::set_preview`] for items turned or flipped by `turns`, in order, before the
    /// move ([`Board::previewed_copies`]). New turns draw the copies again; the preview is
    /// cleared only when there is neither a turn nor an offset.
    pub fn set_turned_preview(
        &mut self,
        board: &Board,
        ids: &[ItemId],
        turns: &[ItemTransform],
        offset: Vector2I,
    ) {
        if turns.is_empty() && offset == Vector2I::default() {
            self.clear_preview();
            return;
        }
        if let Some(p) = &mut self.preview
            && p.source.is_none()
            && p.ids == ids
            && p.turns == turns
        {
            // Only the renderer's shift changes: not the scene's generation, which would have a
            // renderer check every mesh and the emphasis again.
            p.offset = offset;
            p.set_at = crate::clock::now_ms();
            return;
        }
        let previous = self.preview.take();
        self.preview = Some(Preview {
            layers: BTreeMap::new(),
            hidden: Vec::new(),
            images: Vec::new(),
            source: None,
            ids: ids.to_vec(),
            turns: turns.to_vec(),
            offset,
            drawn_offset: offset,
            set_at: crate::clock::now_ms(),
            copies: HashMap::new(),
            owners: Vec::new(),
            names: Vec::new(),
            stamp: 0,
            hidden_stamp: 0,
        });
        if !self.rebuild_preview(board, offset) {
            self.preview = previous;
        }
    }

    /// Draws the items `ids` of another board, turned by `turns` and then moved by `offset`,
    /// over the scene: what a paste would add. They stay until [`Scene::clear_preview`] or a
    /// preview of the scene's own items. A call with the items and turns of the ghost set
    /// only shifts it, as a drag's does. A move the board refuses leaves what was there.
    pub fn set_ghost(
        &mut self,
        board: &Board,
        ghost: &Arc<Board>,
        ids: &[ItemId],
        turns: &[ItemTransform],
        offset: Vector2I,
    ) {
        if let Some(p) = &mut self.preview
            && p.source.as_ref().is_some_and(|s| Arc::ptr_eq(s, ghost))
            && p.ids == ids
            && p.turns == turns
        {
            p.offset = offset;
            p.set_at = crate::clock::now_ms();
            return;
        }
        let previous = self.preview.take();
        self.preview = Some(Preview {
            layers: BTreeMap::new(),
            hidden: Vec::new(),
            images: Vec::new(),
            source: Some(ghost.clone()),
            ids: ids.to_vec(),
            turns: turns.to_vec(),
            offset,
            drawn_offset: offset,
            set_at: crate::clock::now_ms(),
            copies: HashMap::new(),
            owners: Vec::new(),
            names: Vec::new(),
            stamp: 0,
            hidden_stamp: 0,
        });
        if !self.rebuild_preview(board, offset) {
            self.preview = previous;
        }
    }

    /// Takes the preview's copies from the board again, moved by `offset`, draws them and works
    /// out what they hide. Gives `false`, changing nothing, when the board refuses the move or
    /// none of the items is left.
    fn rebuild_preview(&mut self, board: &Board, offset: Vector2I) -> bool {
        let Some(p) = &self.preview else {
            return false;
        };
        let source = p.source.clone();
        let from = source.as_deref().unwrap_or(board);
        // A ghost not yet turned or moved draws its board's items as they are: a move by
        // nothing gives no copies.
        let as_is = source.is_some() && p.turns.is_empty() && offset == Vector2I::default();
        let moved = if as_is {
            Ok(from.items().map(|(id, item)| (*id, item.clone())).collect())
        } else {
            from.previewed_copies(&p.ids, &p.turns, offset)
        };
        let moved = match moved {
            Ok(moved) if !moved.is_empty() => moved,
            _ => return false,
        };
        let owned: BTreeSet<ItemId> = match source {
            Some(_) => moved
                .iter()
                .flat_map(|(_, item)| Board::referenced_ids(item))
                .collect(),
            None => BTreeSet::new(),
        };
        let owners: Vec<ItemId> = moved
            .iter()
            .map(|(id, _)| *id)
            .filter(|id| match source {
                Some(_) => !owned.contains(id),
                None => !self.parents.contains_key(id),
            })
            .collect();
        let Some(p) = &mut self.preview else {
            return false;
        };
        p.copies = moved.into_iter().collect();
        p.owners = owners;
        p.drawn_offset = offset;
        self.draw_preview(board);
        self.hide_preview();
        true
    }

    /// Draws a shifted preview's copies again at its offset, taken from the board afresh, so it
    /// draws exactly what the committed move would. Gives whether it drew. A move the board
    /// now refuses puts the preview back at the offset it was drawn at.
    pub fn settle_preview(&mut self, board: &Board) -> bool {
        let Some(p) = &self.preview else {
            return false;
        };
        if p.shift() == Vector2I::default() {
            return false;
        }
        let offset = p.offset;
        if !self.rebuild_preview(board, offset)
            && let Some(p) = &mut self.preview
        {
            p.offset = p.drawn_offset;
        }
        true
    }

    /// Settles the preview once no offset has come for [`PREVIEW_SETTLE_MS`]: `Working` while
    /// it waits, `Swapped` when it drew, `Idle` when there is nothing to settle.
    pub(super) fn step_preview(&mut self, board: &Board) -> StepResult {
        let Some(p) = &self.preview else {
            return StepResult::Idle;
        };
        if p.shift() == Vector2I::default() {
            return StepResult::Idle;
        }
        if crate::clock::now_ms() - p.set_at < PREVIEW_SETTLE_MS {
            return StepResult::Working;
        }
        self.settle_preview(board);
        StepResult::Swapped
    }

    /// How many times preview copies have been drawn (tessellated): a test counter.
    pub fn preview_draws(&self) -> u64 {
        self.preview_draws
    }

    /// Ends the preview: the scene draws as it is.
    pub fn clear_preview(&mut self) {
        if self.preview.take().is_some() {
            self.generation = next_stamp();
        }
    }

    /// The drag preview, if one is set.
    pub fn preview(&self) -> Option<&Preview> {
        self.preview.as_ref()
    }

    /// Takes the preview's copies from the board again, draws them and works out what they hide
    /// again, after the board, the scene's meshes or its names changed: an edit to a dragged
    /// item shows in the preview, and the preview ends when the board refuses the move or the
    /// items are gone. The copies stay at the offset they were drawn at.
    pub(super) fn refresh_preview(&mut self, board: &Board) {
        let Some(p) = &self.preview else {
            return;
        };
        if !self.rebuild_preview(board, p.drawn_offset) {
            self.clear_preview();
        }
    }

    /// Draws the preview's copies into its meshes.
    fn draw_preview(&mut self, board: &Board) {
        let Some(mut p) = self.preview.take() else {
            return;
        };
        self.preview_draws += 1;
        let vars = self.text_variables.clone();
        let drill = self.drill.clone();
        let mut options = self.options.clone();
        let source = p.source.clone();
        // What the scene knows of its own board's nets says nothing of a ghost's items.
        if source.is_some() {
            Arc::make_mut(&mut options).flashing = Default::default();
        }
        let board = source.as_deref().unwrap_or(board);
        let mut ctx = Context::new(board, &vars, &drill, &options);
        if source.is_none()
            && let Some(display) = self.names.take_display()
        {
            let _ = ctx.display_names.set(display);
        }
        let Preview {
            turns,
            layers,
            images,
            copies,
            owners,
            names,
            drawn_offset,
            ..
        } = &mut p;
        layers.clear();
        images.clear();
        names.clear();
        ctx.moved = Some(copies);
        ctx.moved_by = *drawn_offset;
        ctx.turns = turns;
        for owner in owners.iter() {
            let Some(item) = copies.get(owner) else {
                continue;
            };
            let mut sink = Sink::new(layers, images, &mut self.decoded, *owner);
            match item {
                BoardItem::Footprint(fp) => draw_footprint(&ctx, &mut sink, fp),
                other => {
                    draw_item(&ctx, &mut sink, other, None);
                    if matches!(other, BoardItem::Via(_)) {
                        marker::draw_drill_symbols(&ctx, &mut sink, owner);
                    }
                }
            }
            names.append(&mut sink.names);
        }
        self.names.draw_shown(&ctx, names, layers);
        if source.is_none()
            && let Some(display) = ctx.display_names.into_inner()
        {
            self.names.keep_display(display);
        }
        for mesh in layers.values_mut() {
            mesh.stamp = next_stamp();
        }
        p.stamp = next_stamp();
        self.preview = Some(p);
        self.generation = next_stamp();
    }

    /// Works out the runs of the scene's indices the preview's items drew.
    fn hide_preview(&mut self) {
        let Some(p) = &mut self.preview else {
            return;
        };
        if p.source.is_some() {
            if p.hidden_stamp == 0 {
                p.hidden_stamp = next_stamp();
            }
            return;
        }
        let layers: BTreeSet<RenderLayer> = p
            .owners
            .iter()
            .filter_map(|o| self.owners.get(o))
            .flat_map(|info| info.layers.iter().copied())
            .collect();
        let mut hidden = Vec::new();
        for layer in layers {
            if let Some(mesh) = self.layers.get(&layer) {
                hidden.extend(mesh.runs_of(&p.copies).into_iter().map(|r| (layer, r)));
            }
        }
        for (layer, mesh) in self.names.layers() {
            hidden.extend(mesh.runs_of(&p.copies).into_iter().map(|r| (*layer, r)));
        }
        if hidden != p.hidden || p.hidden_stamp == 0 {
            p.hidden = hidden;
            p.hidden_stamp = next_stamp();
        }
    }
}
