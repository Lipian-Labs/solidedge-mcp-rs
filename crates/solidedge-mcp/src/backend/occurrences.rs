// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of `se_occurrences` and `se_bom`: the occurrence tree and the bill of
//! materials of an assembly, as [`Backend::occurrences`](super::Backend::occurrences) and
//! [`Backend::bom`](super::Backend::bom) return them. The COM reader is `com/occurrences.rs`.
//!
//! # Members read
//!
//! Only property gets, plus `Item(index)` of the two occurrence collections, which the type
//! libraries declare as a method and which is called as one. The document comes from the shared
//! document check (`com/document.rs`), then its `Occurrences`. A collection (`Occurrences`, `SubOccurrences`): `Count`,
//! `Item`. A top-level occurrence: `Name`, `OccurrenceFileName`, `Quantity`, `Visible`,
//! `Subassembly`, `ReferenceOnly`, `IncludeInBom`, `SubOccurrences`. A sub-occurrence (the
//! items of `SubOccurrences`, a type of its own): `Name`, `SubOccurrenceFileName`, `Visible`,
//! `Subassembly`, `ExcludeFromReports`, `SubOccurrences`. A sub-occurrence has no quantity
//! and no reference-only state; each counts once.
//!
//! The members that return the referenced document itself (`OccurrenceDocument`,
//! `SubOccurrenceDocument`) are never read: the file name strings tell which file an
//! occurrence references without asking Solid Edge for that document.
//!
//! # Suppressed occurrences
//!
//! A suppressed occurrence leaves the `Occurrences` collection (measured on Solid Edge 2026:
//! six items became five, and the later ones moved up one place), and no occurrence member
//! says it is suppressed. So both readers also call the document's
//! `GetSuppressedComponents` once, for the top level only ([`Suppressed`]): `se_occurrences`
//! names them in a section of their own, `se_bom` counts them as left out (decision 22).
//!
//! # Cost
//!
//! An occurrence costs one `Item` call, five to seven gets and a release (about 0.5 ms each
//! when Solid Edge is idle), and an assembly two more for its `SubOccurrences` and their
//! count. So both readers stop after a number of occurrences the caller sets, and say where
//! they stopped; the tree is resumed from an occurrence path, reached in a few calls per
//! level because the collections are indexed.

use std::collections::HashMap;
use std::time::Duration;

use super::DocumentKind;

/// The kinds of document whose occurrences can be read.
pub const ASSEMBLY_KINDS: [DocumentKind; 3] =
    [DocumentKind::Assembly, DocumentKind::WeldmentAssembly, DocumentKind::SynchronousAssembly];

/// Whether `se_occurrences` and `se_bom` read documents of `kind`: one of [`ASSEMBLY_KINDS`].
/// A kind Solid Edge did not answer is tried (as the other one-document tools do).
#[must_use]
pub fn reads_occurrences(kind: Option<DocumentKind>) -> bool {
    kind.is_none_or(|k| ASSEMBLY_KINDS.contains(&k))
}

/// What one read cost: occurrences read, calls to Solid Edge (gets and method calls, the
/// document's included; releases not counted) and the time the whole read took.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReadStats {
    /// Occurrences read (each `Item` asked for, also one that could not be read).
    pub occurrences: usize,
    /// Gets and method calls made.
    pub calls: usize,
    /// How long the read took.
    pub elapsed: Duration,
}

/// What [`Backend::occurrences`](super::Backend::occurrences) reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OccurrenceOptions {
    /// How many levels: 1 is the top level only.
    pub depth: usize,
    /// Where to start, as an occurrence path (1-based positions from the top level; empty:
    /// the first occurrence). The walk goes on in depth-first order from there, through the
    /// rest of the tree, and never goes back before it.
    pub from: Vec<usize>,
    /// The most occurrences to read.
    pub max_occurrences: usize,
}

/// One occurrence of the tree. `None` fields are unknown, or (`quantity`, `reference_only`)
/// not offered by a sub-occurrence.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OccurrenceInfo {
    /// Its place: 1-based positions from the top level; its length is its level.
    pub path: Vec<usize>,
    /// Whether Solid Edge returned it at all; when not, every other field is `None`.
    pub read: bool,
    /// Its name.
    pub name: Option<String>,
    /// The file it references, as Solid Edge gives it (usually a full path).
    pub file: Option<String>,
    /// Its quantity (top-level occurrences only).
    pub quantity: Option<i64>,
    /// Whether it is shown.
    pub visible: Option<bool>,
    /// Whether it is itself an assembly.
    pub assembly: Option<bool>,
    /// Whether it is reference only (top-level occurrences only).
    pub reference_only: Option<bool>,
    /// Whether it is included in reports and bills of material.
    pub in_reports: Option<bool>,
    /// How many sub-occurrences it has (assemblies only, when they could be counted).
    pub children: Option<usize>,
}

/// The window of an assembly's occurrence tree that was read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OccurrenceTree {
    /// How many occurrences the top level has.
    pub top_level: usize,
    /// The occurrences read, in depth-first tree order.
    pub items: Vec<OccurrenceInfo>,
    /// The path of the next occurrence when the read stopped at its cap; `None` when it
    /// reached the end of the tree (within the depth). A position, so an occurrence that
    /// could not be read is neither repeated nor skipped by the next call.
    pub next: Option<Vec<usize>>,
    /// The suppressed occurrences of the top level, which are not in `items`.
    pub suppressed: Suppressed,
    /// What the read cost.
    pub stats: ReadStats,
}

/// One suppressed occurrence of an assembly's top level, as `GetSuppressedComponents` gives
/// it. `None` fields are unknown.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SuppressedComponent {
    /// Its name.
    pub name: Option<String>,
    /// Its occurrence id.
    pub id: Option<i64>,
    /// The file it references, as Solid Edge gives it (usually a full path).
    pub file: Option<String>,
}

/// The suppressed occurrences of an assembly's top level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Suppressed {
    /// They were read.
    Read {
        /// How many there are.
        count: usize,
        /// The first ones, at most the read's cap. A bill of materials reads only the count,
        /// so it leaves this empty.
        components: Vec<SuppressedComponent>,
        /// Whether the cap left some out of `components`.
        capped: bool,
    },
    /// They could not be read (the method is missing on an older version, or Solid Edge
    /// refused it); why, in a few words.
    Unknown {
        /// Why.
        reason: String,
    },
}

impl Default for Suppressed {
    /// None suppressed.
    fn default() -> Self {
        Self::Read { count: 0, components: Vec::new(), capped: false }
    }
}

impl Suppressed {
    /// How many there are, `None` when they could not be read.
    #[must_use]
    pub fn count(&self) -> Option<usize> {
        match self {
            Self::Read { count, .. } => Some(*count),
            Self::Unknown { .. } => None,
        }
    }
}

/// How deep [`Backend::bom`](super::Backend::bom) goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BomLevels {
    /// The top-level occurrences only.
    Top,
    /// Down to the parts, sub-assemblies listed as rows of their own as well.
    All,
}

/// How many levels a bill of materials with [`BomLevels::All`] descends at most.
pub const MAX_BOM_LEVELS: usize = 32;

/// What [`Backend::bom`](super::Backend::bom) reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BomOptions {
    /// How deep.
    pub levels: BomLevels,
    /// The most occurrences to read.
    pub max_occurrences: usize,
}

/// One distinct file of a bill of materials.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BomRow {
    /// The file, as Solid Edge gives it (usually a full path); files are told apart by it,
    /// ignoring case.
    pub file: String,
    /// The total quantity: each occurrence's quantity times those of the occurrences above
    /// it, summed.
    pub quantity: u64,
    /// Whether it is an assembly (`None`: unknown for every occurrence of it).
    pub assembly: Option<bool>,
    /// How many occurrences reference it.
    pub occurrences: usize,
}

/// A bill of materials.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bom {
    /// One row per distinct file, sorted by file name (ignoring case), then by the whole
    /// file string.
    pub rows: Vec<BomRow>,
    /// Occurrences left out because they are reference only or excluded from reports; what
    /// they contain is not read.
    pub skipped: usize,
    /// Occurrences that could not be read at all.
    pub unreadable: usize,
    /// Occurrences read whose file Solid Edge did not give (not in `rows`).
    pub unknown_file: usize,
    /// Occurrences whose quantity Solid Edge did not give, or gave as less than 1; counted
    /// as 1.
    pub unknown_quantity: usize,
    /// Sub-assemblies at [`MAX_BOM_LEVELS`] whose contents were not read.
    pub too_deep: usize,
    /// The suppressed top-level occurrences, never counted in `rows` (they are not in the
    /// `Occurrences` collection); only their count is read.
    pub suppressed: Suppressed,
    /// Whether every occurrence was read: `false` when the cap stopped the read, so the
    /// totals are partial.
    pub complete: bool,
    /// What the read cost.
    pub stats: ReadStats,
}

/// Adds up a bill of materials: one row per file, compared ignoring case.
#[derive(Debug, Default)]
pub struct BomTally {
    rows: Vec<BomRow>,
    by_key: HashMap<String, usize>,
}

/// `text` upper-cased one character at a time, `/` as `\`: the key under which two file
/// strings are the same file (as [`crate::live::same_file_name`] compares them).
fn file_key(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c == '/' {
                return '\\';
            }
            let mut upper = c.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(u), None) => u,
                _ => c,
            }
        })
        .collect()
}

/// The file name of `file`: what follows its last `\` or `/`.
#[must_use]
pub fn file_name(file: &str) -> &str {
    file.rsplit(['\\', '/']).next().unwrap_or(file)
}

impl BomTally {
    /// Count `quantity` of `file`.
    pub fn add(&mut self, file: &str, quantity: u64, assembly: Option<bool>) {
        let key = file_key(file);
        let row = match self.by_key.get(&key).copied() {
            Some(at) => self.rows.get_mut(at),
            None => {
                self.by_key.insert(key, self.rows.len());
                self.rows.push(BomRow {
                    file: file.to_owned(),
                    quantity: 0,
                    assembly: None,
                    occurrences: 0,
                });
                self.rows.last_mut()
            }
        };
        if let Some(row) = row {
            row.quantity = row.quantity.saturating_add(quantity);
            row.occurrences = row.occurrences.saturating_add(1);
            row.assembly = match (row.assembly, assembly) {
                (Some(true), _) | (_, Some(true)) => Some(true),
                (Some(false), _) | (_, Some(false)) => Some(false),
                _ => None,
            };
        }
    }

    /// The rows, sorted by file name ignoring case, then by the whole file string.
    #[must_use]
    pub fn into_rows(self) -> Vec<BomRow> {
        let mut rows = self.rows;
        rows.sort_by_cached_key(|r| {
            (file_key(file_name(&r.file)), file_key(&r.file), r.file.clone())
        });
        rows
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tally_sorts_by_file_name_ignoring_case() {
        let mut tally = BomTally::default();
        tally.add("D:\\b\\zeta.par", 1, Some(false));
        tally.add("C:\\a\\Alpha.par", 2, None);
        tally.add("C:\\A\\ALPHA.PAR", 3, Some(false));
        tally.add("D:\\z\\alpha.par", 1, Some(false));
        tally.add("beta.asm", 1, Some(true));
        let rows = tally.into_rows();
        let shown: Vec<(&str, u64, Option<bool>)> =
            rows.iter().map(|r| (r.file.as_str(), r.quantity, r.assembly)).collect();
        assert_eq!(
            shown,
            [
                ("C:\\a\\Alpha.par", 5, Some(false)),
                ("D:\\z\\alpha.par", 1, Some(false)),
                ("beta.asm", 1, Some(true)),
                ("D:\\b\\zeta.par", 1, Some(false)),
            ]
        );
        assert_eq!(file_name("C:/x/y.par"), "y.par");
        assert_eq!(file_name("plain"), "plain");
    }

    #[test]
    fn assemblies_and_unknown_kinds_are_read() {
        for kind in ASSEMBLY_KINDS {
            assert!(reads_occurrences(Some(kind)));
        }
        assert!(reads_occurrences(None));
        for kind in [DocumentKind::Part, DocumentKind::Draft, DocumentKind::AssemblyViewer] {
            assert!(!reads_occurrences(Some(kind)), "{kind:?}");
        }
    }
}
