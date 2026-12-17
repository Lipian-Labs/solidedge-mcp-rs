// SPDX-License-Identifier: MIT OR Apache-2.0
//! The Design Manager side of `se_links` and `se_links_repoint`.
//!
//! # A session of its own, per call
//!
//! Design Manager (`DesignManager.Application`) is its own hidden process. Each call starts a
//! separate `se_com` session with [`CreatedObject`], attaches at once (so a missing
//! installation is told in words, not as a Solid Edge error), does its work through a
//! [`Reader`] and then drops the reader (every handle released) and the session (the root
//! released, the worker gone). When nothing else holds it, Design Manager ends by itself within
//! seconds. COM may hand out a Design Manager the user has open, so it is never quit and its
//! `Visible` is never touched; only `DisplayAlerts` is put to off for the work and put back to
//! what it was afterwards. The Solid Edge session of [`ComBackend`](super::ComBackend) is not
//! used.
//!
//! # Members used (measured with Solid Edge 2026)
//!
//! Application: `DisplayAlerts` (get, put), `Open(path)` (method, a few ms; a missing file is
//! `STG_E_FILENOTFOUND`; a file that is not a model opens with `Status` 6 and no links).
//! Document and linked document: `FullName`, `Status`, `LinkedDocuments` (gets); `Close()` and
//! `SaveAllLinks()` (methods, on the opened document). `LinkedDocuments`: `Count` (get),
//! `Item(index)` (1-based; a get, else a method call). A linked document: `Replace(path)`
//! (method, returns 0). `Replace` WRITES INTO THE PARENT FILE AT ONCE, with no undo, and also
//! answers 0 for a target that does not exist: so every target is checked on disk before, and
//! the links are re-read from a newly opened document after every change. Reading changes
//! nothing on disk.

use std::time::{Duration, Instant};

use se_com::automation::{
    AutomationError, CreatedObject, DESIGN_MANAGER_PROG_ID, Handle, Session, SessionOptions,
    Target, Value,
};

use super::properties::{call_value, count};
use super::{Act, Automation, Object, Reader, fatal};
use crate::backend::BackendError;
use crate::backend::links::paths::{DiskFiles, Files};
use crate::backend::links::tree::{LinkSource, RawLink, WalkSetup, walk};
use crate::backend::links::{
    ChangeDone, LinkTree, LinksRequest, Planned, RepointDone, RepointOutcome, RepointSpec,
    WalkStats, count_of, plan_changes, quoted,
};
use crate::live::same_file_name;

/// The application property that turns Design Manager's message boxes on and off.
const ALERTS: &str = "DisplayAlerts";

/// `se_links` through a Design Manager session of its own.
pub(super) fn read_links(
    timeout: Duration,
    request: &LinksRequest,
) -> Result<LinkTree, BackendError> {
    let started = Instant::now();
    with_design_manager(timeout, |reader| {
        let clock = || started.elapsed();
        links_of(reader, &Job { request, files: &DiskFiles, clock: &clock })
    })
}

/// `se_links_repoint` through a Design Manager session of its own.
pub(super) fn repoint(timeout: Duration, spec: &RepointSpec) -> Result<RepointDone, BackendError> {
    with_design_manager(timeout, |reader| repoint_with(reader, spec))
}

/// Start Design Manager's session, attach, run `work` with a reader, then release everything
/// and end the session.
fn with_design_manager<T>(
    timeout: Duration,
    work: impl FnOnce(&mut Reader<'_, Session>) -> Result<T, BackendError>,
) -> Result<T, BackendError> {
    let options = SessionOptions::default().with_call_timeout(timeout);
    let session = Session::start(CreatedObject::design_manager(), options).map_err(start_error)?;
    session.attach().map_err(start_error)?;
    let mut leftover = Vec::new();
    let mut item = None;
    let result = {
        let mut reader = Reader::new(&session, &mut leftover, &mut item);
        work(&mut reader)
        // `reader` is dropped here, releasing every handle it still holds.
    };
    // Handles a busy worker could not release go with the session; once it is dropped, nothing
    // of this server holds Design Manager any more.
    drop(session);
    result
}

/// Why Design Manager could not be reached, in words.
fn start_error(error: AutomationError) -> BackendError {
    match error {
        AutomationError::UnknownProgId { .. } => BackendError::Unsupported {
            what: format!(
                "Design Manager ({DESIGN_MANAGER_PROG_ID}), which reads the links between files; \
                 it is not registered on this machine. It is installed with Solid Edge"
            ),
        },
        e @ AutomationError::CreateFailed { .. } => {
            BackendError::Failed { cause: format!("Design Manager could not be started: {e}") }
        }
        other => fatal(other, "Design Manager"),
    }
}

/// What one `se_links` read works with.
pub(super) struct Job<'a> {
    /// What to read.
    pub(super) request: &'a LinksRequest,
    /// The file system, for the checks on disk.
    pub(super) files: &'a dyn Files,
    /// The time since the call started.
    pub(super) clock: &'a dyn Fn() -> Duration,
}

/// Put `DisplayAlerts` to off; the value it had, when it could be read.
fn alerts_off<A: Automation>(reader: &mut Reader<'_, A>) -> Result<Option<Value>, BackendError> {
    let what = "Design Manager's Application.DisplayAlerts";
    let old = reader.value(Target::Root, ALERTS, &[], what)?;
    let off = match old {
        Some(Value::Bool(_)) => Value::Bool(false),
        _ => Value::Int(0),
    };
    reader.act(Act::Put, Target::Root, ALERTS, &[off], what)?;
    Ok(old)
}

/// Put `DisplayAlerts` back to `old`; a note when that was not possible.
fn alerts_back<A: Automation>(reader: &mut Reader<'_, A>, old: Option<Value>) -> Option<String> {
    let Some(old) = old else {
        return Some(
            "Design Manager's DisplayAlerts could not be read, so it was left off.".to_owned(),
        );
    };
    let what = "Design Manager's Application.DisplayAlerts";
    reader.act(Act::Put, Target::Root, ALERTS, &[old], what).err().map(|e| {
        format!("Design Manager's DisplayAlerts could not be put back ({e}); it stays off.")
    })
}

/// `Application.Open(path)`: the opened document.
fn open<A: Automation>(reader: &mut Reader<'_, A>, path: &str) -> Result<Handle, BackendError> {
    let args = [Value::Str(path.to_owned())];
    match reader.act(Act::Call, Target::Root, "Open", &args, "Design Manager's Application.Open")? {
        Value::Object(doc) => Ok(doc),
        _ => Err(BackendError::Failed {
            cause: "Design Manager's Application.Open answered no document".to_owned(),
        }),
    }
}

/// `Document.Close()`, then release it; a note when the close failed.
fn close<A: Automation>(reader: &mut Reader<'_, A>, doc: Handle) -> Option<String> {
    let closed = reader.act(Act::Call, doc.into(), "Close", &[], "Document.Close");
    reader.release(doc);
    closed.err().map(|e| format!("Closing the file in Design Manager failed ({e})."))
}

/// A document's `LinkedDocuments` and their count; `None` when it answers nothing.
fn linked<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
) -> Result<Option<(Handle, usize)>, BackendError> {
    let Object::Some(list) =
        reader.object(doc.into(), "LinkedDocuments", "Document.LinkedDocuments")?
    else {
        return Ok(None);
    };
    match count(reader, list, "LinkedDocuments.Count")? {
        Some(n) => Ok(Some((list, n))),
        None => {
            reader.release(list);
            Err(BackendError::Unsupported { what: "LinkedDocuments.Count".to_owned() })
        }
    }
}

/// `LinkedDocuments.Item(index)`, 1-based: a property get, else a method call.
fn item_of<A: Automation>(
    reader: &mut Reader<'_, A>,
    list: Handle,
    index: usize,
) -> Result<Option<Handle>, BackendError> {
    let args = [Value::Int(i64::try_from(index).unwrap_or(i64::MAX))];
    let what = "LinkedDocuments.Item";
    if let Some(value) = reader.value(list.into(), "Item", &args, what)? {
        return Ok(value.as_handle());
    }
    Ok(call_value(reader, list.into(), "Item", &args, what)?.and_then(|v| v.as_handle()))
}

/// The link at 1-based `index`: the document, its `FullName` and its `Status`.
fn link_at<A: Automation>(
    reader: &mut Reader<'_, A>,
    list: Handle,
    index: usize,
) -> Result<RawLink<Handle>, BackendError> {
    let Some(node) = item_of(reader, list, index)? else {
        return Ok(RawLink { node: None, full_name: None, status: None });
    };
    let target = Target::from(node);
    let full_name = reader.string(target, "FullName", "LinkedDocument.FullName")?;
    let status = reader.integer(target, "Status", "LinkedDocument.Status")?;
    Ok(RawLink { node: Some(node), full_name, status })
}

/// The walk's view of Design Manager.
struct DesignManager<'r, 'a, A: Automation> {
    reader: &'r mut Reader<'a, A>,
}

impl<A: Automation> LinkSource for DesignManager<'_, '_, A> {
    type Node = Handle;
    type List = Handle;

    fn list(&mut self, node: &Handle) -> Result<Option<(Handle, usize)>, BackendError> {
        linked(self.reader, *node)
    }

    fn item(&mut self, list: &Handle, index: usize) -> Result<RawLink<Handle>, BackendError> {
        link_at(self.reader, *list, index)
    }

    fn release_node(&mut self, node: Handle) {
        self.reader.release(node);
    }

    fn release_list(&mut self, list: Handle) {
        self.reader.release(list);
    }
}

/// [`read_links`] over any [`Automation`]: alerts off, open, walk, close, alerts back.
pub(super) fn links_of<A: Automation>(
    reader: &mut Reader<'_, A>,
    job: &Job<'_>,
) -> Result<LinkTree, BackendError> {
    let calls_before = reader.reads();
    let old = alerts_off(reader)?;
    let result = open(reader, &job.request.file).and_then(|doc| {
        let read = read_tree(reader, doc, job);
        let note = close(reader, doc);
        read.map(|mut tree| {
            tree.notes.extend(note);
            tree
        })
    });
    let note = alerts_back(reader, old);
    let mut tree = result?;
    tree.notes.extend(note);
    tree.stats.calls = reader.reads().saturating_sub(calls_before);
    tree.stats.elapsed = (job.clock)();
    Ok(tree)
}

/// The opened document's status and link tree.
fn read_tree<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
    job: &Job<'_>,
) -> Result<LinkTree, BackendError> {
    let request = job.request;
    let root_status = reader.integer(doc.into(), "Status", "Document.Status")?;
    let setup = WalkSetup {
        root_file: &request.file,
        folder: request.folder.as_deref(),
        depth: request.depth,
        max_files: request.max_files,
        max_time: request.max_time,
        files: job.files,
        clock: job.clock,
    };
    let walked = walk(&mut DesignManager { reader }, &doc, &setup)?;
    Ok(LinkTree {
        root: request.file.clone(),
        root_status,
        root_links: walked.root_links,
        items: walked.items,
        stop: walked.stop,
        stats: WalkStats { files: walked.files, ..WalkStats::default() },
        notes: Vec::new(),
    })
}

/// A document's direct links: each one's handle (when returned) and `FullName`.
type Direct = Vec<(Option<Handle>, Option<String>)>;

/// The direct links of `doc`, their collection released.
fn read_direct<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
) -> Result<Direct, BackendError> {
    let Some((list, n)) = linked(reader, doc)? else {
        return Ok(Vec::new());
    };
    let mut links = Vec::with_capacity(n.min(1024));
    for index in 1..=n {
        let link = link_at(reader, list, index)?;
        links.push((link.node, link.full_name));
    }
    reader.release(list);
    Ok(links)
}

/// Release the handles of `links`, keeping their names.
fn names_of<A: Automation>(reader: &mut Reader<'_, A>, links: Direct) -> Vec<Option<String>> {
    links
        .into_iter()
        .map(|(node, name)| {
            if let Some(node) = node {
                reader.release(node);
            }
            name
        })
        .collect()
}

/// [`repoint`] over any [`Automation`]: alerts off, plan (and, with `apply`, change), alerts
/// back.
pub(super) fn repoint_with<A: Automation>(
    reader: &mut Reader<'_, A>,
    spec: &RepointSpec,
) -> Result<RepointDone, BackendError> {
    let old = alerts_off(reader)?;
    let result = plan(reader, spec).map(|planned| match planned {
        Ok(planned) if spec.apply => apply(reader, &spec.file, planned),
        Ok(planned) => RepointOutcome::DryRun { planned },
        Err(refused) => refused,
    });
    let note = alerts_back(reader, old);
    Ok(RepointDone { outcome: result?, notes: note.into_iter().collect() })
}

/// Open the document, read its links and match the changes to them; the refusal instead when
/// they do not fit. The document is closed again.
fn plan<A: Automation>(
    reader: &mut Reader<'_, A>,
    spec: &RepointSpec,
) -> Result<Result<Vec<Planned>, RepointOutcome>, BackendError> {
    let doc = open(reader, &spec.file)?;
    let links = read_direct(reader, doc);
    // A failed close of a document that was only read changes nothing; the session ends anyway.
    let _ = close(reader, doc);
    let links = names_of(reader, links?);
    Ok(plan_changes(&spec.file, &links, &spec.changes)
        .map_err(|reasons| RepointOutcome::Refused { reasons, links }))
}

/// Send the changes in order; stop at the first that fails or is not found as asked.
fn apply<A: Automation>(
    reader: &mut Reader<'_, A>,
    file: &str,
    planned: Vec<Planned>,
) -> RepointOutcome {
    let mut done = Vec::new();
    let mut queue = planned.into_iter();
    while let Some(plan) = queue.next() {
        match apply_one(reader, file, &plan) {
            Ok(now) => done.push(ChangeDone { planned: plan, now: Some(now) }),
            Err(why) => {
                return RepointOutcome::Applied {
                    done,
                    failed: Some((plan, why)),
                    not_sent: queue.collect(),
                };
            }
        }
    }
    RepointOutcome::Applied { done, failed: None, not_sent: Vec::new() }
}

/// One change: open, replace, save the links, close; then open again and check that the link
/// became the target. The link as re-read, or what went wrong (with what was found).
fn apply_one<A: Automation>(
    reader: &mut Reader<'_, A>,
    file: &str,
    plan: &Planned,
) -> Result<String, String> {
    let doc = open(reader, file).map_err(|e| format!("the file could not be opened: {e}"))?;
    let sent = replace_in(reader, doc, plan);
    let close_note = close(reader, doc);
    let (old_before, to_before) = sent?;
    let doc = open(reader, file).map_err(|e| format!("the file could not be re-read: {e}"))?;
    let links = read_direct(reader, doc);
    let _ = close(reader, doc);
    let links = links.map_err(|e| format!("the links could not be re-read: {e}"))?;
    let links = names_of(reader, links);
    let moved = count_of(&links, &plan.old).saturating_add(1) == old_before;
    let arrived = count_of(&links, &plan.to) == to_before.saturating_add(1);
    let found = links.iter().flatten().find(|l| same_file_name(l, &plan.to));
    match (moved && arrived, found) {
        (true, Some(now)) => Ok(now.clone()),
        _ => {
            let shown: Vec<String> = links.iter().flatten().map(|l| quoted(l)).collect();
            Err(format!(
                "after it the file links to: {}{}",
                if shown.is_empty() { "nothing".to_owned() } else { shown.join(", ") },
                close_note.map(|n| format!(" ({n})")).unwrap_or_default()
            ))
        }
    }
}

/// Find the link `plan.old` among the opened document's links (exactly once), `Replace` it
/// and save the links; how often the old and the new target were linked before.
fn replace_in<A: Automation>(
    reader: &mut Reader<'_, A>,
    doc: Handle,
    plan: &Planned,
) -> Result<(usize, usize), String> {
    let links =
        read_direct(reader, doc).map_err(|e| format!("its links could not be read: {e}"))?;
    let names: Vec<Option<String>> = links.iter().map(|(_, name)| name.clone()).collect();
    let before = (count_of(&names, &plan.old), count_of(&names, &plan.to));
    let at =
        names.iter().position(|n| n.as_deref().is_some_and(|n| same_file_name(n, &plan.old)));
    let link = at.and_then(|at| links.get(at)).and_then(|(node, _)| *node);
    let sent = match (before.0, link) {
        (1, Some(link)) => send(reader, (doc, link), &plan.to),
        (1, None) => Err("Design Manager did not return the link; nothing was sent".to_owned()),
        (n, _) => Err(format!("the link was found {n} times instead of once; nothing was sent")),
    };
    names_of(reader, links);
    sent.map(|()| before)
}

/// `link.Replace(to)` (which must answer 0), then `doc.SaveAllLinks()`.
fn send<A: Automation>(
    reader: &mut Reader<'_, A>,
    (doc, link): (Handle, Handle),
    to: &str,
) -> Result<(), String> {
    let args = [Value::Str(to.to_owned())];
    match reader.act(Act::Call, link.into(), "Replace", &args, "LinkedDocument.Replace") {
        Ok(Value::Int(0) | Value::Empty) => {}
        Ok(other) => return Err(format!("Replace answered {other:?} instead of 0")),
        Err(e) => return Err(format!("Replace failed: {e}")),
    }
    reader
        .act(Act::Call, doc.into(), "SaveAllLinks", &[], "Document.SaveAllLinks")
        .map(drop)
        .map_err(|e| format!("Replace was sent, then SaveAllLinks failed: {e}"))
}

#[cfg(test)]
mod tests;
