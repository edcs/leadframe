// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr.cpp (format( const PCB_BARCODE* )) @ 2608f6001b
// Deliberate differences: KiCad prints to the output formatter; this builds the node and the board writer prettifies the whole tree. A barcode without a UUID writes none, where KiCad writes the one it made up.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `barcode`.

use lf_board::{Barcode, BarcodeEcc, BarcodeKind};
use lf_geom::{TransformTrs, format_angle};
use lf_sexpr::Node;

use super::eda_text::{format_custom_properties, format_layer, format_uuid};
use super::header::{boolean, list, num, sym, text};

/// `format( const PCB_BARCODE* )`. `fp` places a barcode that is in a footprint.
pub(crate) fn format_barcode(barcode: &Barcode, fp: Option<&TransformTrs>) -> Node {
    let mut items = vec![sym("barcode")];
    if barcode.locked {
        items.push(boolean("locked", true));
    }
    let pos = barcode.position(fp);
    items.push(list(
        "at",
        vec![
            num(pos.x),
            num(pos.y),
            Node::Number(format_angle(barcode.angle(fp).0)),
        ],
    ));
    items.push(format_layer(barcode.layer, false));
    items.push(list("size", vec![num(barcode.width), num(barcode.height)]));
    items.push(list("text", vec![text(&barcode.text)]));
    items.push(list("text_height", vec![num(barcode.text_height)]));
    items.push(list(
        "type",
        vec![sym(match barcode.kind {
            BarcodeKind::Code39 => "code39",
            BarcodeKind::Code128 => "code128",
            BarcodeKind::DataMatrix => "datamatrix",
            BarcodeKind::QrCode => "qr",
            BarcodeKind::MicroQrCode => "microqr",
        })],
    ));
    if matches!(barcode.kind, BarcodeKind::QrCode | BarcodeKind::MicroQrCode) {
        items.push(list(
            "ecc_level",
            vec![sym(match barcode.ecc {
                BarcodeEcc::L => "L",
                BarcodeEcc::M => "M",
                BarcodeEcc::Q => "Q",
                BarcodeEcc::H => "H",
            })],
        ));
    }
    items.push(boolean("hide", !barcode.show_text));
    items.push(boolean("knockout", barcode.knockout));
    if barcode.margin.x != 0 || barcode.margin.y != 0 {
        items.push(list(
            "margins",
            vec![num(barcode.margin.x), num(barcode.margin.y)],
        ));
    }
    if let Some(uuid) = &barcode.uuid {
        items.push(format_uuid(uuid));
    }
    format_custom_properties(&barcode.custom_properties, &mut items);
    Node::List(items)
}
