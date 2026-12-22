// Ported from KiCad: common/bitmap_base.cpp (BITMAP_BASE::ReadImageFile, Mirror, mirrorImageInPlace, SaveImageData) @ 717864d, with what those call outside KiCad: wxWidgets 3.2.11 src/common/imagpng.cpp (wxPNGImageData::DoLoadPNGFile, CopyDataFromPNG, wxPNGHandler::SaveFile, PaletteAdd, PaletteFind) and src/common/image.cpp (wxImageHandler::GetResolutionFromOptions, wxImage::GetOptionInt), and libpng 1.6.59 pngwrite.c (png_write_info, png_write_row), pngwutil.c (png_write_IHDR, png_write_start_row, png_write_find_filter and its png_setup_*_row, png_deflate_claim, png_image_size, optimize_cmf, png_compress_IDAT, png_write_sBIT, png_write_tRNS, png_write_pHYs)
// Deliberate differences: only PNG data is read: KiCad reads any format wxWidgets knows, but its decoders (JPEG above all) can't be matched pixel for pixel, so other data is refused and the image can't be mirrored. The decoder is the `png` crate with libpng's expand and strip-16 transforms (the ones wx asks for); a file it rejects that libpng would read with a warning is refused too. Deflate is `zlib-rs` through its zlib interface. It follows zlib-ng, which Fedora's KiCad links as zlib-ng-compat, built without zlib-ng's own strategies, so its level 6 is the lazy matcher with zlib's level 6 settings; zlib-rs's level 6 is zlib-ng's medium strategy instead, so the stream is made at level 7 (the lazy matcher) tuned to level 6's settings, and the header's level field is set back to 6. A KiCad built against classic zlib, as on Windows and macOS, writes different but equally valid bytes for the same pixels. The image never has a mask, as KiCad never gives one, so wx's mask paths aren't ported; nor are the PNG save options (`wxIMAGE_OPTION_PNG_*`), which KiCad never sets. The palette's colours are kept only as the fact that there is one, which is all the save reads.
// SPDX-License-Identifier: GPL-3.0-or-later

//! A reference image's pixels as KiCad holds them once they change: `BITMAP_BASE::m_image`,
//! the `wxImage` that wx's PNG loader made from the file's bytes, mirrored in place by
//! `mirrorImageInPlace`, and written again through `wxImage::SaveFile` as a new PNG by wx's
//! PNG handler and libpng, with their default settings.

use std::collections::HashMap;
use std::fmt;

use lf_geom::FlipDirection;
use libz_rs_sys as z;

/// Why an image's bytes can't be read as KiCad reads them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BitmapError {
    /// The data isn't a PNG.
    NotPng,
    /// The PNG doesn't decode.
    Decode(String),
}

impl fmt::Display for BitmapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BitmapError::NotPng => write!(f, "the image data isn't a PNG"),
            BitmapError::Decode(e) => write!(f, "the PNG doesn't decode: {e}"),
        }
    }
}

impl std::error::Error for BitmapError {}

/// The resolution options wx's loader sets, as `wxImage::GetOptionInt` reads them back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Resolution {
    /// `wxIMAGE_OPTION_RESOLUTIONX`.
    x: i32,
    /// `wxIMAGE_OPTION_RESOLUTIONY`.
    y: i32,
    /// `wxIMAGE_OPTION_RESOLUTIONUNIT`: `wxIMAGE_RESOLUTION_NONE` (0) or `_CM` (2).
    unit: i32,
}

const WX_RESOLUTION_NONE: i32 = 0;
const WX_RESOLUTION_INCHES: i32 = 1;
const WX_RESOLUTION_CM: i32 = 2;

/// A `wxImage` as KiCad's bitmap holds it: RGB pixels, an alpha channel only when some pixel
/// isn't opaque, whether the file had a palette, and the resolution options.
#[derive(Clone, PartialEq)]
pub struct Bitmap {
    width: u32,
    height: u32,
    /// `GetData`: three bytes a pixel, rows top to bottom.
    rgb: Vec<u8>,
    /// `GetAlpha`: a byte a pixel, or `None` when `HasAlpha` is false.
    alpha: Option<Vec<u8>>,
    /// `HasPalette`.
    has_palette: bool,
    resolution: Option<Resolution>,
}

impl fmt::Debug for Bitmap {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Bitmap")
            .field("width", &self.width)
            .field("height", &self.height)
            .field("alpha", &self.alpha.is_some())
            .field("has_palette", &self.has_palette)
            .field("resolution", &self.resolution)
            .finish_non_exhaustive()
    }
}

impl Bitmap {
    /// `BITMAP_BASE::ReadImageFile`: `wxImage::LoadFile` through wx's PNG handler
    /// (`DoLoadPNGFile`). libpng expands palettes, low bit depths and `tRNS` to 8-bit RGB or
    /// RGBA, turns grey into RGB and drops the low byte of 16-bit samples.
    pub fn read(data: &[u8]) -> Result<Bitmap, BitmapError> {
        if !data.starts_with(b"\x89PNG") {
            return Err(BitmapError::NotPng);
        }
        let err = |e: png::DecodingError| BitmapError::Decode(e.to_string());
        let mut decoder = png::Decoder::new_with_limits(
            std::io::Cursor::new(data),
            png::Limits { bytes: usize::MAX },
        );
        decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = decoder.read_info().map_err(err)?;
        let size = reader
            .output_buffer_size()
            .ok_or_else(|| BitmapError::Decode("the image is too large".to_string()))?;
        let mut buf = vec![0; size];
        let frame = reader.next_frame(&mut buf).map_err(err)?;
        let info = reader.info();
        let (width, height) = (frame.width, frame.height);
        let has_palette = info.color_type == png::ColorType::Indexed;
        let resolution = info.pixel_dims.map(|dims| match dims.unit {
            // `wxString::FromCDouble( res / 100.0, 2 )` in centimetres, read back by
            // `GetOptionInt`, which stops at the decimal point.
            png::Unit::Meter => Resolution {
                x: whole_part(f64::from(dims.xppu) / 100.0),
                y: whole_part(f64::from(dims.yppu) / 100.0),
                unit: WX_RESOLUTION_CM,
            },
            // `SetOption( name, int )`, with the unit `wxIMAGE_RESOLUTION_NONE`.
            png::Unit::Unspecified => Resolution {
                x: dims.xppu as i32,
                y: dims.yppu as i32,
                unit: WX_RESOLUTION_NONE,
            },
        });

        let pixels = (width as usize) * (height as usize);
        let (channels, grey) = match frame.color_type {
            png::ColorType::Rgb => (3, false),
            png::ColorType::Rgba => (4, false),
            png::ColorType::Grayscale => (1, true),
            png::ColorType::GrayscaleAlpha => (2, true),
            png::ColorType::Indexed => {
                return Err(BitmapError::Decode(
                    "the palette wasn't expanded".to_string(),
                ));
            }
        };
        let line = frame.line_size;
        let mut rgb = Vec::with_capacity(pixels * 3);
        let mut alpha: Option<Vec<u8>> = None;
        for y in 0..height as usize {
            let row = &buf[y * line..y * line + width as usize * channels];
            for (x, px) in row.chunks_exact(channels).enumerate() {
                let (r, g, b) = if grey {
                    (px[0], px[0], px[0])
                } else {
                    (px[0], px[1], px[2])
                };
                rgb.extend_from_slice(&[r, g, b]);
                if channels == 2 || channels == 4 {
                    let a = px[channels - 1];
                    // `CopyDataFromPNG`: the alpha channel is made at the first pixel that
                    // isn't opaque, with every pixel before it opaque (`InitAlpha`).
                    if a != 0xff && alpha.is_none() {
                        let mut opaque = vec![0xff; pixels];
                        opaque.truncate(y * width as usize + x);
                        alpha = Some(opaque);
                    }
                    if let Some(alpha) = &mut alpha {
                        alpha.push(a);
                    }
                }
            }
        }
        Ok(Bitmap {
            width,
            height,
            rgb,
            alpha,
            has_palette,
            resolution,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// The pixel at `(x, y)` as RGBA, opaque when the image has no alpha.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = (y as usize) * (self.width as usize) + x as usize;
        let a = self.alpha.as_ref().map_or(0xff, |a| a[i]);
        [self.rgb[i * 3], self.rgb[i * 3 + 1], self.rgb[i * 3 + 2], a]
    }

    /// `mirrorImageInPlace`: columns swap for a left-right mirror, rows for a top-bottom one,
    /// in the RGB data and the alpha channel alike.
    pub fn mirror(&mut self, direction: FlipDirection) {
        let (w, h) = (self.width as usize, self.height as usize);
        if w == 0 || h == 0 {
            return;
        }
        match direction {
            FlipDirection::LeftRight => {
                for row in self.rgb.chunks_exact_mut(w * 3) {
                    let (mut lo, mut hi) = (0, w - 1);
                    while lo < hi {
                        for c in 0..3 {
                            row.swap(lo * 3 + c, hi * 3 + c);
                        }
                        lo += 1;
                        hi -= 1;
                    }
                }
                if let Some(alpha) = &mut self.alpha {
                    for row in alpha.chunks_exact_mut(w) {
                        row.reverse();
                    }
                }
            }
            FlipDirection::TopBottom => {
                swap_rows(&mut self.rgb, w * 3, h);
                if let Some(alpha) = &mut self.alpha {
                    swap_rows(alpha, w, h);
                }
            }
        }
    }

    /// `BITMAP_BASE::SaveImageData` with no encoded data left: `wxImage::SaveFile` as
    /// `wxBITMAP_TYPE_PNG`, through `wxPNGHandler::SaveFile`.
    pub fn write_png(&self) -> Vec<u8> {
        let (width, height) = (self.width as usize, self.height as usize);
        let has_alpha = self.alpha.is_some();

        // A palette when the image came from one and has 256 colours at most, counting each
        // colour with its alpha.
        let mut use_palette = self.has_palette;
        let mut palette: HashMap<u32, usize> = HashMap::new();
        let mut png_rgb = [[0u8; 3]; 256];
        let mut png_trans = [0u8; 256];
        if use_palette {
            for y in 0..height {
                for x in 0..width {
                    let (rgb, alpha) = self.colour(y * width + x);
                    let index = palette_add(&mut palette, rgb, alpha);
                    if index < 256 {
                        png_rgb[index] = rgb;
                        png_trans[index] = alpha;
                    } else {
                        // wx leaves the row only; the palette is given up all the same.
                        use_palette = false;
                        break;
                    }
                }
            }
        }
        let use_alpha = !use_palette && has_alpha;
        let colour_type: u8 = match (use_palette, use_alpha) {
            (true, _) => 3,
            (false, true) => 6,
            (false, false) => 2,
        };
        // `png_color_8 sig_bit`: 8 bits for each channel the file has.
        let channels = match colour_type {
            3 => 1,
            6 => 4,
            _ => 3,
        };

        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = Vec::with_capacity(13);
        ihdr.extend_from_slice(&self.width.to_be_bytes());
        ihdr.extend_from_slice(&self.height.to_be_bytes());
        ihdr.extend_from_slice(&[8, colour_type, 0, 0, 0]);
        write_chunk(&mut out, b"IHDR", &ihdr);
        // `png_write_sBIT`: three colour channels (a palette's too) and alpha when written.
        let sbit: &[u8] = if colour_type == 6 { &[8; 4] } else { &[8; 3] };
        write_chunk(&mut out, b"sBIT", sbit);
        if use_palette {
            let n = palette.len();
            let plte: Vec<u8> = png_rgb[..n].iter().flatten().copied().collect();
            write_chunk(&mut out, b"PLTE", &plte);
            if has_alpha {
                write_chunk(&mut out, b"tRNS", &png_trans[..n]);
            }
        }
        if let Some((x, y)) = self.pixels_per_metre() {
            let mut phys = Vec::with_capacity(9);
            phys.extend_from_slice(&x.to_be_bytes());
            phys.extend_from_slice(&y.to_be_bytes());
            phys.push(1); // PNG_RESOLUTION_METER
            write_chunk(&mut out, b"pHYs", &phys);
        }

        let row_bytes = width * channels;
        let mut idat = IdatWriter::new(colour_type, width, height, row_bytes);
        let mut row = Vec::with_capacity(row_bytes);
        for y in 0..height {
            row.clear();
            for x in 0..width {
                let i = y * width + x;
                let (rgb, alpha) = self.colour(i);
                if use_palette {
                    let index = palette[&palette_key(rgb, alpha)];
                    row.push(index as u8);
                } else {
                    row.extend_from_slice(&rgb);
                    if use_alpha {
                        row.push(alpha);
                    }
                }
            }
            idat.write_row(&row, &mut out);
        }
        idat.finish(&mut out);
        write_chunk(&mut out, b"IEND", &[]);
        out
    }

    /// Pixel `i`'s colour and alpha, as the palette pass reads them: alpha 0 when the image has
    /// none.
    fn colour(&self, i: usize) -> ([u8; 3], u8) {
        let rgb = [self.rgb[i * 3], self.rgb[i * 3 + 1], self.rgb[i * 3 + 2]];
        (rgb, self.alpha.as_ref().map_or(0, |a| a[i]))
    }

    /// `GetResolutionFromOptions` and the conversion to pixels per metre in `SaveFile`, or
    /// `None` when no `pHYs` is written.
    fn pixels_per_metre(&self) -> Option<(u32, u32)> {
        let r = self.resolution?;
        // An unset unit is inches.
        let unit = if r.unit == 0 {
            WX_RESOLUTION_INCHES
        } else {
            r.unit
        };
        let (x, y) = match unit {
            WX_RESOLUTION_INCHES => {
                const INCHES_IN_METER: f64 = 10000.0 / 254.0;
                (
                    (f64::from(r.x) * INCHES_IN_METER) as i32,
                    (f64::from(r.y) * INCHES_IN_METER) as i32,
                )
            }
            WX_RESOLUTION_CM => (r.x.wrapping_mul(100), r.y.wrapping_mul(100)),
            _ => (r.x, r.y),
        };
        (x != 0 && y != 0).then_some((x as u32, y as u32))
    }
}

/// `wxAtoi` of the text `FromCDouble( value, 2 )` gives: the digits before the point.
fn whole_part(value: f64) -> i32 {
    let text = format!("{value:.2}");
    let digits = text.split('.').next().unwrap_or("0");
    digits.parse::<i64>().map_or(0, |v| v as i32)
}

fn swap_rows(data: &mut [u8], row: usize, rows: usize) {
    let (mut lo, mut hi) = (0, rows - 1);
    while lo < hi {
        let (top, bottom) = data.split_at_mut(hi * row);
        top[lo * row..(lo + 1) * row].swap_with_slice(&mut bottom[..row]);
        lo += 1;
        hi -= 1;
    }
}

/// `PaletteMakeKey`: the colour as `wxImageHistogram::MakeKey`, then the alpha.
fn palette_key(rgb: [u8; 3], alpha: u8) -> u32 {
    (u32::from(rgb[0]) << 24)
        | (u32::from(rgb[1]) << 16)
        | (u32::from(rgb[2]) << 8)
        | u32::from(alpha)
}

/// `PaletteAdd`: the colour's index, a new one at the end when it's new.
fn palette_add(palette: &mut HashMap<u32, usize>, rgb: [u8; 3], alpha: u8) -> usize {
    let next = palette.len();
    *palette.entry(palette_key(rgb, alpha)).or_insert(next)
}

/// zlib's `crc32`.
fn crc32(crc: u32, data: &[u8]) -> u32 {
    zlib_rs::crc32::crc32(crc, data)
}

/// `png_write_chunk`: length, type, data and the CRC of type and data.
fn write_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let crc = crc32(crc32(0, kind), data);
    out.extend_from_slice(&crc.to_be_bytes());
}

const PNG_FILTER_NONE: u8 = 0x08;
const PNG_FILTER_SUB: u8 = 0x10;
const PNG_FILTER_UP: u8 = 0x20;
const PNG_FILTER_AVG: u8 = 0x40;
const PNG_FILTER_PAETH: u8 = 0x80;
/// `PNG_ZBUF_SIZE`: the compression buffer, and so the size of every IDAT but the last.
const ZBUF_SIZE: usize = 8192;

/// libpng's row writer from `png_write_start_row` on: each row filtered by the minimum sum of
/// absolute differences, deflated a row at a time, and written as an IDAT whenever the
/// compression buffer fills.
struct IdatWriter {
    filters: u8,
    /// Bytes a pixel, for the filters.
    bpp: usize,
    prev: Vec<u8>,
    /// `png_image_size`: the size of the filtered image data.
    image_size: usize,
    zstream: ZStream,
    buffer: Vec<u8>,
    /// Bytes of `buffer` written so far.
    used: usize,
    wrote_idat: bool,
}

impl IdatWriter {
    fn new(colour_type: u8, width: usize, height: usize, row_bytes: usize) -> IdatWriter {
        // `png_write_IHDR`: no filtering for a palette, every filter otherwise.
        let mut filters = if colour_type == 3 {
            PNG_FILTER_NONE
        } else {
            PNG_FILTER_NONE | PNG_FILTER_SUB | PNG_FILTER_UP | PNG_FILTER_AVG | PNG_FILTER_PAETH
        };
        // `png_write_start_row`.
        if height == 1 {
            filters &= !(PNG_FILTER_UP | PNG_FILTER_AVG | PNG_FILTER_PAETH);
        }
        if width == 1 {
            filters &= !(PNG_FILTER_SUB | PNG_FILTER_AVG | PNG_FILTER_PAETH);
        }
        if filters == 0 {
            filters = PNG_FILTER_NONE;
        }
        let image_size = if row_bytes < 32768 && height < 32768 {
            (row_bytes + 1) * height
        } else {
            0xffff_ffff
        };

        // `png_deflate_claim`: the default level, method and memory level, `Z_FILTERED` when
        // rows are filtered, and the smallest window that holds the whole image.
        let strategy = if filters != PNG_FILTER_NONE {
            z::Z_FILTERED
        } else {
            z::Z_DEFAULT_STRATEGY
        };
        let mut window_bits = 15;
        if image_size <= 16384 {
            let mut half_window_size = 1usize << (window_bits - 1);
            while image_size + 262 <= half_window_size {
                half_window_size >>= 1;
                window_bits -= 1;
            }
        }
        if window_bits == 8 {
            window_bits = 9;
        }
        IdatWriter {
            filters,
            bpp: match colour_type {
                3 => 1,
                6 => 4,
                _ => 3,
            },
            prev: vec![0; row_bytes],
            image_size,
            zstream: ZStream::new(window_bits, strategy),
            buffer: vec![0; ZBUF_SIZE],
            used: 0,
            wrote_idat: false,
        }
    }

    /// `png_write_find_filter`, then `png_write_filtered_row`.
    fn write_row(&mut self, row: &[u8], out: &mut Vec<u8>) {
        let filtered = self.find_filter(row);
        self.compress(&filtered, z::Z_NO_FLUSH, out);
        self.prev.copy_from_slice(row);
    }

    /// The filter with the smallest sum, the first of them on a tie, in the order none,
    /// sub, up, average, Paeth. A filter given alone is used without a sum.
    fn find_filter(&self, row: &[u8]) -> Vec<u8> {
        let only = |f: u8| self.filters == f;
        let mut best = None;
        let mut mins = usize::MAX;
        if self.filters & PNG_FILTER_NONE != 0 {
            let mut none = Vec::with_capacity(row.len() + 1);
            none.push(0);
            none.extend_from_slice(row);
            if !only(PNG_FILTER_NONE) {
                mins = sum(&none[1..]);
            }
            best = Some(none);
        }
        for (flag, kind) in [
            (PNG_FILTER_SUB, 1),
            (PNG_FILTER_UP, 2),
            (PNG_FILTER_AVG, 3),
            (PNG_FILTER_PAETH, 4),
        ] {
            if self.filters & flag == 0 {
                continue;
            }
            let filtered = self.filter(kind, row);
            if only(flag) {
                best = Some(filtered);
                continue;
            }
            let s = sum(&filtered[1..]);
            if s < mins {
                mins = s;
                best = Some(filtered);
            }
        }
        best.unwrap_or_else(|| {
            let mut none = vec![0];
            none.extend_from_slice(row);
            none
        })
    }

    /// `png_setup_sub_row`, `_up_row`, `_avg_row` and `_paeth_row`: the filter type byte and
    /// the filtered row.
    fn filter(&self, kind: u8, row: &[u8]) -> Vec<u8> {
        let bpp = self.bpp;
        let prev = &self.prev;
        let mut out = Vec::with_capacity(row.len() + 1);
        out.push(kind);
        for i in 0..row.len() {
            let a = if i >= bpp { i32::from(row[i - bpp]) } else { 0 };
            let b = i32::from(prev[i]);
            let c = if i >= bpp {
                i32::from(prev[i - bpp])
            } else {
                0
            };
            let x = i32::from(row[i]);
            let v = match kind {
                1 => x - a,
                2 => x - b,
                3 => x - (a + b) / 2,
                _ => {
                    let p = b - c;
                    let pc = a - c;
                    let pa = p.abs();
                    let pb = pc.abs();
                    let pc = (p + pc).abs();
                    x - if pa <= pb && pa <= pc {
                        a
                    } else if pb <= pc {
                        b
                    } else {
                        c
                    }
                }
            };
            out.push((v & 0xff) as u8);
        }
        out
    }

    /// `png_compress_IDAT`: deflate the input, writing a full IDAT each time the buffer fills.
    fn compress(&mut self, mut input: &[u8], flush: i32, out: &mut Vec<u8>) {
        loop {
            let (consumed, written, ret) =
                self.zstream
                    .deflate(input, &mut self.buffer[self.used..], flush);
            input = &input[consumed..];
            self.used += written;

            if self.used == ZBUF_SIZE {
                self.write_idat(out);
                if ret == z::Z_OK && flush != z::Z_NO_FLUSH {
                    continue;
                }
            }
            if ret == z::Z_OK {
                if input.is_empty() {
                    assert!(flush != z::Z_FINISH, "Z_OK on Z_FINISH with output space");
                    return;
                }
            } else if ret == z::Z_STREAM_END && flush == z::Z_FINISH {
                if self.used > 0 {
                    self.write_idat(out);
                }
                return;
            } else {
                panic!("deflate returned {ret}");
            }
        }
    }

    fn write_idat(&mut self, out: &mut Vec<u8>) {
        let image_size = self.image_size;
        let data = &mut self.buffer[..self.used];
        if !self.wrote_idat {
            level_six_header(data);
            optimize_cmf(data, image_size);
        }
        write_chunk(out, b"IDAT", data);
        self.wrote_idat = true;
        self.used = 0;
    }

    /// `png_write_finish_row` at the last row: `Z_FINISH` with no more input.
    fn finish(&mut self, out: &mut Vec<u8>) {
        self.compress(&[], z::Z_FINISH, out);
    }
}

/// A deflate stream as libpng's `png_deflate_claim` sets it up with `Z_DEFAULT_COMPRESSION`,
/// as the zlib KiCad's Linux packages link runs it. That is zlib-ng built as a zlib replacement
/// without its own strategies (Fedora's `zlib-ng-compat`, `-DWITH_NEW_STRATEGIES=OFF`), so
/// level 6 is `deflate_slow` with zlib's level 6 settings: good 8, lazy 16, nice 128, chain
/// 128. `zlib-rs` follows zlib-ng with its strategies, where level 6 is `deflate_medium`, so the
/// stream is made at level 7, its `deflate_slow`, and tuned to those settings with
/// `deflateTune`. Nothing else in `deflate_slow` reads the level, except the header, which
/// [`level_six_header`] puts right.
struct ZStream {
    /// Boxed: the stream state points back at it, so it can't move.
    strm: Box<z::z_stream>,
}

impl ZStream {
    fn new(window_bits: i32, strategy: i32) -> ZStream {
        let mut strm = Box::new(z::z_stream::default());
        // SAFETY: `strm` is a zeroed `z_stream` that outlives the state `deflateInit2_` makes
        // for it, and the version and size are this library's own.
        let ret = unsafe {
            z::deflateInit2_(
                &mut *strm,
                7,
                z::Z_DEFLATED,
                window_bits,
                8,
                strategy,
                z::zlibVersion(),
                std::mem::size_of::<z::z_stream>() as i32,
            )
        };
        assert_eq!(ret, z::Z_OK, "deflateInit2_");
        // SAFETY: the stream was initialised just above.
        let ret = unsafe { z::deflateTune(&mut *strm, 8, 16, 128, 128) };
        assert_eq!(ret, z::Z_OK, "deflateTune");
        ZStream { strm }
    }

    /// One `deflate` call over `input` into `output`: the bytes it read, the bytes it wrote and
    /// its return code.
    fn deflate(&mut self, input: &[u8], output: &mut [u8], flush: i32) -> (usize, usize, i32) {
        let strm = &mut *self.strm;
        strm.next_in = input.as_ptr();
        strm.avail_in = u32::try_from(input.len()).unwrap_or(u32::MAX);
        strm.next_out = output.as_mut_ptr();
        strm.avail_out = u32::try_from(output.len()).unwrap_or(u32::MAX);
        let (avail_in, avail_out) = (strm.avail_in, strm.avail_out);
        // SAFETY: the stream was initialised by `new`, and its input and output pointers name
        // live slices of the lengths given, which outlive the call.
        let ret = unsafe { z::deflate(strm, flush) };
        let read = (avail_in - strm.avail_in) as usize;
        let written = (avail_out - strm.avail_out) as usize;
        strm.next_in = std::ptr::null();
        strm.avail_in = 0;
        strm.next_out = std::ptr::null_mut();
        strm.avail_out = 0;
        (read, written, ret)
    }
}

impl Drop for ZStream {
    fn drop(&mut self) {
        // SAFETY: the stream was initialised by `new` and is ended once.
        unsafe { z::deflateEnd(&mut *self.strm) };
    }
}

/// The zlib header as deflate writes it at level 6: the level bits (`FLEVEL`) say 2, with the
/// check bits made again, where the stream above was made at level 7.
fn level_six_header(data: &mut [u8]) {
    if data.len() < 2 {
        return;
    }
    let cmf = u32::from(data[0]);
    let mut flg = 2 << 6;
    flg += 31 - ((cmf << 8) + flg) % 31;
    data[1] = flg as u8;
}

/// The sum `png_setup_*_row` minimises: each byte as a signed distance from zero.
fn sum(row: &[u8]) -> usize {
    row.iter()
        .map(|&v| {
            if v < 128 {
                usize::from(v)
            } else {
                256 - usize::from(v)
            }
        })
        .sum()
}

/// `optimize_cmf`: the zlib header of the first IDAT names the smallest window that holds
/// the image, which can be smaller than the one deflate was given.
fn optimize_cmf(data: &mut [u8], data_size: usize) {
    if data_size > 16384 || data.len() < 2 {
        return;
    }
    let mut z_cmf = u32::from(data[0]);
    if (z_cmf & 0x0f) != 8 || (z_cmf & 0xf0) > 0x70 {
        return;
    }
    let mut z_cinfo = z_cmf >> 4;
    let mut half_z_window_size = 1usize << (z_cinfo + 7);
    if data_size <= half_z_window_size {
        loop {
            half_z_window_size >>= 1;
            z_cinfo -= 1;
            if !(z_cinfo > 0 && data_size <= half_z_window_size) {
                break;
            }
        }
        z_cmf = (z_cmf & 0x0f) | (z_cinfo << 4);
        data[0] = z_cmf as u8;
        let mut tmp = u32::from(data[1]) & 0xe0;
        tmp += 0x1f - ((z_cmf << 8) + tmp) % 0x1f;
        data[1] = tmp as u8;
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A PNG with the given rows, written plainly (one IDAT, no filtering).
    fn png_of(
        width: u32,
        height: u32,
        depth: u8,
        colour_type: u8,
        rows: &[Vec<u8>],
        extra: &[(&[u8; 4], Vec<u8>)],
    ) -> Vec<u8> {
        let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
        let mut ihdr = width.to_be_bytes().to_vec();
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[depth, colour_type, 0, 0, 0]);
        write_chunk(&mut out, b"IHDR", &ihdr);
        for (kind, data) in extra {
            write_chunk(&mut out, kind, data);
        }
        let raw: Vec<u8> = rows
            .iter()
            .flat_map(|r| std::iter::once(0).chain(r.iter().copied()))
            .collect();
        let mut z = vec![0; raw.len() * 2 + 64];
        let (_, n, _) = ZStream::new(15, 0).deflate(&raw, &mut z, libz_rs_sys::Z_FINISH);
        write_chunk(&mut out, b"IDAT", &z[..n]);
        write_chunk(&mut out, b"IEND", &[]);
        out
    }

    /// A 7 by 5 RGBA PNG with a transparent column.
    pub(crate) fn rgba_image() -> Vec<u8> {
        let rows: Vec<Vec<u8>> = (0..5u8)
            .map(|y| {
                (0..7u8)
                    .flat_map(|x| [x * 30, y * 50, x ^ y, if x == 3 { 0 } else { 255 - y }])
                    .collect()
            })
            .collect();
        png_of(7, 5, 8, 6, &rows, &[])
    }

    #[test]
    fn mirror_twice_is_identity() {
        for direction in [FlipDirection::LeftRight, FlipDirection::TopBottom] {
            let start = Bitmap::read(&rgba_image()).unwrap();
            let mut image = start.clone();
            image.mirror(direction);
            assert_ne!(image, start);
            image.mirror(direction);
            assert_eq!(image, start);
        }
    }

    #[test]
    fn a_mirror_moves_each_pixel_across() {
        let start = Bitmap::read(&rgba_image()).unwrap();
        let mut lr = start.clone();
        lr.mirror(FlipDirection::LeftRight);
        let mut tb = start.clone();
        tb.mirror(FlipDirection::TopBottom);
        for y in 0..5 {
            for x in 0..7 {
                assert_eq!(lr.pixel(6 - x, y), start.pixel(x, y));
                assert_eq!(tb.pixel(x, 4 - y), start.pixel(x, y));
            }
        }
    }

    #[test]
    fn alpha_is_kept_only_when_a_pixel_is_not_opaque() {
        let opaque: Vec<Vec<u8>> = vec![vec![1, 2, 3, 255, 4, 5, 6, 255]];
        let image = Bitmap::read(&png_of(2, 1, 8, 6, &opaque, &[])).unwrap();
        assert!(image.alpha.is_none());
        let clear: Vec<Vec<u8>> = vec![vec![1, 2, 3, 255, 4, 5, 6, 7]];
        let image = Bitmap::read(&png_of(2, 1, 8, 6, &clear, &[])).unwrap();
        assert_eq!(image.alpha, Some(vec![255, 7]));
    }

    #[test]
    fn grey_and_low_bit_depths_expand_to_rgb() {
        // 4-bit grey 0x0 and 0xf, and a 16-bit grey whose high byte is kept.
        let image = Bitmap::read(&png_of(2, 1, 4, 0, &[vec![0x0f]], &[])).unwrap();
        assert_eq!(image.pixel(0, 0), [0, 0, 0, 255]);
        assert_eq!(image.pixel(1, 0), [255, 255, 255, 255]);
        let image = Bitmap::read(&png_of(1, 1, 16, 0, &[vec![0x12, 0xff]], &[])).unwrap();
        assert_eq!(image.pixel(0, 0), [0x12, 0x12, 0x12, 255]);
    }

    #[test]
    fn resolution_is_read_in_whole_centimetres_and_unknown_units_as_inches() {
        let phys = |x: u32, unit: u8| {
            let mut d = x.to_be_bytes().to_vec();
            d.extend_from_slice(&x.to_be_bytes());
            d.push(unit);
            d
        };
        let rows = vec![vec![1, 2, 3]];
        let image = Bitmap::read(&png_of(1, 1, 8, 2, &rows, &[(b"pHYs", phys(3779, 1))])).unwrap();
        assert_eq!(image.pixels_per_metre(), Some((3700, 3700)));
        let image = Bitmap::read(&png_of(1, 1, 8, 2, &rows, &[(b"pHYs", phys(2000, 0))])).unwrap();
        assert_eq!(image.pixels_per_metre(), Some((78740, 78740)));
        let image = Bitmap::read(&png_of(1, 1, 8, 2, &rows, &[])).unwrap();
        assert_eq!(image.pixels_per_metre(), None);
    }

    /// The PNGs a board's `(data ...)` tokens hold, in file order.
    fn images(text: &str) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        let mut rest = text;
        while let Some(start) = rest.find("(data") {
            let end = start + rest[start..].find(')').unwrap();
            let b64: String = rest[start..end].split('"').skip(1).step_by(2).collect();
            out.push(base64_decode(&b64));
            rest = &rest[end..];
        }
        out
    }

    #[test]
    fn a_flip_writes_the_png_kicad_writes() {
        // KiCad flipped a footprint holding an RGB image, a 4-bit grey one with a resolution
        // in unknown units, and a palette one with transparency: each mirrors top to bottom.
        let before = images(include_str!(
            "../../../corpus/edits/flip-image-footprint/before.kicad_pcb"
        ));
        let after = images(include_str!(
            "../../../corpus/edits/flip-image-footprint/after.kicad_pcb"
        ));
        for i in 0..3 {
            let mut image = Bitmap::read(&before[i]).unwrap();
            image.mirror(FlipDirection::TopBottom);
            assert!(image.write_png() == after[i], "image {i}: {image:?}");
        }
    }

    #[test]
    fn non_png_data_is_refused() {
        assert_eq!(
            Bitmap::read(b"\xff\xd8\xff\xe0JFIF"),
            Err(BitmapError::NotPng)
        );
        assert!(matches!(
            Bitmap::read(b"\x89PNG\r\n\x1a\nbroken"),
            Err(BitmapError::Decode(_))
        ));
    }

    fn base64_decode(text: &str) -> Vec<u8> {
        let value = |c: u8| match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            _ => 63,
        };
        let bytes: Vec<u8> = text.bytes().filter(|&c| c != b'=').map(value).collect();
        let mut out = Vec::new();
        for chunk in bytes.chunks(4) {
            let n = chunk
                .iter()
                .enumerate()
                .fold(0u32, |n, (i, &v)| n | (u32::from(v) << (18 - 6 * i)));
            out.extend_from_slice(&n.to_be_bytes()[1..chunk.len()]);
        }
        out
    }
}
