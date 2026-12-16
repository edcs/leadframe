// Ported from KiCad: common/bitmap_base.cpp (BITMAP_BASE::updatePPI, and the m_ppi default) @ 2608f6001b
// Deliberate differences: KiCad decodes the whole image with wxImage and reads its size and resolution options; this reads only the PNG (IHDR, pHYs) or JPEG (JFIF APP0, SOF) header, and any other format has no size. A PNG's pixels per metre are taken as wxWidgets reads them, as pixels per centimetre over 100.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The size and resolution of a reference image, read from its file header.

use lf_geom::ki_round;

/// What an image file says about its size and resolution.
pub struct ImageHeader {
    pub width: u32,
    pub height: u32,
    pub ppi: i32,
}

/// `BITMAP_BASE::m_ppi`'s default.
pub const DEFAULT_PPI: i32 = 300;

/// Reads a PNG's or JPEG's size and resolution from its header, as `updatePPI` takes the
/// resolution: pixels per centimetre times 2.54, or dots per inch.
pub fn image_header(data: &[u8]) -> Option<ImageHeader> {
    let be16 = |b: &[u8], i: usize| -> Option<u32> {
        Some(u32::from(u16::from_be_bytes(
            b.get(i..i + 2)?.try_into().ok()?,
        )))
    };
    let be32 = |b: &[u8], i: usize| -> Option<u32> {
        Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?))
    };
    let from_res = |res: f64, per_cm: bool| -> Option<i32> {
        (res > 1.0).then(|| ki_round(if per_cm { res * 2.54 } else { res }))
    };
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        let (mut width, mut height, mut ppi) = (None, None, DEFAULT_PPI);
        let mut i = 8;
        while i + 8 <= data.len() {
            let len = be32(data, i)? as usize;
            let kind = data.get(i + 4..i + 8)?;
            let body = i + 8;
            match kind {
                b"IHDR" => {
                    width = be32(data, body);
                    height = be32(data, body + 4);
                }
                // Pixels per metre, which wxWidgets reads as pixels per centimetre.
                b"pHYs" if data.get(body + 8) == Some(&1) => {
                    if let Some(p) = from_res(f64::from(be32(data, body)?) / 100.0, true) {
                        ppi = p;
                    }
                }
                b"IDAT" | b"IEND" => break,
                _ => {}
            }
            i = body.checked_add(len)?.checked_add(4)?;
        }
        return Some(ImageHeader {
            width: width?,
            height: height?,
            ppi,
        });
    }
    if data.starts_with(&[0xFF, 0xD8]) {
        let mut ppi = DEFAULT_PPI;
        let mut i = 2;
        while i + 4 <= data.len() {
            if data[i] != 0xFF {
                return None;
            }
            let marker = data[i + 1];
            let len = be16(data, i + 2)? as usize;
            let body = i + 4;
            match marker {
                0xE0 if data.get(body..body + 5) == Some(b"JFIF\0") => {
                    let units = *data.get(body + 7)?;
                    let density = f64::from(be16(data, body + 8)?);
                    if (units == 1 || units == 2)
                        && let Some(p) = from_res(density, units == 2)
                    {
                        ppi = p;
                    }
                }
                0xC0..=0xCF if marker != 0xC4 && marker != 0xC8 && marker != 0xCC => {
                    return Some(ImageHeader {
                        height: be16(data, body + 1)?,
                        width: be16(data, body + 3)?,
                        ppi,
                    });
                }
                _ => {}
            }
            i = i + 2 + len;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn png_header_gives_size_and_resolution() {
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend(13u32.to_be_bytes());
        png.extend(b"IHDR");
        png.extend(640u32.to_be_bytes());
        png.extend(480u32.to_be_bytes());
        png.extend([8, 6, 0, 0, 0]);
        png.extend([0; 4]);
        png.extend(9u32.to_be_bytes());
        png.extend(b"pHYs");
        // 5906 pixels per metre is 150 PPI.
        png.extend(5906u32.to_be_bytes());
        png.extend(5906u32.to_be_bytes());
        png.push(1);
        png.extend([0; 4]);
        let h = image_header(&png).unwrap();
        assert_eq!((h.width, h.height, h.ppi), (640, 480, 150));
    }

    #[test]
    fn jpeg_header_gives_size_and_density() {
        let mut jpg = vec![0xFF, 0xD8];
        // JFIF APP0: 72 dots per inch.
        jpg.extend([0xFF, 0xE0, 0, 16]);
        jpg.extend(b"JFIF\0");
        jpg.extend([1, 2, 1, 0, 72, 0, 72, 0, 0]);
        // SOF0: 8 bits, 100 high, 200 wide.
        jpg.extend([0xFF, 0xC0, 0, 11, 8, 0, 100, 0, 200, 3, 0, 0, 0, 0]);
        let h = image_header(&jpg).unwrap();
        assert_eq!((h.width, h.height, h.ppi), (200, 100, 72));
        assert!(image_header(b"GIF89a").is_none());
    }
}
