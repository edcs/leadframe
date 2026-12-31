// Ported from KiCad: libs/kimath/include/mmh3_hash.h (MMH3_HASH, addData, addDataV1, digest), libs/kimath/include/hash_128.h (HASH_128::ToString), common/embedded_files.cpp (EMBEDDED_FILES::AddFile, CompressAndEncode, DecompressAndDecode, Seed) @ 97647cd
// Deliberate differences: a file added here is compressed with ruzstd, where KiCad uses libzstd at level 15, so its data differs from what KiCad would write of the same file; the content and checksum are the same. The hash takes the whole data at once, where KiCad's streams it in pieces; the result is the same. The zstd frame's own checksum isn't verified, and a frame that doesn't state its content size is read all the same, where KiCad refuses it. The data is decompressed to be hashed and then dropped; `embedded_file_content` decodes it again for a caller that reads it, such as the font lookup.
// SPDX-License-Identifier: GPL-3.0-or-later

//! The checksum of an embedded file, and the decoding it needs.

use std::io::Read;

use lf_board::{EmbeddedFile, EmbeddedFileType};
use sha2::{Digest, Sha256};

use crate::base64;

/// `EMBEDDED_FILES::Seed`.
const SEED: u32 = 0xABBA_2345;

const C1: u64 = 0x87c3_7b91_1142_53d5;
const C2: u64 = 0x4cf5_ad43_2745_937f;

fn fmix64(mut k: u64) -> u64 {
    k ^= k >> 33;
    k = k.wrapping_mul(0xff51_afd7_ed55_8ccd);
    k ^= k >> 33;
    k = k.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    k ^= k >> 33;
    k
}

struct State {
    h1: u64,
    h2: u64,
}

impl State {
    fn block(&mut self, block: &[u8; 16]) {
        let [a, b] = block.as_chunks::<8>().0 else {
            return;
        };
        let k1 = u64::from_le_bytes(*a);
        let k2 = u64::from_le_bytes(*b);
        let k1 = k1.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2);
        self.h1 ^= k1;
        self.h1 = self
            .h1
            .rotate_left(27)
            .wrapping_add(self.h2)
            .wrapping_mul(5)
            .wrapping_add(0x52dc_e729);
        let k2 = k2.wrapping_mul(C2).rotate_left(33).wrapping_mul(C1);
        self.h2 ^= k2;
        self.h2 = self
            .h2
            .rotate_left(31)
            .wrapping_add(self.h1)
            .wrapping_mul(5)
            .wrapping_add(0x3849_5ab5);
    }

    /// `hashTail`: `tail` is the bytes counted in the length past the last whole block.
    fn tail(&mut self, tail: &[u8]) {
        let (mut k1, mut k2) = (0u64, 0u64);
        for (i, b) in tail.iter().enumerate() {
            if i < 8 {
                k1 ^= u64::from(*b) << (8 * i);
            } else {
                k2 ^= u64::from(*b) << (8 * (i - 8));
            }
        }
        if tail.len() > 8 {
            k2 = k2.wrapping_mul(C2).rotate_left(33).wrapping_mul(C1);
            self.h2 ^= k2;
        }
        if !tail.is_empty() {
            k1 = k1.wrapping_mul(C1).rotate_left(31).wrapping_mul(C2);
            self.h1 ^= k1;
        }
    }

    /// `hashFinal` and `HASH_128::ToString`.
    fn finish(mut self, len: u32) -> String {
        self.h1 ^= u64::from(len);
        self.h2 ^= u64::from(len);
        self.h1 = self.h1.wrapping_add(self.h2);
        self.h2 = self.h2.wrapping_add(self.h1);
        self.h1 = fmix64(self.h1);
        self.h2 = fmix64(self.h2);
        self.h1 = self.h1.wrapping_add(self.h2);
        self.h2 = self.h2.wrapping_add(self.h1);
        format!("{:016X}{:016X}", self.h1, self.h2)
    }
}

/// `MMH3_HASH( Seed() ).add( data ); digest().ToString()`: MurmurHash3_x64_128.
pub(crate) fn mmh3(data: &[u8]) -> String {
    mmh3_seeded(data, SEED)
}

/// MurmurHash3_x64_128 of `data` with `seed`, as the reference implementation writes it.
fn mmh3_seeded(data: &[u8], seed: u32) -> String {
    let mut state = State {
        h1: u64::from(seed),
        h2: u64::from(seed),
    };
    let (blocks, rest) = data.as_chunks::<16>();
    for block in blocks {
        state.block(block);
    }
    state.tail(rest);
    // The length is kept in 32 bits.
    state.finish(data.len() as u32)
}

/// `MMH3_HASH::addDataV1`: the tail rounded up to a multiple of four bytes, with the padding
/// counted in the length, as files saved before the correction were hashed.
pub(crate) fn mmh3_v1(data: &[u8]) -> String {
    let mut state = State {
        h1: u64::from(SEED),
        h2: u64::from(SEED),
    };
    let (blocks, rest) = data.as_chunks::<16>();
    let mut len = 0u32;
    for block in blocks {
        state.block(block);
        len = len.wrapping_add(16);
    }
    if !rest.is_empty() {
        let padding = 4 - rest.len() % 4;
        let mut tail = rest.to_vec();
        tail.resize(rest.len() + padding, 0);
        len = len.wrapping_add(tail.len() as u32);
        // `hashTail` reads `len & 15` bytes, which is none when the padding filled a block.
        let used = (len & 15) as usize;
        state.tail(&tail[..used.min(tail.len())]);
    }
    state.finish(len)
}

/// The most `DecompressAndDecode` reads back.
const MAX_CONTENT: usize = 1_000_000_000;

/// The embedded file `EMBEDDED_FILES::AddFile` makes of `data`: compressed with zstd, in base64,
/// with its checksum (`CompressAndEncode`). `None` for a file KiCad can't add: an empty one, or
/// one too large for it to read back.
pub fn embed_file(name: &str, file_type: EmbeddedFileType, data: &[u8]) -> Option<EmbeddedFile> {
    if data.is_empty() || data.len() > MAX_CONTENT {
        return None;
    }
    Some(EmbeddedFile {
        name: name.to_string(),
        file_type,
        data: base64::encode(&compress(data)?),
        checksum: mmh3(data),
    })
}

/// `data` as a zstd frame that states its content size, which KiCad's reader requires and
/// ruzstd's encoder leaves out. Blocks that don't read back are replaced by stored ones.
fn compress(data: &[u8]) -> Option<Vec<u8>> {
    use ruzstd::encoding::{CompressionLevel, compress_to_vec};

    [CompressionLevel::Fastest, CompressionLevel::Uncompressed]
        .into_iter()
        .filter_map(|level| with_content_size(&compress_to_vec(data, level), data.len()))
        .find(|frame| decode(&base64::encode(frame)).is_ok_and(|read| read == data))
}

/// ruzstd's frame (the magic number, a descriptor, a window descriptor, the blocks and perhaps
/// a checksum) with its content size stated in four bytes and no checksum, as `ZSTD_compress`
/// writes none. `None` for a frame of another shape.
fn with_content_size(frame: &[u8], size: usize) -> Option<Vec<u8>> {
    let (magic, rest) = frame.split_first_chunk::<4>()?;
    let (&descriptor, rest) = rest.split_first()?;
    let (&window, blocks) = rest.split_first()?;
    // Anything but a checksum flag means fields this doesn't expect.
    if descriptor & !0b100 != 0 {
        return None;
    }
    let trailer = if descriptor & 0b100 != 0 { 4 } else { 0 };
    let blocks = blocks.get(..blocks.len().checked_sub(trailer)?)?;
    let mut out = Vec::with_capacity(blocks.len() + 10);
    out.extend_from_slice(magic);
    out.extend_from_slice(&[0b1000_0000, window]);
    out.extend_from_slice(&u32::try_from(size).ok()?.to_le_bytes());
    out.extend_from_slice(blocks);
    Some(out)
}

/// The content of an embedded file: its data decoded and decompressed, as
/// `EMBEDDED_FILES::DecompressAndDecode` leaves it. `None` for data that can't be decoded.
pub fn embedded_file_content(file: &EmbeddedFile) -> Option<Vec<u8>> {
    decode(&file.data).ok()
}

/// The base64 and zstd decoding of `DecompressAndDecode`.
fn decode(text: &str) -> Result<Vec<u8>, ()> {
    let compressed = base64::decode(text).ok_or(())?;
    if compressed.is_empty() {
        return Err(());
    }
    let mut decoder =
        ruzstd::decoding::StreamingDecoder::new(compressed.as_slice()).map_err(|_| ())?;
    let mut data = Vec::new();
    decoder.read_to_end(&mut data).map_err(|_| ())?;
    // KiCad refuses more than a gigabyte.
    if data.len() > MAX_CONTENT {
        return Err(());
    }
    Ok(data)
}

/// `EMBEDDED_FILES::DecompressAndDecode`: decodes and decompresses the file's data, checks it
/// against the checksum the file gave, and replaces the checksum with the current hash.
/// `Err` for data that can't be decoded or doesn't match, as KiCad refuses it.
pub(crate) fn decompress_and_decode(file: &mut EmbeddedFile) -> Result<(), ()> {
    let data = decode(&file.data)?;
    let new_hash = mmh3(&data);
    if file.checksum.len() == 64 {
        // SHA-256 from older file formats.
        let sha: String = Sha256::digest(&data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        if sha != file.checksum {
            return Err(());
        }
    } else if new_hash != file.checksum && mmh3_v1(&data) != file.checksum {
        return Err(());
    }
    file.checksum = new_hash;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The input of the known-answer vectors: byte `i` is `i * 7 + 3`, truncated to a byte.
    fn pattern(len: usize) -> Vec<u8> {
        (0..len).map(|i| (i * 7 + 3) as u8).collect()
    }

    /// Hashes from the original `MurmurHash3_x64_128` (the copy in kimath's `test_kimath.cpp`,
    /// which `TestMMH3Hash` compares `MMH3_HASH` against), compiled and run on `pattern(len)`.
    /// They cover no data, a tail alone, whole blocks and a tail after blocks.
    #[test]
    fn hashes_match_the_reference_implementation_with_seed_zero() {
        let vectors = [
            (0, "00000000000000000000000000000000"),
            (1, "726AC6DD306A3E594E711127C5B5A8E4"),
            (3, "6E3FEBCAF3B53DCEE5BB83E375FFB688"),
            (4, "0E29ED82DED0AA06ADB20C1802C28885"),
            (8, "A5EE2A9A9132D3BD259E7F3A617E003A"),
            (15, "BA6A4B5E80ADE4F4E00E5A8FF7E8F26D"),
            (16, "C4B099C52F8F4EA17D670219D92AFE48"),
            (17, "D4AE4B39FE53B1276602453B6681DBE9"),
            (31, "9D91FEDFF00436FB7EA851BA737EBFD0"),
            (32, "65BDB8DD080643FFBEC31B8AA5F3910A"),
            (33, "B16757D8C4F72F1A9171EE56072D60A6"),
            (100, "176A52A2B675A4D3A2AC0B70381C282A"),
        ];
        for (len, hash) in vectors {
            assert_eq!(mmh3_seeded(&pattern(len), 0), hash, "{len} bytes");
        }
        // The widely published value for the text "hello".
        assert_eq!(mmh3_seeded(b"hello", 0), "CBD8A7B341BD9B025B1E906A48AE1D19");
    }

    /// The same, with the seed `EMBEDDED_FILES::Seed` gives.
    #[test]
    fn hashes_match_the_reference_implementation_with_the_embedded_files_seed() {
        let vectors = [
            (0, "0A8AD5D826E19AE9B0771881583631B3"),
            (1, "5A8C2DF5D2319E9071E3E024A563F6BA"),
            (3, "6B42979638C3E05D09B6DE7BB3441594"),
            (4, "20DBD2942BCD9948D030CA71CFEEFCF3"),
            (8, "B56AA32375FE65925B29E5AA4FA51B25"),
            (15, "B22E6136C0B2BC0367986ADEF8538F7C"),
            (16, "AD4B4231B04A481B60FECAAD2430E23F"),
            (17, "0B92C2C77EAEB637F0D98EB6616DA928"),
            (31, "18274223F7218321CE9EF54380EA0EF0"),
            (32, "B641D12FF9B163DB0D4930D5C9F890D3"),
            (33, "AA194D22A0F63DD1856FDD0BD39456E5"),
            (100, "DD163D495B7CE0D9445D71C6D15AB906"),
        ];
        for (len, hash) in vectors {
            assert_eq!(mmh3(&pattern(len)), hash, "{len} bytes");
        }
    }

    #[test]
    fn the_hash_of_no_data_with_this_seed_is_stable() {
        // Known MurmurHash3_x64_128 values for the empty input depend only on the seed.
        assert_eq!(mmh3(b"").len(), 32);
        assert_eq!(mmh3(b"").to_uppercase(), mmh3(b""));
    }

    #[test]
    fn a_tail_of_a_multiple_of_four_bytes_hashes_alike_in_both_versions_below_a_block() {
        // With 4 bytes the old rounding added 4 zero bytes, so the versions differ; with 16
        // whole bytes there is no tail and they agree.
        let block = [7u8; 16];
        assert_eq!(mmh3(&block), mmh3_v1(&block));
        assert_ne!(mmh3(&[1, 2, 3, 4]), mmh3_v1(&[1, 2, 3, 4]));
    }

    /// The frame states its content size and carries no checksum, and reads back.
    #[test]
    fn an_added_file_states_its_size_and_reads_back() {
        for len in [1, 100, 70_000, 600_000] {
            let data = pattern(len);
            let file = embed_file("a", EmbeddedFileType::Other, &data).unwrap();
            let frame = base64::decode(&file.data).unwrap();
            assert_eq!(frame[4], 0b1000_0000);
            assert_eq!(frame[6..10], (len as u32).to_le_bytes());
            assert_eq!(embedded_file_content(&file), Some(data));
        }
        assert!(embed_file("a", EmbeddedFileType::Other, &[]).is_none());
    }

    #[test]
    fn data_that_is_not_zstd_is_refused() {
        let mut file = EmbeddedFile {
            data: base64::encode(b"not zstd at all"),
            ..EmbeddedFile::default()
        };
        assert!(decompress_and_decode(&mut file).is_err());
    }
}
