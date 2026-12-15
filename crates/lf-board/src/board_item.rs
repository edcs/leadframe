// Ported from KiCad: pcbnew/board_item.h @ 2608f6001b
// Deliberate differences: KiCad's BOARD_ITEM is a class hierarchy dispatched through virtual calls; here it is a closed enum over the item types a board file holds, and items refer to each other by ItemId rather than by pointer.
// SPDX-License-Identifier: GPL-3.0-or-later

use crate::{Arc, Footprint, KicadT, Pad, Shape, Text, TextBox, Track, Via, Zone};

/// One typed item in a board's arena.
// The arena holds items by value so that a lookup is one hop; a shape and a text box are
// bigger than the placeholders for the families that aren't typed yet.
#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq)]
pub enum BoardItem {
    Footprint(Footprint),
    Pad(Pad),
    Track(Track),
    Arc(Arc),
    Via(Via),
    Shape(Shape),
    Text(Text),
    TextBox(TextBox),
    Zone(Zone),
}

impl BoardItem {
    /// `EDA_ITEM::Type()`.
    pub fn type_(&self) -> KicadT {
        match self {
            BoardItem::Footprint(_) => KicadT::PcbFootprintT,
            BoardItem::Pad(_) => KicadT::PcbPadT,
            BoardItem::Track(_) => KicadT::PcbTraceT,
            BoardItem::Arc(_) => KicadT::PcbArcT,
            BoardItem::Via(_) => KicadT::PcbViaT,
            BoardItem::Shape(_) => KicadT::PcbShapeT,
            BoardItem::Text(_) => KicadT::PcbTextT,
            BoardItem::TextBox(_) => KicadT::PcbTextboxT,
            BoardItem::Zone(_) => KicadT::PcbZoneT,
        }
    }

    /// Raw sub-nodes held inside this item (not counting items it refers to by ID).
    pub fn raw_node_count(&self) -> usize {
        match self {
            BoardItem::Footprint(i) => i.raw_node_count(),
            BoardItem::Pad(i) => i.raw_node_count(),
            BoardItem::Track(i) => i.raw_node_count(),
            BoardItem::Arc(i) => i.raw_node_count(),
            BoardItem::Via(i) => i.raw_node_count(),
            BoardItem::Shape(i) => i.raw_node_count(),
            BoardItem::Text(i) => i.raw_node_count(),
            BoardItem::TextBox(i) => i.raw_node_count(),
            BoardItem::Zone(i) => i.raw_node_count(),
        }
    }
}
