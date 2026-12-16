// Ported from KiCad: pcbnew/pcb_painter.cpp (PCB_PAINTER::draw( const PCB_REFERENCE_IMAGE* )), pcbnew/pcb_reference_image.cpp (PCB_REFERENCE_IMAGE::ViewGetLayers), common/reference_image.cpp and common/bitmap_base.cpp (GetSize, GetScalingFactor, updatePixelSizeInIU, the 300 PPI default, ReadImageFile) @ 2608f6001b
// Deliberate differences: the image is decoded by `lf_inspect::image_decode` (the `image` crate, PNG and JPEG only, within limits, shrunk to 2048 pixels a side), where KiCad reads every format wxWidgets does at full size; the scene keeps each decode by a hash of the image's bytes until no image on the board has them. An image in another format, one that won't decode, or one too large draws as a labelled outline of the box the query core gives it (`lf_inspect::reference_image_quad`) on its bitmap layer, where KiCad refuses to load the board. The image's size comes from its file header (`lf_inspect::image_header`), so a header that disagrees with its pixels stretches them to the header's size. The selection box and the selected-image alpha floor aren't drawn.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Drawing reference images: their pixels, decoded for the renderer to upload, or a labelled
//! outline when they can't be decoded.

use std::sync::Arc;

use lf_board::ReferenceImage;
use lf_inspect::image_decode::{Decoded, decode_image, image_key};
use lf_inspect::reference_image_quad;

use super::barcode::{StandIn, draw_stand_in};
use super::{Context, SceneImage, Sink, next_stamp};
use crate::layers::RenderLayer;

/// `draw( const PCB_REFERENCE_IMAGE* )` on `BITMAP_LAYER_FOR( layer )`: the image's pixels
/// over its quad, or a labelled outline when it can't be decoded. An image's position is in
/// the board frame even inside a footprint.
pub(super) fn draw_image(ctx: &Context, sink: &mut Sink, image: &ReferenceImage) {
    let quad = reference_image_quad(image);
    let layer = RenderLayer::Bitmap(image.layer);
    // The scene keeps what each image's bytes decoded to, so drawing it again doesn't decode.
    let key = image_key(&image.data);
    sink.image_keys.push(key);
    let decoded: Arc<Decoded> = sink
        .decoded
        .entry(key)
        .or_insert_with(|| Arc::new(decode_image(&image.data)))
        .clone();
    match &*decoded {
        Ok(pixels) => {
            sink.images.push(SceneImage {
                owner: sink.owner,
                layer: image.layer,
                quad,
                rgba: pixels.rgba.clone(),
                size: pixels.size,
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
                label: label.clone(),
                text_height: None,
            },
        ),
    }
}
