// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: `se_occurrences` and `se_bom` on the first open assembly of the running
//! Solid Edge, if any (issue 50, the assembly box).
//!
//! `cargo test -p solidedge-mcp --test live_assembly_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never opens, activates, saves, closes or changes a document:
//! it lists the open documents, counts them, reads the first open assembly's whole occurrence
//! tree by its place in the list, counts the documents again, reads its bill of materials
//! (every level), counts them once more. Only property gets plus the collections' `Item` and
//! the document's `GetSuppressedComponents` (see `backend/com/occurrences.rs`). It prints:
//!
//! - the occurrence count per level;
//! - per occurrence its path, a file NUMBER (the same number for the same file, compared as
//!   the bill of materials compares them; never the name), its `Quantity` next to how many
//!   top-level occurrences share its file, and the flags as read (visible, assembly, reference
//!   only, in reports, which is `IncludeInBom` at the top level and `!ExcludeFromReports`
//!   below);
//! - the occurrences Solid Edge did not return or returned without a file or quantity;
//! - the suppressed top-level occurrences (not in the tree, read with
//!   `GetSuppressedComponents`): their count, and per one its occurrence id, a file number (the
//!   tree's number when the tree references the same file) and its name's length, never the
//!   name; and the count the bill of materials read. The test never suppresses anything;
//!   suppress an occurrence by hand first to see one;
//! - the document count before and after each read, to show the file-name members load no
//!   document;
//! - the time of each read and per occurrence;
//! - per bill-of-materials row its quantity and occurrence count next to a count of the tree's
//!   occurrences of that file (with and without the top-level `Quantity` as a multiplier), and
//!   whether they agree.
//!
//! Each COM call times out after 5 s; on a timeout or a busy Solid Edge the test stops at once
//! without retrying. When Solid Edge is not running, or no assembly is open, it says so and
//! passes. After every backend call the session must hold no object handle.

#[path = "common/live_reads.rs"]
mod reads;

use std::collections::{BTreeMap, HashMap};
use std::time::Duration;

use solidedge_mcp::backend::{
    ASSEMBLY_KINDS, Backend, Bom, BomLevels, BomOptions, ComBackend, DocumentRead, DocumentRef,
    MAX_BOM_LEVELS, OccurrenceInfo, OccurrenceOptions, OccurrenceTree, ReadStats, Suppressed,
};

use reads::*;

const TIMEOUT: Duration = Duration::from_secs(5);
/// The most occurrences each read takes.
const MAX_READ: usize = 5000;
/// The most occurrences printed one per line.
const MAX_PRINTED: usize = 300;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// A file string as a key: each character upper-cased on its own, `/` as `\` (the rule
    /// the bill of materials tells files apart by).
    pub(crate) fn file_key(file: &str) -> String {
        file.chars()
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

    /// A number per distinct file, in the order the tree first names it (1-based).
    #[derive(Default)]
    pub(crate) struct FileNumbers(HashMap<String, usize>);

    impl FileNumbers {
        pub(crate) fn of(items: &[OccurrenceInfo]) -> Self {
            let mut numbers = HashMap::new();
            for file in items.iter().filter_map(|i| i.file.as_deref()) {
                let next = numbers.len().saturating_add(1);
                numbers.entry(file_key(file)).or_insert(next);
            }
            Self(numbers)
        }

        pub(crate) fn of_file(&self, file: Option<&str>) -> Option<usize> {
            file.and_then(|f| self.0.get(&file_key(f)).copied())
        }

        pub(crate) fn len(&self) -> usize {
            self.0.len()
        }
    }

    pub(crate) fn cost(stats: &ReadStats) -> String {
        let total = ms(stats.elapsed);
        let per = if stats.occurrences == 0 { 0.0 } else { total / stats.occurrences as f64 };
        format!(
            "{} occurrences, {} calls, {total:.1} ms ({per:.2} ms per occurrence)",
            stats.occurrences, stats.calls
        )
    }

    /// Whether a bill of materials leaves `info` out (and what it contains).
    pub(crate) fn left_out(info: &OccurrenceInfo) -> bool {
        info.reference_only == Some(true) || info.in_reports == Some(false)
    }

    /// How many top-level occurrences reference each file number.
    pub(crate) fn top_level_counts(
        items: &[OccurrenceInfo],
        files: &FileNumbers,
    ) -> HashMap<usize, usize> {
        let mut counts = HashMap::new();
        for item in items.iter().filter(|i| i.path.len() == 1) {
            if let Some(n) = files.of_file(item.file.as_deref()) {
                let count = counts.entry(n).or_insert(0usize);
                *count = count.saturating_add(1);
            }
        }
        counts
    }

    /// The whole tree of the assembly, every level down to [`MAX_BOM_LEVELS`].
    pub(crate) fn read_tree(
        backend: &ComBackend,
        document: &DocumentRef,
    ) -> Option<OccurrenceTree> {
        let options = OccurrenceOptions {
            depth: MAX_BOM_LEVELS,
            from: Vec::new(),
            max_occurrences: MAX_READ,
        };
        let read = timed("occurrences, every level", || backend.occurrences(document, &options))?;
        assert_released(backend, "occurrences");
        let tree = match read {
            DocumentRead::Read { data, .. } => data,
            other => panic!("the listed assembly was not read: {}", read_kind(&other)),
        };
        println!(
            "  top level {}, read: {}, stopped at the cap of {MAX_READ}: {}",
            tree.top_level,
            cost(&tree.stats),
            tree.next.is_some()
        );
        Some(tree)
    }

    /// The bill of materials, every level.
    pub(crate) fn read_bom(backend: &ComBackend, document: &DocumentRef) -> Option<Bom> {
        let options = BomOptions { levels: BomLevels::All, max_occurrences: MAX_READ };
        let read = timed("bom, every level", || backend.bom(document, &options))?;
        assert_released(backend, "bom");
        let bom = match read {
            DocumentRead::Read { data, .. } => data,
            other => panic!("the listed assembly was not read: {}", read_kind(&other)),
        };
        println!(
            "  rows {}, skipped {}, unreadable {}, unknown file {}, unknown quantity {}, too deep \
             {}, complete {}, suppressed {:?}, read: {}",
            bom.rows.len(),
            bom.skipped,
            bom.unreadable,
            bom.unknown_file,
            bom.unknown_quantity,
            bom.too_deep,
            bom.complete,
            bom.suppressed.count(),
            cost(&bom.stats)
        );
        Some(bom)
    }
}

/// What the tree says each bill-of-materials row should hold.
#[cfg(test)]
mod tally {
    use super::support::*;
    use super::*;

    /// The tree's occurrences of one file, the bill of materials' way: the contents of an
    /// occurrence it leaves out are left out too.
    #[derive(Debug, Default, Clone, Copy)]
    pub(crate) struct Expected {
        /// How many occurrences reference it.
        pub(crate) occurrences: usize,
        /// The same, each counted `Quantity` times of its top-level occurrence.
        pub(crate) weighted: u64,
    }

    /// The top-level `Quantity` of each top-level position, 1 when unknown or below 1.
    fn top_quantities(items: &[OccurrenceInfo]) -> HashMap<usize, u64> {
        items
            .iter()
            .filter(|i| i.path.len() == 1)
            .filter_map(|i| {
                let q = i.quantity.and_then(|q| u64::try_from(q).ok()).filter(|q| *q >= 1);
                i.path.first().map(|at| (*at, q.unwrap_or(1)))
            })
            .collect()
    }

    /// Per file number, what the tree counts.
    pub(crate) fn expected(
        items: &[OccurrenceInfo],
        files: &FileNumbers,
    ) -> BTreeMap<usize, Expected> {
        let quantities = top_quantities(items);
        let mut left: Vec<&[usize]> = Vec::new();
        let mut out: BTreeMap<usize, Expected> = BTreeMap::new();
        for item in items.iter().filter(|i| i.read) {
            if left.iter().any(|p| item.path.starts_with(p)) {
                continue;
            }
            if left_out(item) {
                left.push(&item.path);
                continue;
            }
            let Some(n) = files.of_file(item.file.as_deref()) else { continue };
            let factor = item.path.first().and_then(|at| quantities.get(at)).copied().unwrap_or(1);
            let entry = out.entry(n).or_default();
            entry.occurrences = entry.occurrences.saturating_add(1);
            entry.weighted = entry.weighted.saturating_add(factor);
        }
        out
    }
}

/// What the test prints of the tree.
#[cfg(test)]
mod show {
    use super::support::*;
    use super::*;

    pub(crate) fn levels(tree: &OccurrenceTree) {
        let mut per_level: BTreeMap<usize, usize> = BTreeMap::new();
        for item in &tree.items {
            let count = per_level.entry(item.path.len()).or_insert(0);
            *count = count.saturating_add(1);
        }
        for (level, count) in &per_level {
            println!("  level {level}: {count} occurrences");
        }
    }

    pub(crate) fn occurrences(tree: &OccurrenceTree, files: &FileNumbers) {
        let top = top_level_counts(&tree.items, files);
        println!("  {} distinct files; per occurrence (at most {MAX_PRINTED}):", files.len());
        for item in tree.items.iter().take(MAX_PRINTED) {
            let file = files.of_file(item.file.as_deref());
            let sharing = file.and_then(|n| top.get(&n)).copied();
            println!(
                "  {:?}: read {}, file #{file:?}, quantity {:?} (top-level occurrences of the \
                 file: {sharing:?}), visible {:?}, assembly {:?}, reference only {:?}, in \
                 reports {:?}, children {:?}, name length {:?}",
                item.path,
                item.read,
                item.quantity,
                item.visible,
                item.assembly,
                item.reference_only,
                item.in_reports,
                item.children,
                chars(item.name.as_deref())
            );
        }
    }

    /// The top-level `Quantity` values against the number of top-level occurrences of the
    /// same file: all 1 suggests a per-occurrence multiplier that is never used; equal to the
    /// count where a file repeats suggests a count of identical occurrences.
    pub(crate) fn quantities(tree: &OccurrenceTree, files: &FileNumbers) {
        let top = top_level_counts(&tree.items, files);
        let (mut one, mut equal, mut other, mut unknown) = (0usize, 0usize, 0usize, 0usize);
        for item in tree.items.iter().filter(|i| i.path.len() == 1) {
            let sharing = files.of_file(item.file.as_deref()).and_then(|n| top.get(&n)).copied();
            let slot = match (item.quantity, sharing) {
                (None, _) => &mut unknown,
                (Some(1), _) => &mut one,
                (Some(q), Some(s)) if s > 1 && usize::try_from(q).ok() == Some(s) => &mut equal,
                _ => &mut other,
            };
            *slot = slot.saturating_add(1);
        }
        println!(
            "  top-level Quantity: 1 on {one}, equal to the number of top-level occurrences of \
             its file (more than 1) on {equal}, another value on {other}, unknown on {unknown}"
        );
    }

    /// The suppressed top-level occurrences, which are not in the tree: per one its id, a
    /// file number and its name's length (never the name).
    pub(crate) fn suppressed(tree: &OccurrenceTree, files: &FileNumbers) {
        let (count, components, capped) = match &tree.suppressed {
            Suppressed::Read { count, components, capped } => (count, components, capped),
            Suppressed::Unknown { reason } => {
                println!("  suppressed: could not be read ({reason})");
                return;
            }
        };
        println!(
            "  suppressed (not in the tree): {count}, read {}, cut by the cap {capped}",
            components.len()
        );
        for component in components.iter().take(MAX_PRINTED) {
            println!(
                "  suppressed id {:?}: file #{:?} (file given {}), name length {:?}",
                component.id,
                files.of_file(component.file.as_deref()),
                component.file.is_some(),
                chars(component.name.as_deref())
            );
        }
    }

    /// The occurrences that are otherwise odd: not returned, no file, no quantity at the top
    /// level, or hidden.
    pub(crate) fn odd(tree: &OccurrenceTree, files: &FileNumbers) {
        let odd = tree.items.iter().filter(|i| {
            !i.read
                || i.file.is_none()
                || (i.path.len() == 1 && i.quantity.is_none())
                || i.visible == Some(false)
        });
        for item in odd {
            println!(
                "  odd {:?}: read {}, file #{:?}, quantity {:?}, visible {:?}, assembly {:?}, \
                 reference only {:?}, in reports {:?}",
                item.path,
                item.read,
                files.of_file(item.file.as_deref()),
                item.quantity,
                item.visible,
                item.assembly,
                item.reference_only,
                item.in_reports
            );
        }
    }

    /// How many occurrences per combination of level (top or below) and exclusion flags.
    pub(crate) fn flags(tree: &OccurrenceTree) {
        type Key = (bool, Option<bool>, Option<bool>);
        let mut combos: BTreeMap<Key, usize> = BTreeMap::new();
        for item in tree.items.iter().filter(|i| i.read) {
            let key = (item.path.len() == 1, item.reference_only, item.in_reports);
            let count = combos.entry(key).or_insert(0);
            *count = count.saturating_add(1);
        }
        for ((top, reference, reports), count) in &combos {
            println!(
                "  top level {top}, reference only {reference:?}, in reports {reports:?}: {count}"
            );
        }
    }
}

/// The bill of materials against the tree; whether they agree.
#[cfg(test)]
mod compare {
    use super::support::*;
    use super::*;

    /// Print each row against the tree; the number of rows whose quantity equals the plain
    /// occurrence count, and whether every row agrees with the tree's weighted count.
    pub(crate) fn rows(bom: &Bom, tree: &OccurrenceTree, files: &FileNumbers) -> bool {
        let expected = tally::expected(&tree.items, files);
        let (mut plain, mut agree) = (0usize, true);
        for row in &bom.rows {
            let n = files.of_file(Some(&row.file));
            let want = n.and_then(|n| expected.get(&n)).copied().unwrap_or_default();
            let count = u64::try_from(want.occurrences).unwrap_or(u64::MAX);
            let same = row.occurrences == want.occurrences && row.quantity == want.weighted;
            agree &= same;
            if row.quantity == count {
                plain = plain.saturating_add(1);
            }
            println!(
                "  row file #{n:?}: bom quantity {}, bom occurrences {}, assembly {:?}; tree \
                 occurrences {}, tree count with Quantity {}; agrees {same}",
                row.quantity, row.occurrences, row.assembly, want.occurrences, want.weighted
            );
        }
        let missing = expected.len().saturating_sub(bom.rows.len());
        println!(
            "  bom quantity equals the plain occurrence count on {plain} of {} rows; files the \
             tree counts but the bom has no row for: {missing}; every row agrees: {agree}",
            bom.rows.len()
        );
        agree && missing == 0
    }
}

use support::*;

#[test]
#[ignore = "needs a running Solid Edge with an assembly open; reads properties only"]
fn assembly_occurrences_quantities_flags_and_bom_of_the_running_solid_edge() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    let Some(list) = list_documents(&backend) else { return };
    let Some(at) = position_of(&list, &ASSEMBLY_KINDS) else {
        skipped("assembly");
        return;
    };
    println!("assembly at position {at}, name length {:?}", chars(list.items[at].name.as_deref()));
    let document = listed_ref(&list, at);
    let Some(before) = document_total(&backend, "document count before") else { return };
    let Some(tree) = read_tree(&backend, &document) else { return };
    let Some(after_tree) = document_total(&backend, "document count after the tree") else {
        return;
    };
    println!("  documents open: before {before}, after the tree {after_tree}");
    let files = FileNumbers::of(&tree.items);
    show::levels(&tree);
    show::occurrences(&tree, &files);
    show::quantities(&tree, &files);
    show::suppressed(&tree, &files);
    show::odd(&tree, &files);
    show::flags(&tree);
    let Some(bom) = read_bom(&backend, &document) else { return };
    let Some(after_bom) = document_total(&backend, "document count after the bom") else {
        return;
    };
    println!("  documents open: after the bom {after_bom}");
    let complete = tree.next.is_none() && bom.complete;
    let agree = compare::rows(&bom, &tree, &files);
    if !complete {
        println!("  a read stopped at its cap: the comparison is partial and not asserted");
    }
    assert_eq!(before, after_tree, "reading the tree changed the number of open documents");
    assert_eq!(before, after_bom, "reading the bom changed the number of open documents");
    assert!(!complete || agree, "the bill of materials does not agree with the tree");
    if let (Some(listed), Some(counted)) = (tree.suppressed.count(), bom.suppressed.count()) {
        assert_eq!(listed, counted, "the two reads found different suppressed counts");
    }
}
