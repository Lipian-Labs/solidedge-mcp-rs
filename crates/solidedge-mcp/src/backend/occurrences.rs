// SPDX-License-Identifier: MIT OR Apache-2.0
//! The occurrence tree and the bill of materials of an assembly: the plain data
//! [`Backend::occurrences`](super::Backend::occurrences) and [`Backend::bom`](super::Backend::bom)
//! return, and the COM readers [`ComBackend`](super::ComBackend) runs for them.
//!
//! # Members read
//!
//! Only property gets, plus `Item(index)` of the two occurrence collections, which the type
//! libraries declare as a method and which is called as one. The document: `Name`, `Type`
//! (and, for a document chosen by name, `FullName` and `Path` to check it is still the one the
//! list showed), `Occurrences`. A collection (`Occurrences`, `SubOccurrences`): `Count`,
//! `Item`. A top-level occurrence: `Name`, `OccurrenceFileName`, `Quantity`, `Visible`,
//! `Subassembly`, `ReferenceOnly`, `IncludeInBom`, `SubOccurrences`. A sub-occurrence (the
//! items of `SubOccurrences`, a type of its own): `Name`, `SubOccurrenceFileName`, `Visible`,
//! `Subassembly`, `ExcludeFromReports`, `SubOccurrences`. A sub-occurrence has no quantity
//! and no reference-only state; each counts once.
//!
//! The members that return the referenced document itself (`OccurrenceDocument`,
//! `SubOccurrenceDocument`) are never read: the file name strings tell which file an
//! occurrence references without asking Solid Edge for that document. Suppression is not an
//! occurrence property in the type libraries, so it is not shown.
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

use se_com::automation::{Handle, Target, Value};

use super::com::{Automation, Object, Reader};
use super::{BackendError, DocumentKind};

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

/// The kinds of document whose occurrences can be read.
pub const ASSEMBLY_KINDS: [DocumentKind; 3] =
    [DocumentKind::Assembly, DocumentKind::WeldmentAssembly, DocumentKind::SynchronousAssembly];

/// Whether `kind` is one of [`ASSEMBLY_KINDS`].
#[must_use]
pub fn is_assembly(kind: DocumentKind) -> bool {
    ASSEMBLY_KINDS.contains(&kind)
}

/// What a read of an assembly found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssemblyRead<T> {
    /// The document is an assembly (or of unknown type, and it answered): what was read.
    Read(T),
    /// No document is active (only for [`DocumentRef::Active`]).
    NoActiveDocument,
    /// The document is of another kind; nothing else was read.
    NotAnAssembly {
        /// Its name, when known.
        name: Option<String>,
        /// Its kind.
        kind: DocumentKind,
    },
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
    /// The document.
    pub document: DocumentRef,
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
    /// The document's name.
    pub document: Option<String>,
    /// The document's kind.
    pub kind: Option<DocumentKind>,
    /// How many occurrences the top level has.
    pub top_level: usize,
    /// The occurrences read, in depth-first tree order.
    pub items: Vec<OccurrenceInfo>,
    /// The path of the next occurrence when the read stopped at its cap; `None` when it
    /// reached the end of the tree (within the depth).
    pub next: Option<Vec<usize>>,
    /// What the read cost.
    pub stats: ReadStats,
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
    /// The document.
    pub document: DocumentRef,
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
    /// The document's name.
    pub document: Option<String>,
    /// The document's kind.
    pub kind: Option<DocumentKind>,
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

/// The document a read opened, or why there is none to read.
enum Opened {
    /// An assembly (or a document of unknown type) and its `Occurrences` collection.
    Assembly { name: Option<String>, kind: Option<DocumentKind>, occurrences: Handle },
    /// No document is active.
    NoActive,
    /// A document of another kind.
    Other { name: Option<String>, kind: DocumentKind },
}

impl Opened {
    /// The document and its occurrences, or the answer to give instead.
    fn assembly<T>(
        self,
    ) -> Result<(Option<String>, Option<DocumentKind>, Handle), AssemblyRead<T>> {
        match self {
            Self::Assembly { name, kind, occurrences } => Ok((name, kind, occurrences)),
            Self::NoActive => Err(AssemblyRead::NoActiveDocument),
            Self::Other { name, kind } => Err(AssemblyRead::NotAnAssembly { name, kind }),
        }
    }
}

/// Open the document `document` names and its occurrences, releasing the document itself.
fn open<A: Automation>(
    reader: &mut Reader<'_, A>,
    document: &DocumentRef,
) -> Result<Opened, BackendError> {
    let doc = match document {
        DocumentRef::Active => {
            match reader.object(Target::Root, "ActiveDocument", "Application.ActiveDocument")? {
                Object::Some(doc) => doc,
                Object::Nothing => return Ok(Opened::NoActive),
                Object::Unknown => {
                    return Err(BackendError::Unsupported {
                        what: "the active document".to_owned(),
                    });
                }
            }
        }
        DocumentRef::At { index, name, full_path } => {
            let documents = reader.documents()?;
            let doc = reader.item(documents, index.saturating_add(1))?;
            reader.release(documents);
            let changed = || BackendError::NotFound {
                what: "that document: the open documents changed during the call; try again"
                    .to_owned(),
            };
            let doc = doc.ok_or_else(changed)?;
            let (now_name, now_full) = reader.identity(doc, "Document")?;
            let same = |a: Option<&str>, b: Option<&str>| match (a, b) {
                (Some(a), Some(b)) => crate::live::same_file_name(a, b),
                _ => false,
            };
            let still = match full_path.as_deref() {
                Some("") => {
                    now_full.as_deref() == Some("") && same(name.as_deref(), now_name.as_deref())
                }
                Some(path) => same(Some(path), now_full.as_deref()),
                None => same(name.as_deref(), now_name.as_deref()),
            };
            if !still {
                reader.release(doc);
                return Err(changed());
            }
            doc
        }
    };
    let target = Target::from(doc);
    let name = reader.string(target, "Name", "Document.Name")?;
    let kind = reader.integer(target, "Type", "Document.Type")?.map(DocumentKind::from_raw);
    if let Some(kind) = kind.filter(|k| !is_assembly(*k)) {
        reader.release(doc);
        return Ok(Opened::Other { name, kind });
    }
    let occurrences = reader.object(target, "Occurrences", "AssemblyDocument.Occurrences")?;
    reader.release(doc);
    match occurrences {
        Object::Some(occurrences) => Ok(Opened::Assembly { name, kind, occurrences }),
        _ => Err(BackendError::Unsupported {
            what: "the document's Occurrences collection".to_owned(),
        }),
    }
}

/// A collection's `Count`, `None` when it is not answered or not a count.
fn count<A: Automation>(
    reader: &mut Reader<'_, A>,
    collection: Handle,
    what: &str,
) -> Result<Option<usize>, BackendError> {
    Ok(reader.integer(collection.into(), "Count", what)?.and_then(|n| usize::try_from(n).ok()))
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
}

/// An assembly's open `SubOccurrences` collection and its count, when it could be read.
type Children = (Handle, Option<usize>);

/// One occurrence's fields; `children` is the open `SubOccurrences` collection and its count,
/// when read.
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
        let item_what = if frame.sub() { "SubOccurrences.Item" } else { "Occurrences.Item" };
        let collection = frame.collection;
        let sub = frame.sub();
        let node = match reader.call_object(
            collection.into(),
            "Item",
            &[Value::Int(i64::try_from(at).unwrap_or(i64::MAX))],
            item_what,
        )? {
            Object::Some(node) => node,
            _ => {
                return Err(BackendError::NotFound {
                    what: format!("{}: Solid Edge did not return it", shown_path(&path)),
                });
            }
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
/// `visit` gets each occurrence and the product of the quantities above it.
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
        let (collection, sub, factor) = (frame.collection, frame.sub(), frame.factor);
        walked.read = walked.read.saturating_add(1);
        let item_what = if sub { "SubOccurrences.Item" } else { "Occurrences.Item" };
        let node = reader.call_object(
            collection.into(),
            "Item",
            &[Value::Int(i64::try_from(at).unwrap_or(i64::MAX))],
            item_what,
        )?;
        let Object::Some(node) = node else {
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

/// [`Backend::occurrences`](super::Backend::occurrences) over a [`Reader`]; `clock` gives the
/// time since a fixed start, so tests can fix it.
pub(super) fn read_occurrences<A: Automation>(
    reader: &mut Reader<'_, A>,
    options: &OccurrenceOptions,
    clock: &dyn Fn() -> Duration,
) -> Result<AssemblyRead<OccurrenceTree>, BackendError> {
    let started = clock();
    let calls_before = reader.reads();
    let (document, kind, occurrences) = match open(reader, &options.document)?.assembly() {
        Ok(opened) => opened,
        Err(answer) => return Ok(answer),
    };
    let top_level = count(reader, occurrences, "Occurrences.Count")?
        .ok_or_else(|| BackendError::Unsupported { what: "Occurrences.Count".to_owned() })?;
    let mut stack = vec![Frame {
        collection: occurrences,
        count: top_level,
        next: 1,
        path: Vec::new(),
        factor: 1,
    }];
    let depth = options.depth.max(1).max(options.from.len());
    let mut items = Vec::new();
    let result = descend(reader, &mut stack, &options.from).and_then(|()| {
        walk(reader, &mut stack, depth, options.max_occurrences, Purpose::Tree, &mut |info, _| {
            items.push(info);
        })
    });
    release_all(reader, stack);
    let walked = result?;
    let stats = ReadStats {
        occurrences: walked.read,
        calls: reader.reads().saturating_sub(calls_before),
        elapsed: clock().saturating_sub(started),
    };
    Ok(AssemblyRead::Read(OccurrenceTree {
        document,
        kind,
        top_level,
        items,
        next: walked.next,
        stats,
    }))
}

/// [`Backend::bom`](super::Backend::bom) over a [`Reader`]; `clock` as for
/// [`read_occurrences`].
pub(super) fn read_bom<A: Automation>(
    reader: &mut Reader<'_, A>,
    options: &BomOptions,
    clock: &dyn Fn() -> Duration,
) -> Result<AssemblyRead<Bom>, BackendError> {
    let started = clock();
    let calls_before = reader.reads();
    let (document, kind, occurrences) = match open(reader, &options.document)?.assembly() {
        Ok(opened) => opened,
        Err(answer) => return Ok(answer),
    };
    let top_level = count(reader, occurrences, "Occurrences.Count")?
        .ok_or_else(|| BackendError::Unsupported { what: "Occurrences.Count".to_owned() })?;
    let mut stack = vec![Frame {
        collection: occurrences,
        count: top_level,
        next: 1,
        path: Vec::new(),
        factor: 1,
    }];
    let depth = match options.levels {
        BomLevels::Top => 1,
        BomLevels::All => MAX_BOM_LEVELS,
    };
    let mut bom = Bom { document, kind, ..Bom::default() };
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
    bom.rows = tally.into_rows();
    bom.complete = walked.next.is_none();
    bom.stats = ReadStats {
        occurrences: walked.read,
        calls: reader.reads().saturating_sub(calls_before),
        elapsed: clock().saturating_sub(started),
    };
    Ok(AssemblyRead::Read(bom))
}

#[cfg(test)]
mod tests;
