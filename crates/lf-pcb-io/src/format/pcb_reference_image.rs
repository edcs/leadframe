// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (format( const PCB_REFERENCE_IMAGE* )), common/io/kicad/kicad_io_utils.cpp (FormatStreamData) @ 2608f6001b
// Deliberate differences: KiCad prints to the output formatter; this builds the node and the board writer prettifies the whole tree, which lays the 76-character data chunks out on lines of their own. An image without a UUID writes none, where KiCad writes the one it made up.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `image`.

use lf_board::ReferenceImage;
use lf_geom::{format_angle, format_g};
use lf_sexpr::Node;

use super::eda_text::{format_custom_properties, format_layer, format_uuid};
use super::header::{boolean, list, num, sym, text};
use crate::base64;

/// `FormatStreamData`: `(data` and the base64 text in chunks of 76 characters.
pub(crate) fn format_stream_data(bytes: &[u8]) -> Node {
    let encoded = base64::encode(bytes);
    let mut items = vec![sym("data")];
    items.extend(encoded.as_bytes().chunks(76).map(|chunk| {
        // The alphabet is ASCII, so a chunk is always whole characters.
        text(std::str::from_utf8(chunk).unwrap_or_default())
    }));
    Node::List(items)
}

/// `format( const PCB_REFERENCE_IMAGE* )`.
pub(crate) fn format_reference_image(image: &ReferenceImage) -> Node {
    let mut items = vec![
        sym("image"),
        list("at", vec![num(image.pos.x), num(image.pos.y)]),
        format_layer(image.layer, false),
    ];
    if image.orientation.0 != 0.0 {
        items.push(list(
            "rotate",
            vec![Node::Number(format_angle(image.orientation.0))],
        ));
    }
    if image.scale != 1.0 {
        items.push(list("scale", vec![Node::Number(format_g(image.scale, 6))]));
    }
    if image.opacity < 1.0 {
        items.push(list(
            "opacity",
            vec![Node::Number(format_g(image.opacity, 6))],
        ));
    }
    if image.locked {
        items.push(boolean("locked", true));
    }
    items.push(format_stream_data(&image.data));
    if let Some(uuid) = &image.uuid {
        items.push(format_uuid(uuid));
    }
    format_custom_properties(&image.custom_properties, &mut items);
    Node::List(items)
}
