// SPDX-License-Identifier: MIT OR Apache-2.0
//! The errors of the type-library reader.

use std::error::Error;
use std::fmt;
use std::io;
use std::path::PathBuf;

/// Why a type library could not be found, loaded or read.
#[derive(Debug)]
#[non_exhaustive]
pub enum TypeLibError {
    /// COM could not be initialised on the calling thread.
    ComInit {
        /// The failure, with its `HRESULT`.
        source: windows::core::Error,
    },
    /// `LoadTypeLibEx` refused the file: missing, not a type library, or damaged.
    Load {
        /// The file that failed.
        path: PathBuf,
        /// The failure, with its `HRESULT`.
        source: windows::core::Error,
    },
    /// The library loaded but one of its descriptions could not be read.
    Read {
        /// The library file.
        path: PathBuf,
        /// What was being read, for example `type 12 (Widget): function 3`.
        context: String,
        /// The failure, with its `HRESULT`.
        source: windows::core::Error,
    },
    /// The library holds a description that breaks the format's rules (a null pointer where one
    /// is required, nesting deeper than the reader allows).
    Malformed {
        /// The library file.
        path: PathBuf,
        /// What was wrong and where.
        context: String,
    },
    /// The library holds a count or string over one of the reader's caps
    /// ([`MAX_STRING_UNITS`](super::MAX_STRING_UNITS) and the others). Checked before anything is
    /// read or allocated for it.
    TooLarge {
        /// The library file.
        path: PathBuf,
        /// Where in the library, and what was counted.
        context: String,
        /// The size found.
        size: u64,
        /// The cap.
        limit: u64,
    },
    /// A folder could not be listed.
    Io {
        /// The folder that failed.
        path: PathBuf,
        /// The underlying error.
        source: io::Error,
    },
}

impl TypeLibError {
    /// The `HRESULT` of a COM failure, as a signed 32-bit number; `None` for the other kinds.
    #[must_use]
    pub fn hresult(&self) -> Option<i32> {
        match self {
            Self::ComInit { source } | Self::Load { source, .. } | Self::Read { source, .. } => {
                Some(source.code().0)
            }
            Self::Malformed { .. } | Self::TooLarge { .. } | Self::Io { .. } => None,
        }
    }
}

impl fmt::Display for TypeLibError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ComInit { source } => {
                write!(f, "cannot initialise COM (HRESULT {:#010X})", source.code().0)
            }
            Self::Load { path, source } => write!(
                f,
                "cannot load type library {} (HRESULT {:#010X})",
                path.display(),
                source.code().0
            ),
            Self::Read { path, context, source } => write!(
                f,
                "cannot read {context} of type library {} (HRESULT {:#010X})",
                path.display(),
                source.code().0
            ),
            Self::Malformed { path, context } => {
                write!(f, "malformed type library {}: {context}", path.display())
            }
            Self::TooLarge { path, context, size, limit } => write!(
                f,
                "type library {} is over a size cap: {context} is {size}, the limit is {limit}",
                path.display()
            ),
            Self::Io { path, .. } => write!(f, "cannot list folder {}", path.display()),
        }
    }
}

impl Error for TypeLibError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::ComInit { source } | Self::Load { source, .. } | Self::Read { source, .. } => {
                Some(source)
            }
            Self::Io { source, .. } => Some(source),
            Self::Malformed { .. } | Self::TooLarge { .. } => None,
        }
    }
}
