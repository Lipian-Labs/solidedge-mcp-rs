// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`DocumentRef`]: which open document a live call reads, shared by every tool that reads one
//! document's contents.
//!
//! A tool picks the document from a list it read first and hands the backend the document's
//! position together with what that list showed, so the backend can check, on the very object
//! it then reads, that it is still the document the list showed.

/// Which open document a call reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentRef {
    /// The active document.
    Active,
    /// The document at 0-based `index` of Solid Edge's documents, as a list read just before
    /// showed it. The backend checks it is still that one: by full path, or for a document
    /// never saved (`full_path` `Some("")`) by name; otherwise the call fails with
    /// [`ErrorKind::NotFound`](super::ErrorKind::NotFound).
    At {
        /// Its position.
        index: usize,
        /// Its name, as listed.
        name: Option<String>,
        /// Its full path, as listed (`Some("")`: never saved).
        full_path: Option<String>,
    },
}
