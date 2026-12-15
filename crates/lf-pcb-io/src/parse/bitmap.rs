// Ported from KiCad: common/bitmap_base.cpp (BITMAP_BASE::updatePPI, GetLegacyPPI, ReadImageFile, SetImage) @ 2608f6001b
// Deliberate differences: KiCad hands the bytes to wxWidgets, which decodes the whole image. This reads only what the board needs of it: that the bytes are a PNG or a JPEG with a size, and the pixel density the file declares (the `pHYs` chunk of a PNG, the density of a JFIF header), which wxWidgets turns into the resolution options `updatePPI` reads. Another image format is refused, where wxWidgets would read it; a PNG whose chunks fail their checksum is not refused.
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the board reads from an image's bytes.

use lf_geom::ki_round;

/// `BITMAP_BASE::m_ppi` before an image says otherwise.
pub(crate) const DEFAULT_PPI: i32 = 300;

/// The size and pixel density of an image file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ImageInfo {
    /// `wxIMAGE_OPTION_RESOLUTIONX`, with whether its unit is pixels per centimetre
    /// (`wxIMAGE_RESOLUTION_CM`) rather than per inch.
    resolution: Option<(f64, bool)>,
}

impl ImageInfo {
    /// `updatePPI`: the pixel density from the declared resolution, or `current` when the
    /// image declares none.
    pub(crate) fn ppi(&self, current: i32) -> i32 {
        match self.resolution {
            Some((dpi_x, per_cm)) if dpi_x > 1.0 => {
                if per_cm {
                    ki_round(dpi_x * 2.54)
                } else {
                    ki_round(dpi_x)
                }
            }
            _ => current,
        }
    }

    /// `GetLegacyPPI`: what KiCad worked out before it stopped truncating pixels per
    /// centimetre, which `GetOptionInt` did on the way.
    pub(crate) fn legacy_ppi(&self, current: i32) -> i32 {
        match self.resolution {
            Some((dpi_x, per_cm)) if dpi_x.trunc() > 1.0 => {
                let truncated = dpi_x.trunc();
                if per_cm {
                    ki_round(truncated * 2.54)
                } else {
                    truncated as i32
                }
            }
            _ => current,
        }
    }
}

/// Reads an image file's size and declared resolution, or `None` when it isn't a PNG or JPEG
/// with a size.
pub(crate) fn read_image_info(data: &[u8]) -> Option<ImageInfo> {
    if data.starts_with(b"\x89PNG\r\n\x1a\n") {
        read_png(data)
    } else if data.starts_with(&[0xff, 0xd8]) {
        read_jpeg(data)
    } else {
        None
    }
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

fn read_png(data: &[u8]) -> Option<ImageInfo> {
    let mut at = 8;
    let mut sized = false;
    let mut resolution = None;
    while at + 8 <= data.len() {
        let len = be32(&data[at..]) as usize;
        let kind = &data[at + 4..at + 8];
        let body = data.get(at + 8..at + 8 + len)?;
        match kind {
            b"IHDR" => {
                if body.len() < 13 || be32(body) == 0 || be32(&body[4..]) == 0 {
                    return None;
                }
                sized = true;
            }
            // Pixels per metre; wxWidgets keeps it as pixels per centimetre.
            b"pHYs" if body.len() >= 9 && body[8] == 1 => {
                resolution = Some((f64::from(be32(body)) / 100.0, true));
            }
            b"IDAT" | b"IEND" => break,
            _ => {}
        }
        at += 12 + len;
    }
    sized.then_some(ImageInfo { resolution })
}

fn read_jpeg(data: &[u8]) -> Option<ImageInfo> {
    let mut at = 2;
    let mut sized = false;
    let mut resolution = None;
    while at + 4 <= data.len() {
        if data[at] != 0xff {
            return None;
        }
        let marker = data[at + 1];
        if marker == 0xff {
            at += 1;
            continue;
        }
        if marker == 0xd9 || marker == 0xda {
            break;
        }
        let len = usize::from(u16::from_be_bytes([data[at + 2], data[at + 3]]));
        let body = data.get(at + 4..at + 2 + len)?;
        match marker {
            0xe0 if body.len() >= 12 && body.starts_with(b"JFIF\0") => {
                let x = f64::from(u16::from_be_bytes([body[8], body[9]]));
                match body[7] {
                    1 => resolution = Some((x, false)),
                    2 => resolution = Some((x, true)),
                    _ => {}
                }
            }
            0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) && body.len() >= 5 => {
                let (h, w) = (
                    u16::from_be_bytes([body[1], body[2]]),
                    u16::from_be_bytes([body[3], body[4]]),
                );
                if h == 0 || w == 0 {
                    return None;
                }
                sized = true;
            }
            _ => {}
        }
        at += 2 + len;
    }
    sized.then_some(ImageInfo { resolution })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(phys: Option<(u32, u8)>) -> Vec<u8> {
        let mut v = b"\x89PNG\r\n\x1a\n".to_vec();
        let chunk = |v: &mut Vec<u8>, kind: &[u8], body: &[u8]| {
            v.extend((body.len() as u32).to_be_bytes());
            v.extend(kind);
            v.extend(body);
            v.extend([0; 4]);
        };
        let mut ihdr = Vec::new();
        ihdr.extend(2u32.to_be_bytes());
        ihdr.extend(3u32.to_be_bytes());
        ihdr.extend([8, 2, 0, 0, 0]);
        chunk(&mut v, b"IHDR", &ihdr);
        if let Some((ppm, unit)) = phys {
            let mut body = Vec::new();
            body.extend(ppm.to_be_bytes());
            body.extend(ppm.to_be_bytes());
            body.push(unit);
            chunk(&mut v, b"pHYs", &body);
        }
        chunk(&mut v, b"IEND", &[]);
        v
    }

    #[test]
    fn a_png_with_a_density_has_the_ppi_kicad_derives() {
        // 3780 pixels per metre is 37.8 per centimetre: 96 dpi, where truncating to 37 gave 94.
        let info = read_image_info(&png(Some((3780, 1)))).unwrap();
        assert_eq!(info.ppi(DEFAULT_PPI), 96);
        assert_eq!(info.legacy_ppi(DEFAULT_PPI), 94);
        let info = read_image_info(&png(Some((11811, 1)))).unwrap();
        assert_eq!(info.ppi(DEFAULT_PPI), 300);
    }

    #[test]
    fn a_png_without_a_density_keeps_the_default() {
        let info = read_image_info(&png(None)).unwrap();
        assert_eq!(info.ppi(DEFAULT_PPI), 300);
        assert_eq!(info.legacy_ppi(DEFAULT_PPI), 300);
    }

    #[test]
    fn other_bytes_are_not_an_image() {
        assert!(read_image_info(b"not an image").is_none());
        assert!(read_image_info(b"\x89PNG\r\n\x1a\n").is_none());
    }
}
