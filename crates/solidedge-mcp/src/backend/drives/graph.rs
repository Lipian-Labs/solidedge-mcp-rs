// SPDX-License-Identifier: MIT OR Apache-2.0
//! The graph of what uses what: one node per entry read and per outside source, an edge
//! from an entry to each node its formula uses.
//!
//! Names are looked up in the entry's own document, by display name first, then by system
//! name, ignoring case; a name the table does not have (a unit, a constant) makes no edge. A
//! link is looked up by the file's full path among the documents read (ignoring case and
//! slash direction), then by system name in that document.

use std::collections::HashMap;

use super::link::{Link, split};
use super::{DriveDocument, DrivesRead};
use crate::backend::formula::names_used;
use crate::live::same_file_name;

/// A source outside the entries read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outside {
    /// A file that is not among the documents read.
    NotOpen {
        /// Its path, as the link holds it.
        path: String,
        /// The source's system name.
        system: String,
    },
    /// A document read (or tried) whose entries read do not include that system name.
    NotFound {
        /// The document, by its place in [`DrivesRead::documents`].
        doc: usize,
        /// The source's system name.
        system: String,
        /// Whether its whole table was read (so the entry is not there).
        complete: bool,
    },
    /// A link whose path or number could not be read.
    Unreadable {
        /// The path, when it was read.
        path: Option<String>,
        /// The link's text.
        text: String,
    },
}

/// A node of the graph.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    /// Entry `entry` of document `doc` (places in [`DrivesRead::documents`] and its entries).
    Entry {
        /// The document.
        doc: usize,
        /// The entry.
        entry: usize,
    },
    /// A source outside the entries read.
    Outside(Outside),
}

/// What uses what.
#[derive(Debug, Clone, Default)]
pub struct Graph {
    /// The nodes: the entries of each document in order, then the outside sources.
    pub nodes: Vec<Node>,
    /// For each node, the nodes its formula uses (upstream), in order of first use.
    pub uses: Vec<Vec<usize>>,
    /// For each node, the nodes whose formulas use it (downstream).
    pub used_by: Vec<Vec<usize>>,
    /// For each document, its first node.
    starts: Vec<usize>,
    /// For each document, its entries by lower-case display name and system name.
    names: Vec<HashMap<String, usize>>,
    /// The outside sources by key.
    outside: HashMap<String, usize>,
}

/// An entry's index by lower-case name: display names first, then system names.
fn name_index(doc: &DriveDocument) -> HashMap<String, usize> {
    let mut index = HashMap::new();
    for (at, entry) in doc.entries.iter().enumerate() {
        if let Some(name) = &entry.name {
            index.entry(name.to_lowercase()).or_insert(at);
        }
    }
    for (at, entry) in doc.entries.iter().enumerate() {
        if let Some(name) = &entry.system_name {
            index.entry(name.to_lowercase()).or_insert(at);
        }
    }
    index
}

/// A file name or path folded for comparison as [`same_file_name`] compares.
fn path_key(path: &str) -> String {
    path.chars().map(|c| if c == '/' { '\\' } else { c }).collect::<String>().to_uppercase()
}

impl Graph {
    /// The graph of `read`.
    #[must_use]
    pub fn build(read: &DrivesRead) -> Self {
        let mut graph = Self::default();
        for (doc, document) in read.documents.iter().enumerate() {
            graph.starts.push(graph.nodes.len());
            graph.names.push(name_index(document));
            for entry in 0..document.entries.len() {
                graph.push(Node::Entry { doc, entry });
            }
        }
        for (d, doc) in read.documents.iter().enumerate() {
            for (e, entry) in doc.entries.iter().enumerate() {
                let Some(from) = graph.entry_node(d, e) else { continue };
                let formula = entry.formula.as_deref().unwrap_or_default();
                for to in graph.targets(read, d, formula) {
                    graph.add_edge(from, to);
                }
            }
        }
        graph
    }

    fn push(&mut self, node: Node) -> usize {
        self.nodes.push(node);
        self.uses.push(Vec::new());
        self.used_by.push(Vec::new());
        self.nodes.len().saturating_sub(1)
    }

    fn add_edge(&mut self, from: usize, to: usize) {
        if let Some(uses) = self.uses.get_mut(from)
            && !uses.contains(&to)
        {
            uses.push(to);
            if let Some(back) = self.used_by.get_mut(to) {
                back.push(from);
            }
        }
    }

    /// The node of entry `entry` of document `doc`.
    #[must_use]
    pub fn entry_node(&self, doc: usize, entry: usize) -> Option<usize> {
        let start = *self.starts.get(doc)?;
        let node = start.checked_add(entry)?;
        let same = matches!(
            self.nodes.get(node),
            Some(Node::Entry { doc: d, entry: e }) if *d == doc && *e == entry
        );
        same.then_some(node)
    }

    /// The entry of document `doc` named `name` (display name, else system name, ignoring
    /// case).
    #[must_use]
    pub fn find(&self, doc: usize, name: &str) -> Option<usize> {
        self.names.get(doc)?.get(&name.trim().to_lowercase()).copied()
    }

    /// The nodes a formula of an entry of document `doc` uses, in order of first use; outside
    /// sources it names are added to the graph.
    pub fn targets(&mut self, read: &DrivesRead, doc: usize, formula: &str) -> Vec<usize> {
        let parts = split(formula);
        let mut out = Vec::new();
        for name in names_used(&parts.rest) {
            if let Some(entry) = self.find(doc, &name)
                && let Some(node) = self.entry_node(doc, entry)
                && !out.contains(&node)
            {
                out.push(node);
            }
        }
        for link in &parts.links {
            let node = self.link_node(read, link);
            if !out.contains(&node) {
                out.push(node);
            }
        }
        out
    }

    /// The names a formula of document `doc` uses that its table does not have.
    #[must_use]
    pub fn unknown_names(&self, doc: usize, formula: &str) -> Vec<String> {
        let names = names_used(&split(formula).rest);
        names.into_iter().filter(|n| self.find(doc, n).is_none()).collect()
    }

    /// The node a link leads to.
    fn link_node(&mut self, read: &DrivesRead, link: &Link) -> usize {
        let (Some(path), Some(system)) = (link.path.as_deref(), link.system_name()) else {
            let path = link.path.clone();
            return self.outside_node(Outside::Unreadable { path, text: link.text.clone() });
        };
        let found = read.documents.iter().position(|d| {
            d.full_path.as_deref().is_some_and(|p| !p.is_empty() && same_file_name(p, path))
        });
        let Some(doc) = found else {
            return self.outside_node(Outside::NotOpen { path: path.to_owned(), system });
        };
        let entry = read.documents.get(doc).and_then(|d| {
            d.entries.iter().position(|e| {
                e.system_name.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(&system))
            })
        });
        if let Some(node) = entry.and_then(|e| self.entry_node(doc, e)) {
            return node;
        }
        let complete = read.documents.get(doc).is_some_and(DriveDocument::is_complete);
        self.outside_node(Outside::NotFound { doc, system, complete })
    }

    fn outside_node(&mut self, outside: Outside) -> usize {
        let key = match &outside {
            Outside::NotOpen { path, system } => format!("o|{}|{system}", path_key(path)),
            Outside::NotFound { doc, system, .. } => format!("f|{doc}|{system}"),
            Outside::Unreadable { text, .. } => format!("u|{text}"),
        };
        if let Some(node) = self.outside.get(&key) {
            return *node;
        }
        let node = self.push(Node::Outside(outside));
        self.outside.insert(key, node);
        node
    }

    /// The document a node belongs to: its own for an entry, the linked one for an outside
    /// source found among the documents.
    #[must_use]
    pub fn doc_of(&self, node: usize) -> Option<usize> {
        match self.nodes.get(node)? {
            Node::Entry { doc, .. } | Node::Outside(Outside::NotFound { doc, .. }) => Some(*doc),
            Node::Outside(_) => None,
        }
    }

    /// The entry behind a node, when it is one.
    #[must_use]
    pub fn entry_of(&self, node: usize) -> Option<(usize, usize)> {
        match self.nodes.get(node)? {
            Node::Entry { doc, entry } => Some((*doc, *entry)),
            Node::Outside(_) => None,
        }
    }
}

/// How many entries of `doc` have a formula, and how many link to another file.
#[must_use]
pub fn formula_counts(read: &DrivesRead, doc: usize) -> (usize, usize) {
    let Some(document) = read.documents.get(doc) else { return (0, 0) };
    let own = document.full_path.as_deref().unwrap_or_default();
    let mut with_formula = 0usize;
    let mut linked = 0usize;
    for entry in &document.entries {
        let formula = entry.formula.as_deref().unwrap_or_default();
        if formula.trim().is_empty() {
            continue;
        }
        with_formula = with_formula.saturating_add(1);
        let elsewhere = split(formula)
            .links
            .iter()
            .any(|l| l.path.as_deref().is_none_or(|p| own.is_empty() || !same_file_name(p, own)));
        if elsewhere {
            linked = linked.saturating_add(1);
        }
    }
    (with_formula, linked)
}
