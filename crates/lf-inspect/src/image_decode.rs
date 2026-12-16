// Ported from KiCad: common/bitmap_base.cpp (BITMAP_BASE::ReadImageFile, SetImage) @ 2608f6001b
// Deliberate differences: images are decoded with the `image` crate, which reads PNG and JPEG only, where KiCad reads every format wxWidgets does, and KiCad refuses to load a board whose image won't read. Here an image that won't decode, in another format, or past `limits()` (16384 pixels a side, 128 MiB of decoded pixels, checked against the header's size before decoding and by the decoder) gives the label of a stand-in instead. Pixels are shrunk once, at decode, to at most 2048 on the longer side (WebGL2's smallest maximum texture size), with nearest-neighbour sampling, where KiCad keeps them whole and its GAL caches a texture at full size. Whether an image decodes is cached by a hash of its bytes, so the query core asks once per image.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Decoding reference images, shared by the renderer (which draws the pixels) and the query
//! core (which marks an image that can't be drawn as approximate).

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::io::Cursor;
use std::sync::{Arc, Mutex, OnceLock};

use image::{ImageError, ImageFormat, ImageReader};

use crate::image_header::image_header;

/// The longest side a decoded image keeps: WebGL2's smallest `MAX_TEXTURE_SIZE`.
pub const MAX_DECODED_SIDE: u32 = 2048;

/// The widest or tallest image decoded, in pixels.
pub const MAX_IMAGE_SIDE: u32 = 16384;

/// The most memory the decoder may allocate for one image's pixels.
pub const MAX_IMAGE_ALLOC: u64 = 128 * 1024 * 1024;

/// How many verdicts [`image_decodes`] keeps before it starts again.
const VERDICTS_KEPT: usize = 1024;

/// A decoded image: RGBA rows, not premultiplied, at most [`MAX_DECODED_SIDE`] a side.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedImage {
    pub rgba: Arc<[u8]>,
    pub size: (u32, u32),
}

/// What an image's bytes decode to: its pixels, or the label of the stand-in drawn instead.
pub type Decoded = Result<DecodedImage, String>;

/// The limits the decoder works within.
pub fn limits() -> image::Limits {
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_SIDE);
    limits.max_image_height = Some(MAX_IMAGE_SIDE);
    limits.max_alloc = Some(MAX_IMAGE_ALLOC);
    limits
}

/// A key for an image's bytes, for caches.
pub fn image_key(data: &[u8]) -> u64 {
    let mut h = rustc_hash::FxHasher::default();
    data.hash(&mut h);
    h.finish()
}

/// A format's usual file extension, in capitals.
fn format_name(format: ImageFormat) -> String {
    format
        .extensions_str()
        .first()
        .map_or_else(|| format!("{format:?}"), |e| e.to_uppercase())
}

fn verdicts() -> &'static Mutex<HashMap<u64, bool>> {
    static VERDICTS: OnceLock<Mutex<HashMap<u64, bool>>> = OnceLock::new();
    VERDICTS.get_or_init(|| Mutex::new(HashMap::new()))
}

fn note_verdict(key: u64, decodes: bool) {
    if let Ok(mut v) = verdicts().lock() {
        if v.len() >= VERDICTS_KEPT {
            v.clear();
        }
        v.insert(key, decodes);
    }
}

/// Decodes a PNG or JPEG within [`limits`], shrinking it to [`MAX_DECODED_SIDE`]. Another
/// format, a file that won't decode and one past the limits give a stand-in's label:
/// `image: GIF not drawn`, `image: unreadable PNG`, `image: unreadable` or `image: too large`.
pub fn decode_image(data: &[u8]) -> Decoded {
    let decoded = decode_uncached(data);
    note_verdict(image_key(data), decoded.is_ok());
    decoded
}

fn decode_uncached(data: &[u8]) -> Decoded {
    let format = match image::guess_format(data) {
        Ok(f @ (ImageFormat::Png | ImageFormat::Jpeg)) => f,
        Ok(f) => return Err(format!("image: {} not drawn", format_name(f))),
        Err(_) => return Err("image: unreadable".to_string()),
    };
    // The header's size is checked first, so a huge image isn't even started on.
    if let Some(header) = image_header(data)
        && (header.width > MAX_IMAGE_SIDE
            || header.height > MAX_IMAGE_SIDE
            || 4 * u64::from(header.width) * u64::from(header.height) > MAX_IMAGE_ALLOC)
    {
        return Err("image: too large".to_string());
    }
    let mut reader = ImageReader::with_format(Cursor::new(data), format);
    reader.limits(limits());
    let image = match reader.decode() {
        Ok(image) => image,
        Err(ImageError::Limits(_)) => return Err("image: too large".to_string()),
        Err(_) => return Err(format!("image: unreadable {}", format_name(format))),
    };
    let (w, h) = (image.width(), image.height());
    if w == 0 || h == 0 {
        return Err(format!("image: unreadable {}", format_name(format)));
    }
    // Shrunk in its own pixel format before the RGBA conversion, so the full-size image is
    // never copied.
    let image = if w.max(h) > MAX_DECODED_SIDE {
        let k = f64::from(MAX_DECODED_SIDE) / f64::from(w.max(h));
        let nw = ((f64::from(w) * k).round() as u32).clamp(1, MAX_DECODED_SIDE);
        let nh = ((f64::from(h) * k).round() as u32).clamp(1, MAX_DECODED_SIDE);
        image.resize_exact(nw, nh, image::imageops::FilterType::Nearest)
    } else {
        image
    };
    let rgba = image.into_rgba8();
    let size = rgba.dimensions();
    Ok(DecodedImage {
        rgba: Arc::from(rgba.into_raw()),
        size,
    })
}

/// Whether an image's bytes decode, so the renderer draws its pixels rather than a stand-in.
/// The answer is cached by the bytes' hash.
pub fn image_decodes(data: &[u8]) -> bool {
    let key = image_key(data);
    if let Some(known) = verdicts().lock().ok().and_then(|v| v.get(&key).copied()) {
        return known;
    }
    let decodes = decode_uncached(data).is_ok();
    note_verdict(key, decodes);
    decodes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image::RgbImage::from_pixel(w, h, image::Rgb([1, 2, 3]))
            .write_to(&mut out, ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn a_large_image_is_shrunk_once_at_decode() {
        let decoded = decode_image(&png(4096, 1024)).unwrap();
        assert_eq!(decoded.size, (2048, 512));
        assert_eq!(decoded.rgba.len(), 2048 * 512 * 4);
        assert_eq!(&decoded.rgba[..4], &[1, 2, 3, 255]);
    }

    /// An image past the limits is a `too large` stand-in, and doesn't decode.
    #[test]
    fn an_image_past_the_limits_is_too_large() {
        // A PNG header claiming 20000 by 20000 pixels.
        let mut big = png(1, 1);
        big[16..20].copy_from_slice(&20000u32.to_be_bytes());
        big[20..24].copy_from_slice(&20000u32.to_be_bytes());
        assert_eq!(decode_image(&big), Err("image: too large".to_string()));
        assert!(!image_decodes(&big));
        // Within the sides but past the memory: 8000 by 8000 is 256 MB as RGBA.
        let mut wide = png(1, 1);
        wide[16..20].copy_from_slice(&8000u32.to_be_bytes());
        wide[20..24].copy_from_slice(&8000u32.to_be_bytes());
        assert_eq!(decode_image(&wide), Err("image: too large".to_string()));
    }

    #[test]
    fn the_verdict_is_cached_by_content() {
        let good = png(3, 3);
        assert!(image_decodes(&good));
        assert!(image_decodes(&good.clone()));
        assert!(!image_decodes(&good[..40]));
    }
}
