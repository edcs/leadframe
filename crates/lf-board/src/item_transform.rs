// Ported from KiCad: pcbnew/tools/edit_tool.cpp (EDIT_TOOL::Rotate, Flip and Mirror: each selected item's Rotate, Flip or Mirror then Normalize, MirrorableItems, groupMirrorable, mirrorSelection), pcbnew/pcb_group.cpp (PCB_GROUP::Rotate, Flip, Mirror, groupHasFootprint), pcbnew/pcb_generator.cpp (PCB_GENERATOR::Rotate, Flip, Mirror), pcbnew/generators/pcb_tuning_pattern.h (PCB_TUNING_PATTERN::SetLayer, GetLayer), pcbnew/footprint.cpp (FOOTPRINT::Rotate, Flip), pcbnew/board_item.h (BOARD_ITEM::Rotate, Flip, Mirror) @ 97647cd
// Deliberate differences: the items are given by key, and a group's or generator's members are found through the board, where KiCad's group holds pointers; each item turns, flips or mirrors once however many times it is named, directly or through nested groups. Every transform is worked out on copies and checked against the coordinate range before anything changes, where KiCad doesn't check. A footprint's child is refused (it turns and flips with its footprint), except that a mirror skips a pad, as the mirror tool's selection filter drops it. A reference image whose data isn't a PNG refuses to flip or mirror, as its pixels can't be mirrored and written again as KiCad writes them. A mirror is `BOARD_ITEM::Mirror( centre, direction )` for every item but a reference image, which mirrors as `Mirror( const SEG& )` does, as the tool calls it; the tool calls `Mirror( const SEG& )` on all but a table: a dimension or a table inside a mirrored group mirrors here, where the tool leaves them, as they have no `Mirror( const SEG& )` of their own. The tool's arc anchor follow-up (`followReversedArcs`), its constraint re-solve and a generator's regeneration after the commit aren't ported.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Turning, flipping and mirroring any set of board items, as the edit tool does with a
//! selection.

use std::collections::{HashMap, HashSet};

use lf_geom::{EdaAngle, FlipDirection, TransformTrs, Vector2I, rotate_point_f64};

use crate::pcb_generator::GeneratorKind;
use crate::{Board, BoardError, BoardItem, ItemId, LayerType, PcbLayerId};

/// A turn, flip or mirror of a set of items.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ItemTransform {
    /// `Rotate( centre, angle )`: counter-clockwise on screen, with Y down.
    Rotate { centre: Vector2I, angle: EdaAngle },
    /// `Flip( centre, direction )`: mirrored about `centre` and moved to the other side.
    Flip {
        centre: Vector2I,
        direction: FlipDirection,
    },
    /// `Mirror( centre, direction )`: mirrored about `centre`, keeping its layers.
    Mirror {
        centre: Vector2I,
        direction: FlipDirection,
    },
}

impl ItemTransform {
    /// Whether the point the transform makes of `p` stays inside the `i32` range, with the
    /// difference from the centre that the integer arithmetic works out on the way.
    fn keeps_in_range(&self, p: Vector2I) -> bool {
        let range = f64::from(i32::MIN)..=f64::from(i32::MAX);
        let fits = |v: f64| range.contains(&v.round());
        let (x, y) = (f64::from(p.x), f64::from(p.y));
        match *self {
            ItemTransform::Rotate { centre, angle } => {
                let (cx, cy) = (f64::from(centre.x), f64::from(centre.y));
                let (dx, dy) = (x - cx, y - cy);
                let (rx, ry) = rotate_point_f64(dx, dy, angle);
                fits(dx) && fits(dy) && fits(rx + cx) && fits(ry + cy)
            }
            ItemTransform::Flip { centre, direction }
            | ItemTransform::Mirror { centre, direction } => match direction {
                FlipDirection::LeftRight => {
                    let c = f64::from(centre.x);
                    fits(x - c) && fits(2.0 * c - x)
                }
                FlipDirection::TopBottom => {
                    let c = f64::from(centre.y);
                    fits(y - c) && fits(2.0 * c - y)
                }
            },
        }
    }

    /// Where the transform puts a point.
    pub fn point(&self, p: Vector2I) -> Vector2I {
        match *self {
            ItemTransform::Rotate { centre, angle } => {
                let (dx, dy) = (
                    f64::from(p.x) - f64::from(centre.x),
                    f64::from(p.y) - f64::from(centre.y),
                );
                let (rx, ry) = rotate_point_f64(dx, dy, angle);
                Vector2I::new(
                    (rx + f64::from(centre.x)).round() as i32,
                    (ry + f64::from(centre.y)).round() as i32,
                )
            }
            ItemTransform::Flip { centre, direction }
            | ItemTransform::Mirror { centre, direction } => {
                lf_geom::mirror_point(p, centre, direction)
            }
        }
    }

    fn is_mirror(&self) -> bool {
        matches!(self, ItemTransform::Mirror { .. })
    }
}

/// Whether the item is one of `EDIT_TOOL::MirrorableItems`. A footprint, a target, a
/// dimension, a barcode, a drill map and a constraint aren't, and neither is a pad here: the
/// mirror tool's selection filter drops a footprint's pads.
fn mirrorable(item: &BoardItem) -> bool {
    matches!(
        item,
        BoardItem::Shape(_)
            | BoardItem::Text(_)
            | BoardItem::TextBox(_)
            | BoardItem::Zone(_)
            | BoardItem::Track(_)
            | BoardItem::Arc(_)
            | BoardItem::Via(_)
            | BoardItem::Group(_)
            | BoardItem::Generator(_)
            | BoardItem::Point(_)
            | BoardItem::Table(_)
            | BoardItem::ReferenceImage(_)
            | BoardItem::DrillChart(_)
            | BoardItem::Field(_)
    )
}

/// The board's layer pairing and layer types, for the flips.
struct Sides {
    opposites: Vec<PcbLayerId>,
    layers: crate::LayerTable,
    copper_count: usize,
}

impl Sides {
    fn of(board: &Board) -> Sides {
        Sides {
            opposites: board.layers.opposites(),
            layers: board.layers.clone(),
            copper_count: board.layers.copper_layer_count(),
        }
    }

    /// `GetFlippedLayer`.
    fn flip(&self, layer: PcbLayerId) -> PcbLayerId {
        usize::try_from(layer.0)
            .ok()
            .and_then(|n| self.opposites.get(n).copied())
            .unwrap_or(layer)
    }

    /// `GetLayerType`.
    fn layer_type(&self, layer: PcbLayerId) -> LayerType {
        self.layers.layer_type(layer)
    }
}

/// The type's own `Rotate` for an item that isn't in a footprint. A group has nothing of its
/// own to turn; a generator turns its own geometry, its members being items of their own.
fn rotate_item(item: &mut BoardItem, centre: Vector2I, angle: EdaAngle) {
    match item {
        BoardItem::Track(t) => t.rotate(centre, angle),
        BoardItem::Arc(a) => a.rotate(centre, angle),
        BoardItem::Via(v) => v.rotate(centre, angle),
        BoardItem::Shape(s) => s.rotate(centre, angle),
        BoardItem::Text(t) => t.rotate(centre, angle),
        BoardItem::TextBox(t) => {
            t.rotate(centre, angle);
            t.text.render_cache = None;
        }
        BoardItem::Zone(z) => z.rotate(centre, angle),
        BoardItem::Point(p) => p.rotate(centre, angle),
        BoardItem::Target(t) => t.rotate(centre, angle),
        BoardItem::Generator(g) => g.rotate_own(centre, angle),
        // `PCB_GENERATED_TABLE` turns as the `PCB_TABLE` it is.
        BoardItem::DrillChart(c) => c.table.rotate(centre, angle),
        BoardItem::DrillMap(m) => m.rotate(centre, angle),
        BoardItem::Barcode(b) => b.rotate(None, centre, angle),
        BoardItem::ReferenceImage(i) => i.rotate(centre, angle),
        BoardItem::Table(t) => t.rotate(centre, angle),
        BoardItem::Dimension(d) => d.rotate(centre, angle),
        BoardItem::Group(_)
        | BoardItem::Constraint(_)
        | BoardItem::Footprint(_)
        | BoardItem::Pad(_)
        | BoardItem::Field(_) => {}
    }
}

/// The type's own `Flip` for an item that isn't in a footprint, other than a generator.
fn flip_item(item: &mut BoardItem, centre: Vector2I, direction: FlipDirection, sides: &Sides) {
    let flip_layer = |l: PcbLayerId| sides.flip(l);
    let layer_type = |l: PcbLayerId| sides.layer_type(l);
    match item {
        BoardItem::Track(t) => t.flip(centre, direction, &flip_layer),
        BoardItem::Arc(a) => a.flip(centre, direction, &flip_layer),
        BoardItem::Via(v) => v.flip(centre, direction, &flip_layer, sides.copper_count),
        BoardItem::Shape(s) => s.flip_raw(centre, direction, &flip_layer),
        BoardItem::Text(t) => t.flip(centre, direction, &flip_layer, &layer_type),
        BoardItem::TextBox(t) => t.flip(centre, direction, &flip_layer, &layer_type),
        BoardItem::Zone(z) => z.flip(centre, direction, &flip_layer),
        BoardItem::Point(p) => p.flip(centre, direction, &flip_layer),
        BoardItem::Target(t) => t.flip(centre, direction, &flip_layer),
        BoardItem::DrillChart(c) => c.flip(centre, direction, &flip_layer, &layer_type),
        // The offset is a displacement from each hole, so nothing mirrors.
        BoardItem::DrillMap(m) => m.flip_layer(flip_layer(m.layer)),
        BoardItem::Barcode(b) => b.flip(None, centre, direction, &flip_layer),
        BoardItem::Table(t) => t.flip(centre, direction, &flip_layer, &layer_type),
        BoardItem::Dimension(d) => d.flip(centre, direction, &flip_layer, &layer_type),
        // A reference image flips in `transform_items`, which can refuse it; a generator flips
        // through `Board::flip_generator`.
        BoardItem::ReferenceImage(_)
        | BoardItem::Generator(_)
        | BoardItem::Group(_)
        | BoardItem::Constraint(_)
        | BoardItem::Footprint(_)
        | BoardItem::Pad(_)
        | BoardItem::Field(_) => {}
    }
}

/// The type's own `Mirror( centre, direction )` for an item that isn't in a footprint. A
/// type with no `Mirror` (`BOARD_ITEM::Mirror` does nothing but warn) is left as it is: a
/// barcode, a drill map or a constraint in a mirrored group.
fn mirror_item(item: &mut BoardItem, centre: Vector2I, direction: FlipDirection, sides: &Sides) {
    let flip_layer = |l: PcbLayerId| sides.flip(l);
    let layer_type = |l: PcbLayerId| sides.layer_type(l);
    match item {
        BoardItem::Track(t) => t.mirror(centre, direction),
        BoardItem::Arc(a) => a.mirror(centre, direction),
        BoardItem::Via(v) => v.mirror(centre, direction),
        BoardItem::Shape(s) => s.mirror(centre, direction),
        BoardItem::Text(t) => t.mirror(centre, direction),
        BoardItem::TextBox(t) => t.mirror(centre, direction),
        BoardItem::Zone(z) => z.mirror(centre, direction),
        BoardItem::Point(p) => p.mirror(centre, direction),
        BoardItem::Generator(g) => g.mirror_own(centre, direction),
        BoardItem::DrillChart(c) => c.mirror(centre, direction, &flip_layer, &layer_type),
        BoardItem::Table(t) => t.mirror(centre, direction, &flip_layer, &layer_type),
        BoardItem::Dimension(d) => d.mirror(centre, direction, &layer_type),
        // A reference image mirrors in `transform_items`, which can refuse it.
        BoardItem::ReferenceImage(_)
        | BoardItem::Target(_)
        | BoardItem::DrillMap(_)
        | BoardItem::Barcode(_)
        | BoardItem::Group(_)
        | BoardItem::Constraint(_)
        | BoardItem::Footprint(_)
        | BoardItem::Pad(_)
        | BoardItem::Field(_) => {}
    }
}

/// `BOARD_ITEM::Normalize`, which the edit tool calls on each item it turned or flipped: a
/// shape's and a text box's (`PCB_SHAPE::Normalize`) and a table's (`PCB_TABLE::Normalize`).
fn normalize_item(item: &mut BoardItem) {
    match item {
        BoardItem::Shape(s) => s.normalize(),
        BoardItem::TextBox(t) => t.shape.normalize(),
        BoardItem::Table(t) => t.normalize(),
        BoardItem::DrillChart(c) => c.table.normalize(),
        _ => {}
    }
}

/// The copies a transform leaves, with their keys, and the named items a mirror skips.
type Transformed = (Vec<(ItemId, BoardItem)>, Vec<ItemId>);

/// The items a transform reaches and the ones a mirror skips.
struct Plan {
    /// Each item once, in the order first reached: the named items and the members of the
    /// groups and generators among them, through nested groups.
    items: Vec<ItemId>,
    /// The named items a mirror leaves alone.
    skipped: Vec<ItemId>,
}

impl Board {
    /// The members of a group or generator that are on the board.
    fn members_of(&self, item: &BoardItem) -> Vec<ItemId> {
        let members = match item {
            BoardItem::Group(g) => &g.members[..],
            BoardItem::Generator(g) => &g.members[..],
            _ => &[],
        };
        members
            .iter()
            .filter(|m| self.member(m).is_some())
            .copied()
            .collect()
    }

    /// `groupMirrorable`: no footprint or target in the group, at any depth.
    fn group_mirrorable(&self, item: &BoardItem) -> bool {
        let mut seen = HashSet::new();
        let mut stack = self.members_of(item);
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            match self.item(&id) {
                Some(BoardItem::Footprint(_) | BoardItem::Target(_)) => return false,
                Some(member) => stack.extend(self.members_of(member)),
                None => {}
            }
        }
        true
    }

    /// The items `ids` reach: each named item and, through nested groups and generators,
    /// their members, each once. A mirror skips a named pad and a named item it can't
    /// mirror, and a group that holds a footprint or a target, members and all.
    fn transform_plan(&self, ids: &[ItemId], mirror: bool) -> Result<Plan, BoardError> {
        let mut seen = HashSet::new();
        let mut items = Vec::new();
        let mut skipped = Vec::new();
        for id in ids {
            let item = self.item(id).ok_or(BoardError::NoSuchItem(*id))?;
            if seen.contains(id) {
                continue;
            }
            if mirror && (!mirrorable(item) || !self.group_mirrorable(item)) {
                if !skipped.contains(id) {
                    skipped.push(*id);
                }
                continue;
            }
            let mut stack = vec![*id];
            while let Some(id) = stack.pop() {
                if !seen.insert(id) {
                    continue;
                }
                let Some(item) = self.item(&id) else {
                    continue;
                };
                items.push(id);
                stack.extend(
                    self.members_of(item)
                        .into_iter()
                        .rev()
                        .filter(|m| !seen.contains(m)),
                );
            }
        }
        Ok(Plan { items, skipped })
    }

    /// The copies a footprint's turn or flip leaves, from [`Board::rotate_footprint`] or
    /// [`Board::flip_footprint`] on a scratch board that holds only it and its children, so
    /// every refusal those make is made here and nothing on this board changes.
    fn transformed_footprint(
        &self,
        id: &ItemId,
        t: ItemTransform,
        out: &mut HashMap<ItemId, BoardItem>,
        order: &mut Vec<ItemId>,
    ) -> Result<(), BoardError> {
        let item = self.item(id).ok_or(BoardError::NoSuchItem(*id))?;
        let children = Board::referenced_ids(item);
        let mut scratch = Board::new(self.header.clone());
        scratch.layers = self.layers.clone();
        scratch.add_item(*id, item.clone())?;
        for child in &children {
            if let Some(c) = self.item(child) {
                scratch.add_owned_item(*child, c.clone())?;
            }
        }
        match t {
            ItemTransform::Rotate { centre, angle } => {
                scratch.rotate_footprint(id, centre, angle)?
            }
            ItemTransform::Flip { centre, direction } => {
                scratch.flip_footprint(id, centre, direction)?;
            }
            ItemTransform::Mirror { .. } => return Ok(()),
        }
        for key in std::iter::once(*id).chain(children) {
            if let Some(copy) = scratch.remove_owned_item(&key) {
                order.push(key);
                out.insert(key, copy);
            }
        }
        Ok(())
    }

    /// `PCB_GENERATOR::Flip` for the generator `id` among the working copies: its own part,
    /// then, for a tuning pattern, `SetLayer` on its tracks: `GetLayer` is the layer of its
    /// first track and `SetLayer` puts every track on the flipped one, before each member's
    /// own `Flip` takes it to the other side again.
    fn flip_generator(
        &self,
        id: &ItemId,
        work: &mut HashMap<ItemId, BoardItem>,
        centre: Vector2I,
        direction: FlipDirection,
        sides: &Sides,
    ) {
        let Some(BoardItem::Generator(g)) = work.get(id) else {
            return;
        };
        let tuning = g.kind == GeneratorKind::TuningPattern;
        let members = g.members.clone();
        let track_layer = |item: Option<&BoardItem>| match item {
            Some(BoardItem::Track(t)) => Some(t.layer),
            Some(BoardItem::Arc(a)) => Some(a.track.layer),
            _ => None,
        };
        let layer = if tuning {
            members
                .iter()
                .find_map(|m| track_layer(work.get(m).or_else(|| self.item(m))))
                .unwrap_or(g.layer)
        } else {
            g.layer
        };
        if let Some(BoardItem::Generator(g)) = work.get_mut(id) {
            g.flip_own(centre, direction, layer, &|l| sides.flip(l));
        }
        if tuning {
            let flipped = sides.flip(layer);
            for m in &members {
                if !work.contains_key(m)
                    && let Some(item) = self.item(m)
                {
                    work.insert(*m, item.clone());
                }
                match work.get_mut(m) {
                    Some(BoardItem::Track(t)) => t.layer = flipped,
                    Some(BoardItem::Arc(a)) => a.track.layer = flipped,
                    _ => {}
                }
            }
        }
    }

    /// The copies the transform leaves and the named items a mirror skips, without changing
    /// the board.
    fn transform_items(&self, ids: &[ItemId], t: ItemTransform) -> Result<Transformed, BoardError> {
        let Plan { items, skipped } = self.transform_plan(ids, t.is_mirror())?;
        self.refuse_footprint_children(&items)?;

        // Every point the transform moves stays in range, before anything is worked out.
        for id in &items {
            let item = self.item(id).ok_or(BoardError::NoSuchItem(*id))?;
            if matches!(item, BoardItem::Footprint(_) | BoardItem::DrillMap(_)) {
                continue;
            }
            let mut ok = item
                .transformed_points()
                .into_iter()
                .all(|p| t.keeps_in_range(p));
            if ok
                && let (ItemTransform::Rotate { centre, angle }, BoardItem::TextBox(tb)) = (t, item)
            {
                // A text box slides so its centre turns.
                ok = slid_box_in_range(tb.shape.start, tb.shape.end, centre, angle);
            }
            if !ok {
                return Err(BoardError::TransformOutOfRange(*id));
            }
        }

        let sides = Sides::of(self);
        // The working copies: a tuning pattern's flip sets its tracks' layer before they come
        // up in the order to flip themselves.
        let mut work: HashMap<ItemId, BoardItem> = HashMap::new();
        let mut order = Vec::with_capacity(items.len());
        for id in &items {
            if matches!(self.item(id), Some(BoardItem::Footprint(_))) {
                self.transformed_footprint(id, t, &mut work, &mut order)?;
                continue;
            }
            if !work.contains_key(id) {
                let item = self.item(id).ok_or(BoardError::NoSuchItem(*id))?;
                work.insert(*id, item.clone());
            }
            order.push(*id);
            match t {
                ItemTransform::Rotate { centre, angle } => {
                    if let Some(item) = work.get_mut(id) {
                        rotate_item(item, centre, angle);
                    }
                }
                ItemTransform::Flip { centre, direction } => match work.get_mut(id) {
                    Some(BoardItem::Generator(_)) => {
                        self.flip_generator(id, &mut work, centre, direction, &sides);
                    }
                    Some(BoardItem::ReferenceImage(image)) => image
                        .flip(centre, direction, &|l| sides.flip(l))
                        .map_err(|_| BoardError::ImageUnreadable(*id))?,
                    Some(item) => flip_item(item, centre, direction, &sides),
                    None => {}
                },
                ItemTransform::Mirror { centre, direction } => match work.get_mut(id) {
                    Some(BoardItem::ReferenceImage(image)) => image
                        .mirror(centre, direction)
                        .map_err(|_| BoardError::ImageUnreadable(*id))?,
                    Some(item) => mirror_item(item, centre, direction, &sides),
                    None => {}
                },
            }
        }
        if !t.is_mirror() {
            let mut named = HashSet::new();
            for id in ids {
                if named.insert(*id)
                    && let Some(item) = work.get_mut(id)
                {
                    normalize_item(item);
                }
            }
        }

        // A dimension works out a crossbar and a text position from its points.
        for id in &order {
            if let Some(BoardItem::Dimension(dim)) = work.get(id) {
                let range = f64::from(i32::MIN)..=f64::from(i32::MAX);
                let ok = dim
                    .derived_board_values(&TransformTrs::default())
                    .into_iter()
                    .all(|(x, y)| range.contains(&x.round()) && range.contains(&y.round()));
                if !ok {
                    return Err(BoardError::TransformOutOfRange(*id));
                }
            }
        }

        let copies = order
            .into_iter()
            .filter_map(|id| work.remove(&id).map(|item| (id, item)))
            .collect();
        Ok((copies, skipped))
    }

    /// The items a move of `ids` would leave after `turns`, made in order, and then a move by
    /// `offset`, as a drag that turns or flips what it holds shows them, without changing the
    /// board: what the commands for the drop ([`Board::rotate_items`], [`Board::flip_items`],
    /// [`Board::move_items`]) would do, made on a scratch board that holds only the items they
    /// reach. Without turns it is [`Board::moved_copies`].
    ///
    /// Refused as those commands refuse it.
    pub fn previewed_copies(
        &self,
        ids: &[ItemId],
        turns: &[ItemTransform],
        offset: Vector2I,
    ) -> Result<Vec<(ItemId, BoardItem)>, BoardError> {
        if turns.is_empty() {
            return self.moved_copies(ids, offset);
        }
        let Plan { items, .. } = self.transform_plan(ids, false)?;
        self.refuse_footprint_children(&items)?;
        let mut scratch = Board::new(self.header.clone());
        scratch.layers = self.layers.clone();
        let mut keys = Vec::with_capacity(items.len());
        for id in &items {
            let item = self.item(id).ok_or(BoardError::NoSuchItem(*id))?;
            scratch.add_item(*id, item.clone())?;
            keys.push(*id);
            if matches!(item, BoardItem::Footprint(_)) {
                for child in Board::referenced_ids(item) {
                    if let Some(c) = self.item(&child) {
                        scratch.add_owned_item(child, c.clone())?;
                        keys.push(child);
                    }
                }
            }
        }
        for turn in turns {
            let (copies, _) = scratch.transform_items(ids, *turn)?;
            scratch.apply_copies(copies);
        }
        if offset != Vector2I::default() {
            scratch.move_items(ids, offset)?;
        }
        Ok(keys
            .into_iter()
            .filter_map(|id| scratch.remove_owned_item(&id).map(|item| (id, item)))
            .collect())
    }

    /// The items a turn, flip or mirror of `ids` would leave, each with its key, without
    /// changing the board: what a preview draws in place of the items. The members of a
    /// group or generator come with it, through nested groups; each item comes once even
    /// when it is named more than once; a footprint comes with all its children. A mirror
    /// leaves out what it skips (see [`Board::mirror_items`]).
    ///
    /// Refused as the transform itself refuses it.
    pub fn transformed_copies(
        &self,
        ids: &[ItemId],
        t: ItemTransform,
    ) -> Result<Vec<(ItemId, BoardItem)>, BoardError> {
        Ok(self.transform_items(ids, t)?.0)
    }

    /// [`Board::transformed_copies`] for a mirror, with the named items it skips, in the
    /// order named, as [`Board::mirror_items`] gives them.
    #[allow(clippy::type_complexity)]
    pub fn mirrored_copies(
        &self,
        ids: &[ItemId],
        centre: Vector2I,
        direction: FlipDirection,
    ) -> Result<(Vec<(ItemId, BoardItem)>, Vec<ItemId>), BoardError> {
        self.transform_items(ids, ItemTransform::Mirror { centre, direction })
    }

    /// Puts back the copies a transform or [`Board::previewed_copies`] worked out.
    pub fn apply_copies(&mut self, copies: Vec<(ItemId, BoardItem)>) {
        for (id, item) in copies {
            self.replace_item(&id, item);
        }
    }

    /// Turns the items about `centre` by `angle` (counter-clockwise on screen) as one change,
    /// each by its type's `Rotate`, then lays out again each named shape, text box and table
    /// (`Normalize`), as the edit tool does. The members of a group or generator turn with
    /// it, through nested groups, each once; a footprint turns as [`Board::rotate_footprint`]
    /// turns it, its children with it.
    ///
    /// Nothing changes if any item can't turn: an ID that names no item or a footprint's
    /// child, a footprint that refuses, or a point that would leave the coordinate range.
    pub fn rotate_items(
        &mut self,
        ids: &[ItemId],
        centre: Vector2I,
        angle: EdaAngle,
    ) -> Result<(), BoardError> {
        let (copies, _) = self.transform_items(ids, ItemTransform::Rotate { centre, angle })?;
        self.apply_copies(copies);
        Ok(())
    }

    /// Flips the items to the other side of the board about `centre` as one change, each by
    /// its type's `Flip`, then lays out again each named shape, text box and table, as the
    /// edit tool does. Members go with their group or generator; a footprint flips as
    /// [`Board::flip_footprint`] flips it.
    ///
    /// A reference image's pixels mirror too, and its data becomes the PNG KiCad's save writes
    /// for them (see [`crate::bitmap_mirror`]).
    ///
    /// Nothing changes if any item can't flip: as [`Board::rotate_items`], and a reference
    /// image, or a footprint holding one, whose data isn't a PNG.
    pub fn flip_items(
        &mut self,
        ids: &[ItemId],
        centre: Vector2I,
        direction: FlipDirection,
    ) -> Result<(), BoardError> {
        let (copies, _) = self.transform_items(ids, ItemTransform::Flip { centre, direction })?;
        self.apply_copies(copies);
        Ok(())
    }

    /// `BOARD_ITEM::Mirror( centre, direction )`: geometry only, layers kept. The edit tool's
    /// mirror skips footprints, pads and the items it can't mirror (targets, dimensions,
    /// barcodes, drill maps, constraints, and groups holding a footprint or a target); so
    /// does this, and gives back the named items it skipped, in the order named. The members
    /// of a mirrored group or generator mirror with it.
    ///
    /// Nothing changes if any item can't mirror: an ID that names no item or a footprint's
    /// child other than a pad, a reference image whose data isn't a PNG, or a point that would
    /// leave the coordinate range.
    pub fn mirror_items(
        &mut self,
        ids: &[ItemId],
        centre: Vector2I,
        direction: FlipDirection,
    ) -> Result<Vec<ItemId>, BoardError> {
        let (copies, skipped) =
            self.transform_items(ids, ItemTransform::Mirror { centre, direction })?;
        self.apply_copies(copies);
        Ok(skipped)
    }
}

/// Whether a text box's rectangle, slid so its centre turns about `centre`, stays in range.
fn slid_box_in_range(start: Vector2I, end: Vector2I, centre: Vector2I, angle: EdaAngle) -> bool {
    let range = f64::from(i32::MIN)..=f64::from(i32::MAX);
    let old = (
        (f64::from(start.x) + f64::from(end.x)) * 0.5,
        (f64::from(start.y) + f64::from(end.y)) * 0.5,
    );
    let (cx, cy) = (f64::from(centre.x), f64::from(centre.y));
    let (rx, ry) = rotate_point_f64(old.0 - cx, old.1 - cy, angle);
    let delta = ((rx + cx - old.0).round(), (ry + cy - old.1).round());
    [start, end].iter().all(|p| {
        range.contains(&(f64::from(p.x) + delta.0)) && range.contains(&(f64::from(p.y) + delta.1))
    })
}
