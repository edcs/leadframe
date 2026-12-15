// Ported from KiCad: pcbnew/pcb_io/kicad_sexpr/pcb_io_kicad_sexpr_parser.cpp (parsePCB_REFERENCE_IMAGE) @ 2608f6001b
// Deliberate differences: KiCad reads tokens from a lexer; this reads the nodes of an S-expression tree, so "NeedRIGHT" becomes "the list has no more children". A token that is not a list where KiCad's parser steps over a `(` is an error here. The image bytes are kept as the file gave them, after a check that they are a PNG or JPEG with a size (see `bitmap`).
// SPDX-License-Identifier: GPL-3.0-or-later

//! `image`.

use lf_board::ReferenceImage;
use lf_geom::{EdaAngle, Vector2I};
use lf_sexpr::Node;

use super::ReadContext;
use super::bitmap::{DEFAULT_PPI, ImageInfo, read_image_info};
use super::header::{bad, child_list, double, end, units};
use super::item_tokens::{parse_board_item_layer, parse_bool, parse_custom_property, parse_uuid};
use crate::base64;
use crate::reader::ReadError;

/// `parsePCB_REFERENCE_IMAGE`.
pub(crate) fn parse_pcb_reference_image(
    node: &Node,
    ctx: &mut ReadContext,
) -> Result<ReferenceImage, ReadError> {
    let section = "image";
    let mut image = ReferenceImage::default();
    let (mut info, mut ppi) = (None::<ImageInfo>, DEFAULT_PPI);
    for child in node.children() {
        let (head, a) = child_list(child, section)?;
        match head {
            "at" => {
                let x = units(a.first(), section, "X coordinate")?;
                let y = units(a.get(1), section, "Y coordinate")?;
                end(a, 2, section)?;
                image.pos = Vector2I::new(x, y);
            }
            "layer" => image.layer = parse_board_item_layer(a, ctx, section)?,
            "rotate" => {
                image.set_orientation(EdaAngle(double(a.first(), section, "image rotation")?));
                end(a, 1, section)?;
            }
            "opacity" => {
                image.set_opacity(double(a.first(), section, "image opacity")?);
                end(a, 1, section)?;
            }
            "scale" => {
                image.set_image_scale(double(a.first(), section, "image scale factor")?);
                if !image.scale.is_normal() {
                    image.scale = 1.0;
                }
                end(a, 1, section)?;
            }
            "data" => {
                let mut text = String::new();
                for part in a {
                    match part {
                        Node::Str(s) | Node::Symbol(s) => text.push_str(s),
                        _ => return Err(bad(section, "expecting base64 image data")),
                    }
                }
                let read = base64::decode(&text)
                    .and_then(|bytes| read_image_info(&bytes).map(|i| (bytes, i)));
                let Some((bytes, i)) = read else {
                    return Err(bad(section, "Failed to read image data."));
                };
                ppi = i.ppi(ppi);
                image.data = bytes;
                info = Some(i);
            }
            // This has only ever been (locked yes) format.
            "locked" => image.locked = parse_bool(a, section)?,
            "uuid" => image.uuid = parse_uuid(a, section)?,
            "custom_property" => {
                parse_custom_property(a, &mut image.custom_properties, section)?;
            }
            _ => {
                return Err(bad(
                    section,
                    "expecting at, layer, rotate, opacity, scale, data, locked, uuid, or custom_property",
                ));
            }
        }
    }

    // Before 20260623 the PPI was computed from the embedded resolution but pixels/cm was
    // truncated to an integer, so the stored scale compensated for the wrong PPI. Re-scale
    // to the corrected PPI to preserve the rendered size of existing boards.
    if ctx.version < 20260623
        && let Some(info) = info
    {
        let legacy_ppi = info.legacy_ppi(DEFAULT_PPI);
        if legacy_ppi > 0 && ppi != legacy_ppi {
            image.set_image_scale(image.scale * f64::from(ppi) / f64::from(legacy_ppi));
        }
    }
    Ok(image)
}
