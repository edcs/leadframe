// Ported from KiCad: pcbnew/pcb_painter.cpp (PCB_PAINTER::draw( const PCB_REFERENCE_IMAGE* )), pcbnew/pcb_reference_image.cpp (PCB_REFERENCE_IMAGE::ViewGetLayers), common/reference_image.cpp and common/bitmap_base.cpp (GetSize, GetScalingFactor, updatePixelSizeInIU, the 300 PPI default, ReadImageFile) @ 2608f6001b
// Deliberate differences: the image is decoded with the `image` crate, which reads PNG and JPEG only, where KiCad reads every format wxWidgets does. An image in another format, or one that won't decode, draws as a labelled outline of the box the query core gives it (`lf_inspect::reference_image_quad`) on its bitmap layer, where KiCad refuses to load the board. The image's size comes from its file header (`lf_inspect::image_header`), so a header that disagrees with its pixels stretches them to the header's size. The selection box and the selected-image alpha floor aren't drawn.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Drawing reference images: their pixels, decoded for the renderer to upload, or a labelled
//! outline when they can't be decoded.

use std::sync::Arc;

use image::ImageFormat;
use lf_board::ReferenceImage;
use lf_inspect::reference_image_quad;

use super::barcode::{StandIn, draw_stand_in};
use super::{Context, SceneImage, Sink, next_stamp};
use crate::layers::RenderLayer;

/// Decoded pixels, as RGBA rows, and their width and height.
type Pixels = (Arc<[u8]>, (u32, u32));

/// An image's pixels, or the label of its stand-in.
fn decode(data: &[u8]) -> Result<Pixels, String> {
    let format = image::guess_format(data).ok();
    match format {
        Some(f @ (ImageFormat::Png | ImageFormat::Jpeg)) => {
            match image::load_from_memory_with_format(data, f) {
                Ok(decoded) => {
                    let rgba = decoded.into_rgba8();
                    let size = rgba.dimensions();
                    Ok((Arc::from(rgba.into_raw()), size))
                }
                Err(_) => Err(format!("image: unreadable {}", format_name(f))),
            }
        }
        Some(f) => Err(format!("image: {} not drawn", format_name(f))),
        None => Err("image: unreadable".to_string()),
    }
}

/// A format's usual file extension, in capitals.
fn format_name(format: ImageFormat) -> String {
    format
        .extensions_str()
        .first()
        .map_or_else(|| format!("{format:?}"), |e| e.to_uppercase())
}

/// `draw( const PCB_REFERENCE_IMAGE* )` on `BITMAP_LAYER_FOR( layer )`: the image's pixels
/// over its quad, or a labelled outline when it can't be decoded. An image's position is in
/// the board frame even inside a footprint.
pub(super) fn draw_image(ctx: &Context, sink: &mut Sink, image: &ReferenceImage) {
    let quad = reference_image_quad(image);
    let layer = RenderLayer::Bitmap(image.layer);
    match decode(&image.data) {
        Ok((rgba, size)) => {
            sink.images.push(SceneImage {
                owner: sink.owner,
                layer: image.layer,
                quad,
                rgba,
                size,
                opacity: image.opacity,
                stamp: next_stamp(),
            });
            sink.drawn.insert(layer);
        }
        Err(label) => draw_stand_in(
            ctx,
            sink,
            &StandIn {
                layer,
                quad,
                angle: image.orientation,
                label,
                text_height: None,
            },
        ),
    }
}
