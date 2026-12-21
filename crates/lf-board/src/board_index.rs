// Ported from KiCad: none (Leadframe's lookup tables; KiCad items point at their parent and members)
// Deliberate differences: none
// SPDX-License-Identifier: GPL-3.0-or-later

//! Owner and member indices. KiCad's items hold pointers to their parent footprint or group,
//! so finding who owns or names an item costs nothing there. Here links are IDs, held by the
//! owner, so these maps answer the reverse questions without looking at every item. One more
//! map finds footprints by reference designator, for the API's `REF` and `REF.PAD` names.
//!
//! The indices are built the first time they are asked for, from the board as it is then, and
//! from then on every [`Board`] method that adds, removes, replaces or edits
//! ([`Board::edit_item`]) an item keeps them. A board being read changes links in place, through
//! [`Board::item_mut`], before anything asks.

use std::collections::HashMap;
use std::hash::Hash;
use std::sync::OnceLock;

use crate::item_layers::raw_uuid;
use crate::pcb_field::FieldId;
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
    /// The text of a Reference field: the fields that have it.
    references: HashMap<String, Vec<ItemId>>,
}

impl BoardIndex {
    fn build(board: &Board) -> BoardIndex {
        let mut index = BoardIndex::default();
        // Each list is kept sorted, so the order the items are met in doesn't show.
        for (id, item) in board.arena().iter_unordered() {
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

    /// The footprints whose reference designator, the text of their first Reference field, is
    /// `text`, in ID order.
    pub fn footprints_with_reference(&self, board: &Board, text: &str) -> Vec<ItemId> {
        let fields = self.references.get(text).map_or(&[][..], Vec::as_slice);
        let mut footprints: Vec<ItemId> = fields
            .iter()
            .filter_map(|field| self.listed_by(field).first().copied())
            .filter(|fp| match board.item(fp) {
                Some(BoardItem::Footprint(fp)) => reference(board, fp) == text,
                _ => false,
            })
            .collect();
        footprints.sort();
        footprints.dedup();
        footprints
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
            BoardItem::Field(f) if f.id == FieldId::Reference => {
                edit_by(&mut self.references, &f.text.text.text, *id, add);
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

/// The text of a footprint's first Reference field, or `""` when it has none.
fn reference<'b>(board: &'b Board, fp: &crate::Footprint) -> &'b str {
    fp.fields
        .iter()
        .find_map(|f| match board.item(f) {
            Some(BoardItem::Field(field)) if field.id == FieldId::Reference => {
                Some(field.text.text.text.as_str())
            }
            _ => None,
        })
        .unwrap_or("")
}

/// Lists keyed by a UUID, each in order.
type Lists<V> = HashMap<Kiid, Vec<V>>;

fn slice<'a, V>(map: &'a Lists<V>, key: &Kiid) -> &'a [V] {
    map.get(key).map_or(&[], Vec::as_slice)
}

/// Adds `value` to the list under `key`, in order, or with `add` false takes one out.
fn edit<V: Ord + Copy>(map: &mut Lists<V>, key: Kiid, value: V, add: bool) {
    edit_by(map, &key, value, add);
}

/// [`edit`] for any key, borrowed so that a lookup that finds the key copies nothing.
fn edit_by<K, Q, V>(map: &mut HashMap<K, Vec<V>>, key: &Q, value: V, add: bool)
where
    K: Hash + Eq + std::borrow::Borrow<Q>,
    Q: Hash + Eq + ToOwned<Owned = K> + ?Sized,
    V: Ord + Copy,
{
    if add {
        if !map.contains_key(key) {
            map.insert(key.to_owned(), Vec::new());
        }
        let Some(list) = map.get_mut(key) else {
            return;
        };
        let at = list.partition_point(|v| *v <= value);
        list.insert(at, value);
        return;
    }
    let Some(list) = map.get_mut(key) else {
        return;
    };
    if let Ok(at) = list.binary_search(&value) {
        list.remove(at);
    }
    if list.is_empty() {
        map.remove(key);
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

    /// Records that `old` under `id` was just replaced by `new`. When the two have the same
    /// links, as a footprint moved or turned does, its thousands of children aren't unlisted
    /// and listed again.
    pub(crate) fn replaced(&mut self, id: &ItemId, old: &BoardItem, new: &BoardItem) {
        let Some(index) = self.0.get_mut() else {
            return;
        };
        if same_links(old, new) {
            return;
        }
        if same_links_but_owned(old, new) {
            // A footprint that gained or lost children: only those are listed or unlisted.
            let mut gone = Board::referenced_ids(old);
            let mut came = Board::referenced_ids(new);
            gone.sort_unstable();
            came.sort_unstable();
            let (gone, came) = (without(&gone, &came), without(&came, &gone));
            for owned in gone {
                edit(&mut index.listed_by, owned, *id, false);
            }
            for owned in came {
                edit(&mut index.listed_by, owned, *id, true);
            }
        } else {
            index.unlink(id, old);
            index.link(id, new);
        }
    }

    /// Drops the indices, to be built again when next asked for.
    pub(crate) fn forget(&mut self) {
        self.0.take();
    }
}

/// Sorted `a` with one of its IDs taken out for each in sorted `b`: what `a` has more of.
fn without(a: &[ItemId], b: &[ItemId]) -> Vec<ItemId> {
    let mut out = Vec::new();
    let mut j = 0;
    for id in a {
        while j < b.len() && b[j] < *id {
            j += 1;
        }
        if j < b.len() && b[j] == *id {
            j += 1;
        } else {
            out.push(*id);
        }
    }
    out
}

/// Whether two states of an item have the links [`BoardIndex::each_link`] records alike but
/// for what they own (`Board::referenced_ids`).
fn same_links_but_owned(a: &BoardItem, b: &BoardItem) -> bool {
    fn reference(item: &BoardItem) -> Option<&str> {
        match item {
            BoardItem::Field(f) if f.id == FieldId::Reference => Some(&f.text.text.text),
            _ => None,
        }
    }
    std::mem::discriminant(a) == std::mem::discriminant(b)
        && a.file_uuid() == b.file_uuid()
        && reference(a) == reference(b)
        && Board::member_uuids(a) == Board::member_uuids(b)
        && Board::raw_uuids(a) == Board::raw_uuids(b)
}

/// Whether two states of an item have the links [`BoardIndex::each_link`] records alike.
fn same_links(a: &BoardItem, b: &BoardItem) -> bool {
    same_links_but_owned(a, b) && Board::referenced_ids(a) == Board::referenced_ids(b)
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

#[cfg(test)]
mod tests {
    use crate::pcb_field::{Field, FieldId};
    use crate::pcb_text::Text;
    use crate::{Board, BoardItem, Footprint, Header, ItemId, Kiid, Track};

    fn id(n: u8) -> ItemId {
        let mut b = [0; 16];
        b[15] = n;
        Kiid::from_bytes(b)
    }

    fn reference(text: &str) -> BoardItem {
        let mut field = Text::default();
        field.text.text = text.to_string();
        BoardItem::Field(Box::new(Field {
            text: field,
            id: FieldId::Reference,
            name: String::new(),
            ordinal: 0,
        }))
    }

    /// Footprints 1 ("U1", field 2) and 3 ("U2", field 4), and track 5.
    fn board() -> Board {
        let mut board = Board::new(Header {
            version: 20261031,
            generator: "pcbnew".into(),
            generator_version: None,
        });
        for (fp, field, text) in [(1, 2, "U1"), (3, 4, "U2")] {
            let footprint = Footprint {
                fields: vec![id(field)],
                ..Footprint::default()
            };
            board
                .add_item(id(fp), BoardItem::Footprint(Box::new(footprint)))
                .unwrap();
            board.add_owned_item(id(field), reference(text)).unwrap();
        }
        let track = Track {
            uuid: Some(id(5)),
            ..Track::default()
        };
        board.add_item(id(5), BoardItem::Track(track)).unwrap();
        board
    }

    #[test]
    fn a_renamed_reference_is_found_by_its_new_name() {
        let mut board = board();
        assert_eq!(
            board.index().footprints_with_reference(&board, "U1"),
            [id(1)]
        );
        board.replace_item(&id(2), reference("U7"));
        let index = board.index();
        assert_eq!(index.footprints_with_reference(&board, "U7"), [id(1)]);
        assert!(index.footprints_with_reference(&board, "U1").is_empty());
        assert!(board.check_indices());
    }

    #[test]
    fn footprints_sharing_a_reference_come_in_id_order() {
        let mut board = board();
        board.replace_item(&id(4), reference("U1"));
        assert_eq!(
            board.index().footprints_with_reference(&board, "U1"),
            [id(1), id(3)]
        );
    }

    #[test]
    fn replacing_an_item_with_its_links_unchanged_keeps_the_index_true() {
        let mut board = board();
        board.index();
        let mut moved = board.item(&id(1)).cloned().unwrap();
        if let BoardItem::Footprint(fp) = &mut moved {
            fp.locked = !fp.locked;
        }
        board.replace_item(&id(1), moved);
        assert!(board.check_indices());
        assert_eq!(board.index().listed_by(&id(2)), [id(1)]);
    }

    #[test]
    fn replacing_a_footprint_that_lost_and_gained_children_keeps_the_index_true() {
        let mut board = board();
        board.index();
        let mut changed = board.item(&id(1)).cloned().unwrap();
        if let BoardItem::Footprint(fp) = &mut changed {
            let field = fp.fields.remove(0);
            fp.drawings.push(field);
            fp.pads.push(id(5));
        }
        board.replace_item(&id(1), changed);
        assert!(board.check_indices());
        assert_eq!(board.index().listed_by(&id(5)), [id(1)]);
        let before = board.item(&id(1)).cloned().unwrap();
        if let BoardItem::Footprint(mut fp) = before {
            fp.pads.clear();
            fp.drawings.clear();
            board.replace_item(&id(1), BoardItem::Footprint(fp));
        }
        assert!(board.check_indices());
        assert!(board.index().listed_by(&id(5)).is_empty());
        assert!(board.index().listed_by(&id(2)).is_empty());
    }

    #[test]
    fn edit_item_keeps_the_index_true() {
        let mut board = board();
        board.index();
        let changed = board.edit_item(&id(5), |item| item.set_file_uuid(Some(id(9))));
        assert_eq!(changed, Some(()));
        assert!(board.check_indices());
        assert_eq!(board.index().with_file_uuid(&id(9)), [id(5)]);
        assert!(board.index().with_file_uuid(&id(5)).is_empty());
        assert_eq!(board.edit_item(&id(99), |_| ()), None);
    }

    #[test]
    fn edit_item_on_a_footprint_keeps_the_index_built() {
        let mut board = board();
        board.index();
        board.edit_item(&id(1), |item| {
            if let BoardItem::Footprint(fp) = item {
                fp.fields.clear();
            }
        });
        assert!(board.index.0.get().is_some());
        assert!(board.index().listed_by(&id(2)).is_empty());
        assert!(board.check_indices());
    }
}
