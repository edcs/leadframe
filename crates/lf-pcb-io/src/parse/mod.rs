// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parseBOARD_unchecked's item dispatch) @ 2608f6001b
// Deliberate differences: a token whose family isn't typed yet is not an error; the dispatcher returns None and the reader keeps the node raw.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Item parsers, one module per family, and the dispatch from a node's head to them.
//!
//! A family plugs in by adding its `parse/<family>.rs` and a match arm in [`parse_item`] for
//! its heads. Its parser returns a [`ParsedItem`]; sub-nodes it doesn't understand yet stay
//! inside the item as raw sub-nodes, so the writer can put them back.

use lf_board::{BoardItem, ItemId};
use lf_sexpr::Node;

use crate::reader::ReadError;

/// What the parser state carries between items: KiCad's `m_requiredVersion` and friends.
#[derive(Debug, Clone)]
pub(crate) struct ReadContext {
    /// The file's `(version N)`: `m_requiredVersion`. Family parsers branch on it.
    #[allow(dead_code)]
    pub version: u32,
}

/// One parsed item and the items it owns (a footprint's pads, for one), which go into the
/// arena under their own IDs.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParsedItem {
    /// The item's ID from the file, or `None` when the file gives it none.
    pub id: Option<ItemId>,
    pub item: BoardItem,
    pub owned: Vec<ParsedItem>,
}

/// Parses a top-level node into a typed item, or gives `None` when its family isn't typed yet.
pub(crate) fn parse_item(node: &Node, ctx: &ReadContext) -> Result<Option<ParsedItem>, ReadError> {
    let _ = ctx;
    #[allow(clippy::match_single_binding)]
    match node.head() {
        // Each family adds its heads here, as parseBOARD_unchecked's switch does.
        _ => Ok(None),
    }
}
