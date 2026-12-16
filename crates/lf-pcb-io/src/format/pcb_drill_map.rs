// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (format( const PCB_DRILL_MAP* ), formatDrillSpan) @ 2608f6001b
// Deliberate differences: KiCad prints to the output formatter; this builds the node and the board writer prettifies the whole tree. A map without a UUID writes none, where KiCad writes the one it made up.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `drill_map`.

use lf_board::DrillMap;
use lf_sexpr::Node;

use super::eda_text::{format_custom_properties, format_layer, format_uuid};
use super::header::{boolean, list, num, sym, text};

/// `formatDrillSpan`: the layers, then the flags that tell a backdrill or non-plated span from
/// the primary one that shares its layer pair.
pub(crate) fn format_drill_span(span: &lf_board::DrillSpan) -> Vec<Node> {
    let mut items = vec![text(&span.start_layer.name()), text(&span.end_layer.name())];
    if span.is_backdrill {
        items.push(sym("backdrill"));
    }
    if span.is_non_plated_file {
        items.push(sym("npth"));
    }
    items
}

/// `format( const PCB_DRILL_MAP* )`.
pub(crate) fn format_drill_map(map: &DrillMap) -> Node {
    let mut items = vec![sym("drill_map")];
    if let Some(uuid) = &map.uuid {
        items.push(format_uuid(uuid));
    }
    if map.locked {
        items.push(boolean("locked", true));
    }
    items.push(format_layer(map.layer, false));
    items.push(list("offset", vec![num(map.offset.x), num(map.offset.y)]));
    items.push(list("size", vec![num(map.symbol_size)]));
    if map.all_spans {
        items.push(list("span", vec![sym("all")]));
    } else {
        items.push(list("span", format_drill_span(&map.span)));
    }
    items.push(boolean("outline_slots", map.outline_slots));
    items.push(boolean("guide_cross", map.guide_cross));
    format_custom_properties(&map.custom_properties, &mut items);
    Node::List(items)
}
