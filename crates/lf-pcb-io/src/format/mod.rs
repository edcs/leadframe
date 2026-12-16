// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (PCB_IO_KICAD_SEXPR::Format) @ 2608f6001b
// Deliberate differences: KiCad prints each item straight to the output formatter. Here a formatter builds the item's node, and the board writer prettifies the whole tree once, which gives the same text because KiCad prettifies its compact output too.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Item formatters, one module per family, and the dispatch from an item to them.
//!
//! A family plugs in by adding its `format/<family>.rs` and replacing its arm in
//! [`format_item`]. The formatter gets the board, when there is one, to look up items it
//! refers to by ID.

pub(crate) mod header;
pub(crate) mod plot_params;
pub(crate) mod stackup;
pub(crate) mod value_string;

use lf_board::{Board, BoardItem};
use lf_sexpr::Node;

use crate::writer::WriteError;

/// `PCB_IO_KICAD_SEXPR::Format( const BOARD_ITEM* )` for one item.
pub(crate) fn format_item(item: &BoardItem, board: Option<&Board>) -> Result<Node, WriteError> {
    #[cfg(test)]
    {
        crate::parse::mock::format(item, board)
    }
    #[cfg(not(test))]
    {
        let _ = board;
        // Placeholders have nothing to write until their family is typed; the reader never
        // makes one, so only code that builds them by hand gets here.
        Err(WriteError::Untyped(item.type_()))
    }
}
