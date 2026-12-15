// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (FormatBoardToFormatter, format( const BOARD* ), formatHeader), pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.h (SEXPR_BOARD_FILE_VERSION), common/build_version.cpp (GetMajorMinorVersion) @ 2608f6001b
// Deliberate differences: the board-level sections (general, paper, title block, layers, setup, properties, variants, net chains) are written from the board's own fields, as KiCad writes them from the BOARD object. KiCad rebuilds the file from typed containers, each sorted by its comparator. This writer walks the board's children, raw or typed, and stable-sorts them by the container format( const BOARD* ) writes them from, then by KICAD_T among drawings (the first key of BOARD::cmp_drawings); the comparators' later keys need typed fields and come with their families. A child the writer can't place stays behind the one before it. Writing refuses a board older than the current format that still holds raw nodes, because raw text can't be upgraded.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Writing a [`Board`] as a `.kicad_pcb` file.

use std::fmt;

use lf_board::{Board, BoardChild, BoardItem, ItemId, KicadT};
use lf_sexpr::Node;

use crate::format::format_item;
use crate::format::header::{format_header, format_net_chains};
use crate::raw::raw_sort_key;

/// `SEXPR_BOARD_FILE_VERSION` at the pin: the version every written file carries.
pub const SEXPR_BOARD_FILE_VERSION: u32 = 20261031;

/// The first version of KiCad 10.0's final format. Raw nodes from a file at least this new can
/// be written back as they are.
pub const CURRENT_FORMAT_VERSION: u32 = 20260206;

/// The `(generator ...)` KiCad writes for a board.
pub const GENERATOR: &str = "pcbnew";

/// `GetMajorMinorVersion()` at the pin, written as `(generator_version ...)`.
pub const GENERATOR_VERSION: &str = "10.99";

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
        BoardItem::Shape(_) | BoardItem::Text(_) | BoardItem::TextBox(_) => {
            Ok((Section::Drawings, Some(t)))
        }
        BoardItem::Track(_) | BoardItem::Arc(_) | BoardItem::Via(_) => Ok((Section::Tracks, None)),
        BoardItem::Zone(_) => Ok((Section::Zones, None)),
        BoardItem::Pad(_) => Err(WriteError::NotTopLevel(t)),
    }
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
    let mut keyed: Vec<(SortKey, Node)> = Vec::with_capacity(board.children.len() + 8);
    for (section, node) in format_header(board) {
        keyed.push(((section, None), node));
    }
    let mut last = (Section::General, None);
    for child in &board.children {
        let (key, node) = match child {
            BoardChild::Raw(node) => (raw_sort_key(node).unwrap_or(last), node.clone()),
            BoardChild::Item(id) => {
                let item = lookup(board, id)?;
                (item_sort_key(item)?, format_item(item, Some(board))?)
            }
        };
        last = key;
        keyed.push((key, node));
    }
    if let Some(chains) = format_net_chains(board) {
        keyed.push(((Section::NetChains, None), chains));
    }
    // Stable, so children with the same key keep their order.
    keyed.sort_by_key(|(key, _)| *key);

    let mut list = vec![
        Node::Symbol("kicad_pcb".into()),
        pair(
            "version",
            Node::Number(SEXPR_BOARD_FILE_VERSION.to_string()),
        ),
        pair("generator", Node::Str(GENERATOR.into())),
        pair("generator_version", Node::Str(GENERATOR_VERSION.into())),
    ];
    list.extend(keyed.into_iter().map(|(_, node)| node));
    Ok(lf_sexpr::to_kicad_text(&Node::List(list)))
}

/// `PCB_IO_KICAD_SEXPR::Format` for one item, as KiCad puts it on the clipboard: the item's
/// text, prettified.
pub fn item_to_sexpr(item: &BoardItem) -> Result<String, WriteError> {
    format_item(item, None).map(|node| lf_sexpr::to_kicad_text(&node))
}

fn lookup<'a>(board: &'a Board, id: &ItemId) -> Result<&'a BoardItem, WriteError> {
    board.item(id).ok_or(WriteError::MissingItem(*id))
}

fn pair(head: &str, value: Node) -> Node {
    Node::List(vec![Node::Symbol(head.into()), value])
}
