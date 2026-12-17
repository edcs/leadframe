// Ported from KiCad: pcbnew/pcb_group.cpp (PCB_GROUP::Move), pcbnew/pcb_generator.cpp (PCB_GENERATOR::Move), pcbnew/footprint.cpp (FOOTPRINT::Move) @ 2608f6001b
// Deliberate differences: the items to move are given by key, and a group's or generator's members are found through the board, where KiCad's group holds pointers and moves them as it goes. Each item moves once however many times it is named, directly or through nested groups. A move that would put any point outside the coordinate range is refused before anything changes, where most of KiCad's `Move` functions don't check. A footprint's child is refused: it moves with its footprint.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Moving any set of board items by an offset, as the move tool does with a selection.

use std::collections::HashSet;

use lf_geom::{TransformTrs, Vector2I};

use crate::{Board, BoardError, BoardItem, ItemId};

/// Whether `p + offset` stays inside the `i32` coordinate range.
fn fits(p: Vector2I, offset: Vector2I) -> bool {
    i32::try_from(i64::from(p.x) + i64::from(offset.x)).is_ok()
        && i32::try_from(i64::from(p.y) + i64::from(offset.y)).is_ok()
}

/// Whether an item of this kind can be a footprint's child.
fn may_be_owned(item: &BoardItem) -> bool {
    !matches!(
        item,
        BoardItem::Footprint(_)
            | BoardItem::Track(_)
            | BoardItem::Arc(_)
            | BoardItem::Via(_)
            | BoardItem::Target(_)
            | BoardItem::Generator(_)
            | BoardItem::DrillChart(_)
            | BoardItem::DrillMap(_)
    )
}

impl Board {
    /// The items a move of `ids` moves, each once, in the order first reached: every ID, and
    /// the members of each group and of each generator whose `Move` takes them along, through
    /// nested groups.
    fn items_to_move(&self, ids: &[ItemId]) -> Result<Vec<ItemId>, BoardError> {
        let mut seen = HashSet::new();
        let mut order = Vec::new();
        let mut stack: Vec<ItemId> = ids.iter().rev().copied().collect();
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            let item = self.item(&id).ok_or(BoardError::NoSuchItem(id))?;
            order.push(id);
            let members = match item {
                BoardItem::Group(g) => &g.members[..],
                BoardItem::Generator(g) if g.moves_members() => &g.members[..],
                _ => &[],
            };
            stack.extend(
                members
                    .iter()
                    .rev()
                    .filter(|m| self.member(m).is_some() && !seen.contains(*m)),
            );
        }
        Ok(order)
    }

    /// Refuses an item that a footprint holds: it moves with its footprint.
    fn refuse_footprint_children(&self, items: &[ItemId]) -> Result<(), BoardError> {
        if !items
            .iter()
            .any(|id| self.item(id).is_some_and(may_be_owned))
        {
            return Ok(());
        }
        let wanted: HashSet<&ItemId> = items.iter().collect();
        for (key, item) in self.items() {
            if !matches!(item, BoardItem::Footprint(_)) {
                continue;
            }
            if let Some(child) = Board::referenced_ids(item)
                .into_iter()
                .find(|c| wanted.contains(c))
            {
                return Err(BoardError::InFootprint {
                    item: child,
                    footprint: *key,
                });
            }
        }
        Ok(())
    }

    /// Refuses a move of one item that would leave the coordinate range. A footprint is
    /// checked as `set_footprint_position` checks it; a dimension also checks the values its
    /// `Update` works out from the moved points.
    fn check_move(&mut self, id: &ItemId, offset: Vector2I) -> Result<(), BoardError> {
        if let Some(BoardItem::Footprint(fp)) = self.item(id) {
            let old = fp.transform;
            if !fits(old.translate, offset) {
                return Err(BoardError::OutOfRange { footprint: *id });
            }
            let mut moved = old;
            moved.translate = old.translate + offset;
            return self.check_in_range(id, &old, &moved);
        }
        let Some(item) = self.arena_mut().get_mut(id) else {
            return Err(BoardError::NoSuchItem(*id));
        };
        let mut ok = true;
        item.moved_points(&mut |p| ok &= fits(*p, offset));
        if ok && let BoardItem::Dimension(dim) = item {
            // A board dimension's points are board points, so the move is a transform that
            // only translates.
            let shift = TransformTrs {
                translate: offset,
                ..TransformTrs::default()
            };
            let range = f64::from(i32::MIN)..=f64::from(i32::MAX);
            ok = dim
                .derived_board_values(&shift)
                .into_iter()
                .all(|(x, y)| range.contains(&x.round()) && range.contains(&y.round()));
        }
        if ok {
            Ok(())
        } else {
            Err(BoardError::MoveOutOfRange(*id))
        }
    }

    /// Moves the items by `offset`, each by its type's `Move`, as one change: the members of a
    /// group (and of a generator that carries its members) go with it, through nested groups,
    /// and each item moves once even when it is named more than once. A footprint moves as
    /// [`Board::move_footprint`] moves it, its children with it.
    ///
    /// Nothing changes if an ID names no item, names a footprint's child, or if any moved
    /// point would leave the coordinate range: every item is checked before any moves.
    pub fn move_items(&mut self, ids: &[ItemId], offset: Vector2I) -> Result<(), BoardError> {
        let items = self.items_to_move(ids)?;
        self.refuse_footprint_children(&items)?;
        for id in &items {
            self.check_move(id, offset)?;
        }
        if offset == Vector2I::default() {
            return Ok(());
        }
        for id in &items {
            if matches!(self.item(id), Some(BoardItem::Footprint(_))) {
                self.move_footprint(id, offset)?;
            } else if let Some(item) = self.item_mut(id) {
                item.move_by(offset);
            }
        }
        Ok(())
    }
}
