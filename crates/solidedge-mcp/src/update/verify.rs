// SPDX-License-Identifier: MIT OR Apache-2.0
//! Checking a downloaded package before anything runs it.
//!
//! Today the only check is the SHA-256 against the release's `.sha256` file, fetched over HTTPS
//! from the same release: it proves the file arrived intact, not who made it (the package is
//! not code-signed). [`verify_package`] is the one place that decides; a signature check
//! (Authenticode) would be a second step there, after the checksum, adding to [`Verified`].

use std::fmt::Write as _;
use std::fs::File;
use std::io;
use std::path::Path;

use sha2::{Digest, Sha256};

/// The length of a SHA-256 digest in hexadecimal digits.
const SHA256_HEX_LEN: usize = 64;

/// What the user is told the check proves.
pub const TRUST_NOTE: &str = "The package is checked against the SHA-256 checksum published \
     with the same release over HTTPS. That proves the file arrived intact, not who made it: \
     the package is not code-signed.";

/// Reads a `.sha256` file: one line `<64 hex digits>  <file name>` (the `sha256sum` format; a
/// `*` before the name, binary mode, is accepted). The name must be `expected_name`. Returns
/// the digest in lower case.
///
/// # Errors
///
/// A message saying what is wrong with the file.
pub fn parse_checksum_file(text: &str, expected_name: &str) -> Result<String, String> {
    let line = text.lines().next().unwrap_or_default().trim();
    let (digest, name) = line
        .split_once(char::is_whitespace)
        .ok_or_else(|| "the checksum file is not \"<digest>  <file name>\"".to_owned())?;
    let name = name.trim_start();
    let name = name.strip_prefix('*').unwrap_or(name);
    let is_hex = digest.len() == SHA256_HEX_LEN && digest.bytes().all(|b| b.is_ascii_hexdigit());
    if !is_hex {
        return Err("the checksum file does not start with a SHA-256 digest".to_owned());
    }
    if name != expected_name {
        return Err(format!("the checksum file is for \"{name}\", not \"{expected_name}\""));
    }
    Ok(digest.to_ascii_lowercase())
}

/// The SHA-256 of the file at `path`, in lower-case hexadecimal.
///
/// # Errors
///
/// The error of opening or reading the file.
pub fn sha256_file(path: &Path) -> io::Result<String> {
    let mut hasher = Sha256::new();
    io::copy(&mut File::open(path)?, &mut hasher)?;
    let mut hex = String::with_capacity(SHA256_HEX_LEN);
    for byte in hasher.finalize().iter() {
        // Writing to a String cannot fail.
        let _ = write!(hex, "{byte:02x}");
    }
    Ok(hex)
}

/// What a package passed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    /// Its SHA-256, equal to the published one.
    pub sha256: String,
}

/// Why a package must not be run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rejected {
    /// The checksum differs.
    Mismatch {
        /// The published digest.
        expected: String,
        /// The downloaded file's digest.
        actual: String,
    },
    /// The file could not be read.
    Unreadable(String),
}

/// Checks the package at `path` against the published `expected` digest (lower case).
///
/// # Errors
///
/// [`Rejected`] when the package must not be run.
pub fn verify_package(path: &Path, expected: &str) -> Result<Verified, Rejected> {
    let actual = sha256_file(path).map_err(|err| Rejected::Unreadable(err.to_string()))?;
    if actual != expected {
        return Err(Rejected::Mismatch { expected: expected.to_owned(), actual });
    }
    Ok(Verified { sha256: actual })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::Scratch;
    use crate::update::testing::ABC_SHA256;

    const NAME: &str = "solidedge-mcp-1.2.3-x64.msi";

    #[test]
    fn the_sha256sum_line_is_read() {
        let upper = ABC_SHA256.to_ascii_uppercase();
        let table = [
            format!("{ABC_SHA256}  {NAME}\n"),
            format!("{ABC_SHA256} *{NAME}"),
            format!("{upper}  {NAME}\r\n"),
            format!("{ABC_SHA256}\t{NAME}\nsecond line ignored"),
        ];
        for text in table {
            assert_eq!(parse_checksum_file(&text, NAME).as_deref(), Ok(ABC_SHA256), "{text:?}");
        }
    }

    #[test]
    fn other_checksum_files_are_refused() {
        let short = &ABC_SHA256[1..];
        let not_hex = ABC_SHA256.replace('a', "g");
        let table = [
            (String::new(), "is not"),
            (ABC_SHA256.to_owned(), "is not"),
            (format!("{short}  {NAME}"), "does not start with"),
            (format!("{not_hex}  {NAME}"), "does not start with"),
            (format!("{ABC_SHA256}  other.msi"), "is for \"other.msi\""),
            (format!("{ABC_SHA256}  {NAME}.old"), "is for"),
        ];
        for (text, expected) in table {
            let err = parse_checksum_file(&text, NAME).unwrap_err();
            assert!(err.contains(expected), "{text:?}: {err}");
        }
    }

    #[test]
    fn a_package_passes_only_with_its_own_digest() {
        let scratch = Scratch::new("update-verify");
        let path = scratch.path().join(NAME);
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(sha256_file(&path).unwrap(), ABC_SHA256);
        let verified = verify_package(&path, ABC_SHA256).unwrap();
        assert_eq!(verified.sha256, ABC_SHA256);
        let wrong = "0".repeat(64);
        assert_eq!(
            verify_package(&path, &wrong),
            Err(Rejected::Mismatch { expected: wrong.clone(), actual: ABC_SHA256.to_owned() })
        );
        let missing = scratch.path().join("missing.msi");
        assert!(matches!(verify_package(&missing, ABC_SHA256), Err(Rejected::Unreadable(_))));
    }
}
