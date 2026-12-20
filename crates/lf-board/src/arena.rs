// Ported from KiCad: none (Leadframe's item store; KiCad links items by pointer)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The item arena. KiCad's BOARD owns its items through pointer containers and items point at
//! each other. Here every typed item lives in one map keyed by its KIID, and links are IDs.

use std::collections::{BTreeMap, BTreeSet};

use crate::{BoardItem, ItemId};

/// Typed items keyed by ID. Iteration is in ID order, so it is deterministic.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Arena {
    items: BTreeMap<ItemId, BoardItem>,
    /// The IDs of the drill charts, so finding the generated tables doesn't search every item.
    /// Callers must not change an item's kind through `get_mut` (or `Board::item_mut`): use
    /// `replace`, which keeps this set right.
    charts: BTreeSet<ItemId>,
    /// The IDs of the footprints, so finding one by reference doesn't search every item. Kept
    /// as `charts` is.
    footprints: BTreeSet<ItemId>,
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
        self.track(&id, &item);
        self.items.insert(id, item);
        Ok(())
    }

    /// Swaps the item stored under an existing ID and returns the old one. An ID that isn't in
    /// the arena is left absent and gives `None`.
    pub fn replace(&mut self, id: &ItemId, item: BoardItem) -> Option<BoardItem> {
        let slot = self.items.get_mut(id)?;
        let (chart, footprint) = kind_of(&item);
        let old = std::mem::replace(slot, item);
        if chart {
            self.charts.insert(*id);
        } else {
            self.charts.remove(id);
        }
        if footprint {
            self.footprints.insert(*id);
        } else {
            self.footprints.remove(id);
        }
        Some(old)
    }

    pub fn remove(&mut self, id: &ItemId) -> Option<BoardItem> {
        self.charts.remove(id);
        self.footprints.remove(id);
        self.items.remove(id)
    }

    /// The IDs of the drill charts, in ID order.
    pub fn drill_chart_ids(&self) -> impl Iterator<Item = &ItemId> {
        self.charts.iter()
    }

    /// The IDs of the footprints, in ID order.
    pub fn footprint_ids(&self) -> impl Iterator<Item = &ItemId> {
        self.footprints.iter()
    }

    fn track(&mut self, id: &ItemId, item: &BoardItem) {
        let (chart, footprint) = kind_of(item);
        if chart {
            self.charts.insert(*id);
        }
        if footprint {
            self.footprints.insert(*id);
        }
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

/// Whether an item is a drill chart, and whether it is a footprint.
fn kind_of(item: &BoardItem) -> (bool, bool) {
    (
        matches!(item, BoardItem::DrillChart(_)),
        matches!(item, BoardItem::Footprint(_)),
    )
}
