// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (PCB_IO_KICAD_SEXPR::Format) @ 2608f6001b
// Deliberate differences: KiCad prints each item straight to the output formatter. Here a formatter builds the item's node, and the board writer prettifies the whole tree once, which gives the same text because KiCad prettifies its compact output too.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Item formatters, one module per family, and the dispatch from an item to them.
//!
//! A family plugs in by adding its `format/<family>.rs` and replacing its arm in
//! [`format_item`]. The formatter gets the board, when there is one, to look up items it
//! refers to by ID.

pub(crate) mod eda_text;
pub(crate) mod embedded_files;
pub(crate) mod footprint;
pub(crate) mod header;
pub(crate) mod pad;
pub(crate) mod pcb_barcode;
pub(crate) mod pcb_dimension;
pub(crate) mod pcb_drill_chart;
pub(crate) mod pcb_drill_map;
pub(crate) mod pcb_generator;
pub(crate) mod pcb_group;
pub(crate) mod pcb_point;
pub(crate) mod pcb_reference_image;
pub(crate) mod pcb_shape;
pub(crate) mod pcb_table;
pub(crate) mod pcb_text;
pub(crate) mod pcb_track;
pub(crate) mod plot_params;
pub(crate) mod stackup;
pub(crate) mod value_string;
pub(crate) mod zone;

use lf_board::{Board, BoardItem};
use lf_sexpr::Node;

use crate::writer::WriteError;

/// `PCB_IO_KICAD_SEXPR::Format( const BOARD_ITEM* )` for one item at board level. `None` when
/// KiCad writes nothing for it: a polygon with fewer than three points.
pub(crate) fn format_item(
    item: &BoardItem,
    board: Option<&Board>,
) -> Result<Option<Node>, WriteError> {
    use crate::parse::pcb_shape::Parent;
    match item {
        BoardItem::Shape(shape) => Ok(pcb_shape::format_pcb_shape(
            shape,
            board,
            Parent::Board,
            None,
        )),
        BoardItem::Text(text) => Ok(Some(pcb_text::format_pcb_text(text, Parent::Board, None))),
        BoardItem::TextBox(text_box) => Ok(Some(pcb_text::format_pcb_textbox(
            text_box,
            Parent::Board,
            None,
        ))),
        BoardItem::Track(track) => Ok(Some(pcb_track::format_track(track, board))),
        BoardItem::Arc(arc) => Ok(Some(pcb_track::format_arc(arc, board))),
        BoardItem::Via(via) => Ok(Some(pcb_track::format_via(via, board))),
        // A pad on its own, as on the clipboard: no footprint places it.
        BoardItem::Pad(pad) => Ok(Some(pad::format_pad(pad, None, board))),
        #[cfg(test)]
        BoardItem::Footprint(fp) if crate::parse::mock::is_mock(fp) => {
            crate::parse::mock::format(item, board).map(Some)
        }
        #[cfg(test)]
        BoardItem::Zone(zone) if crate::parse::mock::is_mock_item(zone) => {
            crate::parse::mock::format(item, board).map(Some)
        }
        BoardItem::Zone(zone) => Ok(Some(zone::format_zone(zone, board))),
        BoardItem::ReferenceImage(image) => {
            Ok(Some(pcb_reference_image::format_reference_image(image)))
        }
        BoardItem::Dimension(dim) => Ok(Some(pcb_dimension::format_dimension(dim, None))),
        BoardItem::Table(table) => Ok(Some(pcb_table::format_table(table, None))),
        BoardItem::Barcode(barcode) => Ok(Some(pcb_barcode::format_barcode(barcode, None))),
        BoardItem::DrillChart(chart) => Ok(Some(pcb_drill_chart::format_drill_chart(chart))),
        BoardItem::DrillMap(map) => Ok(Some(pcb_drill_map::format_drill_map(map))),
        BoardItem::Point(point) => Ok(Some(pcb_point::format_point(point))),
        BoardItem::Target(target) => Ok(Some(pcb_point::format_target(target))),
        BoardItem::Group(group) => Ok(pcb_group::format_group(group, board)),
        BoardItem::Generator(generator) => Ok(pcb_generator::format_generator(generator, board)),
        BoardItem::Constraint(constraint) => Ok(pcb_group::format_constraint(constraint)),
        BoardItem::Footprint(fp) => Ok(Some(footprint::format_footprint(fp, board)?)),
        // A field is written inside its footprint.
        BoardItem::Field(_) => Err(WriteError::NotTopLevel(item.type_())),
    }
}
