// SPDX-License-Identifier: MIT OR Apache-2.0
//! The COM readers of `se_occurrences` and `se_bom`. The document comes from
//! [`checked_document`](super::document::checked_document), and the occurrences are read from
//! the handle it returns, so the check and the read are bound to one object.
//!
//! # Members used
//!
//! The document check's members (see `document.rs`), then all checked as read-only in the API
//! index built from the installed type libraries. Document: `Occurrences` (get). A collection
//! (`Occurrences`, `SubOccurrences`): `Count` (get) and `Item(index)`, which the type libraries
//! declare as a METHOD and which is called as one, 1-based. A top-level occurrence: `Name`,
//! `OccurrenceFileName`, `Quantity`, `Visible`, `Subassembly`, `ReferenceOnly`, `IncludeInBom`,
//! `SubOccurrences` (gets). A sub-occurrence: `Name`, `SubOccurrenceFileName`, `Visible`,
//! `Subassembly`, `ExcludeFromReports`, `SubOccurrences` (gets). Never `OccurrenceDocument` or
//! `SubOccurrenceDocument`, which hand out the referenced document. Nothing is put, saved or
//! activated. After the walk, the document's `GetSuppressedComponents` (a method with
//! by-reference outputs) and three gets per suppressed occurrence, in the `suppressed`
//! submodule.

use std::time::Duration;

use se_com::automation::{Handle, Target};

use super::document::checked_document;
use super::properties::{count, item};
use super::{Automation, Object, Reader};
use crate::backend::occurrences::{
    Bom, BomLevels, BomOptions, BomTally, MAX_BOM_LEVELS, OccurrenceInfo, OccurrenceOptions,
    OccurrenceTree, ReadStats, reads_occurrences,
};
use crate::backend::{BackendError, DocumentHeader, DocumentRead, DocumentRef};

mod suppressed;

use suppressed::{Want, read_suppressed};

/// An assembly opened for a read.
struct Opened {
    /// What the document check read of it.
    document: DocumentHeader,
    /// The document itself, kept for its suppressed occurrences.
    doc: Handle,
    /// Its `Occurrences` collection.
    occurrences: Handle,
}

/// The checked document and its `Occurrences` collection, or the answer to give instead (no
/// active document, or a document of another kind; nothing more was read).
fn open<A: Automation, T>(
    reader: &mut Reader<'_, A>,
    target: &DocumentRef,
) -> Result<Result<Opened, DocumentRead<T>>, BackendError> {
    let Some(doc) = checked_document(reader, target)? else {
        return Ok(Err(DocumentRead::NoActiveDocument));
    };
    let document = doc.header;
    if !reads_occurrences(document.kind) {
        reader.release(doc.handle);
        return Ok(Err(DocumentRead::WrongKind { document }));
    }
    let occurrences =
        reader.object(doc.handle.into(), "Occurrences", "AssemblyDocument.Occurrences")?;
    match occurrences {
        Object::Some(occurrences) => Ok(Ok(Opened { document, doc: doc.handle, occurrences })),
        _ => {
            reader.release(doc.handle);
            Err(BackendError::Unsupported {
                what: "the document's Occurrences collection".to_owned(),
            })
        }
    }
}

/// What a walk reads of each occurrence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    /// Everything [`OccurrenceInfo`] holds.
    Tree,
    /// What a bill of materials needs: file, quantity, assembly and the report flags.
    Bom,
}

/// One collection being walked.
struct Frame {
    /// `Occurrences` or a `SubOccurrences`.
    collection: Handle,
    /// Its count.
    count: usize,
    /// The 1-based position of the next item to read.
    next: usize,
    /// The path of the occurrence it belongs to (empty: the top level).
    path: Vec<usize>,
    /// The product of the quantities above it.
    factor: u64,
}

impl Frame {
    /// Whether its items are sub-occurrences.
    fn sub(&self) -> bool {
        !self.path.is_empty()
    }

    /// What its `Item` is called in errors.
    fn item_what(&self) -> &'static str {
        if self.sub() { "SubOccurrences.Item" } else { "Occurrences.Item" }
    }
}

/// An assembly's open `SubOccurrences` collection and its count, when it could be read.
type Children = (Handle, Option<usize>);

/// One occurrence's fields, and its open `SubOccurrences` collection with its count when
/// `want_children` and it is an assembly.
fn read_occurrence<A: Automation>(
    reader: &mut Reader<'_, A>,
    node: Handle,
    sub: bool,
    purpose: Purpose,
    want_children: bool,
) -> Result<(OccurrenceInfo, Option<Children>), BackendError> {
    let t = Target::from(node);
    let (kind, file_member) = if sub {
        ("SubOccurrence", "SubOccurrenceFileName")
    } else {
        ("Occurrence", "OccurrenceFileName")
    };
    let what = |member: &str| format!("{kind}.{member}");
    let mut info = OccurrenceInfo { read: true, ..OccurrenceInfo::default() };
    if purpose == Purpose::Tree {
        info.name = reader.string(t, "Name", &what("Name"))?;
    }
    info.file = reader.string(t, file_member, &what(file_member))?;
    if !sub {
        info.quantity = reader.integer(t, "Quantity", &what("Quantity"))?;
    }
    if purpose == Purpose::Tree {
        info.visible = reader.boolean(t, "Visible", &what("Visible"))?;
    }
    info.assembly = reader.boolean(t, "Subassembly", &what("Subassembly"))?;
    if sub {
        info.in_reports =
            reader.boolean(t, "ExcludeFromReports", &what("ExcludeFromReports"))?.map(|b| !b);
    } else {
        info.reference_only = reader.boolean(t, "ReferenceOnly", &what("ReferenceOnly"))?;
        info.in_reports = reader.boolean(t, "IncludeInBom", &what("IncludeInBom"))?;
    }
    let skipped = purpose == Purpose::Bom && left_out(&info);
    let mut children = None;
    if want_children && !skipped && info.assembly == Some(true) {
        match reader.object(t, "SubOccurrences", &what("SubOccurrences"))? {
            Object::Some(collection) => {
                let n = count(reader, collection, "SubOccurrences.Count")?;
                info.children = n;
                children = Some((collection, n));
            }
            Object::Nothing => info.children = Some(0),
            Object::Unknown => {}
        }
    }
    Ok((info, children))
}

/// Whether a bill of materials leaves `info` out: reference only, or excluded from reports.
fn left_out(info: &OccurrenceInfo) -> bool {
    info.reference_only == Some(true) || info.in_reports == Some(false)
}

/// The path `parent` + `at`.
fn child_path(parent: &[usize], at: usize) -> Vec<usize> {
    let mut path = parent.to_vec();
    path.push(at);
    path
}

/// "occurrence 2/5"
fn shown_path(path: &[usize]) -> String {
    let parts: Vec<String> = path.iter().map(usize::to_string).collect();
    format!("occurrence {}", parts.join("/"))
}

/// Go down to `from` (see [`OccurrenceOptions::from`]): the frames above it, the last one
/// positioned at it.
fn descend<A: Automation>(
    reader: &mut Reader<'_, A>,
    stack: &mut Vec<Frame>,
    from: &[usize],
) -> Result<(), BackendError> {
    let Some((last, parents)) = from.split_last() else {
        return Ok(());
    };
    let missing = |path: &[usize], count: usize| BackendError::NotFound {
        what: format!(
            "{} ({} at that level)",
            shown_path(path),
            match count {
                1 => "there is 1 occurrence".to_owned(),
                n => format!("there are {n} occurrences"),
            }
        ),
    };
    for &at in parents {
        let Some(frame) = stack.last_mut() else { return Ok(()) };
        let path = child_path(&frame.path, at);
        if at == 0 || at > frame.count {
            return Err(missing(&path, frame.count));
        }
        frame.next = at.saturating_add(1);
        let (collection, sub, item_what) = (frame.collection, frame.sub(), frame.item_what());
        let Some(node) = item(reader, collection, at.saturating_sub(1), item_what)? else {
            return Err(BackendError::NotFound {
                what: format!("{}: Solid Edge did not return it", shown_path(&path)),
            });
        };
        let member_what =
            if sub { "SubOccurrence.SubOccurrences" } else { "Occurrence.SubOccurrences" };
        let children = reader.object(node.into(), "SubOccurrences", member_what)?;
        reader.release(node);
        let Object::Some(children) = children else {
            return Err(BackendError::NotFound {
                what: format!("the sub-occurrences of {} (it has none)", shown_path(&path)),
            });
        };
        let n = count(reader, children, "SubOccurrences.Count")?.unwrap_or(0);
        stack.push(Frame { collection: children, count: n, next: 1, path, factor: 1 });
    }
    if let Some(frame) = stack.last_mut() {
        if *last == 0 || *last > frame.count {
            return Err(missing(&child_path(&frame.path, *last), frame.count));
        }
        frame.next = *last;
    }
    Ok(())
}

/// What a walk reports besides the occurrences.
#[derive(Default)]
struct Walked {
    next: Option<Vec<usize>>,
    read: usize,
}

/// Walk the tree below `stack` depth-first, at most `max` occurrences, `depth` levels;
/// `visit` gets each occurrence (one Solid Edge did not return too, with `read` false) and
/// the product of the quantities above it. Every position is visited once, in order.
fn walk<A: Automation>(
    reader: &mut Reader<'_, A>,
    stack: &mut Vec<Frame>,
    depth: usize,
    max: usize,
    purpose: Purpose,
    visit: &mut dyn FnMut(OccurrenceInfo, u64),
) -> Result<Walked, BackendError> {
    let mut walked = Walked::default();
    while let Some(frame) = stack.last_mut() {
        if frame.next > frame.count {
            let collection = frame.collection;
            stack.pop();
            reader.release(collection);
            continue;
        }
        if walked.read >= max {
            walked.next = Some(child_path(&frame.path, frame.next));
            break;
        }
        let at = frame.next;
        frame.next = at.saturating_add(1);
        let path = child_path(&frame.path, at);
        let (collection, sub, factor, item_what) =
            (frame.collection, frame.sub(), frame.factor, frame.item_what());
        walked.read = walked.read.saturating_add(1);
        let Some(node) = item(reader, collection, at.saturating_sub(1), item_what)? else {
            visit(OccurrenceInfo { path, ..OccurrenceInfo::default() }, factor);
            continue;
        };
        let level = path.len();
        // The tree shows how many sub-occurrences an assembly at its last level has; a bill
        // of materials needs them only to descend, or to count what is too deep.
        let want_children = purpose == Purpose::Tree || level < depth || depth >= MAX_BOM_LEVELS;
        let (mut info, children) = read_occurrence(reader, node, sub, purpose, want_children)?;
        reader.release(node);
        info.path = path.clone();
        let quantity = info.quantity.and_then(|q| u64::try_from(q).ok()).filter(|q| *q >= 1);
        let below = factor.saturating_mul(quantity.unwrap_or(1));
        match children {
            Some((collection, Some(n))) if n > 0 && level < depth => {
                stack.push(Frame { collection, count: n, next: 1, path, factor: below });
            }
            Some((collection, _)) => reader.release(collection),
            None => {}
        }
        visit(info, factor);
    }
    Ok(walked)
}

/// Release every collection still on `stack`.
fn release_all<A: Automation>(reader: &mut Reader<'_, A>, stack: Vec<Frame>) {
    for frame in stack {
        reader.release(frame.collection);
    }
}

/// The top-level frame of `occurrences`.
fn top<A: Automation>(
    reader: &mut Reader<'_, A>,
    occurrences: Handle,
) -> Result<Frame, BackendError> {
    match count(reader, occurrences, "Occurrences.Count")? {
        Some(n) => {
            Ok(Frame { collection: occurrences, count: n, next: 1, path: Vec::new(), factor: 1 })
        }
        None => {
            reader.release(occurrences);
            Err(BackendError::Unsupported { what: "Occurrences.Count".to_owned() })
        }
    }
}

/// [`Backend::occurrences`](crate::backend::Backend::occurrences) over a [`Reader`]; `clock`
/// gives the time since a fixed start, so tests can fix it.
pub(super) fn read_occurrences<A: Automation>(
    reader: &mut Reader<'_, A>,
    target: &DocumentRef,
    options: &OccurrenceOptions,
    clock: &dyn Fn() -> Duration,
) -> Result<DocumentRead<OccurrenceTree>, BackendError> {
    let started = clock();
    let calls_before = reader.reads();
    let Opened { document, doc, occurrences } = match open(reader, target)? {
        Ok(opened) => opened,
        Err(answer) => return Ok(answer),
    };
    let first = top(reader, occurrences)?;
    let top_level = first.count;
    let mut stack = vec![first];
    let depth = options.depth.max(1).max(options.from.len());
    let mut items = Vec::new();
    let result = descend(reader, &mut stack, &options.from).and_then(|()| {
        walk(reader, &mut stack, depth, options.max_occurrences, Purpose::Tree, &mut |info, _| {
            items.push(info);
        })
    });
    release_all(reader, stack);
    let walked = result?;
    let suppressed = read_suppressed(reader, doc, Want::List { cap: options.max_occurrences })?;
    reader.release(doc);
    let stats = ReadStats {
        occurrences: walked.read,
        calls: reader.reads().saturating_sub(calls_before),
        elapsed: clock().saturating_sub(started),
    };
    Ok(DocumentRead::Read {
        document,
        data: OccurrenceTree { top_level, items, next: walked.next, suppressed, stats },
    })
}

/// [`Backend::bom`](crate::backend::Backend::bom) over a [`Reader`]; `clock` as for
/// [`read_occurrences`].
pub(super) fn read_bom<A: Automation>(
    reader: &mut Reader<'_, A>,
    target: &DocumentRef,
    options: &BomOptions,
    clock: &dyn Fn() -> Duration,
) -> Result<DocumentRead<Bom>, BackendError> {
    let started = clock();
    let calls_before = reader.reads();
    let Opened { document, doc, occurrences } = match open(reader, target)? {
        Ok(opened) => opened,
        Err(answer) => return Ok(answer),
    };
    let mut stack = vec![top(reader, occurrences)?];
    let depth = match options.levels {
        BomLevels::Top => 1,
        BomLevels::All => MAX_BOM_LEVELS,
    };
    let mut bom = Bom::default();
    let mut tally = BomTally::default();
    let result = walk(
        reader,
        &mut stack,
        depth,
        options.max_occurrences,
        Purpose::Bom,
        &mut |info, factor| {
            if !info.read {
                bom.unreadable = bom.unreadable.saturating_add(1);
                return;
            }
            if left_out(&info) {
                bom.skipped = bom.skipped.saturating_add(1);
                return;
            }
            if options.levels == BomLevels::All
                && info.path.len() >= MAX_BOM_LEVELS
                && info.children.is_some_and(|n| n > 0)
            {
                bom.too_deep = bom.too_deep.saturating_add(1);
            }
            let own = if info.path.len() == 1 {
                match info.quantity.and_then(|q| u64::try_from(q).ok()).filter(|q| *q >= 1) {
                    Some(q) => q,
                    None => {
                        bom.unknown_quantity = bom.unknown_quantity.saturating_add(1);
                        1
                    }
                }
            } else {
                1
            };
            match info.file.as_deref() {
                Some(file) => tally.add(file, factor.saturating_mul(own), info.assembly),
                None => bom.unknown_file = bom.unknown_file.saturating_add(1),
            }
        },
    );
    release_all(reader, stack);
    let walked = result?;
    bom.suppressed = read_suppressed(reader, doc, Want::Count)?;
    reader.release(doc);
    bom.rows = tally.into_rows();
    bom.complete = walked.next.is_none();
    bom.stats = ReadStats {
        occurrences: walked.read,
        calls: reader.reads().saturating_sub(calls_before),
        elapsed: clock().saturating_sub(started),
    };
    Ok(DocumentRead::Read { document, data: bom })
}

#[cfg(test)]
mod tests;
