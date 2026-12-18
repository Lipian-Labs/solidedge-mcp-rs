// SPDX-License-Identifier: MIT OR Apache-2.0
//! Links that are allowed but unusual, as warnings: an assembly variable that follows a
//! variable of a file the assembly contains (parts usually follow their assembly, not the
//! other way round), and a plain link whose value is not its source's value yet (links
//! follow only on an update).
//!
//! Containment comes from the top-level occurrences read of each assembly, followed through
//! the open subassemblies whose occurrences were read too. When they do not show it, an
//! assembly following a part is still told, "by document type only".

use std::collections::HashSet;

use super::graph::{Graph, Node, Outside};
use super::link::split;
use super::{DriveEntry, DrivesRead};
use crate::backend::DocumentKind;
use crate::live::same_file_name;

/// How a link against the usual direction was told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Evidence {
    /// The assembly's occurrences contain the file (directly or through a subassembly).
    Contains,
    /// Only by the documents' types: an assembly following a part.
    ByType,
}

/// An assembly entry that follows an entry of a file it contains.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Against {
    /// The assembly's entry.
    pub from: usize,
    /// The node it follows.
    pub to: usize,
    /// How it was told.
    pub evidence: Evidence,
}

/// Whether `kind` is a part (part or sheet metal, also synchronous).
fn is_part(kind: DocumentKind) -> bool {
    matches!(
        kind,
        DocumentKind::Part
            | DocumentKind::SheetMetal
            | DocumentKind::SynchronousPart
            | DocumentKind::SynchronousSheetMetal
    )
}

/// Whether a file not open is a part, by its extension.
fn part_by_extension(path: &str) -> bool {
    let lower = path.to_lowercase();
    lower.ends_with(".par") || lower.ends_with(".psm")
}

/// Whether assembly `doc` contains the file `path`, by the occurrences read.
#[must_use]
pub fn contains(read: &DrivesRead, doc: usize, path: &str) -> bool {
    let mut seen = HashSet::from([doc]);
    let mut queue = vec![doc];
    while let Some(at) = queue.pop() {
        let files = read.documents.get(at).and_then(|d| d.children.as_ref());
        for file in files.map(|c| c.files.as_slice()).unwrap_or_default() {
            if same_file_name(file, path) {
                return true;
            }
            let open = read.documents.iter().position(|d| {
                d.full_path.as_deref().is_some_and(|p| !p.is_empty() && same_file_name(p, file))
            });
            if let Some(sub) = open
                && seen.insert(sub)
            {
                queue.push(sub);
            }
        }
    }
    false
}

/// The path and whether it is a part, of the file a node lives in, when it is another file
/// than `own`.
fn target_file(read: &DrivesRead, graph: &Graph, to: usize, own: usize) -> Option<(String, bool)> {
    let doc = match graph.nodes.get(to)? {
        Node::Outside(Outside::NotOpen { path, .. }) => {
            return Some((path.clone(), part_by_extension(path)));
        }
        Node::Entry { doc, .. } | Node::Outside(Outside::NotFound { doc, .. }) => *doc,
        Node::Outside(Outside::Unreadable { .. }) => return None,
    };
    if doc == own {
        return None;
    }
    let document = read.documents.get(doc)?;
    let path = document.full_path.clone().filter(|p| !p.is_empty())?;
    Some((path, document.kind.is_some_and(is_part)))
}

/// Every link against the usual direction, in node order.
#[must_use]
pub fn against(read: &DrivesRead, graph: &Graph) -> Vec<Against> {
    let mut out = Vec::new();
    for (from, uses) in graph.uses.iter().enumerate() {
        let Some((doc, _)) = graph.entry_of(from) else { continue };
        if !read.documents.get(doc).is_some_and(super::DriveDocument::is_assembly) {
            continue;
        }
        for &to in uses {
            let Some((path, part)) = target_file(read, graph, to, doc) else { continue };
            let evidence = if contains(read, doc, &path) {
                Evidence::Contains
            } else if part {
                Evidence::ByType
            } else {
                continue;
            };
            out.push(Against { from, to, evidence });
        }
    }
    out
}

fn entry<'r>(read: &'r DrivesRead, graph: &Graph, node: usize) -> Option<&'r DriveEntry> {
    let (doc, entry) = graph.entry_of(node)?;
    read.documents.get(doc)?.entries.get(entry)
}

/// Whether two values differ beyond rounding.
fn differ(a: f64, b: f64) -> bool {
    let scale = a.abs().max(b.abs()).max(1e-12);
    (a - b).abs() > scale * 1e-9
}

/// Whether `node` is a plain link (its formula is one link and nothing else) to an entry
/// read whose value differs from its own, with both values and the same units type known:
/// the link was not updated yet.
#[must_use]
pub fn not_updated(read: &DrivesRead, graph: &Graph, node: usize) -> bool {
    let Some(own) = entry(read, graph, node) else { return false };
    let parts = split(own.formula.as_deref().unwrap_or_default());
    if parts.links.len() != 1 || !parts.rest.trim().is_empty() {
        return false;
    }
    let Some(&[source]) = graph.uses.get(node).map(Vec::as_slice) else { return false };
    let Some(theirs) = entry(read, graph, source) else { return false };
    match (own.value, theirs.value, own.units, theirs.units) {
        (Some(a), Some(b), Some(u), Some(v)) if u == v => differ(a, b),
        _ => false,
    }
}
