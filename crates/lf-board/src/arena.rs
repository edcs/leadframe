// Ported from KiCad: none (Leadframe's item store; KiCad links items by pointer)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The item arena. KiCad's BOARD owns its items through pointer containers and items point at
//! each other. Here every typed item lives in one map keyed by its KIID, and links are IDs.

use std::collections::BTreeMap;

use crate::{BoardItem, ItemId};

/// Typed items keyed by ID. Iteration is in ID order, so it is deterministic.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Arena {
    items: BTreeMap<ItemId, BoardItem>,
}

impl Arena {
    pub fn new() -> Arena {
        Arena::default()
    }

    pub fn get(&self, id: &ItemId) -> Option<&BoardItem> {
        self.items.get(id)
    }

    pub fn get_mut(&mut self, id: &ItemId) -> Option<&mut BoardItem> {
        self.items.get_mut(id)
    }

    pub fn contains(&self, id: &ItemId) -> bool {
        self.items.contains_key(id)
    }

    /// Adds an item under a new ID. Returns the item back when the ID is taken.
    pub fn insert(&mut self, id: ItemId, item: BoardItem) -> Result<(), BoardItem> {
        if self.items.contains_key(&id) {
            return Err(item);
        }
        self.items.insert(id, item);
        Ok(())
    }

    /// Swaps the item stored under an existing ID and returns the old one. An ID that isn't in
    /// the arena is left absent and gives `None`.
    pub fn replace(&mut self, id: &ItemId, item: BoardItem) -> Option<BoardItem> {
        self.items
            .get_mut(id)
            .map(|slot| std::mem::replace(slot, item))
    }

    pub fn remove(&mut self, id: &ItemId) -> Option<BoardItem> {
        self.items.remove(id)
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&ItemId, &BoardItem)> {
        self.items.iter()
    }

    /// The first free ID at or after `id`, stepping with `KIID::Increment` as KiCad does when
    /// it needs a deterministic replacement for a duplicate.
    pub fn free_id(&self, mut id: ItemId) -> ItemId {
        while self.items.contains_key(&id) {
            id.increment();
        }
        id
    }
}
