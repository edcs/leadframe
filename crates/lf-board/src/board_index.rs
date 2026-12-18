// Ported from KiCad: none (Leadframe's lookup tables; KiCad items point at their parent and members)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Owner and member indices. KiCad's items hold pointers to their parent footprint or group,
//! so finding who owns or names an item costs nothing there. Here links are IDs, held by the
//! owner, so these maps answer the reverse questions without looking at every item.
//!
//! The indices are built the first time they are asked for, from the board as it is then, and
//! from then on every [`Board`] method that adds, removes or replaces an item keeps them. A
//! board being read changes links in place, through [`Board::item_mut`], before anything asks.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::item_layers::raw_uuid;
use crate::{Board, BoardChild, BoardItem, ItemId, Kiid};

/// What links to what, by ID. Each list is in ID order and holds an entry once per link, so an
/// owner that lists an item twice appears twice.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BoardIndex {
    /// Owned ID: the items whose [`Board::referenced_ids`] list it (a footprint's children).
    listed_by: Lists<ItemId>,
    /// Arena key: the groups and generators that name it as a member.
    named_by_key: Lists<ItemId>,
    /// File UUID: the constraints that name it as a member.
    named_by_file: Lists<ItemId>,
    /// File UUID: the items that have it.
    file_uuids: Lists<ItemId>,
    /// The UUID of a raw node: the footprint that keeps it, or `None` for a top-level one.
    raw: Lists<Option<ItemId>>,
}

impl BoardIndex {
    fn build(board: &Board) -> BoardIndex {
        let mut index = BoardIndex::default();
        for (id, item) in board.arena().iter() {
            index.link(id, item);
        }
        for child in &board.children {
            if let BoardChild::Raw(node) = child
                && let Some(uuid) = raw_uuid(node)
            {
                edit(&mut index.raw, uuid, None, true);
            }
        }
        index
    }

    /// The items that list `id` as something they own: its footprint, or several when the board
    /// is wrong.
    pub fn listed_by(&self, id: &ItemId) -> &[ItemId] {
        slice(&self.listed_by, id)
    }

    /// The groups and generators that name the arena key `key` as a member.
    pub fn named_by_key(&self, key: &Kiid) -> &[ItemId] {
        slice(&self.named_by_key, key)
    }

    /// The constraints that name the file UUID `uuid` as a member.
    pub fn named_by_file(&self, uuid: &Kiid) -> &[ItemId] {
        slice(&self.named_by_file, uuid)
    }

    /// The items whose file UUID is `uuid`, in ID order.
    pub fn with_file_uuid(&self, uuid: &Kiid) -> &[ItemId] {
        slice(&self.file_uuids, uuid)
    }

    /// Where the raw nodes with this UUID are kept: the footprint, or `None` for a top-level
    /// node.
    pub fn raw_holders(&self, uuid: &Kiid) -> &[Option<ItemId>] {
        slice(&self.raw, uuid)
    }

    fn link(&mut self, id: &ItemId, item: &BoardItem) {
        self.each_link(id, item, true);
    }

    fn unlink(&mut self, id: &ItemId, item: &BoardItem) {
        self.each_link(id, item, false);
    }

    /// Records each link of `item`, or with `add` false, forgets it.
    fn each_link(&mut self, id: &ItemId, item: &BoardItem, add: bool) {
        for owned in Board::referenced_ids(item) {
            edit(&mut self.listed_by, owned, *id, add);
        }
        match item {
            BoardItem::Group(g) => {
                for m in &g.members {
                    edit(&mut self.named_by_key, *m, *id, add);
                }
            }
            BoardItem::Generator(g) => {
                for m in &g.members {
                    edit(&mut self.named_by_key, *m, *id, add);
                }
            }
            BoardItem::Constraint(c) => {
                for m in &c.members {
                    edit(&mut self.named_by_file, m.item, *id, add);
                }
            }
            _ => {}
        }
        if let Some(uuid) = item.file_uuid() {
            edit(&mut self.file_uuids, uuid, *id, add);
        }
        for uuid in Board::raw_uuids(item) {
            edit(&mut self.raw, uuid, Some(*id), add);
        }
    }
}

/// Lists keyed by a UUID, each in order.
type Lists<V> = HashMap<Kiid, Vec<V>>;

fn slice<'a, V>(map: &'a Lists<V>, key: &Kiid) -> &'a [V] {
    map.get(key).map_or(&[], Vec::as_slice)
}

/// Adds `value` to the list under `key`, in order, or with `add` false takes one out.
fn edit<V: Ord + Copy>(map: &mut Lists<V>, key: Kiid, value: V, add: bool) {
    if add {
        let list = map.entry(key).or_default();
        let at = list.partition_point(|v| *v <= value);
        list.insert(at, value);
        return;
    }
    let Some(list) = map.get_mut(&key) else {
        return;
    };
    if let Ok(at) = list.binary_search(&value) {
        list.remove(at);
    }
    if list.is_empty() {
        map.remove(&key);
    }
}

/// The indices of a board, once built. They follow from the board's items, so they take no
/// part in comparing boards.
#[derive(Clone, Default)]
pub(crate) struct IndexCell(OnceLock<BoardIndex>);

impl PartialEq for IndexCell {
    fn eq(&self, _: &IndexCell) -> bool {
        true
    }
}

impl std::fmt::Debug for IndexCell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IndexCell")
            .field("built", &self.0.get().is_some())
            .finish()
    }
}

impl IndexCell {
    /// Records an item that was just added.
    pub(crate) fn added(&mut self, id: &ItemId, item: &BoardItem) {
        if let Some(index) = self.0.get_mut() {
            index.link(id, item);
        }
    }

    /// Records an item that was just removed.
    pub(crate) fn removed(&mut self, id: &ItemId, item: &BoardItem) {
        if let Some(index) = self.0.get_mut() {
            index.unlink(id, item);
        }
    }

    /// Drops the indices, to be built again when next asked for.
    pub(crate) fn forget(&mut self) {
        self.0.take();
    }
}

/// Whether an item holds links that an edit in place could change unseen: what it owns, the
/// members it names or the raw nodes it keeps.
pub(crate) fn holds_links(item: &BoardItem) -> bool {
    matches!(
        item,
        BoardItem::Footprint(_)
            | BoardItem::Group(_)
            | BoardItem::Generator(_)
            | BoardItem::Constraint(_)
    )
}

impl Board {
    /// The indices, built now if they aren't yet.
    pub fn index(&self) -> &BoardIndex {
        self.index.0.get_or_init(|| BoardIndex::build(self))
    }

    /// The footprint, group or generator that lists `id`, if any.
    pub fn owner_of(&self, id: &ItemId) -> Option<ItemId> {
        let index = self.index();
        index
            .listed_by(id)
            .first()
            .or_else(|| index.named_by_key(id).first())
            .copied()
    }

    /// Groups, generators and constraints that name `id` as a member, by key or file UUID.
    pub fn naming(&self, id: &ItemId) -> impl Iterator<Item = ItemId> + '_ {
        let index = self.index();
        // A raw node isn't in the arena: a constraint names it by its own UUID.
        let file = match self.item(id) {
            Some(item) => item.file_uuid(),
            None => Some(*id),
        };
        let by_file = file.map_or(&[][..], |uuid| index.named_by_file(&uuid));
        let mut last = None;
        index
            .named_by_key(id)
            .iter()
            .chain(by_file)
            .copied()
            .filter(move |namer| last.replace(*namer) != Some(*namer))
    }

    /// Where a top-level item sits in `children`.
    ///
    /// `children` is a list anyone can edit, and an insert or removal moves every child after
    /// it, so this searches it rather than keeping a map that each edit would have to redo.
    pub fn child_position(&self, id: &ItemId) -> Option<usize> {
        self.children
            .iter()
            .position(|c| matches!(c, BoardChild::Item(i) if i == id))
    }

    /// Whether the indices, as kept, match ones built from scratch: for tests. Builds them
    /// first if they aren't yet.
    pub fn check_indices(&self) -> bool {
        *self.index() == BoardIndex::build(self)
    }
}
