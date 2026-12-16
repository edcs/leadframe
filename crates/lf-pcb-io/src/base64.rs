// Ported from KiCad: wxWidgets wxBase64Encode and wxBase64Decode (wx/base64.h), as common/io/kicad/kicad_io_utils.cpp (FormatStreamData) and the board parser use them @ 2608f6001b
// Deliberate differences: the decoder is wxBase64DecodeMode_Strict: it refuses any byte that is not in the alphabet, and padding anywhere but the end. It returns `None` where wxWidgets returns an empty buffer.
// SPDX-License-Identifier: GPL-3.0-or-later

//! Base64, as the board file stores images and embedded files.

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// `wxBase64Encode`: with padding, on one line.
pub fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16)
            | (u32::from(chunk.get(1).copied().unwrap_or(0)) << 8)
            | u32::from(chunk.get(2).copied().unwrap_or(0));
        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            ALPHABET[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            ALPHABET[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// `wxBase64Decode` in strict mode.
pub fn decode(text: &str) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    let end = bytes.iter().rposition(|b| *b != b'=').map_or(0, |p| p + 1);
    let (body, padding) = bytes.split_at(end);
    if padding.len() > 2 || (!padding.is_empty() && (body.len() + padding.len()) % 4 != 0) {
        return None;
    }
    let mut out = Vec::with_capacity(body.len() * 3 / 4);
    let (mut acc, mut bits) = (0u32, 0u32);
    for b in body {
        let v = ALPHABET.iter().position(|a| a == b)? as u32;
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1 << bits) - 1;
        }
    }
    // A lone leftover sextet carries no whole byte.
    if body.len() % 4 == 1 {
        return None;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_round_trips_every_padding_length() {
        for data in [&b""[..], b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar"] {
            assert_eq!(decode(&encode(data)).as_deref(), Some(data));
        }
        assert_eq!(encode(b"foob"), "Zm9vYg==");
    }

    #[test]
    fn it_refuses_bytes_outside_the_alphabet() {
        assert_eq!(decode("Zm9v Yg=="), None);
        assert_eq!(decode("Zm9v*g=="), None);
        assert_eq!(decode("Z"), None);
    }
}
