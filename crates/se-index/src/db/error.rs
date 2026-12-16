// SPDX-License-Identifier: MIT OR Apache-2.0
//! The error type of the index database.

use std::fmt;
use std::io;
use std::path::PathBuf;

/// A failure inside SQLite. Opaque so the SQLite binding does not become part of the public API;
/// its message and [`std::error::Error::source`] chain still tell what happened.
#[derive(Debug)]
pub struct SqliteError {
    context: &'static str,
    source: rusqlite::Error,
}

impl fmt::Display for SqliteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.context, self.source)
    }
}

impl std::error::Error for SqliteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

/// An error building, opening or querying the index.
#[derive(Debug)]
pub enum DbError {
    /// There is no file at the path given to [`Index::open`](super::Index::open).
    Missing {
        /// The path.
        path: PathBuf,
    },
    /// The file exists but is not an index built by this crate.
    NotAnIndex {
        /// The path.
        path: PathBuf,
    },
    /// The file is an index of a different schema version: rebuild it.
    SchemaMismatch {
        /// The path.
        path: PathBuf,
        /// The version the file has, if it could be read.
        found: Option<i64>,
        /// The version this build of the crate reads ([`SCHEMA_VERSION`](super::SCHEMA_VERSION)).
        expected: i64,
    },
    /// [`IndexBuilder`](super::IndexBuilder) refuses to replace a file that is not an index.
    RefuseOverwrite {
        /// The path.
        path: PathBuf,
    },
    /// A name or other input is longer than its cap.
    InputTooLong {
        /// What the input is, for example `type name`.
        what: &'static str,
        /// Its length in bytes.
        length: usize,
        /// The cap in bytes.
        limit: usize,
    },
    /// [`IndexBuilder::set_meta`](super::IndexBuilder::set_meta) was given a key the builder
    /// writes itself.
    ReservedMetaKey {
        /// The key.
        key: String,
    },
    /// A file-system operation failed.
    Io {
        /// The path being read or written.
        path: PathBuf,
        /// The cause.
        source: io::Error,
    },
    /// SQLite reported an error.
    Sqlite(SqliteError),
}

impl DbError {
    /// Wrap a SQLite error with a short description of what was being done.
    pub(crate) fn sqlite(context: &'static str) -> impl FnOnce(rusqlite::Error) -> Self {
        move |source| Self::Sqlite(SqliteError { context, source })
    }
}

impl fmt::Display for DbError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing { path } => {
                write!(f, "no index at {}: build it first", path.display())
            }
            Self::NotAnIndex { path } => {
                write!(f, "{} is not a Solid Edge API index built by this tool", path.display())
            }
            Self::SchemaMismatch { path, found, expected } => {
                let found = found.map_or_else(|| "unknown".to_owned(), |v| v.to_string());
                write!(
                    f,
                    "the index at {} has schema version {found}, this program reads version \
                     {expected}: rebuild the index",
                    path.display()
                )
            }
            Self::RefuseOverwrite { path } => write!(
                f,
                "{} exists and is not an index built by this tool; refusing to overwrite it",
                path.display()
            ),
            Self::InputTooLong { what, length, limit } => {
                write!(f, "{what} is {length} bytes long, over the {limit}-byte limit")
            }
            Self::ReservedMetaKey { key } => {
                write!(f, "the metadata key '{key}' is written by the index builder itself")
            }
            Self::Io { path, source } => write!(f, "{}: {source}", path.display()),
            Self::Sqlite(err) => err.fmt(f),
        }
    }
}

impl std::error::Error for DbError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Sqlite(err) => Some(err),
            _ => None,
        }
    }
}
