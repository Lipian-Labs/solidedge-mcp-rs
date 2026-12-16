// SPDX-License-Identifier: MIT OR Apache-2.0
//! A preflight on a zip archive's end-of-central-directory record, read before the archive is
//! handed to the zip reader, so an archive that claims too many entries or too large a central
//! directory is refused without being parsed.
//!
//! The zip reader (`zip` 9.9) parses the whole central directory when an archive is opened. It
//! bounds its up-front allocation by the declared directory size (at least 46 bytes per entry)
//! and offset, but it still reads up to the declared number of headers, so its work is bounded
//! only by the file size, not by this crate's caps. This preflight applies the caps first.

use std::io::{self, Read, Seek, SeekFrom};

/// Signature of the classic end-of-central-directory record.
const EOCD_SIG: u32 = 0x0605_4b50;
/// Signature of the zip64 end-of-central-directory locator.
const LOCATOR_SIG: u32 = 0x0706_4b50;
/// Signature of the zip64 end-of-central-directory record.
const EOCD64_SIG: u32 = 0x0606_4b50;
/// Size of the classic record without its comment.
const EOCD_LEN: usize = 22;
/// Size of the zip64 locator.
const LOCATOR_LEN: usize = 20;
/// Size of the zip64 record's fixed part.
const EOCD64_LEN: usize = 56;
/// Longest archive comment.
const MAX_COMMENT: usize = 0xFFFF;

/// What the end-of-central-directory record declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Directory {
    /// Number of entries in the central directory.
    pub entries: u64,
    /// Size of the central directory in bytes.
    pub size: u64,
    /// Whether the values came from a zip64 record.
    pub zip64: bool,
}

/// Why the record could not be read.
#[derive(Debug)]
pub(crate) enum EocdError {
    /// Reading the file failed.
    Io(io::Error),
    /// No end-of-central-directory record was found, or the zip64 record it points to is
    /// missing or cut off.
    Malformed(&'static str),
}

fn u16_at(buf: &[u8], at: usize) -> Option<u16> {
    let bytes = buf.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes(bytes.try_into().ok()?))
}

fn u32_at(buf: &[u8], at: usize) -> Option<u32> {
    let bytes = buf.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes(bytes.try_into().ok()?))
}

fn u64_at(buf: &[u8], at: usize) -> Option<u64> {
    let bytes = buf.get(at..at.checked_add(8)?)?;
    Some(u64::from_le_bytes(bytes.try_into().ok()?))
}

fn read_exact_at<R: Read + Seek>(
    reader: &mut R,
    at: u64,
    len: usize,
) -> Result<Vec<u8>, EocdError> {
    reader.seek(SeekFrom::Start(at)).map_err(EocdError::Io)?;
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).map_err(|e| {
        if e.kind() == io::ErrorKind::UnexpectedEof {
            EocdError::Malformed("the zip64 end-of-central-directory record is cut off")
        } else {
            EocdError::Io(e)
        }
    })?;
    Ok(buf)
}

/// Read what the archive's end-of-central-directory record declares.
///
/// The record is searched for in the last 64 KiB + 22 bytes, from the end backwards; a
/// candidate only counts when its comment length reaches exactly to the end of the file, so a
/// signature inside the comment is skipped. When the record holds the zip64 sentinel values,
/// the zip64 locator just before it and the zip64 record it points to are read instead.
pub(crate) fn read_directory<R: Read + Seek>(reader: &mut R) -> Result<Directory, EocdError> {
    let len = reader.seek(SeekFrom::End(0)).map_err(EocdError::Io)?;
    let max_tail = u64::try_from(EOCD_LEN.saturating_add(MAX_COMMENT)).unwrap_or(u64::MAX);
    let tail_len = len.min(max_tail);
    let tail_start = len.saturating_sub(tail_len);
    let tail = read_exact_at(reader, tail_start, usize::try_from(tail_len).unwrap_or(0))?;
    let Some(last) = tail.len().checked_sub(EOCD_LEN) else {
        return Err(EocdError::Malformed("no end-of-central-directory record"));
    };
    let found = (0..=last).rev().find(|&at| {
        u32_at(&tail, at) == Some(EOCD_SIG)
            && u16_at(&tail, at.saturating_add(20))
                .map(usize::from)
                .and_then(|comment| at.checked_add(EOCD_LEN)?.checked_add(comment))
                == Some(tail.len())
    });
    let Some(at) = found else {
        return Err(EocdError::Malformed("no end-of-central-directory record"));
    };
    let field = |offset: usize| at.checked_add(offset);
    let (Some(entries), Some(size), Some(offset)) = (
        field(10).and_then(|o| u16_at(&tail, o)),
        field(12).and_then(|o| u32_at(&tail, o)),
        field(16).and_then(|o| u32_at(&tail, o)),
    ) else {
        return Err(EocdError::Malformed("no end-of-central-directory record"));
    };
    if entries != u16::MAX && size != u32::MAX && offset != u32::MAX {
        return Ok(Directory { entries: u64::from(entries), size: u64::from(size), zip64: false });
    }
    // Zip64: the locator sits right before the classic record.
    let record_at = tail_start.saturating_add(u64::try_from(at).unwrap_or(u64::MAX));
    let Some(locator_at) = record_at.checked_sub(u64::try_from(LOCATOR_LEN).unwrap_or(u64::MAX))
    else {
        return Err(EocdError::Malformed("the zip64 end-of-central-directory locator is missing"));
    };
    let locator = read_exact_at(reader, locator_at, LOCATOR_LEN)?;
    if u32_at(&locator, 0) != Some(LOCATOR_SIG) {
        return Err(EocdError::Malformed("the zip64 end-of-central-directory locator is missing"));
    }
    let Some(eocd64_at) = u64_at(&locator, 8) else {
        return Err(EocdError::Malformed("the zip64 end-of-central-directory locator is missing"));
    };
    if eocd64_at > locator_at {
        return Err(EocdError::Malformed("the zip64 end-of-central-directory record is cut off"));
    }
    let record = read_exact_at(reader, eocd64_at, EOCD64_LEN)?;
    match (u32_at(&record, 0), u64_at(&record, 32), u64_at(&record, 40)) {
        (Some(EOCD64_SIG), Some(entries), Some(size)) => {
            Ok(Directory { entries, size, zip64: true })
        }
        _ => Err(EocdError::Malformed("the zip64 end-of-central-directory record is missing")),
    }
}

#[cfg(test)]
#[allow(clippy::arithmetic_side_effects, clippy::cast_possible_truncation)]
mod tests {
    use std::io::Cursor;

    use super::*;

    fn eocd(entries: u16, size: u32, offset: u32, comment: &[u8]) -> Vec<u8> {
        let mut out = EOCD_SIG.to_le_bytes().to_vec();
        out.extend_from_slice(&[0, 0, 0, 0]); // disk numbers
        out.extend_from_slice(&entries.to_le_bytes());
        out.extend_from_slice(&entries.to_le_bytes());
        out.extend_from_slice(&size.to_le_bytes());
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&(comment.len() as u16).to_le_bytes());
        out.extend_from_slice(comment);
        out
    }

    fn read(bytes: Vec<u8>) -> Result<Directory, EocdError> {
        read_directory(&mut Cursor::new(bytes))
    }

    #[test]
    fn classic_record() {
        let mut bytes = vec![0xAA; 100]; // stands in for entries and central directory
        bytes.extend(eocd(3, 150, 10, b""));
        assert_eq!(read(bytes).unwrap(), Directory { entries: 3, size: 150, zip64: false });
    }

    #[test]
    fn a_signature_inside_the_comment_is_skipped() {
        // The comment holds a fake record whose comment length does not reach the end.
        let mut comment = eocd(60_000, 1, 2, b"");
        comment.extend_from_slice(b" and more comment");
        let mut bytes = vec![0u8; 10];
        bytes.extend(eocd(2, 92, 0, &comment));
        assert_eq!(read(bytes).unwrap(), Directory { entries: 2, size: 92, zip64: false });
    }

    #[test]
    fn zip64_record() {
        let mut bytes = vec![0u8; 16];
        let eocd64_at = bytes.len() as u64;
        bytes.extend_from_slice(&EOCD64_SIG.to_le_bytes());
        bytes.extend_from_slice(&44u64.to_le_bytes()); // size of the rest of the record
        bytes.extend_from_slice(&[45, 0, 45, 0]); // versions
        bytes.extend_from_slice(&[0; 8]); // disk numbers
        bytes.extend_from_slice(&7_000_000u64.to_le_bytes()); // entries on this disk
        bytes.extend_from_slice(&7_000_000u64.to_le_bytes()); // entries
        bytes.extend_from_slice(&123_456_789u64.to_le_bytes()); // directory size
        bytes.extend_from_slice(&0u64.to_le_bytes()); // directory offset
        bytes.extend_from_slice(&LOCATOR_SIG.to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&eocd64_at.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend(eocd(u16::MAX, u32::MAX, u32::MAX, b""));
        assert_eq!(
            read(bytes).unwrap(),
            Directory { entries: 7_000_000, size: 123_456_789, zip64: true }
        );
    }

    #[test]
    fn zip64_sentinels_without_a_locator_are_malformed() {
        let mut bytes = vec![0u8; 40];
        bytes.extend(eocd(u16::MAX, 10, 0, b""));
        assert!(matches!(read(bytes), Err(EocdError::Malformed(_))));
    }

    #[test]
    fn truncated_or_missing_records_are_malformed() {
        assert!(matches!(read(Vec::new()), Err(EocdError::Malformed(_))));
        assert!(matches!(read(vec![0u8; 21]), Err(EocdError::Malformed(_))));
        let mut cut = eocd(1, 46, 0, b"a comment");
        cut.truncate(cut.len() - 3); // the comment no longer reaches the declared length
        assert!(matches!(read(cut), Err(EocdError::Malformed(_))));
        assert!(matches!(
            read(b"PK\x03\x04 not a whole archive".to_vec()),
            Err(EocdError::Malformed(_))
        ));
    }
}
