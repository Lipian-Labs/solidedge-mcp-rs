// SPDX-License-Identifier: MIT OR Apache-2.0
//! How `se_drives` names documents, entries, outside sources, formulas and loops. File
//! names only, unless the call asked for full paths; two open files of one name in two
//! folders are told apart by their place in the document list.

use std::collections::HashSet;
use std::fmt::Write as _;

use super::super::{MAX_NAME_CHARS, MAX_PATH_CHARS, safe_text, same_file_name};
use crate::backend::drives::direction::not_updated;
use crate::backend::drives::graph::{Graph, Node, Outside};
use crate::backend::drives::link::replace_links;
use crate::backend::drives::{DriveDocument, DriveEntry, DrivesRead, Stop, TableState};
use crate::backend::file_name;
use crate::backend::variables::{VariableSource, units_label};

/// The most characters of a formula shown.
pub const MAX_SHOWN_FORMULA: usize = 300;

/// What a loop is, in words, as the result's headline says it.
pub const LOOP_ERROR: &str = "A loop across files is an error in the model: Solid Edge \
    reports nothing when it is closed or updated, and every update goes round the loop once \
    more and changes the sizes again (with a factor below 1 they shrink towards zero). Break \
    it by removing one link or formula of the loop.";

/// What a partial read means for loops.
pub const PARTIAL: &str = "The read was partial, so a loop could be missed, and Solid Edge \
    will not catch a loop across files either.";

/// The graph of a read, with the names to show.
pub(crate) struct View<'a> {
    pub(crate) read: &'a DrivesRead,
    pub(crate) graph: Graph,
    docs: Vec<String>,
    paths: bool,
}

/// A document's label: its file name (cut and made safe), or with `paths` its full path.
fn doc_label(doc: &DriveDocument, paths: bool) -> String {
    match (paths, doc.full_path.as_deref(), doc.name.as_deref()) {
        (true, Some(path), _) if !path.is_empty() => safe_text(path, MAX_PATH_CHARS),
        (_, _, Some(name)) => safe_text(name, MAX_NAME_CHARS),
        (_, Some(path), None) if !path.is_empty() => safe_text(file_name(path), MAX_NAME_CHARS),
        _ => "(document name unknown)".to_owned(),
    }
}

/// Labels for every document; equal ones get their place in the document list.
fn doc_labels(read: &DrivesRead, paths: bool) -> Vec<String> {
    let plain: Vec<String> = read.documents.iter().map(|d| doc_label(d, paths)).collect();
    let mut twice = HashSet::new();
    for (at, label) in plain.iter().enumerate() {
        if plain.iter().skip(at.saturating_add(1)).any(|other| same_file_name(other, label)) {
            twice.insert(label.to_uppercase());
        }
    }
    plain
        .into_iter()
        .zip(&read.documents)
        .map(|(label, doc)| match doc.index {
            Some(index) if twice.contains(&label.to_uppercase()) => {
                format!("{label} (document {})", index.saturating_add(1))
            }
            _ => label,
        })
        .collect()
}

impl<'a> View<'a> {
    /// The view of `read`; full paths when `paths`.
    pub(crate) fn new(read: &'a DrivesRead, paths: bool) -> Self {
        Self { read, graph: Graph::build(read), docs: doc_labels(read, paths), paths }
    }

    /// Document `doc`'s label.
    pub(crate) fn doc(&self, doc: usize) -> String {
        self.docs.get(doc).cloned().unwrap_or_else(|| "(document unknown)".to_owned())
    }

    /// A file a link names: its file name, or with `paths` the path.
    fn file(&self, path: &str) -> String {
        if self.paths {
            safe_text(path, MAX_PATH_CHARS)
        } else {
            safe_text(file_name(path), MAX_NAME_CHARS)
        }
    }

    pub(crate) fn entry(&self, node: usize) -> Option<&'a DriveEntry> {
        let (doc, entry) = self.graph.entry_of(node)?;
        self.read.documents.get(doc)?.entries.get(entry)
    }

    /// `Top.asm: Width`, or an outside source in words.
    pub(crate) fn node(&self, node: usize) -> String {
        let partial = !self.read.is_complete();
        match self.graph.nodes.get(node) {
            Some(Node::Entry { doc, .. }) => {
                let entry = self.entry(node);
                let name = entry.and_then(|e| e.name.as_deref().or(e.system_name.as_deref()));
                let name =
                    name.map_or_else(|| "(unnamed)".to_owned(), |n| safe_text(n, MAX_NAME_CHARS));
                format!("{}: {name}", self.doc(*doc))
            }
            Some(Node::Outside(Outside::NotOpen { path, system })) => {
                let why = if partial { "not open, or not read" } else { "not open" };
                format!("{}, system name {} ({why})", self.file(path), safe_text(system, 32))
            }
            Some(Node::Outside(Outside::NotFound { doc, system, complete })) => {
                let why = if *complete { "not in its table" } else { "not among the entries read" };
                format!("{}, system name {} ({why})", self.doc(*doc), safe_text(system, 32))
            }
            Some(Node::Outside(Outside::Unreadable { path, .. })) => match path {
                Some(path) => {
                    format!("{}, a link whose source could not be read", self.file(path))
                }
                None => "a link that could not be read".to_owned(),
            },
            None => "(unknown)".to_owned(),
        }
    }

    /// A formula as shown: links name their file only (unless `paths`), made safe and cut.
    pub(crate) fn formula(&self, formula: &str) -> String {
        let paths = self.paths;
        let text = replace_links(formula, &mut |link| {
            if paths {
                return link.text;
            }
            match (link.path.as_deref(), link.number) {
                (Some(path), Some(n)) => format!("@'{}'!'{n:x}'", file_name(path)),
                (Some(path), None) => format!("@'{}'!(unreadable)", file_name(path)),
                (None, _) => "@(a link that could not be read)".to_owned(),
            }
        });
        safe_text(&text, MAX_SHOWN_FORMULA)
    }

    /// A node with its value and formula, and a mark when it is a link not updated yet.
    pub(crate) fn row(&self, node: usize) -> String {
        let mut line = self.node(node);
        let Some(entry) = self.entry(node) else { return line };
        match entry.value {
            Some(v) => {
                let _ = write!(line, " = {v}");
            }
            None => line.push_str(" = unknown"),
        }
        if let Some(word) = entry.units.and_then(units_label) {
            let _ = write!(line, " ({word})");
        }
        match entry.formula.as_deref() {
            Some("") => {}
            Some(f) => {
                let _ = write!(line, "; formula \"{}\"", self.formula(f));
            }
            None => line.push_str("; formula unknown"),
        }
        if not_updated(self.read, &self.graph, node) {
            line.push_str(
                "; not updated yet (its source has another value; links follow on an update)",
            );
        }
        line
    }

    /// The documents a loop runs through.
    pub(crate) fn files_of(&self, path: &[usize]) -> usize {
        let mut docs = HashSet::new();
        let mut outside = 0usize;
        for &node in path {
            match self.graph.doc_of(node) {
                Some(doc) => {
                    docs.insert(doc);
                }
                None => outside = outside.saturating_add(1),
            }
        }
        docs.len().saturating_add(usize::from(outside > 0))
    }

    /// A loop: `Top.asm: A -> Post.par: B -> Top.asm: A`.
    pub(crate) fn loop_text(&self, path: &[usize]) -> String {
        let steps: Vec<String> = path.iter().map(|&n| self.node(n)).collect();
        steps.join(" -> ")
    }

    /// Why a document's entries are missing or cut, as a phrase; `None` when read whole.
    pub(crate) fn doc_state(doc: &DriveDocument) -> Option<String> {
        match doc.state {
            TableState::NoTable => return Some("no variable table (not read)".to_owned()),
            TableState::Unreadable => {
                return Some("its variable table could not be read".to_owned());
            }
            TableState::Gone => return Some("went away while it was read (closed?)".to_owned()),
            TableState::Read => {}
        }
        let mut notes = Vec::new();
        if let Some(stop) = doc.cut {
            let why = match stop {
                Stop::Cap => "the entry cap",
                Stop::Time => "the time limit",
            };
            notes.push(format!("only {} of {} entries read ({why})", doc.entries.len(), doc.total));
        }
        if doc.unreadable > 0 {
            notes.push(format!("{} entries could not be read", doc.unreadable));
        }
        if doc.doubtful > 0 {
            notes.push(format!(
                "{} entries have a name or formula that was not read whole",
                doc.doubtful
            ));
        }
        if doc.source == VariableSource::Collection {
            notes.push(
                "variables only, no dimensions (the table's query was not answered)".to_owned(),
            );
        }
        (!notes.is_empty()).then(|| notes.join("; "))
    }
}
