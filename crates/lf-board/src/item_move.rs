// Ported from KiCad: pcbnew/pcb_group.cpp (PCB_GROUP::Move), pcbnew/pcb_generator.cpp (PCB_GENERATOR::Move), pcbnew/footprint.cpp (FOOTPRINT::Move) @ 717864d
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
    /// nested groups. Refused if an ID names no item.
    pub fn items_to_move(&self, ids: &[ItemId]) -> Result<Vec<ItemId>, BoardError> {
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
    pub(crate) fn refuse_footprint_children(&self, items: &[ItemId]) -> Result<(), BoardError> {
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

    /// Appends the copies one item's move leaves, or refuses the move. A footprint moves as
    /// [`Board::move_footprint`] moves it, on a scratch board that holds only it and its
    /// children, so every refusal that path makes is made here and nothing on this board
    /// changes; the copies are the footprint and all its children. Any other item is moved by
    /// its type's `Move` once its points (and a dimension's derived values) are known to stay
    /// in range.
    fn push_moved_copy(
        &self,
        id: &ItemId,
        offset: Vector2I,
        out: &mut Vec<(ItemId, BoardItem)>,
    ) -> Result<(), BoardError> {
        let item = self.item(id).ok_or(BoardError::NoSuchItem(*id))?;
        if let BoardItem::Footprint(fp) = item {
            if !fits(fp.transform.translate, offset) {
                return Err(BoardError::OutOfRange { footprint: *id });
            }
            let children = Board::referenced_ids(item);
            let mut scratch = Board::new(self.header.clone());
            scratch.add_item(*id, item.clone())?;
            for child in &children {
                if let Some(c) = self.item(child) {
                    scratch.add_owned_item(*child, c.clone())?;
                }
            }
            scratch.move_footprint(id, offset)?;
            if let Some(moved) = scratch.remove_owned_item(id) {
                out.push((*id, moved));
            }
            for child in children {
                if let Some(moved) = scratch.remove_owned_item(&child) {
                    out.push((child, moved));
                }
            }
            return Ok(());
        }
        let mut copy = item.clone();
        let mut ok = true;
        copy.moved_points(&mut |p| ok &= fits(*p, offset));
        if ok && let BoardItem::Dimension(dim) = &copy {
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
        if !ok {
            return Err(BoardError::MoveOutOfRange(*id));
        }
        copy.move_by(offset);
        out.push((*id, copy));
        Ok(())
    }

    /// The items a move of `ids` by `offset` would leave, each with its key, without changing
    /// the board: what a drag draws in place of the items it moves. The members of a group
    /// (and of a generator that carries its members) come with it, through nested groups;
    /// each item comes once even when it is named more than once; a footprint comes with all
    /// its children, as [`Board::move_footprint`] leaves them (its zones unfilled). A zero
    /// offset changes nothing, so it gives no copies.
    ///
    /// Refused, as [`Board::move_items`] refuses it, if an ID names no item, names a
    /// footprint's child, names a footprint that can't move, or if any moved point would leave
    /// the coordinate range.
    pub fn moved_copies(
        &self,
        ids: &[ItemId],
        offset: Vector2I,
    ) -> Result<Vec<(ItemId, BoardItem)>, BoardError> {
        let items = self.items_to_move(ids)?;
        self.refuse_footprint_children(&items)?;
        let mut out = Vec::with_capacity(items.len());
        for id in &items {
            self.push_moved_copy(id, offset, &mut out)?;
        }
        if offset == Vector2I::default() {
            out.clear();
        }
        Ok(out)
    }

    /// Moves the items by `offset`, each by its type's `Move`, as one change: the members of a
    /// group (and of a generator that carries its members) go with it, through nested groups,
    /// and each item moves once even when it is named more than once. A footprint moves as
    /// [`Board::move_footprint`] moves it, its children with it.
    ///
    /// Nothing changes if any item can't move: an ID that names no item or a footprint's
    /// child, a footprint that refuses to move, or a point that would leave the coordinate
    /// range. The moved items are worked out in full ([`Board::moved_copies`]) before any is
    /// put back.
    pub fn move_items(&mut self, ids: &[ItemId], offset: Vector2I) -> Result<(), BoardError> {
        for (id, item) in self.moved_copies(ids, offset)? {
            self.replace_item(&id, item);
        }
        Ok(())
    }
}
