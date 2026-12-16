// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parsePCB_BARCODE) @ 2608f6001b
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". A token that is not a list where KiCad's parser steps over a `(` is an error here. `AssembleBarcode`, which builds the polygons for drawing, isn't called: nothing here draws.
// SPDX-License-Identifier: GPL-3.0-or-later

//! `barcode`.

use lf_board::{Barcode, BarcodeEcc, BarcodeKind};
use lf_geom::{TransformTrs, Vector2I};
use lf_sexpr::Node;

use super::ReadContext;
use super::header::{bad, child_list, double, end, units};
use super::item_tokens::{
    maybe_absent_bool, parse_board_item_layer, parse_bool, parse_custom_property, parse_uuid,
};
use crate::reader::ReadError;

/// `parsePCB_BARCODE`. `fp` is the transform of the footprint that holds the barcode, if any:
/// the file gives the board position, and the barcode keeps it in the library frame.
pub(crate) fn parse_pcb_barcode(
    node: &Node,
    ctx: &mut ReadContext,
    fp: Option<&TransformTrs>,
) -> Result<Barcode, ReadError> {
    let section = "barcode";
    let mut barcode = Barcode::default();
    for child in node.children() {
        let (head, a) = child_list(child, section)?;
        match head {
            "at" => {
                let x = units(a.first(), section, "X coordinate")?;
                let y = units(a.get(1), section, "Y coordinate")?;
                barcode.set_position(fp, Vector2I::new(x, y));
                let mut used = 2;
                if let Some(Node::Number(_)) = a.get(used) {
                    let degrees = double(a.get(used), section, "angle")?;
                    barcode.set_orientation(fp, degrees);
                    used += 1;
                }
                end(a, used, section)?;
            }
            "layer" => barcode.layer = parse_board_item_layer(a, ctx, section)?,
            "size" => {
                barcode.width = units(a.first(), section, "barcode width")?;
                barcode.height = units(a.get(1), section, "barcode height")?;
                end(a, 2, section)?;
            }
            "text" => match a {
                [Node::Str(s)] => barcode.text = s.clone(),
                _ => return Err(bad(section, "expecting a string")),
            },
            "text_height" => {
                barcode.set_text_size(units(a.first(), section, "barcode text height")?);
                end(a, 1, section)?;
            }
            "type" => {
                let kind = symbol_arg(a, section)?;
                barcode.kind = match kind {
                    "code39" => BarcodeKind::Code39,
                    "code128" => BarcodeKind::Code128,
                    "datamatrix" | "data_matrix" => BarcodeKind::DataMatrix,
                    "qr" | "qrcode" => BarcodeKind::QrCode,
                    "microqr" | "micro_qr" => BarcodeKind::MicroQrCode,
                    _ => return Err(bad(section, "expecting barcode type")),
                };
            }
            "ecc_level" => {
                barcode.ecc = match symbol_arg(a, section)? {
                    "L" | "l" => BarcodeEcc::L,
                    "M" | "m" => BarcodeEcc::M,
                    "Q" | "q" => BarcodeEcc::Q,
                    "H" | "h" => BarcodeEcc::H,
                    _ => return Err(bad(section, "expecting ecc level")),
                };
            }
            "locked" => barcode.locked = maybe_absent_bool(child, true, section)?,
            "tstamp" | "uuid" => barcode.uuid = parse_uuid(a, section)?,
            "hide" => barcode.show_text = !parse_bool(a, section)?,
            "knockout" => barcode.knockout = parse_bool(a, section)?,
            "margins" => {
                let x = units(a.first(), section, "margin X")?;
                let y = units(a.get(1), section, "margin Y")?;
                end(a, 2, section)?;
                barcode.margin = Vector2I::new(x, y);
            }
            "custom_property" => {
                parse_custom_property(a, &mut barcode.custom_properties, section)?;
            }
            _ => {
                return Err(bad(
                    section,
                    "expecting at, layer, size, text, text_height, type, ecc_level, locked, hide, knockout, margins, uuid, or custom_property",
                ));
            }
        }
    }
    Ok(barcode)
}

/// `NeedSYMBOL`, then `NeedRIGHT`.
fn symbol_arg<'a>(args: &'a [Node], section: &str) -> Result<&'a str, ReadError> {
    match args {
        [Node::Symbol(s)] => Ok(s),
        _ => Err(bad(section, "expecting a symbol")),
    }
}
