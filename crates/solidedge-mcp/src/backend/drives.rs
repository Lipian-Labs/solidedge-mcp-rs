// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of `se_drives` and the graph built from it: what drives what among the
//! variables and dimensions of every open document.
//!
//! # Why variables, not files
//!
//! Assemblies are often built so that a top assembly holds the input variables, calculated
//! variables follow them, and subassemblies and parts link back up to the assembly that
//! drives them. So a file-level two-way link (the assembly contains the part, the part links
//! to the assembly) is normal. Only a loop between variables is an error, so the graph works
//! on variables and dimensions, never on files.
//!
//! # A loop across files
//!
//! Measured on Solid Edge 2026: inside one document Solid Edge refuses a formula that closes
//! a loop (`0x80010007`). A loop that runs through two files is NOT refused: no error when it
//! is closed (by a formula or a pasted link) and none from an update; each update goes round
//! the loop once more and changes the sizes again (with a factor below 1 they shrink towards
//! zero). So a loop across files is the error this tool exists to find, and a partial read
//! must say that a loop could be missed, which Solid Edge will not catch either.
//!
//! Links follow only on an update, so a linked value can be older than its source.
//!
//! # Links
//!
//! A link to another file is a formula like `@'C:\Work\Top.asm'!'1166'`: the file's full
//! path and the source entry's system number in hexadecimal (`0x1166` is 4454, system name
//! `V4454`); see [`link`].
//!
//! # Nodes and edges
//!
//! A node is one entry (variable or dimension) of one document read, or a source outside the
//! entries read (a file that is not open, an entry not found, a link that could not be read).
//! An edge goes from an entry to each entry its formula uses: names of its own document
//! ([`crate::backend::formula::names_used`]) and decoded links ([`graph`]).

use std::time::Duration;

use super::DocumentKind;
use super::variables::VariableSource;

pub mod direction;
pub mod graph;
pub mod link;
pub mod loops;
pub mod tree;

/// The most documents one read takes (the asked one included).
pub const MAX_DOCUMENTS: usize = 64;
/// The most entries read of one document's variable table.
pub const MAX_ENTRIES: usize = 1000;
/// The most top-level occurrences read of one assembly (for the direction warnings).
pub const MAX_CHILDREN: usize = 500;
/// How long one read may take in all; it stops at the next entry after that.
pub const TIME_LIMIT: Duration = Duration::from_secs(20);

/// The caps of one read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrivesOptions {
    /// The most documents read.
    pub max_documents: usize,
    /// The most entries read per document.
    pub max_entries: usize,
    /// The most top-level occurrences read per assembly.
    pub max_children: usize,
    /// How long the read may take in all.
    pub time_limit: Duration,
}

impl Default for DrivesOptions {
    fn default() -> Self {
        Self {
            max_documents: MAX_DOCUMENTS,
            max_entries: MAX_ENTRIES,
            max_children: MAX_CHILDREN,
            time_limit: TIME_LIMIT,
        }
    }
}

/// One entry of a variable table. `None` fields are unknown.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DriveEntry {
    /// Its display name, or its name when the display name is empty.
    pub name: Option<String>,
    /// Its system name, such as `V4454`.
    pub system_name: Option<String>,
    /// Its formula; empty when it has none.
    pub formula: Option<String>,
    /// Its value, in internal units.
    pub value: Option<f64>,
    /// Its units type number.
    pub units: Option<i64>,
}

/// What happened to a document's variable table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableState {
    /// It was read (maybe cut; see [`DriveDocument::cut`]).
    Read,
    /// Not read: a document of this kind has no variable table (a drawing, say).
    NoTable,
    /// Solid Edge did not give the table, or the document itself.
    Unreadable,
    /// The document went away (closed?) while it was read.
    Gone,
}

/// Why a read stopped before its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// A cap on documents or entries.
    Cap,
    /// The time limit.
    Time,
}

/// The top-level occurrences of an assembly, by referenced file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Children {
    /// The referenced files' full paths, as read.
    pub files: Vec<String>,
    /// How many top-level occurrences there are.
    pub total: usize,
}

/// One open document and its entries.
#[derive(Debug, Clone, PartialEq)]
pub struct DriveDocument {
    /// Its 0-based position among the open documents; `None` when not seen in the list.
    pub index: Option<usize>,
    /// Its name.
    pub name: Option<String>,
    /// Its full path; `Some("")` for a document never saved.
    pub full_path: Option<String>,
    /// Its kind.
    pub kind: Option<DocumentKind>,
    /// Whether it is the document the call asked for (or the active one).
    pub focus: bool,
    /// What happened to its table.
    pub state: TableState,
    /// Where its entries came from.
    pub source: VariableSource,
    /// How many entries the table has.
    pub total: usize,
    /// The entries read, in table order.
    pub entries: Vec<DriveEntry>,
    /// How many entries Solid Edge did not return.
    pub unreadable: usize,
    /// How many entries read have a name, system name or formula that was not answered or
    /// was cut: what they use, or who uses them, may be missing from the graph.
    pub doubtful: usize,
    /// Why the entries stop before `total`, when they do.
    pub cut: Option<Stop>,
    /// The top-level occurrences, read only for an assembly with links.
    pub children: Option<Children>,
}

impl DriveDocument {
    /// A document with nothing read yet.
    #[must_use]
    pub fn new(index: Option<usize>, state: TableState) -> Self {
        Self {
            index,
            name: None,
            full_path: None,
            kind: None,
            focus: false,
            state,
            source: VariableSource::Query,
            total: 0,
            entries: Vec::new(),
            unreadable: 0,
            doubtful: 0,
            cut: None,
            children: None,
        }
    }

    /// Whether every entry of its table (variables and dimensions) was read.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.state == TableState::Read
            && self.cut.is_none()
            && self.unreadable == 0
            && self.doubtful == 0
            && self.source == VariableSource::Query
            && self.entries.len() >= self.total
    }

    /// Whether it is an assembly (by kind).
    #[must_use]
    pub fn is_assembly(&self) -> bool {
        self.kind.is_some_and(|k| super::ASSEMBLY_KINDS.contains(&k))
    }
}

/// What one read cost.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DriveStats {
    /// Entries read, over all documents.
    pub entries: usize,
    /// Gets and method calls made.
    pub calls: usize,
    /// How long the read took.
    pub elapsed: Duration,
}

/// What [`Backend::drives`](super::Backend::drives) read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DrivesRead {
    /// How many documents are open.
    pub open: usize,
    /// The documents read or tried, the asked one first.
    pub documents: Vec<DriveDocument>,
    /// Why the read stopped before the last open document, when it did.
    pub stopped: Option<Stop>,
    /// What the read cost.
    pub stats: DriveStats,
}

impl DrivesRead {
    /// Whether every open document with a table was read whole: only then can no loop have
    /// been missed.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.stopped.is_none()
            && self.documents.iter().filter(|d| d.index.is_some()).count() >= self.open
            && self.documents.iter().all(|d| d.state == TableState::NoTable || d.is_complete())
    }

    /// The document the call asked for, when it was found.
    #[must_use]
    pub fn focus(&self) -> Option<usize> {
        self.documents.iter().position(|d| d.focus)
    }
}

#[cfg(test)]
mod tests;
