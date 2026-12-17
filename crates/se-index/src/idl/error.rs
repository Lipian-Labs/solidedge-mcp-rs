// SPDX-License-Identifier: MIT OR Apache-2.0
//! The hard errors of the IDL parser.

use std::error::Error;
use std::fmt;
use std::io;
use std::path::PathBuf;

/// Why an IDL source could not be parsed at all. Smaller problems are
/// [`Diagnostic`](super::Diagnostic)s instead.
#[derive(Debug)]
#[non_exhaustive]
pub enum IdlError {
    /// The input is larger than [`MAX_IDL_BYTES`](super::MAX_IDL_BYTES).
    TooLarge {
        /// The input size in bytes.
        size: u64,
        /// The cap in bytes.
        limit: u64,
    },
    /// The input holds no `library` block, so it is not a type-library IDL file.
    NotIdl,
    /// The file could not be opened or read.
    Io {
        /// The file that failed.
        path: PathBuf,
        /// The underlying error.
        source: io::Error,
    },
}

impl fmt::Display for IdlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TooLarge { size, limit } => {
                write!(f, "IDL input is {size} bytes, over the {limit}-byte limit")
            }
            Self::NotIdl => f.write_str("input is not IDL: no library block found"),
            Self::Io { path, .. } => write!(f, "cannot read IDL file {}", path.display()),
        }
    }
}

impl Error for IdlError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::TooLarge { .. } | Self::NotIdl => None,
        }
    }
}
