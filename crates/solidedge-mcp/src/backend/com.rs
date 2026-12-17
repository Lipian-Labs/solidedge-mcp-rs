// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`ComBackend`]: the [`Backend`] over `se_com::automation::Session`.
//!
//! The session is started on the first call, never earlier, so a server with no Solid Edge
//! answers its lookup tools; it then lives as long as the backend. Calls are serialised by one
//! lock (the session's worker runs one COM call at a time anyway), which also keeps one call's
//! handle bookkeeping apart from another's.
//!
//! # Handles
//!
//! Every object a read returns (also an unexpected one, or one inside an array) is recorded by
//! a [`Reader`], which releases it as soon as it is no longer needed and, when dropped,
//! releases whatever is still recorded, so an early return or an error releases too. A release
//! that fails because the worker is still busy with a timed-out call cannot be done then; such
//! handles are kept and released at the start of the next call. Released or stale handles (after
//! a disconnect the worker has dropped them all) count as released.
//!
//! # Members read
//!
//! Only property gets, plus `Documents.Item(index)`: read as a property first, and only when
//! that is refused as a property (`MemberNotFound` or `BadArgumentCount`) as a method; which
//! one worked is remembered ([`ComBackend::item_access`]). Application: `Name`, `Version`,
//! `Visible`, `ActiveDocument`, `ActiveDocumentType`, `Documents`. Documents: `Count`, `Item`.
//! Document: `Name`, `FullName`, `Path`, `Type`, `Dirty`, `ReadOnly`.

use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use se_com::automation::{
    ActiveObject, AutomationError, Handle, SOLID_EDGE_PROG_ID, Session, SessionOptions, Target,
    Value,
};

use super::{
    ActiveDocument, AppStatus, Backend, BackendError, DocumentInfo, DocumentKind, DocumentList,
    ListOptions,
};

/// `RPC_E_CALL_REJECTED`: the server's message filter rejected the call (it is busy).
const RPC_E_CALL_REJECTED: i32 = 0x8001_0001_u32 as i32;
/// `RPC_E_SERVERCALL_RETRYLATER`: the server asked to retry later (it is busy).
const RPC_E_SERVERCALL_RETRYLATER: i32 = 0x8001_010A_u32 as i32;

/// The late-bound calls the readers need; [`Session`] provides them, tests provide a double.
pub(super) trait Automation {
    /// A property get.
    fn get(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError>;
    /// A method call.
    fn call(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError>;
    /// Gives an object back.
    fn release(&self, handle: Handle) -> Result<(), AutomationError>;
}

impl Automation for Session {
    fn get(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError> {
        Session::get(self, target, name, args)
    }

    fn call(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError> {
        Session::call(self, target, name, args)
    }

    fn release(&self, handle: Handle) -> Result<(), AutomationError> {
        Session::release(self, handle)
    }
}

/// How `Documents.Item(index)` was answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemAccess {
    /// As an indexed property get.
    PropertyGet,
    /// As a method call, after the property get was refused.
    MethodCall,
}

#[derive(Debug, Default)]
struct State {
    session: Option<Session>,
    /// Handles whose release failed (the worker was busy); released at the next call.
    leftover: Vec<Handle>,
    item: Option<ItemAccess>,
}

/// The [`Backend`] over a lazily started `se_com` session attached to the running Solid Edge.
#[derive(Debug)]
pub struct ComBackend {
    prog_id: String,
    timeout: Duration,
    state: Mutex<State>,
}

impl ComBackend {
    /// A backend for the running Solid Edge (`SolidEdge.Application`) whose COM calls time out
    /// after `timeout` each. Nothing starts until the first call.
    #[must_use]
    pub fn solid_edge(timeout: Duration) -> Self {
        Self::with_prog_id(SOLID_EDGE_PROG_ID, timeout)
    }

    /// A backend that attaches to the running object of `prog_id` instead (tests). The ProgID
    /// is checked on the first call.
    #[must_use]
    pub fn with_prog_id(prog_id: &str, timeout: Duration) -> Self {
        Self { prog_id: prog_id.to_owned(), timeout, state: Mutex::default() }
    }

    /// The timeout of each COM call.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// The session's live handles, `None` before the first call started it.
    ///
    /// # Errors
    ///
    /// The session's own errors (busy, timeout, worker gone) as a [`BackendError`].
    pub fn live_handles(&self) -> Result<Option<usize>, BackendError> {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match &state.session {
            None => Ok(None),
            Some(session) => session
                .status()
                .map(|s| Some(s.live_handles))
                .map_err(|e| fatal(e, "the session status")),
        }
    }

    /// How `Documents.Item` was answered so far, `None` before it was read.
    #[must_use]
    pub fn item_access(&self) -> Option<ItemAccess> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner).item
    }

    /// Run `read` with a [`Reader`] on the session, starting it first when needed. Every handle
    /// the reader recorded is released before this returns.
    fn run<T>(
        &self,
        read: impl FnOnce(&mut Reader<'_, Session>) -> Result<T, BackendError>,
    ) -> Result<T, BackendError> {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let State { session, leftover, item } = &mut *guard;
        if session.is_none() {
            let connector = ActiveObject::new(&self.prog_id)
                .map_err(|e| BackendError::Failed { cause: e.to_string() })?;
            let options = SessionOptions::default().with_call_timeout(self.timeout);
            *session = Some(
                Session::start(connector, options)
                    .map_err(|e| BackendError::Failed { cause: e.to_string() })?,
            );
        }
        let Some(session) = session.as_ref() else {
            return Err(BackendError::Failed { cause: "the COM session did not start".to_owned() });
        };
        retry_releases(session, leftover);
        let mut reader = Reader::new(session, leftover, item);
        read(&mut reader)
        // `reader` is dropped here, releasing what it still holds.
    }
}

/// Release the handles a busy worker kept from an earlier call; keep those it still refuses.
fn retry_releases(auto: &impl Automation, leftover: &mut Vec<Handle>) {
    leftover.retain(|handle| match auto.release(*handle) {
        Ok(()) | Err(AutomationError::StaleHandle { .. }) => false,
        Err(_) => true,
    });
}

impl Backend for ComBackend {
    fn status(&self) -> Result<AppStatus, BackendError> {
        self.run(read_status)
    }

    fn documents(&self, options: ListOptions) -> Result<DocumentList, BackendError> {
        self.run(|reader| read_documents(reader, options))
    }

    fn active_document(&self) -> Result<Option<DocumentInfo>, BackendError> {
        self.run(read_active_document)
    }
}

/// An error that concerns the whole connection, as a [`BackendError`]; every other error is
/// about one member and makes that field unknown ([`degrades`]).
fn fatal(error: AutomationError, what: &str) -> BackendError {
    match error {
        AutomationError::NotRunning { .. } => {
            BackendError::NotRunning { detail: "no running Solid Edge to attach to".to_owned() }
        }
        AutomationError::UnknownProgId { .. } => BackendError::NotRunning {
            detail: "Solid Edge is not registered on this machine; is it installed?".to_owned(),
        },
        AutomationError::Busy { member, running_for } => BackendError::Busy {
            detail: format!(
                "an earlier call ({member}) did not return and has been running for {} ms",
                running_for.as_millis()
            ),
        },
        AutomationError::QueueFull { capacity } => {
            BackendError::Busy { detail: format!("{capacity} calls are already waiting for it") }
        }
        AutomationError::Timeout { waited, .. } => {
            BackendError::Timeout { what: what.to_owned(), waited }
        }
        AutomationError::Disconnected { hresult, .. } => BackendError::Disconnected {
            detail: format!("while reading {what}, HRESULT {hresult:#010X}"),
        },
        AutomationError::StaleHandle { .. } => {
            BackendError::Disconnected { detail: format!("while reading {what}") }
        }
        other
            if matches!(
                other.hresult(),
                Some(RPC_E_CALL_REJECTED | RPC_E_SERVERCALL_RETRYLATER)
            ) =>
        {
            BackendError::Busy { detail: format!("it refused {what} for now") }
        }
        other => BackendError::Failed { cause: format!("reading {what}: {other}") },
    }
}

/// Whether `error` is about one member only (missing, refused, an exception, an unexpected
/// value), so the field becomes unknown instead of failing the call.
fn degrades(error: &AutomationError) -> bool {
    if matches!(error.hresult(), Some(RPC_E_CALL_REJECTED | RPC_E_SERVERCALL_RETRYLATER)) {
        return false;
    }
    matches!(
        error,
        AutomationError::MemberNotFound { .. }
            | AutomationError::BadArgumentCount { .. }
            | AutomationError::TypeMismatch { .. }
            | AutomationError::ParameterNotFound { .. }
            | AutomationError::Exception { .. }
            | AutomationError::UnsupportedType { .. }
            | AutomationError::OutOfRange { .. }
            | AutomationError::TooLarge { .. }
            | AutomationError::Com { .. }
    )
}

/// An object property's answer.
enum Object {
    /// An object (recorded by the reader).
    Some(Handle),
    /// A null object, empty or null: there is none.
    Nothing,
    /// The member was not answered, or answered something else.
    Unknown,
}

/// Reads members for one backend call and records every handle it obtains, releasing them
/// when they are no longer needed and, at the latest, when it is dropped.
pub(super) struct Reader<'a, A: Automation> {
    auto: &'a A,
    held: Vec<Handle>,
    leftover: &'a mut Vec<Handle>,
    item: &'a mut Option<ItemAccess>,
}

impl<'a, A: Automation> Reader<'a, A> {
    pub(super) fn new(
        auto: &'a A,
        leftover: &'a mut Vec<Handle>,
        item: &'a mut Option<ItemAccess>,
    ) -> Self {
        Self { auto, held: Vec::new(), leftover, item }
    }

    fn track(&mut self, value: &Value) {
        match value {
            Value::Object(handle) => self.held.push(*handle),
            Value::Array(items) => items.iter().for_each(|v| self.track(v)),
            _ => {}
        }
    }

    /// Release `handle` now (it was recorded); a failed release is retried by the next call.
    fn release(&mut self, handle: Handle) {
        if let Some(at) = self.held.iter().rposition(|h| *h == handle) {
            self.held.swap_remove(at);
        }
        match self.auto.release(handle) {
            Ok(()) | Err(AutomationError::StaleHandle { .. }) => {}
            Err(_) => self.leftover.push(handle),
        }
    }

    /// A property get whose objects are recorded. `Err` only for errors that fail the call;
    /// `Ok(None)` when the member was not answered.
    fn value(
        &mut self,
        target: Target,
        member: &str,
        args: &[Value],
        what: &str,
    ) -> Result<Option<Value>, BackendError> {
        match self.auto.get(target, member, args) {
            Ok(value) => {
                self.track(&value);
                Ok(Some(value))
            }
            Err(e) if degrades(&e) => Ok(None),
            Err(e) => Err(fatal(e, what)),
        }
    }

    fn string(
        &mut self,
        target: Target,
        member: &str,
        what: &str,
    ) -> Result<Option<String>, BackendError> {
        Ok(match self.value(target, member, &[], what)? {
            Some(Value::Str(s)) => Some(s),
            _ => None,
        })
    }

    fn boolean(
        &mut self,
        target: Target,
        member: &str,
        what: &str,
    ) -> Result<Option<bool>, BackendError> {
        Ok(match self.value(target, member, &[], what)? {
            Some(Value::Bool(b)) => Some(b),
            Some(Value::Int(0)) => Some(false),
            Some(Value::Int(-1 | 1)) => Some(true),
            _ => None,
        })
    }

    fn integer(
        &mut self,
        target: Target,
        member: &str,
        what: &str,
    ) -> Result<Option<i64>, BackendError> {
        Ok(match self.value(target, member, &[], what)? {
            Some(Value::Int(n)) => Some(n),
            _ => None,
        })
    }

    fn object(&mut self, target: Target, member: &str, what: &str) -> Result<Object, BackendError> {
        Ok(match self.value(target, member, &[], what)? {
            Some(Value::Object(handle)) => Object::Some(handle),
            Some(Value::Nothing | Value::Empty | Value::Null) => Object::Nothing,
            _ => Object::Unknown,
        })
    }

    /// `Documents.Count`.
    fn count(&mut self, documents: Handle) -> Result<Option<usize>, BackendError> {
        Ok(self
            .integer(documents.into(), "Count", "Documents.Count")?
            .and_then(|n| usize::try_from(n).ok()))
    }

    /// `Documents.Item(index)` (1-based): a property get first, a method call only when the get
    /// is refused as such.
    fn item(&mut self, documents: Handle, index: usize) -> Result<Option<Handle>, BackendError> {
        let what = "Documents.Item";
        let args = [Value::Int(i64::try_from(index).unwrap_or(i64::MAX))];
        let target = Target::from(documents);
        let answer = if *self.item == Some(ItemAccess::MethodCall) {
            self.auto.call(target, "Item", &args)
        } else {
            match self.auto.get(target, "Item", &args) {
                Ok(v) => {
                    *self.item = Some(ItemAccess::PropertyGet);
                    Ok(v)
                }
                Err(
                    AutomationError::MemberNotFound { .. }
                    | AutomationError::BadArgumentCount { .. },
                ) if self.item.is_none() => {
                    let called = self.auto.call(target, "Item", &args);
                    if called.is_ok() {
                        *self.item = Some(ItemAccess::MethodCall);
                    }
                    called
                }
                Err(e) => Err(e),
            }
        };
        match answer {
            Ok(value) => {
                self.track(&value);
                Ok(value.as_handle())
            }
            Err(e) if degrades(&e) => Ok(None),
            Err(e) => Err(fatal(e, what)),
        }
    }

    /// The `Documents` collection, or why it cannot be read.
    fn documents(&mut self) -> Result<Handle, BackendError> {
        match self.object(Target::Root, "Documents", "Application.Documents")? {
            Object::Some(handle) => Ok(handle),
            _ => Err(BackendError::Unsupported { what: "the Documents collection".to_owned() }),
        }
    }

    /// One document's fields, its full path included (read always, to tell the active
    /// document; the caller drops it when not asked for).
    fn document(&mut self, doc: Handle) -> Result<DocumentInfo, BackendError> {
        let target = Target::from(doc);
        let name = self.string(target, "Name", "Document.Name")?;
        let full = self.string(target, "FullName", "Document.FullName")?;
        let kind = self.integer(target, "Type", "Document.Type")?.map(DocumentKind::from_raw);
        let modified = self.boolean(target, "Dirty", "Document.Dirty")?;
        let read_only = self.boolean(target, "ReadOnly", "Document.ReadOnly")?;
        // A document never saved answers `FullName` with its title (measured) and `Path` with
        // an empty string: shown as "never saved", not as a path.
        let folder = self.string(target, "Path", "Document.Path")?;
        let full = if folder.as_deref() == Some("") { Some(String::new()) } else { full };
        Ok(DocumentInfo { name, kind, modified, read_only, active: None, full_path: full })
    }
}

impl<A: Automation> Drop for Reader<'_, A> {
    fn drop(&mut self) {
        while let Some(handle) = self.held.pop() {
            match self.auto.release(handle) {
                Ok(()) | Err(AutomationError::StaleHandle { .. }) => {}
                Err(_) => self.leftover.push(handle),
            }
        }
    }
}

/// Which document is active, as far as can be told.
enum ActiveKey {
    /// None is.
    None,
    /// Solid Edge did not say.
    Unknown,
    /// This one: its name and full path, as read.
    Some { name: Option<String>, full: Option<String> },
}

impl ActiveKey {
    /// Whether `doc` is the active document: by full path when both have one, else by name.
    fn matches(&self, doc: &DocumentInfo) -> Option<bool> {
        match self {
            Self::None => Some(false),
            Self::Unknown => None,
            Self::Some { name, full } => {
                let nonempty = |s: &Option<String>| s.clone().filter(|s| !s.is_empty());
                match (nonempty(full), nonempty(&doc.full_path)) {
                    (Some(a), Some(b)) => Some(crate::live::same_file_name(&a, &b)),
                    _ => match (name, &doc.name) {
                        (Some(a), Some(b)) => Some(crate::live::same_file_name(a, b)),
                        _ => None,
                    },
                }
            }
        }
    }
}

fn read_active_key<A: Automation>(reader: &mut Reader<'_, A>) -> Result<ActiveKey, BackendError> {
    Ok(match reader.object(Target::Root, "ActiveDocument", "Application.ActiveDocument")? {
        Object::Nothing => ActiveKey::None,
        Object::Unknown => ActiveKey::Unknown,
        Object::Some(doc) => {
            let name = reader.string(doc.into(), "Name", "ActiveDocument.Name")?;
            let full = reader.string(doc.into(), "FullName", "ActiveDocument.FullName")?;
            reader.release(doc);
            ActiveKey::Some { name, full }
        }
    })
}

pub(super) fn read_status<A: Automation>(
    reader: &mut Reader<'_, A>,
) -> Result<AppStatus, BackendError> {
    // The first read attaches; when Solid Edge is not running it fails with `NotRunning`.
    let name = reader.string(Target::Root, "Name", "Application.Name")?;
    let version = reader.string(Target::Root, "Version", "Application.Version")?;
    let visible = reader.boolean(Target::Root, "Visible", "Application.Visible")?;
    let document_count = match reader.object(Target::Root, "Documents", "Application.Documents")? {
        Object::Some(documents) => {
            let count = reader.count(documents)?;
            reader.release(documents);
            count
        }
        Object::Nothing | Object::Unknown => None,
    };
    let active = if document_count == Some(0) {
        ActiveDocument::None
    } else {
        match reader.object(Target::Root, "ActiveDocument", "Application.ActiveDocument")? {
            Object::Nothing => ActiveDocument::None,
            Object::Unknown => ActiveDocument::Unknown,
            Object::Some(doc) => {
                let name = reader.string(doc.into(), "Name", "ActiveDocument.Name")?;
                reader.release(doc);
                let kind = reader
                    .integer(Target::Root, "ActiveDocumentType", "Application.ActiveDocumentType")?
                    .map(DocumentKind::from_raw);
                ActiveDocument::Some { name, kind }
            }
        }
    };
    Ok(AppStatus { name, version, visible, document_count, active })
}

pub(super) fn read_documents<A: Automation>(
    reader: &mut Reader<'_, A>,
    options: ListOptions,
) -> Result<DocumentList, BackendError> {
    let documents = reader.documents()?;
    let total = reader
        .count(documents)?
        .ok_or_else(|| BackendError::Unsupported { what: "Documents.Count".to_owned() })?;
    let active = if total == 0 { ActiveKey::None } else { read_active_key(reader)? };
    let shown = total.min(options.limit);
    let mut items = Vec::with_capacity(shown);
    for index in 1..=shown {
        let mut info = match reader.item(documents, index)? {
            Some(doc) => {
                let info = reader.document(doc)?;
                reader.release(doc);
                info
            }
            None => DocumentInfo::default(),
        };
        info.active = active.matches(&info);
        if !options.with_paths {
            info.full_path = None;
        }
        items.push(info);
    }
    reader.release(documents);
    Ok(DocumentList { total, items })
}

pub(super) fn read_active_document<A: Automation>(
    reader: &mut Reader<'_, A>,
) -> Result<Option<DocumentInfo>, BackendError> {
    let documents = reader.documents()?;
    let count = reader.count(documents)?;
    reader.release(documents);
    if count == Some(0) {
        return Ok(None);
    }
    match reader.object(Target::Root, "ActiveDocument", "Application.ActiveDocument")? {
        Object::Nothing => Ok(None),
        Object::Unknown => {
            Err(BackendError::Unsupported { what: "the active document".to_owned() })
        }
        Object::Some(doc) => {
            let mut info = reader.document(doc)?;
            reader.release(doc);
            info.active = Some(true);
            Ok(Some(info))
        }
    }
}

#[cfg(test)]
mod tests;
