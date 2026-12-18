// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`scan`]: reads the members of each manifest type from the API index ([`Index::type_by_name`])
//! and [`judge`]s the manifest against them: counts per mark, the members the manifest does not
//! list (missing), and the [`Problem`]s: names the index does not have, and members listed twice.
//! Names are compared case-insensitively, as the index looks them up.

use std::collections::HashSet;
use std::fmt;

use se_index::db::{DbError, Index};

use super::manifest::{Mark, ToolManifest, TypeManifest};
use crate::coverage::Provenance;

/// What one manifest type came to against the members the index lists for it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TypeCounts {
    /// The type's name, as the manifest writes it.
    pub type_name: &'static str,
    /// Whether the index has the type; when not, every count is zero.
    pub in_index: bool,
    /// How many members the index lists for the type.
    pub members: usize,
    /// Members marked [`Mark::Used`].
    pub used: usize,
    /// Members marked [`Mark::Offered`].
    pub offered: usize,
    /// Members marked [`Mark::NotApplicable`].
    pub not_applicable: usize,
    /// The members the index lists and the manifest does not, in the index's order and spelling.
    pub missing: Vec<String>,
}

impl TypeCounts {
    /// The counts of a type the index does not have.
    #[must_use]
    pub fn absent(type_name: &'static str) -> Self {
        Self { type_name, ..Self::default() }
    }

    /// Counts one member listed with `mark`.
    fn add(&mut self, mark: Mark) {
        let slot = match mark {
            Mark::Used => &mut self.used,
            Mark::Offered(_) => &mut self.offered,
            Mark::NotApplicable(_) => &mut self.not_applicable,
        };
        *slot = slot.saturating_add(1);
    }
}

/// The counts of one tool, a [`TypeCounts`] per type in the manifest's order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolCounts {
    /// The tool's name.
    pub tool: &'static str,
    /// Its types.
    pub types: Vec<TypeCounts>,
}

/// What is wrong with one manifest entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flaw {
    /// The index has no type of that name in that library.
    UnknownType,
    /// The index lists no member of that name for the type.
    UnknownMember(&'static str),
    /// The manifest lists the member more than once (only the first is counted).
    ListedTwice(&'static str),
}

/// A manifest entry that does not match the index, with where it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Problem {
    /// The tool whose manifest it is in.
    pub tool: &'static str,
    /// The type's library.
    pub library: &'static str,
    /// The type.
    pub type_name: &'static str,
    /// What is wrong.
    pub flaw: Flaw,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { tool, library, type_name, flaw } = self;
        match flaw {
            Flaw::UnknownType => write!(
                f,
                "{tool} drives the type {library}.{type_name}, which the index does not have"
            ),
            Flaw::UnknownMember(member) => {
                write!(f, "{tool} lists {type_name}.{member}, which the index does not have")
            }
            Flaw::ListedTwice(member) => {
                write!(f, "{tool} lists {type_name}.{member} more than once")
            }
        }
    }
}

/// Everything the report shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scan {
    /// Where the index came from.
    pub provenance: Provenance,
    /// The counts per tool, in the order of the manifests.
    pub tools: Vec<ToolCounts>,
    /// The manifest entries that do not match the index.
    pub problems: Vec<Problem>,
}

/// The counts of `manifest`, a type of `tool`, against `listed`, the member names the index
/// has for it, and the problems found.
#[must_use]
pub fn judge(
    tool: &'static str,
    manifest: &TypeManifest,
    listed: &[String],
) -> (TypeCounts, Vec<Problem>) {
    let (library, type_name) = (manifest.library, manifest.type_name);
    let mut counts =
        TypeCounts { in_index: true, members: listed.len(), ..TypeCounts::absent(type_name) };
    let problem = |flaw| Problem { tool, library, type_name, flaw };
    let known: HashSet<String> = listed.iter().map(|name| name.to_ascii_lowercase()).collect();
    let mut marked: HashSet<String> = HashSet::new();
    let mut problems = Vec::new();
    for &(member, mark) in manifest.members {
        let key = member.to_ascii_lowercase();
        if !marked.insert(key.clone()) {
            problems.push(problem(Flaw::ListedTwice(member)));
        } else if known.contains(&key) {
            counts.add(mark);
        } else {
            problems.push(problem(Flaw::UnknownMember(member)));
        }
    }
    let unlisted = |name: &&String| !marked.contains(&name.to_ascii_lowercase());
    counts.missing = listed.iter().filter(unlisted).cloned().collect();
    (counts, problems)
}

/// The names of the members `index` lists for the type of `manifest` (properties, methods,
/// events and constants, each name once); `None` when the index has no such type.
fn listed(index: &Index, manifest: &TypeManifest) -> Result<Option<Vec<String>>, DbError> {
    let found = index.type_by_name(manifest.type_name, Some(manifest.library))?;
    let Some(info) = found.into_iter().next() else {
        return Ok(None);
    };
    let mut seen = HashSet::new();
    let names = [info.properties, info.methods, info.events, info.constants]
        .into_iter()
        .flatten()
        .map(|member| member.name)
        .filter(|name| seen.insert(name.to_ascii_lowercase()))
        .collect();
    Ok(Some(names))
}

/// The counts of `tool` against `index`, adding its problems to `problems`.
fn scan_tool(
    index: &Index,
    tool: &ToolManifest,
    problems: &mut Vec<Problem>,
) -> Result<ToolCounts, DbError> {
    let mut types = Vec::new();
    for manifest in tool.types {
        let Some(names) = listed(index, manifest)? else {
            let (library, type_name) = (manifest.library, manifest.type_name);
            problems.push(Problem { tool: tool.tool, library, type_name, flaw: Flaw::UnknownType });
            types.push(TypeCounts::absent(type_name));
            continue;
        };
        let (counts, found) = judge(tool.tool, manifest, &names);
        problems.extend(found);
        types.push(counts);
    }
    Ok(ToolCounts { tool: tool.tool, types })
}

/// The counts of every manifest in `tools` against `index`.
///
/// # Errors
///
/// [`DbError`] when the index cannot be read.
pub fn scan(index: &Index, tools: &[&ToolManifest]) -> Result<Scan, DbError> {
    let provenance = Provenance::from_meta(&index.stats()?.meta);
    let mut problems = Vec::new();
    let mut counted = Vec::new();
    for tool in tools {
        counted.push(scan_tool(index, tool, &mut problems)?);
    }
    Ok(Scan { provenance, tools: counted, problems })
}

#[cfg(test)]
mod tests;
