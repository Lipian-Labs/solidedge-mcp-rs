// SPDX-License-Identifier: MIT OR Apache-2.0
//! Turns the bytes of an IDL file into text without failing on any input.

/// Windows-1252 characters for the bytes `0x80..=0x9F`. The five bytes the code page leaves
/// undefined map to the C1 control of the same value, as Windows itself does.
const CP1252_HIGH: [char; 32] = [
    '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}', '\u{2021}',
    '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}', '\u{017D}', '\u{008F}',
    '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}', '\u{2022}', '\u{2013}', '\u{2014}',
    '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}', '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
];

/// Decodes IDL bytes: UTF-8 (BOM dropped), UTF-16 LE/BE (by BOM, or LE when the second byte is
/// zero), else Windows-1252.
pub(crate) fn decode(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return utf8_or_cp1252(rest);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return utf16(rest, u16::from_le_bytes);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return utf16(rest, u16::from_be_bytes);
    }
    if matches!((bytes.first(), bytes.get(1)), (Some(&a), Some(&0)) if a != 0) {
        return utf16(bytes, u16::from_le_bytes);
    }
    utf8_or_cp1252(bytes)
}

fn utf8_or_cp1252(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.to_owned(),
        Err(_) => bytes.iter().map(|&b| cp1252_char(b)).collect(),
    }
}

fn cp1252_char(byte: u8) -> char {
    byte.checked_sub(0x80)
        .and_then(|i| CP1252_HIGH.get(usize::from(i)))
        .copied()
        .unwrap_or_else(|| char::from(byte))
}

fn utf16(bytes: &[u8], unit: fn([u8; 2]) -> u16) -> String {
    let (pairs, _odd_byte) = bytes.as_chunks::<2>();
    let units: Vec<u16> = pairs.iter().copied().map(unit).collect();
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_with_and_without_bom() {
        assert_eq!(decode(b"abc"), "abc");
        assert_eq!(decode(b"\xEF\xBB\xBFab\xC3\xA9"), "ab\u{e9}");
    }

    #[test]
    fn invalid_utf8_reads_as_cp1252() {
        // 0x96 is an en dash, 0xE9 a small e with acute, 0x81 undefined.
        assert_eq!(decode(b"a\x96b\xE9\x81"), "a\u{2013}b\u{e9}\u{81}");
    }

    #[test]
    fn public_decoder_reads_bom_utf8_utf16le_and_cp1252() {
        use crate::idl::decode_idl_bytes;
        assert_eq!(decode_idl_bytes(b"\xEF\xBB\xBFlibrary \xC3\xA9"), "library \u{e9}");
        assert_eq!(decode_idl_bytes(b"\xFF\xFEl\x00i\x00b\x00\xE9\x00"), "lib\u{e9}");
        assert_eq!(decode_idl_bytes(b"caf\xE9 \x93q\x94"), "caf\u{e9} \u{201C}q\u{201D}");
    }

    #[test]
    fn utf16_by_bom_and_by_zero_bytes() {
        assert_eq!(decode(b"\xFF\xFEa\x00b\x00"), "ab");
        assert_eq!(decode(b"\xFE\xFF\x00a\x00b"), "ab");
        assert_eq!(decode(b"a\x00b\x00"), "ab");
        // A trailing odd byte is dropped.
        assert_eq!(decode(b"\xFF\xFEa\x00b"), "a");
    }
}
