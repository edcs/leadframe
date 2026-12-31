// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (FormatBoardToFormatter, format( const BOARD* ), formatHeader), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.h (SEXPR_BOARD_FILE_VERSION), common/build_version.cpp (GetMajorMinorVersion), pcbnew/board_loader.cpp (BOARD_LOADER::SaveBoard, its RefreshGeneratedTables), pcbnew/board_item.cpp (BOARD_ITEM::IsLocked, for the lock a top-level item is written with), pcbnew/pcb_tablecell.h (PCB_TABLECELL::GetParentGroup) @ 97647cd
// Deliberate differences: the sort is a stable merge sort, because drawings compare with KiCad's tolerant `EDA_SHAPE::Compare`, which isn't a strict weak order, and the standard sort may panic on such a comparator. The board-level sections (general, paper, title block, layers, setup, properties, variants, net chains) are written from the board's own fields, as KiCad writes them from the BOARD object. KiCad rebuilds the file from typed containers, each sorted by its comparator. This writer walks the board's children, raw or typed, and stable-sorts them by the container format( const BOARD* ) writes them from, then by KICAD_T among drawings (the first key of BOARD::cmp_drawings), then by layer, the item's own comparison and its UUID for the drawings that are typed. Tracks, arcs and vias are ordered by `PCB_TRACK::cmp_tracks` (net name, layer, type, UUID), and zones by `ZONE::cmp_zones` (ending on the UUID); KiCad's last tiebreak, the pointer, is the stable sort. The later keys of the other comparators come with their families. A child the writer can't place stays behind the one before it. Writing refuses a board older than the current format that still holds raw nodes, because raw text can't be upgraded. `save_board` rebuilds stale generated tables in a copy of the board it writes, where `SaveBoard` rebuilds them in the board itself: the board a save is given is the one its clients and its undo history hold, and an edit rebuilds them there anyway. Text for a replica (`write_board_transport`) isn't sorted: the children follow the header in the board's order, and each item carries its own lock where a file writes a locked group's members locked. A footprint's children are written with their own locks, whatever a group inside the footprint says. `FootprintTexts` keeps the text of footprints' children between writes of a change set, which KiCad has no need of; its text is the same as a whole write.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Writing a [`Board`] as a `.kicad_pcb` file.

use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt;

use std::cmp::Ordering;

use lf_board::{Board, BoardChild, BoardItem, ItemId, KicadT, LayerTable, PcbLayerId, cmp_points};
use lf_geom::TransformTrs;
use lf_sexpr::Node;

use crate::format::embedded_files::{format_board_embedded, format_own_embedded};
use crate::format::format_item;
use crate::format::header::{format_header, format_net_chains, format_transport_net_classes};
use crate::format::zone::compare_zones;
use crate::raw::raw_sort_key;

/// `SEXPR_BOARD_FILE_VERSION` at the pin: the version every written file carries.
pub const SEXPR_BOARD_FILE_VERSION: u32 = 20261217;

/// The first version of KiCad 10.0's final format. Raw nodes from a file at least this new can
/// be written back as they are.
pub const CURRENT_FORMAT_VERSION: u32 = 20260206;

/// The `(generator ...)` KiCad writes for a board.
pub const GENERATOR: &str = "pcbnew";

/// `GetMajorMinorVersion()` of the KiCad build the oracle runs (11.0 rc1), written as
/// `(generator_version ...)`. The vendored source still says 10.99; the oracle's output decides.
pub const GENERATOR_VERSION: &str = "11.0";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriteError {
    /// The board was read from a format older than [`CURRENT_FORMAT_VERSION`] and still holds
    /// raw nodes, which would be written in the old format's terms.
    Lossy { raw_nodes: usize },
    /// A child names an item the arena doesn't hold.
    MissingItem(ItemId),
    /// The item's family isn't typed yet, so it has nothing to write.
    Untyped(KicadT),
    /// The item can't be a top-level child of a board.
    NotTopLevel(KicadT),
    /// A copy for the clipboard can't be moved to its origin.
    Unmovable(String),
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WriteError::Lossy { raw_nodes } => write!(
                f,
                "the board is in an older file format and {raw_nodes} part(s) of it can't be upgraded yet; saving would lose data"
            ),
            WriteError::MissingItem(id) => write!(f, "no item with id {id}"),
            WriteError::Untyped(t) => write!(f, "{t:?} items can't be written yet"),
            WriteError::NotTopLevel(t) => write!(f, "{t:?} can't be a top-level board item"),
            WriteError::Unmovable(why) => write!(f, "the copy can't be moved to its origin: {why}"),
        }
    }
}

impl std::error::Error for WriteError {}

/// The containers `format( const BOARD* )` writes, in the order it writes them. The first seven
/// are `formatHeader`: `formatGeneral` writes general, paper and title block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    General,
    Paper,
    TitleBlock,
    Layers,
    Setup,
    Properties,
    Variants,
    Footprints,
    Drawings,
    Points,
    Tracks,
    Zones,
    Groups,
    Generators,
    Constraints,
    NetChains,
    EmbeddedFonts,
    EmbeddedFiles,
}

type SortKey = (Section, Option<KicadT>);

/// Where a typed item goes.
fn item_sort_key(item: &BoardItem) -> Result<SortKey, WriteError> {
    let t = item.type_();
    match item {
        BoardItem::Footprint(_) => Ok((Section::Footprints, None)),
        BoardItem::Shape(_)
        | BoardItem::Text(_)
        | BoardItem::TextBox(_)
        | BoardItem::Target(_)
        | BoardItem::DrillChart(_)
        | BoardItem::DrillMap(_)
        | BoardItem::Barcode(_)
        | BoardItem::Table(_)
        | BoardItem::Dimension(_)
        | BoardItem::ReferenceImage(_) => Ok((Section::Drawings, Some(t))),
        BoardItem::Point(_) => Ok((Section::Points, None)),
        BoardItem::Group(_) => Ok((Section::Groups, None)),
        BoardItem::Generator(_) => Ok((Section::Generators, None)),
        BoardItem::Constraint(_) => Ok((Section::Constraints, None)),
        BoardItem::Track(_) | BoardItem::Arc(_) | BoardItem::Via(_) => Ok((Section::Tracks, None)),
        BoardItem::Zone(_) => Ok((Section::Zones, None)),
        BoardItem::Pad(_) | BoardItem::Field(_) => Err(WriteError::NotTopLevel(t)),
    }
}

/// The file text `BOARD_LOADER::SaveBoard` writes: [`write_board`] after
/// `RefreshGeneratedTables`, so a generated table says what the board says. Every place that
/// writes a board file for a user goes through this; [`write_board`] alone is the format, as
/// KiCad's plugin is.
pub fn save_board(board: &Board) -> Result<String, WriteError> {
    if !board.has_stale_generated_tables() {
        return write_board(board);
    }
    let mut refreshed = board.clone();
    refreshed.refresh_generated_tables();
    write_board(&refreshed)
}

/// `PCB_IO_KICAD_SEXPR::FormatBoardToFormatter` and `format( const BOARD* )`: the stamped
/// header, then every child in KiCad's order, prettified as `PRETTIFIED_FILE_OUTPUTFORMATTER`
/// does.
pub fn write_board(board: &Board) -> Result<String, WriteError> {
    let raw_nodes = board.raw_node_count();
    if board.header.version < CURRENT_FORMAT_VERSION && raw_nodes > 0 {
        return Err(WriteError::Lossy { raw_nodes });
    }

    // The board-level sections come from the board's own fields, then the children in file
    // order; one stable sort puts everything in the order `format( const BOARD* )` writes it.
    let mut keyed: Vec<Keyed> = Vec::with_capacity(board.children.len() + 8);
    for (section, node) in format_header(board) {
        keyed.push(Keyed {
            key: (section, None),
            node,
            item: None,
            layers: Vec::new(),
        });
    }
    if replica_text() {
        for node in format_transport_net_classes(board) {
            keyed.push(Keyed {
                key: (Section::Setup, None),
                node,
                item: None,
                layers: Vec::new(),
            });
        }
    }
    let mut last = (Section::General, None);
    for child in &board.children {
        let (key, node, item) = match child {
            BoardChild::Raw(node) => (raw_sort_key(node).unwrap_or(last), Some(node.clone()), None),
            BoardChild::Item(id) => {
                let item = lookup(board, id)?;
                (
                    item_sort_key(item)?,
                    format_item(
                        &locked_as_saved(board, as_written(item, id), id),
                        Some(board),
                    )?,
                    Some((item, *id)),
                )
            }
        };
        last = key;
        // An item KiCad writes nothing for is left out.
        if let Some(node) = node {
            let layers = match (&item, key.0) {
                (Some((_, id)), Section::Groups | Section::Generators) => {
                    Board::layer_seq(board.item_layer_set(id))
                }
                _ => Vec::new(),
            };
            keyed.push(Keyed {
                key,
                node,
                item,
                layers,
            });
        }
    }
    if let Some(chains) = format_net_chains(board) {
        keyed.push(Keyed {
            key: (Section::NetChains, None),
            node: chains,
            item: None,
            layers: Vec::new(),
        });
    }
    // Stable, so children that compare equal keep their order. Text for transport isn't sorted:
    // the header comes first and the children follow in the board's order, which the replica's
    // connectivity needs.
    if !replica_text() {
        merge_sort_by(&mut keyed, |a, b| {
            a.key.cmp(&b.key).then_with(|| match (&a.item, &b.item) {
                (Some(x), Some(y)) if a.key.0 == Section::Tracks => compare_tracks(x, y),
                (Some(x), Some(y)) if a.key.0 == Section::Footprints => compare_footprints(x, y),
                (Some(x), Some(y)) if a.key.0 == Section::Zones => compare_zones_of(x, y),
                (Some(x), Some(y)) if a.key.0 == Section::Points => compare_points_of(x, y),
                (Some(x), Some(y))
                    if a.key.0 == Section::Groups || a.key.0 == Section::Generators =>
                {
                    // `BOARD_ITEM::ptr_cmp`: the layers, then the UUID.
                    a.layers
                        .cmp(&b.layers)
                        .then_with(|| file_uuid_or_key(x).cmp(&file_uuid_or_key(y)))
                }
                (Some(x), Some(y)) if a.key.0 == Section::Constraints => {
                    file_uuid_or_key(x).cmp(&file_uuid_or_key(y))
                }
                (Some(x), Some(y)) => compare_drawings(x, y),
                // A raw node has no drawing key to compare, so it stays where the file had it
                // relative to the typed items of its kind.
                (None, Some(_)) | (Some(_), None) => Ordering::Equal,
                (None, None) => Ordering::Equal,
            })
        });
    }

    // `(embedded_fonts yes|no)` is always written, then the board's files and those of its
    // footprints, in the order the footprints are written.
    let footprints: Vec<&BoardItem> = keyed
        .iter()
        .filter(|k| k.key.0 == Section::Footprints)
        .filter_map(|k| k.item.map(|(item, _)| item))
        .collect();
    let (fonts, files) = format_board_embedded(board, &footprints);
    keyed.push(Keyed {
        key: (Section::EmbeddedFonts, None),
        node: fonts,
        item: None,
        layers: Vec::new(),
    });
    if let Some(files) = files {
        keyed.push(Keyed {
            key: (Section::EmbeddedFiles, None),
            node: files,
            item: None,
            layers: Vec::new(),
        });
    }

    let mut list = vec![
        Node::Symbol("kicad_pcb".into()),
        pair(
            "version",
            Node::Number(SEXPR_BOARD_FILE_VERSION.to_string()),
        ),
        pair("generator", Node::Str(GENERATOR.into())),
        pair("generator_version", Node::Str(GENERATOR_VERSION.into())),
    ];
    list.extend(keyed.into_iter().map(|k| k.node));
    Ok(lf_sexpr::to_kicad_text(&Node::List(list)))
}

/// What the text being written is for.
#[derive(Clone, Copy, PartialEq)]
enum Mode {
    /// A file: what KiCad writes.
    Save,
    /// A saved file whose keys are written as UUIDs: see [`write_board_keyed`].
    Keyed,
    /// A replica: see [`write_board_transport`].
    Replica,
}

thread_local! {
    static MODE: std::cell::Cell<Mode> = const { std::cell::Cell::new(Mode::Save) };
}

/// Whether every arena key is written as its item's UUID: see [`write_board_keyed`].
pub(crate) fn transport_ids() -> bool {
    MODE.with(std::cell::Cell::get) != Mode::Save
}

/// Whether the text is for a replica, which reads the board as it is held rather than as a
/// save and load would leave it: see [`write_board_transport`].
pub(crate) fn replica_text() -> bool {
    MODE.with(std::cell::Cell::get) == Mode::Replica
}

/// Sets the mode and puts the old one back when dropped.
struct TransportGuard(Mode);

impl TransportGuard {
    fn on(mode: Mode) -> TransportGuard {
        TransportGuard(MODE.with(|t| t.replace(mode)))
    }
}

impl Drop for TransportGuard {
    fn drop(&mut self) {
        MODE.with(|t| t.set(self.0));
    }
}

/// The item as it is written: itself, or for transport a copy that carries its arena key as
/// its UUID (see [`write_board_transport`]). Only items whose UUID isn't their key are copied,
/// one at a time, so a transport write never copies the board.
pub(crate) fn as_written<'a>(item: &'a BoardItem, key: &ItemId) -> Cow<'a, BoardItem> {
    if transport_ids() && item.file_uuid() != Some(*key) {
        let mut copy = item.clone();
        copy.set_file_uuid(Some(*key));
        Cow::Owned(copy)
    } else {
        Cow::Borrowed(item)
    }
}

/// The item as `format` writes its lock, which it asks `IsLocked()` for: an item in a locked
/// group or generator, at any depth, is written locked (`BOARD_ITEM::IsLocked` asks the parent
/// group, which asks its own). A replica keeps each item's own lock, as the board holds it.
fn locked_as_saved<'a>(board: &Board, item: Cow<'a, BoardItem>, id: &ItemId) -> Cow<'a, BoardItem> {
    if replica_text() || item.own_lock().is_none() || !in_locked_group(board, id) {
        return item;
    }
    let mut item = item.into_owned();
    lock_in_group(&mut item);
    Cow::Owned(item)
}

/// Locks an item as a locked group's member is written: itself, and a table's cells, whose
/// parent group is their table's (`PCB_TABLECELL::GetParentGroup`).
pub(crate) fn lock_in_group(item: &mut BoardItem) {
    item.set_own_lock(true);
    let cells = match item {
        BoardItem::Table(t) => &mut t.cells,
        BoardItem::DrillChart(c) => &mut c.table.cells,
        _ => return,
    };
    for cell in cells {
        cell.text_box.locked = true;
    }
}

/// Whether a group or generator holding `id`, at any depth, is locked.
pub(crate) fn in_locked_group(board: &Board, id: &ItemId) -> bool {
    let index = board.index();
    let mut seen = std::collections::HashSet::new();
    let mut stack: Vec<ItemId> = index.named_by_key(id).to_vec();
    while let Some(parent) = stack.pop() {
        if !seen.insert(parent) {
            continue;
        }
        match board.item(&parent) {
            Some(BoardItem::Group(g)) if g.locked => return true,
            Some(BoardItem::Generator(g)) if g.locked => return true,
            Some(BoardItem::Group(_) | BoardItem::Generator(_)) => {
                stack.extend(index.named_by_key(&parent));
            }
            _ => {}
        }
    }
    false
}

/// [`write_board`] for sending the board to a replica, not for saving it: every item's arena
/// key is written as its `(uuid ...)`, including items the file gave none (their key was made
/// up when the file was read), pads and fields, and teardrop zones, which a saved file leaves
/// the UUID out of. A reader of this text gets the same keys as `board` has. Never use it to
/// save: a saved file must not carry UUIDs KiCad wouldn't write. Nothing is sorted: the items
/// are written in the board's order, a footprint's children and a group's members in theirs,
/// so a reader of the text holds them in the same order.
pub fn write_board_transport(board: &Board) -> Result<String, WriteError> {
    let _guard = TransportGuard::on(Mode::Replica);
    write_board(board)
}

/// The board's header sections (general, paper, title block, layers, setup, properties and
/// variants) as replica text: a `kicad_pcb` with no items, which [`crate::read_board`] reads
/// into a board whose [`Board::setup`] is this board's. For telling a replica of a change to
/// the board's setup without sending the whole board.
pub fn write_board_header_transport(board: &Board) -> String {
    let _guard = TransportGuard::on(Mode::Replica);
    let mut list = vec![
        Node::Symbol("kicad_pcb".into()),
        pair(
            "version",
            Node::Number(SEXPR_BOARD_FILE_VERSION.to_string()),
        ),
        pair("generator", Node::Str(GENERATOR.into())),
        pair("generator_version", Node::Str(GENERATOR_VERSION.into())),
    ];
    let mut setup_at = None;
    for (section, node) in format_header(board) {
        list.push(node);
        if section == Section::Setup {
            setup_at = Some(list.len());
        }
    }
    // A legacy board's own net classes follow the setup, as the board's replica text has them.
    let at = setup_at.unwrap_or(list.len());
    list.splice(at..at, format_transport_net_classes(board));
    lf_sexpr::to_kicad_text(&Node::List(list))
}

/// The board's `embedded_fonts` and its own embedded files as replica text: a `kicad_pcb` with
/// no items, which [`crate::read_board`] reads into a board whose [`Board::embedded`] is this
/// board's. For telling a replica of a change to them.
pub fn write_board_embedded_transport(board: &Board) -> String {
    let mut list = vec![
        Node::Symbol("kicad_pcb".into()),
        pair(
            "version",
            Node::Number(SEXPR_BOARD_FILE_VERSION.to_string()),
        ),
        pair("generator", Node::Str(GENERATOR.into())),
        pair("generator_version", Node::Str(GENERATOR_VERSION.into())),
    ];
    let (fonts, files) = format_own_embedded(board);
    list.push(fonts);
    list.extend(files);
    lf_sexpr::to_kicad_text(&Node::List(list))
}

/// [`write_board`] with every item's arena key written as its `(uuid ...)`, as
/// [`write_board_transport`] does, and otherwise the saved file: sorted, and with what a save
/// changes when read back. For checking what a save would lose: a reader of this text gets
/// the keys the board has now and the board a save and load would give.
pub fn write_board_keyed(board: &Board) -> Result<String, WriteError> {
    let _guard = TransportGuard::on(Mode::Keyed);
    write_board(board)
}

/// [`item_to_sexpr_in`] with the keys written as UUIDs, as [`write_board_transport`] does for
/// the whole board: the text a replica reads with `item_from_sexpr_in`, whose items then get
/// the keys they have here. The item must be a top-level item of `board`.
pub fn item_to_sexpr_transport(board: &Board, id: &ItemId) -> Result<String, WriteError> {
    let item = lookup(board, id)?;
    if matches!(item, BoardItem::Pad(_) | BoardItem::Field(_)) {
        return Err(WriteError::NotTopLevel(item.type_()));
    }
    item_to_sexpr_in_transport(board, id)
}

/// The text of footprints as [`item_to_sexpr_transport`] writes them, kept child by child, so
/// a footprint written again after a change to a few of its children formats only those.
/// The text of a child is kept for the footprint's transform and the board's layers it was
/// written under; when either has changed, every child of that footprint is written again.
/// Anything else that changes a child's text is the keeper's to report: [`FootprintTexts::forget`]
/// each item that changed, joined a footprint or left one, before the footprint is written.
/// The text is the same, byte for byte, as [`item_to_sexpr_transport`] gives.
#[derive(Debug, Clone, Default)]
pub struct FootprintTexts {
    footprints: HashMap<ItemId, KeptFootprint>,
    /// The footprint each kept child's text was written for.
    owners: HashMap<ItemId, ItemId>,
}

#[derive(Debug, Clone)]
struct KeptFootprint {
    transform: TransformTrs,
    layers: LayerTable,
    children: HashMap<ItemId, String>,
}

impl FootprintTexts {
    /// Forgets what is kept for the item `id`: for a footprint, every child's text; for a
    /// child, its own.
    pub fn forget(&mut self, id: &ItemId) {
        if let Some(kept) = self.footprints.remove(id) {
            for child in kept.children.keys() {
                self.owners.remove(child);
            }
        }
        if let Some(owner) = self.owners.remove(id)
            && let Some(kept) = self.footprints.get_mut(&owner)
        {
            kept.children.remove(id);
        }
    }

    /// Forgets everything kept.
    pub fn clear(&mut self) {
        self.footprints.clear();
        self.owners.clear();
    }

    /// [`item_to_sexpr_transport`] of the item `id`, with a footprint's children's text taken
    /// from what is kept, and kept for next time.
    pub fn transport(&mut self, board: &Board, id: &ItemId) -> Result<String, WriteError> {
        let item = lookup(board, id)?;
        let BoardItem::Footprint(_) = item else {
            return item_to_sexpr_transport(board, id);
        };
        let _guard = TransportGuard::on(Mode::Replica);
        let shown = as_written(item, id);
        let BoardItem::Footprint(fp) = &*shown else {
            return item_to_sexpr_transport(board, id);
        };
        let kept = self.footprints.entry(*id).or_insert_with(|| KeptFootprint {
            transform: fp.transform,
            layers: board.layers.clone(),
            children: HashMap::new(),
        });
        if kept.transform != fp.transform || kept.layers != board.layers {
            for child in kept.children.keys() {
                self.owners.remove(child);
            }
            kept.children.clear();
            kept.transform = fp.transform;
            kept.layers = board.layers.clone();
        }
        let mut added = Vec::new();
        let text = crate::format::footprint::footprint_replica_text(
            fp,
            board,
            &mut kept.children,
            &mut added,
        )?;
        for child in added {
            self.owners.insert(child, *id);
        }
        Ok(text)
    }
}

/// [`item_to_sexpr_in`] with the keys written as UUIDs, for any item, top-level or owned: a
/// footprint as [`item_to_sexpr_transport`] gives it, a pad or a field on its own, as the
/// clipboard has it, carrying its key. An item KiCad writes nothing for gives an empty string.
pub fn item_to_sexpr_in_transport(board: &Board, id: &ItemId) -> Result<String, WriteError> {
    let _guard = TransportGuard::on(Mode::Replica);
    item_to_sexpr_in(board, id)
}

/// [`item_to_sexpr_in`] with the keys written as UUIDs, as [`write_board_keyed`] does for the
/// whole board: the item as the saved file has it, under the keys the board has now.
pub fn item_to_sexpr_in_keyed(board: &Board, id: &ItemId) -> Result<String, WriteError> {
    let _guard = TransportGuard::on(Mode::Keyed);
    item_to_sexpr_in(board, id)
}

/// `PCB_IO_KICAD_SEXPR::Format` for one item, as KiCad puts it on the clipboard: the item's
/// text, prettified.
pub fn item_to_sexpr(item: &BoardItem) -> Result<String, WriteError> {
    format_item(item, None).map(|node| {
        node.map(|n| lf_sexpr::to_kicad_text(&n))
            .unwrap_or_default()
    })
}

/// `PCB_IO_KICAD_SEXPR::Format` for the item `id` of `board`, written as the board file writes
/// it: a footprint carries its fields, pads and other children, and layer names and layer sets
/// follow the board's layers and copper layer count. [`item_to_sexpr`] has no board to look
/// these up in.
///
/// An item KiCad writes nothing for (an empty group) gives an empty string.
pub fn item_to_sexpr_in(board: &Board, id: &ItemId) -> Result<String, WriteError> {
    let item = lookup(board, id)?;
    format_item(&as_written(item, id), Some(board)).map(|node| {
        node.map(|n| lf_sexpr::to_kicad_text(&n))
            .unwrap_or_default()
    })
}

/// A child with the key `format( const BOARD* )` sorts it by, and the typed item behind it.
struct Keyed<'a> {
    key: SortKey,
    node: Node,
    item: Option<(&'a BoardItem, ItemId)>,
    /// `GetLayerSet().Seq()`, which `BOARD_ITEM::ptr_cmp` compares for groups and generators.
    layers: Vec<PcbLayerId>,
}

/// `BOARD::cmp_drawings` after the type: the layer, the item's own comparison, then the UUID.
/// Items of other kinds, which share a key only when they are raw, compare equal.
fn compare_drawings(a: &(&BoardItem, ItemId), b: &(&BoardItem, ItemId)) -> Ordering {
    let layer_of = |item: &BoardItem| match item {
        BoardItem::Shape(s) => Some(s.layer),
        BoardItem::Text(t) => Some(t.layer),
        BoardItem::TextBox(t) => Some(t.shape.layer),
        BoardItem::Target(t) => Some(t.layer),
        BoardItem::DrillChart(c) => Some(c.table.layer),
        BoardItem::DrillMap(m) => Some(m.layer),
        BoardItem::Barcode(b) => Some(b.layer),
        BoardItem::Table(t) => Some(t.layer),
        BoardItem::Dimension(d) => Some(d.text.layer),
        BoardItem::ReferenceImage(i) => Some(i.layer),
        _ => None,
    };
    let own = match (a.0, b.0) {
        (BoardItem::Shape(x), BoardItem::Shape(y)) => x.compare(y),
        (BoardItem::Text(x), BoardItem::Text(y)) => x.compare(y),
        (BoardItem::TextBox(x), BoardItem::TextBox(y)) => x.compare(y),
        // A target has no comparison of its own: the UUID decides.
        (BoardItem::Target(_), BoardItem::Target(_)) => Ordering::Equal,
        // A drill chart is a table: `BaseType` gives `PCB_TABLE_T`.
        (BoardItem::DrillChart(x), BoardItem::DrillChart(y)) => x.table.compare(&y.table),
        (BoardItem::DrillMap(_), BoardItem::DrillMap(_)) => Ordering::Equal,
        (BoardItem::Barcode(x), BoardItem::Barcode(y)) => x.compare(y, None, None),
        (BoardItem::Table(x), BoardItem::Table(y)) => x.compare(y),
        (BoardItem::Dimension(x), BoardItem::Dimension(y)) => x.compare(y),
        (BoardItem::ReferenceImage(_), BoardItem::ReferenceImage(_)) => Ordering::Equal,
        _ => return Ordering::Equal,
    };
    let uuid_of = |item: &BoardItem, id: ItemId| match item {
        BoardItem::Shape(s) => s.uuid.unwrap_or(id),
        BoardItem::Text(t) => t.uuid.unwrap_or(id),
        BoardItem::TextBox(t) => t.uuid.unwrap_or(id),
        BoardItem::Target(t) => t.uuid.unwrap_or(id),
        BoardItem::DrillChart(c) => c.table.uuid.unwrap_or(id),
        BoardItem::DrillMap(m) => m.uuid.unwrap_or(id),
        BoardItem::Barcode(b) => b.uuid.unwrap_or(id),
        BoardItem::Table(t) => t.uuid.unwrap_or(id),
        BoardItem::Dimension(d) => d.text.uuid.unwrap_or(id),
        BoardItem::ReferenceImage(i) => i.uuid.unwrap_or(id),
        _ => id,
    };
    layer_of(a.0)
        .cmp(&layer_of(b.0))
        .then(own)
        .then_with(|| uuid_of(a.0, a.1).cmp(&uuid_of(b.0, b.1)))
}

/// `BOARD_ITEM::ptr_cmp` for footprints: the layer set (a front footprint before a back one),
/// then the UUID. KiCad ends on the pointer, which the stable sort stands in for.
fn compare_footprints(a: &(&BoardItem, ItemId), b: &(&BoardItem, ItemId)) -> Ordering {
    fn parts(item: &BoardItem, id: ItemId) -> Option<(PcbLayerId, ItemId)> {
        match item {
            BoardItem::Footprint(fp) => Some((fp.layer, fp.uuid.unwrap_or(id))),
            _ => None,
        }
    }
    match (parts(a.0, a.1), parts(b.0, b.1)) {
        (Some(x), Some(y)) => x.cmp(&y),
        _ => Ordering::Equal,
    }
}

/// The UUID the file gave an item, or its arena key when it gave none.
fn file_uuid_or_key(item: &(&BoardItem, ItemId)) -> ItemId {
    item.0.file_uuid().unwrap_or(item.1)
}

/// `PCB_POINT::cmp_points` for the board's points.
fn compare_points_of(a: &(&BoardItem, ItemId), b: &(&BoardItem, ItemId)) -> Ordering {
    match (a.0, b.0) {
        (BoardItem::Point(x), BoardItem::Point(y)) => cmp_points((x, a.1, None), (y, b.1, None)),
        _ => Ordering::Equal,
    }
}

/// `ZONE::cmp_zones` for the board's zones.
fn compare_zones_of(a: &(&BoardItem, ItemId), b: &(&BoardItem, ItemId)) -> Ordering {
    match (a.0, b.0) {
        (BoardItem::Zone(x), BoardItem::Zone(y)) => compare_zones((x, a.1), (y, b.1)),
        _ => Ordering::Equal,
    }
}

/// `PCB_TRACK::cmp_tracks`: the net's name, the layer, the type, then the UUID. KiCad ends on the
/// pointer, which the stable sort stands in for. A via's layer is its start layer.
fn compare_tracks(a: &(&BoardItem, ItemId), b: &(&BoardItem, ItemId)) -> Ordering {
    fn parts(item: &BoardItem, id: ItemId) -> Option<(&str, PcbLayerId, KicadT, ItemId)> {
        let (net, layer, uuid) = match item {
            BoardItem::Track(t) => (&t.net, t.layer, t.uuid),
            BoardItem::Arc(a) => (&a.track.net, a.track.layer, a.track.uuid),
            BoardItem::Via(v) => (&v.net, v.layer(), v.uuid),
            _ => return None,
        };
        Some((
            net.as_deref().unwrap_or(""),
            layer,
            item.type_(),
            uuid.unwrap_or(id),
        ))
    }
    match (parts(a.0, a.1), parts(b.0, b.1)) {
        (Some(x), Some(y)) => x.cmp(&y),
        _ => Ordering::Equal,
    }
}

/// A stable merge sort. It never panics, whatever the comparator does.
fn merge_sort_by<T>(items: &mut Vec<T>, cmp: impl Fn(&T, &T) -> Ordering) {
    fn sort<T>(items: Vec<T>, cmp: &impl Fn(&T, &T) -> Ordering) -> Vec<T> {
        if items.len() <= 1 {
            return items;
        }
        let mut left = items;
        let right = left.split_off(left.len() / 2);
        let (left, right) = (sort(left, cmp), sort(right, cmp));
        let mut out = Vec::with_capacity(left.len() + right.len());
        let (mut l, mut r) = (left.into_iter().peekable(), right.into_iter().peekable());
        while let (Some(a), Some(b)) = (l.peek(), r.peek()) {
            // The left item goes first unless the right one is strictly smaller.
            if cmp(b, a) == Ordering::Less {
                out.extend(r.next());
            } else {
                out.extend(l.next());
            }
        }
        out.extend(l);
        out.extend(r);
        out
    }
    *items = sort(std::mem::take(items), &cmp);
}

fn lookup<'a>(board: &'a Board, id: &ItemId) -> Result<&'a BoardItem, WriteError> {
    board.item(id).ok_or(WriteError::MissingItem(*id))
}

fn pair(head: &str, value: Node) -> Node {
    Node::List(vec![Node::Symbol(head.into()), value])
}
