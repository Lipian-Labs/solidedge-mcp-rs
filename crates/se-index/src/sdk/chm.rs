// SPDX-License-Identifier: MIT OR Apache-2.0
//! The list of files a compiled help file holds, read from its own directory, so a decompile can
//! be checked for completeness: every page the help file lists must be in the output.
//!
//! A compiled help file (`ITSF` format) keeps a directory of every file it holds: after the
//! `ITSF` header, at the offset that header names, an `ITSP` header and a sequence of fixed-size
//! chunks; the `PMGL` ("listing") chunks hold the entries, each a name (UTF-8, `/`-rooted) and
//! three numbers (content section, offset, length), all lengths and numbers as `ENCINT`s
//! (7 bits per byte, most significant group first, high bit set on every byte but the last).
//! `PMGI` (index) chunks only speed lookups up and are skipped.
//!
//! The format is public knowledge (documented by the projects that read it); nothing here is
//! taken from Siemens material. The file is treated as hostile: every offset and length is
//! checked against the file and against [`MAX_DIRECTORY_BYTES`] / [`MAX_DIRECTORY_ENTRIES`]
//! before use, and nothing is indexed unchecked.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::SdkError;
use super::layout::has_extension;

/// Largest directory read from a help file, in bytes (64 MiB; the real one is under 2 MiB).
pub const MAX_DIRECTORY_BYTES: u64 = 64 * 1024 * 1024;
/// Most directory entries read from a help file (the real one has about 25,000).
pub const MAX_DIRECTORY_ENTRIES: usize = 1_000_000;

/// Size of the `ITSF` header fields read (up to and including the directory length).
const ITSF_FIELDS: usize = 88;
/// Size of the `ITSP` header fields read (up to and including the chunk count).
const ITSP_FIELDS: usize = 48;
/// Smallest and largest chunk size accepted.
const MIN_CHUNK: usize = 32;
const MAX_CHUNK: usize = 1024 * 1024;
/// Where the entries of a `PMGL` chunk start.
const PMGL_ENTRIES: usize = 20;

fn refused(chm: &Path, reason: impl Into<String>) -> SdkError {
    SdkError::NotRecognised {
        path: chm.to_path_buf(),
        reason: format!("its directory of files cannot be read: {}", reason.into()),
    }
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    let end = at.checked_add(4)?;
    let raw: [u8; 4] = bytes.get(at..end)?.try_into().ok()?;
    Some(u32::from_le_bytes(raw))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    let end = at.checked_add(8)?;
    let raw: [u8; 8] = bytes.get(at..end)?.try_into().ok()?;
    Some(u64::from_le_bytes(raw))
}

/// One `ENCINT` at `*at`, advancing `*at`; `None` when it runs past `end` or over 63 bits.
fn encint(bytes: &[u8], at: &mut usize, end: usize) -> Option<u64> {
    let mut value: u64 = 0;
    for _ in 0..9 {
        if *at >= end {
            return None;
        }
        let byte = *bytes.get(*at)?;
        *at = at.checked_add(1)?;
        value = value.checked_mul(128)?.checked_add(u64::from(byte & 0x7F))?;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// Read the fixed header fields: a file that ends first is not compiled help
/// ([`SdkError::NotRecognised`]); any other read failure keeps its cause ([`SdkError::Io`]).
fn read_header(reader: &mut impl Read, header: &mut [u8], chm: &Path) -> Result<(), SdkError> {
    reader.read_exact(header).map_err(|e| {
        if e.kind() == std::io::ErrorKind::UnexpectedEof {
            refused(chm, "the file is too short")
        } else {
            SdkError::io(chm, e)
        }
    })
}

/// Every file name in the help file's directory (`/`-rooted, as stored), in directory order.
///
/// # Errors
///
/// [`SdkError::Io`] when the file cannot be read; [`SdkError::NotRecognised`] when it is not a
/// compiled help file or its directory is malformed or over the caps.
pub fn listed_files(chm: &Path) -> Result<Vec<String>, SdkError> {
    let mut file = File::open(chm).map_err(|e| SdkError::io(chm, e))?;
    let size = file.metadata().map_err(|e| SdkError::io(chm, e))?.len();
    let mut header = [0u8; ITSF_FIELDS];
    read_header(&mut file, &mut header, chm)?;
    if header.get(..4) != Some(b"ITSF".as_slice()) {
        return Err(refused(chm, "it is not a compiled help file"));
    }
    let version = u32_at(&header, 4).unwrap_or(0);
    if !(2..=3).contains(&version) {
        return Err(refused(chm, format!("unknown format version {version}")));
    }
    let (Some(offset), Some(length)) = (u64_at(&header, 72), u64_at(&header, 80)) else {
        return Err(refused(chm, "the header is cut short"));
    };
    if length > MAX_DIRECTORY_BYTES || offset.checked_add(length).is_none_or(|end| end > size) {
        return Err(refused(chm, "the directory lies outside the file or is too large"));
    }
    let length = usize::try_from(length).map_err(|_| refused(chm, "the directory is too large"))?;
    file.seek(SeekFrom::Start(offset)).map_err(|e| SdkError::io(chm, e))?;
    let mut directory = vec![0u8; length];
    file.read_exact(&mut directory).map_err(|e| SdkError::io(chm, e))?;
    parse_directory(&directory).map_err(|reason| refused(chm, reason))
}

/// The entry names of an `ITSP` directory.
fn parse_directory(dir: &[u8]) -> Result<Vec<String>, &'static str> {
    if dir.len() < ITSP_FIELDS || dir.get(..4) != Some(b"ITSP".as_slice()) {
        return Err("no directory header");
    }
    let header = u32_at(dir, 8).ok_or("no directory header")?;
    let chunk = u32_at(dir, 16).ok_or("no directory header")?;
    let chunks = u32_at(dir, 44).ok_or("no directory header")?;
    let (Ok(header), Ok(chunk), Ok(chunks)) =
        (usize::try_from(header), usize::try_from(chunk), usize::try_from(chunks))
    else {
        return Err("directory sizes out of range");
    };
    if !(MIN_CHUNK..=MAX_CHUNK).contains(&chunk) {
        return Err("unusual chunk size");
    }
    let end = chunk.checked_mul(chunks).and_then(|all| all.checked_add(header));
    if end.is_none_or(|end| end > dir.len()) {
        return Err("the chunks run past the directory");
    }
    let mut names = Vec::new();
    for index in 0..chunks {
        let start =
            index.checked_mul(chunk).and_then(|o| o.checked_add(header)).ok_or("overflow")?;
        let body = dir.get(start..start.saturating_add(chunk)).ok_or("chunk out of range")?;
        if body.get(..4) != Some(b"PMGL".as_slice()) {
            continue;
        }
        let free = u32_at(body, 4).and_then(|f| usize::try_from(f).ok()).ok_or("bad chunk")?;
        let stop = chunk.checked_sub(free).filter(|s| *s >= PMGL_ENTRIES).ok_or("bad chunk")?;
        let mut at = PMGL_ENTRIES;
        while at < stop {
            let length = encint(body, &mut at, stop).ok_or("bad entry")?;
            let length = usize::try_from(length).map_err(|_| "bad entry")?;
            let name_end = at.checked_add(length).filter(|e| *e <= stop).ok_or("bad entry")?;
            let name = body.get(at..name_end).ok_or("bad entry")?;
            at = name_end;
            for _ in 0..3 {
                encint(body, &mut at, stop).ok_or("bad entry")?;
            }
            if names.len() >= MAX_DIRECTORY_ENTRIES {
                return Err("too many entries");
            }
            names.push(String::from_utf8_lossy(name).into_owned());
        }
    }
    Ok(names)
}

/// The pages a decompile writes into its output folder itself: the `.html` / `.htm` files at the
/// top of the help file's directory, by name (without the leading `/`), in directory order.
///
/// # Errors
///
/// As [`listed_files`].
pub fn listed_pages(chm: &Path) -> Result<Vec<String>, SdkError> {
    Ok(listed_files(chm)?
        .into_iter()
        .filter_map(|name| {
            let rest = name.strip_prefix('/')?;
            let is_page = !rest.is_empty()
                && !rest.contains('/')
                && (has_extension(rest, "html") || has_extension(rest, "htm"));
            is_page.then(|| rest.to_owned())
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_header_read_keeps_its_cause() {
        struct Broken;
        impl Read for Broken {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "invented failure"))
            }
        }
        let chm = Path::new("help.chm");
        let mut header = [0u8; ITSF_FIELDS];
        let err = read_header(&mut Broken, &mut header, chm).unwrap_err();
        assert!(
            matches!(&err, SdkError::Io { source, .. } if source.kind() == std::io::ErrorKind::PermissionDenied),
            "{err:?}"
        );
        assert_eq!(err.to_string(), "help.chm: invented failure");
        // A file that ends early is still "not compiled help".
        let err = read_header(&mut &b"ITSF"[..], &mut header, chm).unwrap_err();
        assert_eq!(
            err.to_string(),
            "help.chm is not a Solid Edge SDK source: its directory of files cannot be read: the \
             file is too short"
        );
    }

    #[test]
    fn encints_decode_and_stop_at_bounds() {
        let bytes = [0x81, 0x00, 0x7F, 0xFF];
        let mut at = 0;
        assert_eq!(encint(&bytes, &mut at, 4), Some(128));
        assert_eq!(at, 2);
        assert_eq!(encint(&bytes, &mut at, 4), Some(127));
        // A continuation byte at the end runs past the bound.
        assert_eq!(encint(&bytes, &mut at, 4), None);
        // More than nine bytes is refused.
        let long = [0xFFu8; 10];
        let mut at = 0;
        assert_eq!(encint(&long, &mut at, 10), None);
    }

    #[test]
    fn malformed_directories_are_refused_not_panicking() {
        assert!(parse_directory(b"").is_err());
        assert!(parse_directory(&[0u8; 64]).is_err());
        let mut dir = vec![0u8; ITSP_FIELDS];
        dir[..4].copy_from_slice(b"ITSP");
        dir[8..12].copy_from_slice(&48u32.to_le_bytes());
        dir[16..20].copy_from_slice(&4096u32.to_le_bytes());
        dir[44..48].copy_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(parse_directory(&dir), Err("the chunks run past the directory"));
        dir[16..20].copy_from_slice(&3u32.to_le_bytes());
        assert_eq!(parse_directory(&dir), Err("unusual chunk size"));
        // One chunk whose entry claims a name longer than the chunk.
        let mut dir = vec![0u8; ITSP_FIELDS + 64];
        dir[..4].copy_from_slice(b"ITSP");
        dir[8..12].copy_from_slice(&48u32.to_le_bytes());
        dir[16..20].copy_from_slice(&64u32.to_le_bytes());
        dir[44..48].copy_from_slice(&1u32.to_le_bytes());
        dir[48..52].copy_from_slice(b"PMGL");
        dir[52..56].copy_from_slice(&0u32.to_le_bytes());
        dir[68] = 0x7F;
        assert_eq!(parse_directory(&dir), Err("bad entry"));
    }
}
