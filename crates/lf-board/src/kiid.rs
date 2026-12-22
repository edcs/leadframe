// Ported from KiCad: common/kiid.cpp, include/kiid.h @ 2608f6001b
// Deliberate differences: KIID( std::string ) never fails and assigns a random UUID to text it can't parse; Kiid::parse returns None instead and leaves the choice to the caller, because this crate has no random source (it builds for wasm32). The string form is parsed by a port of boost::uuids::string_generator. Random and deterministic-string constructors are not ported yet.
// SPDX-License-Identifier: GPL-3.0-or-later

use std::fmt;

/// KiCad's stable item ID: a 128-bit UUID, compared and ordered by its bytes as in `KIID`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Kiid([u8; 16]);

/// Board items are keyed by their KIID.
pub type ItemId = Kiid;

impl Kiid {
    /// `KIID( 0 )`, the nil UUID.
    pub const fn nil() -> Kiid {
        Kiid([0; 16])
    }

    /// True for the nil UUID, which KiCad uses as its "no link" value (`niluuid`).
    pub fn is_nil(&self) -> bool {
        self.0 == [0; 16]
    }

    /// `KIID::FromBytes`.
    pub const fn from_bytes(bytes: [u8; 16]) -> Kiid {
        Kiid(bytes)
    }

    /// `KIID::AsBytes`.
    pub const fn as_bytes(&self) -> [u8; 16] {
        self.0
    }

    /// `KIID( const std::string& )`. Up to 8 hex digits is a legacy timestamp, which fills only
    /// the last 4 octets. Anything else goes through `boost::uuids::string_generator`.
    /// Returns `None` where KiCad would fall back to a random UUID.
    pub fn parse(text: &str) -> Option<Kiid> {
        if !text.is_empty() && text.len() <= 8 && text.bytes().all(|c| c.is_ascii_hexdigit()) {
            let mut bytes = [0u8; 16];
            for i in 0..4 {
                // The octets are taken from the right, so a short string fills the low ones.
                let end = text.len() as isize - 8 + i as isize * 2 + 2;
                let start = (end - 2).max(0);
                let end = end.max(0);
                let octet = &text[start as usize..end as usize];
                // strtol of an empty string is 0.
                bytes[i + 12] = u8::from_str_radix(octet, 16).unwrap_or(0);
            }
            return Some(Kiid(bytes));
        }
        string_generator(text).map(Kiid)
    }

    /// `KIID::AsString`: lowercase, hyphenated 8-4-4-4-12.
    pub fn as_string(&self) -> String {
        self.to_string()
    }

    /// `KIID::SniffTest`: true when the text has a UUID's length and only hex digits and `-`.
    pub fn sniff_test(candidate: &str) -> bool {
        candidate.chars().count() == 36
            && candidate.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
    }

    /// `KIID::IsLegacyTimestamp`.
    pub fn is_legacy_timestamp(&self) -> bool {
        self.0[8..12].iter().all(|&b| b == 0)
    }

    /// `KIID::AsLegacyTimestamp`.
    pub fn as_legacy_timestamp(&self) -> u32 {
        u32::from_be_bytes([self.0[12], self.0[13], self.0[14], self.0[15]])
    }

    /// `KIID::Increment`: adds one to the 128-bit value, carrying from the last byte. Used for a
    /// deterministic replacement when an ID is already taken.
    pub fn increment(&mut self) {
        for i in (0..16).rev() {
            self.0[i] = self.0[i].wrapping_add(1);
            if self.0[i] != 0 {
                break;
            }
        }
    }

    /// `KIID::FromName`: the name-based (SHA-1, version 5) UUID of `name` in KiCad's fixed
    /// namespace, as `boost::uuids::name_generator_sha1` makes it. The same name gives the same
    /// ID forever.
    pub fn from_name(name: &str) -> Kiid {
        use sha1::{Digest, Sha1};
        /// `nsUuid` in `KIID::FromName`.
        const NAMESPACE: Kiid = Kiid([
            0x8b, 0x8b, 0x58, 0xe2, 0x3d, 0x21, 0x4a, 0x24, 0x9d, 0xcf, 0x42, 0xe0, 0xf1, 0x40,
            0x01, 0xa2,
        ]);
        let mut hasher = Sha1::new();
        hasher.update(NAMESPACE.0);
        hasher.update(name.as_bytes());
        let digest = hasher.finalize();
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&digest[..16]);
        // The RFC 4122 variant, then version 5 (name-based, SHA-1).
        bytes[8] = (bytes[8] & 0xbf) | 0x80;
        bytes[6] = (bytes[6] & 0x0f) | 0x50;
        Kiid(bytes)
    }

    /// `KIID::Combine`: the bytewise XOR of two IDs.
    pub fn combine(a: &Kiid, b: &Kiid) -> Kiid {
        let mut out = [0u8; 16];
        for (i, o) in out.iter_mut().enumerate() {
            *o = a.0[i] ^ b.0[i];
        }
        Kiid(out)
    }
}

impl fmt::Display for Kiid {
    /// `boost::uuids::to_string`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut text = [0u8; 36];
        let mut at = 0;
        for (i, b) in self.0.iter().enumerate() {
            if matches!(i, 4 | 6 | 8 | 10) {
                text[at] = b'-';
                at += 1;
            }
            text[at] = HEX[usize::from(b >> 4)];
            text[at + 1] = HEX[usize::from(b & 0xf)];
            at += 2;
        }
        // Only ASCII hex digits and dashes were written.
        f.write_str(std::str::from_utf8(&text).map_err(|_| fmt::Error)?)
    }
}

/// `boost::uuids::string_generator`: 32 hex digits, optionally in braces, with dashes either
/// at all four of the 8-4-4-4-12 positions or at none of them.
fn string_generator(text: &str) -> Option<[u8; 16]> {
    let mut chars = text.chars();
    let mut c = chars.next()?;
    let has_open_brace = c == '{';
    if has_open_brace {
        c = chars.next()?;
    }
    let mut has_dashes = false;
    let mut bytes = [0u8; 16];
    for (i, byte) in bytes.iter_mut().enumerate() {
        if i == 4 {
            has_dashes = c == '-';
            if has_dashes {
                c = chars.next()?;
            }
        } else if has_dashes && matches!(i, 6 | 8 | 10) {
            if c != '-' {
                return None;
            }
            c = chars.next()?;
        }
        let hi = c.to_digit(16)?;
        c = chars.next()?;
        let lo = c.to_digit(16)?;
        *byte = (hi << 4 | lo) as u8;
        if i != 15 {
            c = chars.next()?;
        }
    }
    if has_open_brace && chars.next()? != '}' {
        return None;
    }
    if chars.next().is_some() {
        return None;
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uuid_round_trips_through_as_string() {
        let s = "0b2e7f3a-1c4d-4e5f-8a9b-0c1d2e3f4a5b";
        assert_eq!(Kiid::parse(s).unwrap().as_string(), s);
    }

    #[test]
    fn uppercase_braces_and_no_dashes_are_accepted_and_written_lowercase() {
        let want = "0b2e7f3a-1c4d-4e5f-8a9b-0c1d2e3f4a5b";
        for s in [
            "0B2E7F3A-1C4D-4E5F-8A9B-0C1D2E3F4A5B",
            "{0b2e7f3a-1c4d-4e5f-8a9b-0c1d2e3f4a5b}",
            "0b2e7f3a1c4d4e5f8a9b0c1d2e3f4a5b",
        ] {
            assert_eq!(Kiid::parse(s).unwrap().as_string(), want, "{s}");
        }
    }

    #[test]
    fn malformed_text_is_refused() {
        for s in [
            "",
            "0b2e7f3a-1c4d-4e5f-8a9b-0c1d2e3f4a5",
            "0b2e7f3a-1c4d-4e5f-8a9b-0c1d2e3f4a5b0",
            "0b2e7f3a-1c4d4e5f-8a9b-0c1d2e3f4a5b",
            "{0b2e7f3a-1c4d-4e5f-8a9b-0c1d2e3f4a5b",
            "0b2e7f3a-1c4d-4e5f-8a9b-0c1d2e3f4a5g",
            "123456789",
        ] {
            assert_eq!(Kiid::parse(s), None, "{s}");
        }
    }

    #[test]
    fn legacy_timestamp_fills_the_last_four_octets() {
        let id = Kiid::parse("5C2F1A3B").unwrap();
        assert_eq!(id.as_string(), "00000000-0000-0000-0000-00005c2f1a3b");
        assert!(id.is_legacy_timestamp());
        assert_eq!(id.as_legacy_timestamp(), 0x5C2F_1A3B);
    }

    #[test]
    fn short_legacy_timestamp_is_right_aligned_by_octet() {
        // KiCad takes the octets from the right; an odd leftover digit becomes its own octet.
        assert_eq!(
            Kiid::parse("ABC").unwrap().as_string(),
            "00000000-0000-0000-0000-000000000abc"
        );
        assert_eq!(Kiid::parse("1").unwrap().as_legacy_timestamp(), 1);
    }

    #[test]
    fn increment_carries() {
        let mut id = Kiid::parse("00000000-0000-0000-0000-0000000000ff").unwrap();
        id.increment();
        assert_eq!(id.as_string(), "00000000-0000-0000-0000-000000000100");
        let mut max = Kiid::from_bytes([0xff; 16]);
        max.increment();
        assert_eq!(max, Kiid::nil());
    }

    #[test]
    fn sniff_test_checks_shape_only() {
        assert!(Kiid::sniff_test("0b2e7f3a-1c4d-4e5f-8a9b-0c1d2e3f4a5b"));
        assert!(!Kiid::sniff_test("0b2e7f3a"));
        assert!(!Kiid::sniff_test("0b2e7f3a-1c4d-4e5f-8a9b-0c1d2e3f4a5z"));
    }

    #[test]
    fn ordering_is_bytewise() {
        let a = Kiid::parse("00000000-0000-0000-0000-000000000001").unwrap();
        let b = Kiid::parse("10000000-0000-0000-0000-000000000000").unwrap();
        assert!(a < b);
        assert_eq!(Kiid::combine(&a, &a), Kiid::nil());
    }

    /// Checked against Python's `uuid.uuid5`, another RFC 4122 implementation.
    #[test]
    fn from_name_is_a_version_5_uuid_in_kicads_namespace() {
        assert_eq!(
            Kiid::from_name("teardrop:F.Cu;100,200;300,400").to_string(),
            "c88db278-ed47-5340-8c76-4f41826cb891"
        );
        assert_eq!(
            Kiid::from_name("").to_string(),
            "a01baf89-6722-503b-945e-7ed6fd8c7ebf"
        );
    }
}
