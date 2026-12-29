// Ported from KiCad: none (Leadframe's item store; KiCad links items by pointer)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! The item arena. KiCad's BOARD owns its items through pointer containers and items point at
//! each other. Here every typed item lives in one map keyed by its KIID, and links are IDs.

use std::collections::BTreeSet;
use std::fmt;

use rustc_hash::FxHashMap;

use crate::{BoardItem, ItemId};

/// Typed items keyed by ID. Iteration is in ID order, so it is deterministic.
#[derive(Clone, Default, PartialEq)]
pub struct Arena {
    /// The items, found by ID in one step: edits look items up far more often than they walk
    /// them all.
    items: FxHashMap<ItemId, BoardItem>,
    /// Every ID, in order, which walks follow.
    ids: BTreeSet<ItemId>,
    /// The IDs of the drill charts, so finding the generated tables doesn't search every item.
    /// Callers must not change an item's kind through `get_mut` (or `Board::item_mut`): use
    /// `replace`, which keeps this set right.
    charts: BTreeSet<ItemId>,
    /// The IDs of the footprints, so finding one by reference doesn't search every item. Kept
    /// as `charts` is.
    footprints: BTreeSet<ItemId>,
    /// The IDs of the generators, so a commit finds the empty tuning patterns without
    /// searching every item, as KiCad walks `BOARD::m_generators`. Kept as `charts` is.
    generators: BTreeSet<ItemId>,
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
        self.ids.insert(id);
        self.items.insert(id, item);
        Ok(())
    }

    /// Swaps the item stored under an existing ID and returns the old one. An ID that isn't in
    /// the arena is left absent and gives `None`.
    pub fn replace(&mut self, id: &ItemId, item: BoardItem) -> Option<BoardItem> {
        let slot = self.items.get_mut(id)?;
        let (chart, footprint, generator) = kind_of(&item);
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
        if generator {
            self.generators.insert(*id);
        } else {
            self.generators.remove(id);
        }
        Some(old)
    }

    pub fn remove(&mut self, id: &ItemId) -> Option<BoardItem> {
        self.charts.remove(id);
        self.footprints.remove(id);
        self.generators.remove(id);
        self.ids.remove(id);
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

    /// The IDs of the generators, in ID order.
    pub fn generator_ids(&self) -> impl Iterator<Item = &ItemId> {
        self.generators.iter()
    }

    fn track(&mut self, id: &ItemId, item: &BoardItem) {
        let (chart, footprint, generator) = kind_of(item);
        if chart {
            self.charts.insert(*id);
        }
        if footprint {
            self.footprints.insert(*id);
        }
        if generator {
            self.generators.insert(*id);
        }
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&ItemId, &BoardItem)> {
        self.ids
            .iter()
            .filter_map(|id| self.items.get(id).map(|item| (id, item)))
    }

    /// Every item, in no set order: for a walk whose result doesn't depend on the order, as
    /// building an index of sorted lists doesn't. It reads the items where they lie.
    pub(crate) fn iter_unordered(&self) -> impl Iterator<Item = (&ItemId, &BoardItem)> {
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

/// Whether an item is a drill chart, whether it is a footprint and whether it is a generator.
fn kind_of(item: &BoardItem) -> (bool, bool, bool) {
    (
        matches!(item, BoardItem::DrillChart(_)),
        matches!(item, BoardItem::Footprint(_)),
        matches!(item, BoardItem::Generator(_)),
    )
}

impl fmt::Debug for Arena {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Arena")
            .field("items", &DebugItems(self))
            .field("charts", &self.charts)
            .field("footprints", &self.footprints)
            .field("generators", &self.generators)
            .finish()
    }
}

/// The items in ID order, as a map, for [`Arena`]'s `Debug`.
struct DebugItems<'a>(&'a Arena);

impl fmt::Debug for DebugItems<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.0.iter()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Generator, GeneratorKind, Kiid, PcbLayerId, Track};

    fn track(width: i32) -> BoardItem {
        BoardItem::Track(Track {
            width,
            ..Track::default()
        })
    }

    /// Items come back in ID order however they went in, and the arena's `Debug` lists them
    /// so, after inserts, a replacement and removals.
    #[test]
    fn items_are_walked_in_id_order() {
        let mut arena = Arena::new();
        let mut keys: Vec<ItemId> = (0..200u8)
            .map(|n| {
                Kiid::from_bytes([
                    n.wrapping_mul(37),
                    n,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                    n,
                ])
            })
            .collect();
        for (i, key) in keys.iter().enumerate() {
            arena.insert(*key, track(i as i32)).unwrap();
        }
        assert!(arena.insert(keys[3], track(0)).is_err());
        arena.replace(&keys[5], track(-1));
        for key in keys.iter().step_by(7) {
            arena.remove(key);
        }
        keys = keys
            .into_iter()
            .enumerate()
            .filter(|(i, _)| i % 7 != 0)
            .map(|(_, k)| k)
            .collect();
        let mut sorted = keys.clone();
        sorted.sort();
        let walked: Vec<ItemId> = arena.iter().map(|(k, _)| *k).collect();
        assert_eq!(walked, sorted);
        assert_eq!(arena.len(), sorted.len());
        let debug = format!("{arena:?}");
        let at: Vec<usize> = sorted
            .iter()
            .map(|k| debug.find(&format!("{k:?}")).unwrap())
            .collect();
        assert!(at.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(arena.get(&keys[4]), Some(&track(-1)));
    }

    fn generator() -> BoardItem {
        BoardItem::Generator(Box::new(Generator::from_file(
            GeneratorKind::TuningPattern,
            PcbLayerId::F_CU,
            &Default::default(),
            None,
        )))
    }

    fn key(n: u8) -> ItemId {
        let mut bytes = [0; 16];
        bytes[15] = n;
        Kiid::from_bytes(bytes)
    }

    /// The generator index lists exactly the generators through inserts, a replacement each
    /// way and a removal.
    #[test]
    fn the_generator_index_follows_inserts_replacements_and_removals() {
        let mut arena = Arena::new();
        arena.insert(key(1), generator()).unwrap();
        arena.insert(key(2), track(1)).unwrap();
        arena.insert(key(3), generator()).unwrap();
        let ids = |arena: &Arena| arena.generator_ids().copied().collect::<Vec<_>>();
        assert_eq!(ids(&arena), [key(1), key(3)]);
        // A refused insert changes nothing.
        assert!(arena.insert(key(2), generator()).is_err());
        assert_eq!(ids(&arena), [key(1), key(3)]);
        arena.replace(&key(2), generator());
        arena.replace(&key(1), track(2));
        assert_eq!(ids(&arena), [key(2), key(3)]);
        arena.remove(&key(3));
        assert_eq!(ids(&arena), [key(2)]);
        assert!(format!("{arena:?}").contains("generators"));
    }
}
