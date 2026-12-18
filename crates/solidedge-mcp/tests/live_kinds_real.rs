// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: a sheet-metal document and a draft of the running Solid Edge, if any (issue
//! 50, the sheet metal and draft box), and the wrong-kind answers of the tools that do not
//! apply to a document.
//!
//! `cargo test -p solidedge-mcp --test live_kinds_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never opens, activates, saves, closes or changes a document:
//! it lists the open documents and reads the first of each kind by its place in that list.
//! For the first sheet-metal document: its feature list (or the wrong-kind answer for a
//! synchronous one), and occurrences and bill of materials, which must answer the wrong kind.
//! For the first draft: property sets and selection (which read drafts), and features,
//! variables, occurrences and bill of materials, which must answer the wrong kind. For the
//! first part: occurrences and bill of materials; for the first assembly: features; all must
//! answer the wrong kind. A wrong-kind answer is `DocumentRead::WrongKind`, or an error of
//! kind `Unsupported`; any other error fails the test. Each read that does not apply reads
//! only the document's identity and kind. It prints kinds, counts, type numbers and name
//! lengths only.
//!
//! Each COM call times out after 5 s; on a timeout or a busy Solid Edge the test stops at once
//! without retrying. When Solid Edge is not running it says so and passes; a kind with no
//! document open is skipped with a message. After every backend call the session must hold no
//! object handle.

#[path = "common/live_reads.rs"]
mod reads;

use std::time::Duration;

use solidedge_mcp::backend::{
    ASSEMBLY_KINDS, Backend, BomLevels, BomOptions, ComBackend, DocumentKind, DocumentList,
    DocumentRead, DocumentRef, ErrorKind, OccurrenceOptions, Page, VariableQuery,
};

use reads::*;

const TIMEOUT: Duration = Duration::from_secs(5);
/// The most features, property sets and selected objects read.
const PAGE: Page = Page { offset: 0, limit: 200 };
/// The most occurrences or variables a read that should not apply would take.
const SMALL_CAP: usize = 10;
/// The sheet-metal kinds.
const SHEET_METAL_KINDS: [DocumentKind; 2] =
    [DocumentKind::SheetMetal, DocumentKind::SynchronousSheetMetal];

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// The first document of `kinds` as the tools name it; says so when there is none.
    pub(crate) fn first(
        list: &DocumentList,
        kinds: &[DocumentKind],
        what: &str,
    ) -> Option<DocumentRef> {
        let Some(at) = position_of(list, kinds) else {
            skipped(what);
            return None;
        };
        let doc = &list.items[at];
        println!(
            "{what} at position {at}: {}, name length {:?}",
            kind_label(doc.kind),
            chars(doc.name.as_deref())
        );
        Some(listed_ref(list, at))
    }

    /// Occurrences and bill of materials, which must answer the wrong kind.
    pub(crate) fn no_occurrences(backend: &ComBackend, target: &DocumentRef) -> Option<()> {
        let options = OccurrenceOptions { depth: 1, from: Vec::new(), max_occurrences: SMALL_CAP };
        expect_not_applicable("occurrences", || backend.occurrences(target, &options))?;
        assert_released(backend, "occurrences");
        let options = BomOptions { levels: BomLevels::All, max_occurrences: SMALL_CAP };
        expect_not_applicable("bom", || backend.bom(target, &options))?;
        assert_released(backend, "bom");
        Some(())
    }

    /// The feature list, which must answer the wrong kind.
    pub(crate) fn no_features(backend: &ComBackend, target: &DocumentRef) -> Option<()> {
        expect_not_applicable("features", || backend.features(target, PAGE))?;
        assert_released(backend, "features");
        Some(())
    }

    /// The feature list of a sheet-metal document as read, or its wrong-kind answer.
    pub(crate) fn sheet_metal_features(backend: &ComBackend, target: &DocumentRef) -> Option<()> {
        let read = timed("features", || backend.features(target, PAGE))?;
        assert_released(backend, "features");
        println!("  features: {}", read_kind(&read));
        let DocumentRead::Read { data, .. } = read else { return Some(()) };
        println!(
            "  {} features, {} read, {} unreadable",
            data.total,
            data.items.len(),
            data.unreadable
        );
        for f in &data.items {
            println!(
                "  - {}: {}, status {:?}, suppressed {:?}, mode {:?}, name length {:?}",
                f.position,
                shown_type(f.type_number),
                f.status,
                f.suppressed,
                f.mode,
                f.name.as_ref().map(|n| n.chars)
            );
        }
        Some(())
    }

    /// What a draft answers: property sets and selection read; the rest the wrong kind.
    pub(crate) fn draft(backend: &ComBackend, target: &DocumentRef) -> Option<()> {
        let sets = timed("property sets", || backend.property_sets(target, PAGE))?;
        assert_released(backend, "property sets");
        println!("  property sets: {}", read_kind(&sets));
        assert!(matches!(sets, DocumentRead::Read { .. }), "a draft's property sets are read");
        match backend.selection(target, PAGE) {
            Ok(selection) => println!("  selection: {}", read_kind(&selection)),
            Err(e) if e.kind() == ErrorKind::Unsupported => println!("  selection: unsupported"),
            Err(e) => panic!("selection: error kind {:?}, stopping without retrying", e.kind()),
        }
        assert_released(backend, "selection");
        no_features(backend, target)?;
        let query = VariableQuery { offset: 0, limit: SMALL_CAP, filter: None };
        expect_not_applicable("variables", || backend.variables(target, &query))?;
        assert_released(backend, "variables");
        no_occurrences(backend, target)
    }
}

use support::*;

#[test]
#[ignore = "needs a running Solid Edge with a sheet metal document and a draft open; reads only"]
fn sheet_metal_and_draft_and_the_wrong_kind_answers_of_the_running_solid_edge() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    let Some(list) = list_documents(&backend) else { return };
    if let Some(target) = first(&list, &SHEET_METAL_KINDS, "sheet metal document")
        && sheet_metal_features(&backend, &target)
            .and_then(|()| no_occurrences(&backend, &target))
            .is_none()
    {
        return;
    }
    if let Some(target) = first(&list, &[DocumentKind::Draft], "draft")
        && draft(&backend, &target).is_none()
    {
        return;
    }
    if let Some(target) = first(&list, &[DocumentKind::Part], "part")
        && no_occurrences(&backend, &target).is_none()
    {
        return;
    }
    if let Some(target) = first(&list, &ASSEMBLY_KINDS, "assembly") {
        let _ = no_features(&backend, &target);
    }
}
