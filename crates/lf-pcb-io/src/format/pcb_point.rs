// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (format( const PCB_POINT* ), format( const PCB_TARGET* )) @ 2608f6001b
// Deliberate differences: KiCad prints to the output formatter; this builds the node and the board writer prettifies the whole tree. A point or target without a UUID writes none, where KiCad writes the one it made up.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `point` and `target`.

use lf_board::{Point, Target};
use lf_sexpr::Node;

use super::eda_text::{format_custom_properties, format_layer, format_uuid};
use super::header::{list, num, sym};

/// `format( const PCB_POINT* )`: `(point (at x y) (size s) (layer ..) (uuid ..))`.
pub(crate) fn format_point(point: &Point) -> Node {
    let mut items = vec![
        sym("point"),
        list("at", vec![num(point.lib_pos.x), num(point.lib_pos.y)]),
        list("size", vec![num(point.size)]),
        format_layer(point.layer, false),
    ];
    if let Some(uuid) = &point.uuid {
        items.push(format_uuid(uuid));
    }
    format_custom_properties(&point.custom_properties, &mut items);
    Node::List(items)
}

/// `format( const PCB_TARGET* )`.
pub(crate) fn format_target(target: &Target) -> Node {
    let mut items = vec![
        sym("target"),
        sym(if target.shape != 0 { "x" } else { "plus" }),
        list("at", vec![num(target.pos.x), num(target.pos.y)]),
        list("size", vec![num(target.size)]),
    ];
    if target.width != 0 {
        items.push(list("width", vec![num(target.width)]));
    }
    items.push(format_layer(target.layer, false));
    if let Some(uuid) = &target.uuid {
        items.push(format_uuid(uuid));
    }
    format_custom_properties(&target.custom_properties, &mut items);
    Node::List(items)
}
