// Ported from KiCad: pcbnew/board.h @ 97647cd
// Deliberate differences: KiCad's BOARD sorts its items into typed containers (footprints, drawings, tracks, zones and so on) and rebuilds the file order when it writes. This Board keeps its top-level children in one list in file order, each one a typed item in the arena or a raw node not typed yet; the writer applies KiCad's ordering. The board-level settings (general, paper, title block, layers, setup, properties, variants and nets) are fields of the board, not children, because KiCad writes them from the BOARD object rather than from items.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::collections::BTreeMap;
use std::fmt;

use lf_sexpr::Node;

use crate::board_index::{IndexCell, holds_links};
use crate::net_settings::{CompiledNetSettings, NetSettings};
use crate::{
    Arena, BoardDesignSettings, BoardItem, EmbeddedFile, ItemId, LayerTable, NetInfo, PageInfo,
    TitleBlock,
};

/// The `kicad_pcb` header: the fields KiCad reads in `parseHeader` and the `generator` pair.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    /// `(version N)` as read: `BOARD::GetFileFormatVersionAtLoad`. A file without one reads as
    /// 20201115, as in KiCad.
    pub version: u32,
    /// `(generator ...)`, or the legacy `(host ...)`: `BOARD::GetGenerator`.
    pub generator: String,
    /// `(generator_version ...)`, when the file has one.
    pub generator_version: Option<String>,
}

/// `BOARD::GetVariantNames` and `GetVariantDescription` for one variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Variant {
    pub name: String,
    /// Empty when the variant has no description.
    pub description: String,
}

/// One top-level child of the board, in file order.
#[derive(Debug, Clone, PartialEq)]
pub enum BoardChild {
    /// A typed item, stored in the board's arena.
    Item(ItemId),
    /// A node whose family isn't typed yet, kept exactly as read.
    Raw(Node),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BoardError {
    /// An item with this ID is already on the board.
    DuplicateId(ItemId),
    /// No item has this ID.
    NoSuchItem(ItemId),
    /// The item with this ID isn't a footprint.
    NotAFootprint(ItemId),
    /// The footprint holds a child of a family not typed yet that it can't carry along: one a
    /// file gives in board coordinates (`dimension` or `image`) when it moves or turns, or one
    /// that would also have to mirror and change sides (`point`, `table` or `barcode`
    /// besides those) when it flips.
    UntypedFootprintChild { footprint: ItemId, kind: String },
    /// Moving or turning the footprint would put it, or one of its children, outside the
    /// coordinate range: a board coordinate is an `i32` of nanometres.
    OutOfRange { footprint: ItemId },
    /// Moving the item would put one of its points outside the coordinate range.
    MoveOutOfRange(ItemId),
    /// The item is a footprint's child, which moves with its footprint, not on its own.
    InFootprint { item: ItemId, footprint: ItemId },
    /// Turning, flipping or mirroring the item would put one of its points outside the
    /// coordinate range.
    TransformOutOfRange(ItemId),
    /// Flipping or mirroring this reference image mirrors its pixels and writes them again as a
    /// PNG, and its data isn't a PNG that can be read (KiCad also reads JPEG, BMP and others).
    ImageUnreadable(ItemId),
}

impl fmt::Display for BoardError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BoardError::DuplicateId(id) => {
                write!(f, "an item with id {id} is already on the board")
            }
            BoardError::NoSuchItem(id) => write!(f, "no item with id {id}"),
            BoardError::NotAFootprint(id) => write!(f, "item {id} is not a footprint"),
            BoardError::OutOfRange { footprint } => write!(
                f,
                "moving footprint {footprint} there would put it or one of its children outside the board's coordinate range"
            ),
            BoardError::MoveOutOfRange(id) => write!(
                f,
                "moving item {id} by that much would put it outside the board's coordinate range"
            ),
            BoardError::InFootprint { item, footprint } => write!(
                f,
                "item {item} belongs to footprint {footprint} and moves with it"
            ),
            BoardError::TransformOutOfRange(id) => write!(
                f,
                "turning or flipping item {id} there would put it outside the board's coordinate range"
            ),
            BoardError::ImageUnreadable(id) => write!(
                f,
                "reference image {id} can't be flipped or mirrored: its data isn't a PNG that can be read"
            ),
            BoardError::UntypedFootprintChild { footprint, kind } => write!(
                f,
                "footprint {footprint} holds a `{kind}`, which can't move or flip with it yet"
            ),
        }
    }
}

impl std::error::Error for BoardError {}

/// What Board Setup changes on the board: its layers, its design settings (the general
/// thickness among them) and its properties, which KiCad copies from the project's text
/// variables when the dialog closes (`BOARD::SynchronizeProperties`). The title block and the
/// page stay out.
#[derive(Debug, Clone, PartialEq)]
pub struct BoardSetup {
    pub layers: LayerTable,
    pub design_settings: BoardDesignSettings,
    pub properties: BTreeMap<String, String>,
}

/// The board's own `EMBEDDED_FILES`, which Board Setup's Embedded Files page changes. Kept
/// apart from [`BoardSetup`], as its data is large and a change to any other page leaves it.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BoardEmbedded {
    /// `Board::embedded_fonts`.
    pub fonts: bool,
    /// `Board::embedded_files`.
    pub files: BTreeMap<String, EmbeddedFile>,
}

/// A board: its header, its top-level children in order, and the arena of typed items.
///
/// Typed items appear in `children` as [`BoardChild::Item`]. Items owned by another item, such
/// as a footprint's pads, live in the arena too but are listed by their owner, not here.
#[derive(Debug, Clone, PartialEq)]
pub struct Board {
    pub header: Header,
    /// `(general (legacy_teardrops ...))`: `BOARD::LegacyTeardrops`.
    pub legacy_teardrops: bool,
    /// `(paper ...)`: `BOARD::GetPageSettings`.
    pub page: PageInfo,
    /// `(title_block ...)`: `BOARD::GetTitleBlock`.
    pub title_block: TitleBlock,
    /// `(layers ...)`.
    pub layers: LayerTable,
    /// `(setup ...)` and `(general (thickness ...))`: `BOARD::GetDesignSettings`.
    pub design_settings: BoardDesignSettings,
    /// `(property "name" "value")`: `BOARD::GetProperties`, ordered by name.
    pub properties: BTreeMap<String, String>,
    /// `(variants ...)`: `BOARD::GetVariantNames`, in file order.
    pub variants: Vec<Variant>,
    /// The nets, in the order KiCad would number them.
    pub nets: Vec<NetInfo>,
    /// `(embedded_fonts yes|no)`: `EMBEDDED_FILES::GetAreFontsEmbedded` of the board.
    pub embedded_fonts: bool,
    /// `(embedded_files ...)`: the board's own files by name, as `EMBEDDED_FILES` keeps them.
    pub embedded_files: BTreeMap<String, EmbeddedFile>,
    pub children: Vec<BoardChild>,
    items: Arena,
    /// Who owns and who names each item: see [`Board::index`].
    pub(crate) index: IndexCell,
    /// The project's net settings: see [`Board::project_net_settings`].
    project_nets: ProjectNets,
}

/// The net settings of the project a board is loaded with (`BOARD::GetProject`'s
/// `NET_SETTINGS`). They belong to the project, not the board file, so they take no part in
/// comparing boards.
#[derive(Clone, Default)]
struct ProjectNets(Option<std::sync::Arc<CompiledNetSettings>>);

impl PartialEq for ProjectNets {
    fn eq(&self, _: &ProjectNets) -> bool {
        true
    }
}

impl std::fmt::Debug for ProjectNets {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProjectNets")
            .field("set", &self.0.is_some())
            .finish()
    }
}

impl Board {
    pub fn new(header: Header) -> Board {
        Board {
            header,
            legacy_teardrops: false,
            page: PageInfo::default(),
            title_block: TitleBlock::default(),
            layers: LayerTable::default(),
            design_settings: BoardDesignSettings::default(),
            properties: BTreeMap::new(),
            variants: Vec::new(),
            nets: Vec::new(),
            embedded_fonts: false,
            embedded_files: BTreeMap::new(),
            children: Vec::new(),
            items: Arena::new(),
            index: IndexCell::default(),
            project_nets: ProjectNets::default(),
        }
    }

    /// Gives the board its project's net settings, which say the class of each net (and so
    /// the drill of a via that has none of its own).
    pub fn set_project_net_settings(&mut self, settings: NetSettings) {
        self.project_nets = ProjectNets(Some(std::sync::Arc::new(CompiledNetSettings::new(
            settings,
        ))));
    }

    /// Takes back the net settings [`Board::set_project_net_settings`] gave, so the board reads
    /// its nets' classes from its own (legacy) classes again.
    pub fn clear_project_net_settings(&mut self) {
        self.project_nets = ProjectNets(None);
    }

    /// The net settings [`Board::set_project_net_settings`] gave, if any.
    pub fn project_net_settings(&self) -> Option<&CompiledNetSettings> {
        self.project_nets.0.as_deref()
    }

    /// The part of the board Board Setup changes.
    pub fn setup(&self) -> BoardSetup {
        BoardSetup {
            layers: self.layers.clone(),
            design_settings: self.design_settings.clone(),
            properties: self.properties.clone(),
        }
    }

    /// Replaces the part of the board Board Setup changes.
    pub fn set_setup(&mut self, setup: BoardSetup) {
        let BoardSetup {
            layers,
            design_settings,
            properties,
        } = setup;
        self.layers = layers;
        self.design_settings = design_settings;
        self.properties = properties;
    }

    /// The board's embedded files and whether it embeds its fonts.
    pub fn embedded(&self) -> BoardEmbedded {
        BoardEmbedded {
            fonts: self.embedded_fonts,
            files: self.embedded_files.clone(),
        }
    }

    /// Replaces the board's embedded files and whether it embeds its fonts.
    pub fn set_embedded(&mut self, embedded: BoardEmbedded) {
        let BoardEmbedded { fonts, files } = embedded;
        self.embedded_fonts = fonts;
        self.embedded_files = files;
    }

    /// `BOARD::FindNet( name )`: the index in `nets`. The unconnected net, whose name is empty,
    /// isn't in the list.
    pub fn find_net(&self, name: &str) -> Option<usize> {
        self.nets.iter().position(|n| n.name == name)
    }

    /// `BOARD::FindOrAddNet`: the index of the net with this name, adding it when new. An
    /// empty name is the unconnected net and gives `None`.
    pub fn find_or_add_net(&mut self, name: &str) -> Option<usize> {
        if name.is_empty() {
            return None;
        }
        if let Some(i) = self.find_net(name) {
            return Some(i);
        }
        self.nets.push(NetInfo::new(name));
        Some(self.nets.len() - 1)
    }

    pub fn item(&self, id: &ItemId) -> Option<&BoardItem> {
        self.items.get(id)
    }

    /// The item under an ID, for editing in place, for an edit that leaves its links and its
    /// file UUID unchanged.
    ///
    /// Taking a footprint, group, generator or constraint here drops the indices
    /// ([`Board::index`]), to be built again when next asked for. Change links, a file UUID or
    /// a Reference field's text with [`Board::edit_item`] or [`Board::replace_item`], which the
    /// indices see.
    pub fn item_mut(&mut self, id: &ItemId) -> Option<&mut BoardItem> {
        let item = self.items.get_mut(id)?;
        if holds_links(item) {
            self.index.forget();
        }
        Some(item)
    }

    /// Edits the item under an ID in place with `f`, keeping the indices true whatever `f`
    /// changes, and gives what `f` returns. Gives `None`, and calls nothing, when no item has
    /// that ID.
    pub fn edit_item<R>(&mut self, id: &ItemId, f: impl FnOnce(&mut BoardItem) -> R) -> Option<R> {
        let item = self.items.get_mut(id)?;
        self.index.removed(id, item);
        let result = f(item);
        self.index.added(id, item);
        Some(result)
    }

    /// Swaps the item under an existing ID and returns the old one. Gives `None`, and changes
    /// nothing, when no item has that ID.
    pub fn replace_item(&mut self, id: &ItemId, item: BoardItem) -> Option<BoardItem> {
        let old = self.items.replace(id, item)?;
        if let Some(new) = self.items.get(id) {
            self.index.replaced(id, &old, new);
        }
        Some(old)
    }

    /// Adds a top-level item: it goes into the arena and onto the end of `children`.
    pub fn add_item(&mut self, id: ItemId, item: BoardItem) -> Result<(), BoardError> {
        self.add_owned_item(id, item)?;
        self.children.push(BoardChild::Item(id));
        Ok(())
    }

    /// Adds an item that another item owns and lists by ID (a footprint's pads, for one). It
    /// goes into the arena only.
    pub fn add_owned_item(&mut self, id: ItemId, item: BoardItem) -> Result<(), BoardError> {
        self.items
            .insert(id, item)
            .map_err(|_| BoardError::DuplicateId(id))?;
        if let Some(item) = self.items.get(&id) {
            self.index.added(&id, item);
        }
        Ok(())
    }

    /// Removes an item from the arena and, if it is a top-level child, from `children`. The
    /// owner of an owned item must drop its own reference.
    pub fn remove_item(&mut self, id: &ItemId) -> Option<BoardItem> {
        let item = self.remove_owned_item(id)?;
        self.children
            .retain(|c| !matches!(c, BoardChild::Item(i) if i == id));
        Some(item)
    }

    /// Removes an item from the arena only, leaving `children` as it is: for an owned item, or
    /// for a caller that fixes `children` itself.
    pub fn remove_owned_item(&mut self, id: &ItemId) -> Option<BoardItem> {
        let item = self.items.remove(id)?;
        self.index.removed(id, &item);
        Some(item)
    }

    /// Removes several items as [`Board::remove_item`] does. For more than a few, `children`
    /// is passed over once rather than searched for each. IDs no item has are skipped.
    pub fn remove_items(&mut self, ids: &[ItemId]) {
        /// Up to this many, searching for each costs less than looking every child up in a set.
        const FEW: usize = 8;
        let mut gone = std::collections::HashSet::with_capacity(ids.len());
        for id in ids {
            if self.remove_owned_item(id).is_some() {
                gone.insert(*id);
            }
        }
        if gone.len() <= FEW {
            for id in &gone {
                if let Some(at) = self.child_position(id) {
                    self.children.remove(at);
                }
            }
        } else {
            self.children
                .retain(|c| !matches!(c, BoardChild::Item(i) if gone.contains(i)));
        }
    }

    /// The arena keys an item owns and lists by ID: a footprint's fields, drawings, pads,
    /// zones, points, groups and constraints. Other items own nothing.
    pub fn referenced_ids(item: &BoardItem) -> Vec<ItemId> {
        match item {
            BoardItem::Footprint(fp) => fp
                .fields
                .iter()
                .chain(&fp.drawings)
                .chain(&fp.pads)
                .chain(&fp.zones)
                .chain(&fp.points)
                .chain(&fp.groups)
                .chain(&fp.constraints)
                .copied()
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The IDs a group, generator or constraint names as members: arena keys for a group or
    /// generator, file UUIDs for a constraint. They refer to items that something else owns, and
    /// may name a raw node (see [`Board::raw_item_owners`]).
    pub fn member_uuids(item: &BoardItem) -> Vec<crate::Kiid> {
        match item {
            BoardItem::Group(g) => g.members.clone(),
            BoardItem::Generator(g) => g.members.clone(),
            BoardItem::Constraint(c) => c.members.iter().map(|m| m.item).collect(),
            _ => Vec::new(),
        }
    }

    /// The footprints, in ID order, without looking at every item.
    pub fn footprints(&self) -> impl Iterator<Item = (&ItemId, &crate::Footprint)> {
        self.items
            .footprint_ids()
            .filter_map(|id| match self.items.get(id) {
                Some(BoardItem::Footprint(fp)) => Some((id, &**fp)),
                _ => None,
            })
    }

    /// The generators, in ID order, without looking at every item.
    pub fn generators(&self) -> impl Iterator<Item = (&ItemId, &crate::Generator)> {
        self.items
            .generator_ids()
            .filter_map(|id| match self.items.get(id) {
                Some(BoardItem::Generator(g)) => Some((id, &**g)),
                _ => None,
            })
    }

    /// The arena, to read in other modules of this crate.
    pub(crate) fn arena(&self) -> &Arena {
        &self.items
    }

    /// The arena, for the item operations in other modules of this crate.
    pub(crate) fn arena_mut(&mut self) -> &mut Arena {
        &mut self.items
    }

    /// Every typed item, top-level or owned, in ID order.
    pub fn items(&self) -> impl Iterator<Item = (&ItemId, &BoardItem)> {
        self.items.iter()
    }

    /// Every typed item, top-level or owned, in no set order: for a walk whose result doesn't
    /// depend on the order. It reads the items where they lie, so on a large board it is much
    /// quicker than [`Board::items`], which looks each one up in ID order.
    pub fn items_unordered(&self) -> impl Iterator<Item = (&ItemId, &BoardItem)> {
        self.items.iter_unordered()
    }

    /// The first ID at or after `id`, stepping with `KIID::Increment`, that no item uses as
    /// its key or as its file UUID, and that no raw node names as its UUID: a key that
    /// matched a UUID in the file would be written for a second item.
    ///
    /// It walks the whole board on every call, so it is built only for tests, here and in
    /// other crates through the `test-support` feature.
    #[cfg(any(test, feature = "test-support"))]
    pub fn free_id(&self, id: ItemId) -> ItemId {
        let mut used: std::collections::HashSet<crate::Kiid> = std::collections::HashSet::new();
        for (_, item) in self.items.iter() {
            used.extend(item.file_uuid());
            used.extend(Board::raw_uuids(item));
        }
        used.extend(self.raw_item_owners().into_keys());
        let mut id = self.items.free_id(id);
        while used.contains(&id) || self.items.get(&id).is_some() {
            id.increment();
        }
        id
    }

    /// Raw nodes anywhere on the board: raw top-level children plus the raw sub-nodes kept
    /// inside typed items. Each raw node counts once, whatever it contains.
    pub fn raw_node_count(&self) -> usize {
        let top = self
            .children
            .iter()
            .filter(|c| matches!(c, BoardChild::Raw(_)))
            .count();
        let inner: usize = self.items.iter().map(|(_, i)| i.raw_node_count()).sum();
        top + inner
    }

    /// The head of every raw node counted by [`Board::raw_node_count`], top-level ones in file
    /// order, then those inside items. A raw node that isn't a list reads as `(atom)`.
    pub fn raw_node_heads(&self) -> Vec<String> {
        let mut heads: Vec<String> = self
            .children
            .iter()
            .filter_map(|c| match c {
                BoardChild::Raw(n) => Some(crate::footprint::raw_head(n)),
                BoardChild::Item(_) => None,
            })
            .collect();
        for (_, item) in self.items.iter() {
            heads.extend(item.raw_node_heads());
        }
        heads
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Kiid;

    fn header() -> Header {
        Header {
            version: 20261031,
            generator: "pcbnew".into(),
            generator_version: Some("10.99".into()),
        }
    }

    fn id(n: u8) -> Kiid {
        let mut b = [0; 16];
        b[15] = n;
        Kiid::from_bytes(b)
    }

    #[test]
    fn typed_and_raw_children_keep_their_order() {
        let mut board = Board::new(header());
        board
            .children
            .push(BoardChild::Raw(Node::List(vec![Node::Symbol(
                "general".into(),
            )])));
        board
            .add_item(id(1), BoardItem::Footprint(Box::default()))
            .unwrap();
        board
            .add_owned_item(id(2), BoardItem::Pad(Box::default()))
            .unwrap();
        assert_eq!(board.children.len(), 2);
        assert_eq!(board.children[1], BoardChild::Item(id(1)));
        assert_eq!(board.raw_node_count(), 1);
        assert_eq!(board.raw_node_heads(), vec!["general".to_string()]);
        assert_eq!(board.items().count(), 2);
    }

    #[test]
    fn duplicate_ids_are_refused() {
        let mut board = Board::new(header());
        board
            .add_item(id(1), BoardItem::Pad(Box::default()))
            .unwrap();
        assert_eq!(
            board.add_item(id(1), BoardItem::Pad(Box::default())),
            Err(BoardError::DuplicateId(id(1)))
        );
        assert_eq!(board.children.len(), 1);
        assert_eq!(board.free_id(id(1)), id(2));
    }

    #[test]
    fn free_ids_keep_clear_of_file_uuids() {
        let mut board = Board::new(header());
        // An item keyed 1 whose file UUID is 2: neither is free.
        let mut pad = crate::Pad::default();
        pad.uuid = Some(id(2));
        board
            .add_item(id(1), BoardItem::Pad(Box::new(pad)))
            .unwrap();
        assert_eq!(board.free_id(id(1)), id(3));
        assert_eq!(board.free_id(id(2)), id(3));
    }

    #[test]
    fn replace_only_touches_existing_items() {
        let mut board = Board::new(header());
        assert_eq!(
            board.replace_item(&id(1), BoardItem::Pad(Box::default())),
            None
        );
        assert!(board.item(&id(1)).is_none());
        board
            .add_item(id(1), BoardItem::Footprint(Box::default()))
            .unwrap();
        let old = board.replace_item(&id(1), BoardItem::Pad(Box::default()));
        assert_eq!(old, Some(BoardItem::Footprint(Box::default())));
        assert_eq!(board.item(&id(1)), Some(&BoardItem::Pad(Box::default())));
    }

    #[test]
    fn remove_drops_the_child_too() {
        let mut board = Board::new(header());
        board
            .add_item(id(1), BoardItem::Pad(Box::default()))
            .unwrap();
        assert!(board.remove_item(&id(1)).is_some());
        assert!(board.children.is_empty());
        assert!(board.remove_item(&id(1)).is_none());
    }

    #[test]
    fn remove_items_drops_several_children_in_one_pass() {
        let mut board = Board::new(header());
        for n in 1..=4 {
            board
                .add_item(id(n), BoardItem::Pad(Box::default()))
                .unwrap();
        }
        board.remove_items(&[id(3), id(1), id(9)]);
        assert_eq!(
            board.children,
            vec![BoardChild::Item(id(2)), BoardChild::Item(id(4))]
        );
        assert!(board.item(&id(1)).is_none() && board.item(&id(3)).is_none());
        // Arena only: the child stays listed.
        assert!(board.remove_owned_item(&id(2)).is_some());
        assert_eq!(board.children.len(), 2);
    }
}
