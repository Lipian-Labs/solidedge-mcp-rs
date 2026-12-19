// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`ComBackend`]: the [`Backend`] over `se_com::automation::Session`.
//!
//! The session is started on the first call, never earlier, so a server with no Solid Edge
//! answers its lookup tools; it then lives as long as the backend.
//!
//! # Locking
//!
//! Two locks, never held together for long. `session` guards only the creation of the session
//! and is held just long enough to clone it (a `Session` is a cheap handle to its worker).
//! `calls` serialises the reads (the session's worker runs one COM call at a time anyway) and
//! keeps one call's handle bookkeeping apart from another's; it is held for a whole call.
//! [`Backend::dialog`] takes only `session`, so it answers while a call holds `calls` and is
//! stuck in Solid Edge, which is the moment it exists for; `Session::dialog_state` itself never
//! waits for the worker.
//!
//! # Handles
//!
//! Every object a read returns (also an unexpected one, or one inside an array) is recorded by
//! a [`Reader`], which releases it as soon as it is no longer needed and, when dropped,
//! releases whatever is still recorded, so an early return or an error releases too. A release
//! that fails because the worker is still busy with a timed-out call cannot be done then; such
//! handles are kept and released at the start of the next call. Released or stale handles (after
//! a disconnect the worker has dropped them all) count as released. The only handles kept past
//! a call on purpose are the modeling registry's and the objects `se_get` and `se_call`
//! returned (the `generic` submodule); the reader is told to stop recording them, so neither
//! its release on drop nor the leftover retry ever touches them.
//!
//! # Which document is active
//!
//! The `se_com` API offers no object identity: the same object returned twice gets two
//! unrelated handles, and no member compares two objects. So the active document is told from
//! the others by what can be compared: equal full paths (Solid Edge does not open one file
//! twice); for a document never saved, its name, but only when no other document in a list
//! that covers every open document could have that name. Anything less proves nothing, and the
//! document's `active` is unknown.
//!
//! # Members read
//!
//! Only property gets, plus `Documents.Item(index)`: read as a property first, and only when
//! that is refused as a property (`MemberNotFound` or `BadArgumentCount`) as a method; which
//! one worked is remembered ([`ComBackend::item_access`]). Application: `Name`, `Version`,
//! `Visible`, `ActiveDocument`, `Documents` (and `hWnd`, read by `se-com` itself once per attach
//! for its dialog probe). Documents: `Count`, `Item`. Document: `Name`,
//! `FullName`, `Path`, `Type`, `Dirty`, `ReadOnly`. The active document's name and type come
//! from the one document object `ActiveDocument` returned, so they always belong together.
//! The members `se_properties`, `se_variables`, `se_occurrences`, `se_bom`, `se_selection`
//! and `se_features` read are listed in the `properties`, `variables`, `occurrences`,
//! `selection` and `features` submodules.
//!
//! `se_data_files` reads `GetGlobalParameter` for a closed list of constants and the material
//! table (the `data_files` submodule).
//!
//! `DisplayAlerts` is read and set only by the alerts guard, through the `alerts` submodule,
//! which also turns it on once after each attach.
//!
//! `se_links` and `se_links_repoint` do not use this session: they reach Design Manager through
//! a session of their own per call (the `links` submodule).

use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use se_com::automation::{
    ActiveObject, Argument, AutomationError, CallOutputs, DialogState, Handle, SOLID_EDGE_PROG_ID,
    Session, SessionOptions, Target, TypeIdentity, Value,
};

use super::{
    ActiveDocument, AppStatus, Backend, BackendError, Bom, BomOptions, DialogInfo, DocumentInfo,
    DocumentKind, DocumentList, ListOptions, OccurrenceOptions, OccurrenceTree,
};

/// `RPC_E_CALL_REJECTED`: the server's message filter rejected the call (it is busy).
const RPC_E_CALL_REJECTED: i32 = 0x8001_0001_u32 as i32;
/// `RPC_E_SERVERCALL_RETRYLATER`: the server asked to retry later (it is busy).
const RPC_E_SERVERCALL_RETRYLATER: i32 = 0x8001_010A_u32 as i32;
/// `DISP_E_MEMBERNOTFOUND`.
const DISP_E_MEMBERNOTFOUND: i32 = 0x8002_0003_u32 as i32;

/// The late-bound calls the readers need; [`Session`] provides them, tests provide a double.
pub(super) trait Automation {
    /// A property get.
    fn get(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError>;
    /// A method call.
    fn call(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError>;
    /// A method call with by-reference arguments (`se_call`, the occurrence readers'
    /// `GetSuppressedComponents` and the modeling tools' volume read). Test doubles that never
    /// make one keep this refusal.
    fn call_by_ref(
        &self,
        _target: Target,
        name: &str,
        _args: &[Argument],
    ) -> Result<CallOutputs, AutomationError> {
        Err(AutomationError::MemberNotFound {
            member: name.to_owned(),
            access: se_com::automation::Access::Call,
            hresult: DISP_E_MEMBERNOTFOUND,
        })
    }
    /// A property put (the modeling tools only, on documents the server created). The
    /// readers' test doubles never put, so they keep this refusal.
    fn put(&self, _target: Target, name: &str, _value: Value) -> Result<(), AutomationError> {
        Err(AutomationError::MemberNotFound {
            member: name.to_owned(),
            access: se_com::automation::Access::Put,
            hresult: DISP_E_MEMBERNOTFOUND,
        })
    }
    /// Gives an object back.
    fn release(&self, handle: Handle) -> Result<(), AutomationError>;
    /// The dialog probe; must not wait for a running call.
    fn dialog(&self) -> DialogInfo;
    /// The type name and library of `target` (the generic tools only). The readers' test
    /// doubles offer no type information, so they keep this answer.
    fn type_identity(&self, _target: Target) -> Result<Option<TypeIdentity>, AutomationError> {
        Ok(None)
    }
}

impl Automation for Session {
    fn get(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError> {
        Session::get(self, target, name, args)
    }

    fn call(&self, target: Target, name: &str, args: &[Value]) -> Result<Value, AutomationError> {
        Session::call(self, target, name, args)
    }

    fn call_by_ref(
        &self,
        target: Target,
        name: &str,
        args: &[Argument],
    ) -> Result<CallOutputs, AutomationError> {
        Session::call_by_ref(self, target, name, args)
    }

    fn put(&self, target: Target, name: &str, value: Value) -> Result<(), AutomationError> {
        Session::put(self, target, name, &[], value)
    }

    fn release(&self, handle: Handle) -> Result<(), AutomationError> {
        Session::release(self, handle)
    }

    fn dialog(&self) -> DialogInfo {
        dialog_info(self.dialog_state())
    }

    fn type_identity(&self, target: Target) -> Result<Option<TypeIdentity>, AutomationError> {
        Session::type_identity(self, target)
    }
}

/// `se_com`'s dialog state in this crate's terms.
pub(super) fn dialog_info(state: DialogState) -> DialogInfo {
    match state {
        DialogState::None => DialogInfo::None,
        DialogState::Modal { title, title_truncated, class } => {
            DialogInfo::Modal { title, title_cut: title_truncated, class }
        }
        DialogState::Disabled => DialogInfo::Disabled,
        DialogState::Hung => DialogInfo::Hung,
        DialogState::Unknown { why } => DialogInfo::Unknown { reason: why.to_string() },
        other => DialogInfo::Unknown { reason: format!("the probe answered {other}") },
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

/// What one call at a time works with.
#[derive(Debug, Default)]
struct CallState {
    /// Handles whose release failed (the worker was busy); released at the next call.
    leftover: Vec<Handle>,
    item: Option<ItemAccess>,
    /// The connection whose `DisplayAlerts` was last checked (the `alerts` submodule).
    attach: alerts::AttachCheck,
}

/// The [`Backend`] over a lazily started `se_com` session attached to the running Solid Edge.
#[derive(Debug)]
pub struct ComBackend {
    prog_id: String,
    timeout: Duration,
    /// Held only to create or clone the session, never during a call.
    session: Mutex<Option<Session>>,
    /// Held for a whole call.
    calls: Mutex<CallState>,
    /// The documents and sketches the modeling tools created; taken only while `calls` is
    /// held, for as long as a modeling call runs.
    registry: Mutex<modeling::Registry>,
    /// What `registry` held after the last call that could change it. Only ever locked to copy
    /// it, so asking never waits for a running call (the server asks on its runtime thread).
    registered: Mutex<Registered>,
    /// The plane and loops of each registered sketch, copied as `registered` is.
    sections: Mutex<Vec<SectionSketch>>,
    /// The registered reference planes, copied as `registered` is.
    planes: Mutex<Vec<MadePlane>>,
    /// The handles `se_get` and `se_call` keep; taken only while `calls` is held.
    kept: Mutex<generic::Kept>,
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
        Self {
            prog_id: prog_id.to_owned(),
            timeout,
            session: Mutex::default(),
            calls: Mutex::default(),
            registry: Mutex::default(),
            registered: Mutex::default(),
            sections: Mutex::default(),
            planes: Mutex::default(),
            kept: Mutex::default(),
        }
    }

    /// The timeout of each COM call.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// The session, `None` before the first call started it.
    fn existing_session(&self) -> Option<Session> {
        self.session.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The session, started first when needed.
    fn session(&self) -> Result<Session, BackendError> {
        let mut slot = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(session) = slot.as_ref() {
            return Ok(session.clone());
        }
        let connector = ActiveObject::new(&self.prog_id)
            .map_err(|e| BackendError::Failed { cause: e.to_string() })?;
        let options = SessionOptions::default().with_call_timeout(self.timeout);
        let session = Session::start(connector, options)
            .map_err(|e| BackendError::Failed { cause: e.to_string() })?;
        *slot = Some(session.clone());
        Ok(session)
    }

    /// The session's live handles, `None` before the first call started it.
    ///
    /// # Errors
    ///
    /// The session's own errors (busy, timeout, worker gone) as a [`BackendError`].
    pub fn live_handles(&self) -> Result<Option<usize>, BackendError> {
        match self.existing_session() {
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
        self.calls.lock().unwrap_or_else(PoisonError::into_inner).item
    }

    /// Run `read` with a [`Reader`] on the session, starting it first when needed. Every handle
    /// the reader recorded is released before this returns.
    fn run<T>(
        &self,
        read: impl FnOnce(&mut Reader<'_, Session>) -> Result<T, BackendError>,
    ) -> Result<T, BackendError> {
        self.run_watched(read, |result| matches!(result, Err(BackendError::Disconnected { .. })))
    }

    /// As [`ComBackend::run`]; `lost` tells from the result whether the connection was lost
    /// (a listing that stopped on it is still an answer).
    fn run_watched<T>(
        &self,
        read: impl FnOnce(&mut Reader<'_, Session>) -> Result<T, BackendError>,
        lost: impl FnOnce(&Result<T, BackendError>) -> bool,
    ) -> Result<T, BackendError> {
        let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        let session = self.session()?;
        let CallState { leftover, item, attach } = &mut *calls;
        retry_releases(&session, leftover);
        let result = {
            let mut reader = Reader::new(&session, leftover, item);
            read(&mut reader)
            // `reader` is dropped here, releasing what it still holds.
        };
        attach.after_call(&session);
        if lost(&result) {
            let mut registry = self.registry.lock().unwrap_or_else(PoisonError::into_inner);
            modeling::forget_all(&session, &mut registry, leftover);
            self.publish(&registry);
            self.forget_kept();
        }
        result
    }

    /// As [`ComBackend::run`], for a modeling call: `act` also gets the registry. A call that
    /// finds the connection lost clears the registry (its handles are stale then).
    fn run_model<T>(
        &self,
        act: impl FnOnce(&mut Reader<'_, Session>, &mut modeling::Registry) -> Result<T, BackendError>,
    ) -> Result<T, BackendError> {
        let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        let session = self.session()?;
        let CallState { leftover, item, attach } = &mut *calls;
        retry_releases(&session, leftover);
        let mut registry = self.registry.lock().unwrap_or_else(PoisonError::into_inner);
        let result = modeling::run(&session, leftover, item, &mut registry, act);
        attach.after_call(&session);
        self.publish(&registry);
        if matches!(result, Err(BackendError::Disconnected { .. })) {
            self.forget_kept();
        }
        result
    }

    /// The handles `se_get` and `se_call` keep, now stale: the connection was lost.
    fn forget_kept(&self) {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner).take_all();
    }

    /// Let [`Backend::modeling_registry`] answer what `registry` holds now.
    fn publish(&self, registry: &modeling::Registry) {
        *self.registered.lock().unwrap_or_else(PoisonError::into_inner) = registry.view();
        *self.sections.lock().unwrap_or_else(PoisonError::into_inner) = registry.sections();
        *self.planes.lock().unwrap_or_else(PoisonError::into_inner) = registry.made_planes();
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

    fn dialog(&self) -> DialogInfo {
        match self.existing_session() {
            Some(session) => session.dialog(),
            None => {
                DialogInfo::Unknown { reason: "no call has attached to Solid Edge yet".to_owned() }
            }
        }
    }

    fn call_timeout(&self) -> Duration {
        self.timeout
    }

    fn property_sets(
        &self,
        document: &DocumentRef,
        page: Page,
    ) -> Result<DocumentRead<PropertySetList>, BackendError> {
        self.run(|reader| properties::read_property_sets(reader, document, page))
    }

    fn properties(
        &self,
        document: &DocumentRef,
        set: &str,
        page: Page,
    ) -> Result<DocumentRead<SetLookup>, BackendError> {
        self.run(|reader| properties::read_properties(reader, document, set, page))
    }

    fn variables(
        &self,
        document: &DocumentRef,
        query: &VariableQuery,
    ) -> Result<DocumentRead<VariableTable>, BackendError> {
        self.run(|reader| variables::read_variables(reader, document, query))
    }

    fn occurrences(
        &self,
        document: &DocumentRef,
        options: &OccurrenceOptions,
    ) -> Result<DocumentRead<OccurrenceTree>, BackendError> {
        let started = Instant::now();
        self.run(|reader| {
            occurrences::read_occurrences(reader, document, options, &|| started.elapsed())
        })
    }

    fn bom(
        &self,
        document: &DocumentRef,
        options: &BomOptions,
    ) -> Result<DocumentRead<Bom>, BackendError> {
        let started = Instant::now();
        self.run(|reader| occurrences::read_bom(reader, document, options, &|| started.elapsed()))
    }

    fn selection(
        &self,
        document: &DocumentRef,
        page: Page,
    ) -> Result<DocumentRead<Selection>, BackendError> {
        self.run(|reader| selection::read_selection(reader, document, page))
    }

    fn features(
        &self,
        document: &DocumentRef,
        page: Page,
    ) -> Result<DocumentRead<FeatureList>, BackendError> {
        self.run(|reader| features::read_features(reader, document, page))
    }

    fn modeling_registry(&self) -> Registered {
        self.registered.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn variable_set(&self, spec: &VariableSetSpec) -> Result<VariableSetDone, BackendError> {
        self.run_model(|reader, registry| modeling::variable_set(reader, registry, spec))
    }

    fn part_new(&self) -> Result<NewPart, BackendError> {
        self.run_model(modeling::part_new)
    }

    fn sketch(&self, spec: &SketchSpec) -> Result<SketchDone, BackendError> {
        self.run_model(|reader, registry| modeling::sketch(reader, registry, spec))
    }

    fn extrude(&self, spec: &ExtrudeSpec) -> Result<FeatureDone, BackendError> {
        self.run_model(|reader, registry| modeling::extrude(reader, registry, spec))
    }

    fn revolve(&self, spec: &RevolveSpec) -> Result<FeatureDone, BackendError> {
        self.run_model(|reader, registry| modeling::revolve(reader, registry, spec))
    }

    fn cut_extrude(&self, spec: &CutExtrudeSpec) -> Result<CutDone, BackendError> {
        self.run_model(|reader, registry| modeling::cut_extrude(reader, registry, spec))
    }

    fn cut_revolve(&self, spec: &CutRevolveSpec) -> Result<CutDone, BackendError> {
        self.run_model(|reader, registry| modeling::cut_revolve(reader, registry, spec))
    }

    fn hole(&self, spec: &HoleSpec) -> Result<HoleDone, BackendError> {
        self.run_model(|reader, registry| modeling::hole(reader, registry, spec))
    }

    fn feature_suppress(&self, spec: &SuppressSpec) -> Result<SuppressDone, BackendError> {
        self.run_model(|reader, registry| modeling::feature_suppress(reader, registry, spec))
    }

    fn section_sketches(&self) -> Vec<SectionSketch> {
        self.sections.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn sweep(&self, spec: &SweepSpec) -> Result<SweepDone, BackendError> {
        self.run_model(|reader, registry| modeling::sweep(reader, registry, spec))
    }

    fn made_planes(&self) -> Vec<MadePlane> {
        self.planes.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn plane(&self, spec: &PlaneSpec) -> Result<PlaneDone, BackendError> {
        self.run_model(|reader, registry| modeling::plane(reader, registry, spec))
    }

    fn view(&self, spec: &ViewSpec) -> Result<ViewImage, BackendError> {
        self.run_model(|reader, registry| view::show(reader, registry, spec))
    }

    fn drawing(&self, spec: &DrawingSpec) -> Result<DrawingDone, BackendError> {
        self.run_model(|reader, registry| drawing::drawing(reader, registry, spec))
    }

    fn drives(
        &self,
        document: &DocumentRef,
        options: &DrivesOptions,
    ) -> Result<DrivesRead, BackendError> {
        let started = Instant::now();
        self.run(|reader| drives::read_drives(reader, document, options, &|| started.elapsed()))
    }

    fn links(&self, request: &LinksRequest) -> Result<LinkTree, BackendError> {
        links::read_links(self.timeout, request)
    }

    fn links_repoint(&self, spec: &RepointSpec) -> Result<RepointDone, BackendError> {
        links::repoint(self.timeout, spec)
    }

    fn generic(
        &self,
        request: &GenericRequest,
        check: MemberCheck<'_>,
    ) -> Result<GenericOutcome, BackendError> {
        self.run(|reader| {
            let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
            generic::call(reader, &mut kept, generic::Ask { request, check })
        })
    }

    fn generic_set(
        &self,
        request: &SetRequest,
        check: SetCheck<'_>,
    ) -> Result<SetOutcome, BackendError> {
        self.run(|reader| {
            let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
            generic::set(reader, &mut kept, generic::SetAsk { request, check })
        })
    }

    fn generic_release(&self, request: &ReleaseRequest) -> Result<ReleaseOutcome, BackendError> {
        self.run(|reader| {
            let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
            Ok(generic::release(reader, &mut kept, request))
        })
    }

    fn generic_items(
        &self,
        spec: &ItemsSpec,
        check: &dyn ItemsCheck,
    ) -> Result<ItemsOutcome, BackendError> {
        let lost = |result: &Result<ItemsOutcome, BackendError>| match result {
            Ok(ItemsOutcome::Listed(listing)) => listing.lost_connection(),
            Ok(ItemsOutcome::Refused(_)) => false,
            Err(error) => matches!(error, BackendError::Disconnected { .. }),
        };
        let ask = generic::items::ItemsAsk { spec, check };
        self.run_watched(
            |reader| {
                let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
                generic::items::list(reader, &mut kept, ask)
            },
            lost,
        )
    }

    fn document_open(&self, spec: &OpenSpec) -> Result<Outcome<Opened>, BackendError> {
        self.run_model(|reader, registry| lifecycle::open(reader, registry, spec))
    }

    fn document_save(&self, spec: &SaveSpec) -> Result<Outcome<Saved>, BackendError> {
        self.run_model(|reader, registry| lifecycle::save(reader, registry, spec))
    }

    fn document_close(&self, spec: &CloseSpec) -> Result<Outcome<Closed>, BackendError> {
        self.run_model(|reader, registry| lifecycle::close(reader, registry, spec))
    }

    fn document_export(&self, spec: &ExportSpec) -> Result<Outcome<Exported>, BackendError> {
        self.run_model(|reader, registry| export::export(reader, registry, spec))
    }

    fn data_files(&self, request: &DataFilesRequest) -> Result<DataFilesRead, BackendError> {
        self.run(|reader| data_files::read_data_files(reader, request))
    }

    fn alerts(&self) -> Result<Option<bool>, BackendError> {
        self.read_alerts()
    }

    fn set_alerts(&self, on: bool) -> Result<(), BackendError> {
        self.write_alerts(on)
    }
}

/// How [`Reader::act`] reaches a member.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Act {
    /// A property get.
    Get,
    /// A method call.
    Call,
    /// A property put of the first argument.
    Put,
}

/// What a not-found error says when the object behind a handle went away; the modeling
/// registry looks for it to drop documents closed in Solid Edge (issue 60).
pub(super) const OBJECT_WENT_AWAY: &str = "went away (closed?) while it was read";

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
        AutomationError::ServerBusy { waited, .. } => BackendError::Busy {
            detail: format!("it refused {what} for {} ms", waited.as_millis()),
        },
        AutomationError::QueueFull { capacity } => {
            BackendError::Busy { detail: format!("{capacity} calls are already waiting for it") }
        }
        AutomationError::Timeout { waited, .. } => {
            BackendError::Timeout { what: what.to_owned(), waited }
        }
        // One object went away (its document closed, say) while Solid Edge and every other
        // handle stay: the read can be repeated, so this is no lost connection.
        AutomationError::ObjectGone { .. } => BackendError::NotFound {
            what: format!("the object behind {what} {OBJECT_WENT_AWAY}; read it again"),
        },
        AutomationError::Disconnected { hresult, .. } => BackendError::Disconnected {
            detail: format!("while reading {what}, HRESULT {hresult:#010X}"),
        },
        AutomationError::StaleHandle { .. } => {
            BackendError::Disconnected { detail: format!("while reading {what}") }
        }
        // A busy refusal that reached us some other way (inside an exception, say).
        other
            if matches!(
                other.hresult(),
                Some(RPC_E_CALL_REJECTED | RPC_E_SERVERCALL_RETRYLATER)
            ) =>
        {
            BackendError::Busy { detail: format!("it refused {what}") }
        }
        other => BackendError::Failed { cause: format!("reading {what}: {other}") },
    }
}

/// Whether `error` is about one member only (missing, refused, an exception, an unexpected
/// value), so the field becomes unknown instead of failing the call.
fn degrades(error: &AutomationError) -> bool {
    if error.is_unresponsive()
        || matches!(error.hresult(), Some(RPC_E_CALL_REJECTED | RPC_E_SERVERCALL_RETRYLATER))
    {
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
pub(super) enum Object {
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
    /// How many gets and method calls this reader made.
    reads: usize,
}

impl<'a, A: Automation> Reader<'a, A> {
    pub(super) fn new(
        auto: &'a A,
        leftover: &'a mut Vec<Handle>,
        item: &'a mut Option<ItemAccess>,
    ) -> Self {
        Self { auto, held: Vec::new(), leftover, item, reads: 0 }
    }

    fn track(&mut self, value: &Value) {
        match value {
            Value::Object(handle) => self.held.push(*handle),
            Value::Array(items) => items.iter().for_each(|v| self.track(v)),
            _ => {}
        }
    }

    /// Release `handle` now (it was recorded); a failed release is retried by the next call.
    pub(super) fn release(&mut self, handle: Handle) {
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
        self.reads = self.reads.saturating_add(1);
        match self.auto.get(target, member, args) {
            Ok(value) => {
                self.track(&value);
                Ok(Some(value))
            }
            Err(e) if degrades(&e) => Ok(None),
            Err(e) => Err(fatal(e, what)),
        }
    }

    pub(super) fn string(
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

    pub(super) fn boolean(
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

    pub(super) fn integer(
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

    /// A number property; an integer answer counts too.
    pub(super) fn float(
        &mut self,
        target: Target,
        member: &str,
        what: &str,
    ) -> Result<Option<f64>, BackendError> {
        Ok(match self.value(target, member, &[], what)? {
            Some(Value::Float(f)) => Some(f),
            #[allow(clippy::cast_precision_loss)]
            Some(Value::Int(n)) => Some(n as f64),
            _ => None,
        })
    }

    pub(super) fn object(
        &mut self,
        target: Target,
        member: &str,
        what: &str,
    ) -> Result<Object, BackendError> {
        Ok(match self.value(target, member, &[], what)? {
            Some(Value::Object(handle)) => Object::Some(handle),
            Some(Value::Nothing | Value::Empty | Value::Null) => Object::Nothing,
            _ => Object::Unknown,
        })
    }

    /// How many gets and method calls this reader made so far.
    pub(super) fn reads(&self) -> usize {
        self.reads
    }

    /// Stop recording `handle`: it is kept past this call (the modeling registry owns it).
    pub(super) fn keep(&mut self, handle: Handle) {
        if let Some(at) = self.held.iter().rposition(|h| *h == handle) {
            self.held.swap_remove(at);
        }
    }

    /// A get, call or put whose objects are recorded, for the modeling tools: every error
    /// fails the call, naming `what` (the member) and Solid Edge's own description and
    /// `HRESULT`; none makes a field unknown.
    pub(super) fn act(
        &mut self,
        how: Act,
        target: Target,
        member: &str,
        args: &[Value],
        what: &str,
    ) -> Result<Value, BackendError> {
        self.reads = self.reads.saturating_add(1);
        let answer = match how {
            Act::Get => self.auto.get(target, member, args),
            Act::Call => self.auto.call(target, member, args),
            Act::Put => {
                let value = args.first().cloned().unwrap_or(Value::Empty);
                self.auto.put(target, member, value).map(|()| Value::Empty)
            }
        };
        match answer {
            Ok(value) => {
                self.track(&value);
                Ok(value)
            }
            Err(e) if degrades(&e) => {
                let code = e.hresult().map(|h| format!(" [HRESULT {h:#010X}]")).unwrap_or_default();
                Err(BackendError::Failed { cause: format!("{what} failed: {e}{code}") })
            }
            Err(e) => Err(fatal(e, what)),
        }
    }

    /// `Documents.Count`.
    fn count(&mut self, documents: Handle) -> Result<Option<usize>, BackendError> {
        Ok(self
            .integer(documents.into(), "Count", "Documents.Count")?
            .and_then(|n| usize::try_from(n).ok()))
    }

    /// `Documents.Item(index)` (1-based): a property get first, a method call only when the get
    /// is refused as such.
    pub(super) fn item(
        &mut self,
        documents: Handle,
        index: usize,
    ) -> Result<Option<Handle>, BackendError> {
        let what = "Documents.Item";
        let args = [Value::Int(i64::try_from(index).unwrap_or(i64::MAX))];
        let target = Target::from(documents);
        self.reads = self.reads.saturating_add(1);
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
                    self.reads = self.reads.saturating_add(1);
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
    pub(super) fn documents(&mut self) -> Result<Handle, BackendError> {
        match self.object(Target::Root, "Documents", "Application.Documents")? {
            Object::Some(handle) => Ok(handle),
            _ => Err(BackendError::Unsupported { what: "the Documents collection".to_owned() }),
        }
    }

    /// A document's name and full path: `FullName`, or `Some("")` when `Path` is empty (a
    /// document never saved answers `FullName` with its title, measured on Solid Edge 2026).
    pub(super) fn identity(
        &mut self,
        doc: Handle,
        what: &str,
    ) -> Result<(Option<String>, Option<String>), BackendError> {
        let target = Target::from(doc);
        let name = self.string(target, "Name", &format!("{what}.Name"))?;
        let full = self.string(target, "FullName", &format!("{what}.FullName"))?;
        let folder = self.string(target, "Path", &format!("{what}.Path"))?;
        let full = if folder.as_deref() == Some("") { Some(String::new()) } else { full };
        Ok((name, full))
    }

    /// One document's fields, its full path included (the caller drops it when not asked for).
    fn document(&mut self, doc: Handle) -> Result<DocumentInfo, BackendError> {
        let (name, full_path) = self.identity(doc, "Document")?;
        let target = Target::from(doc);
        let kind = self.integer(target, "Type", "Document.Type")?.map(DocumentKind::from_raw);
        let modified = self.boolean(target, "Dirty", "Document.Dirty")?;
        let read_only = self.boolean(target, "ReadOnly", "Document.ReadOnly")?;
        Ok(DocumentInfo { name, kind, modified, read_only, active: None, full_path })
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
#[derive(Debug)]
pub(super) enum ActiveKey {
    /// None is.
    None,
    /// Solid Edge did not say.
    Unknown,
    /// This one: its name and full path (`Some("")`: never saved), as read.
    Some { name: Option<String>, full: Option<String> },
}

/// Mark the active document among `items`, a window of the open documents that covers all of
/// them when `whole`. See the module notes for what counts as proof.
pub(super) fn mark_active(items: &mut [DocumentInfo], active: &ActiveKey, whole: bool) {
    let (name, full) = match active {
        ActiveKey::None => {
            items.iter_mut().for_each(|d| d.active = Some(false));
            return;
        }
        ActiveKey::Unknown => {
            items.iter_mut().for_each(|d| d.active = None);
            return;
        }
        ActiveKey::Some { name, full } => (name.as_deref(), full.as_deref()),
    };
    let same = crate::live::same_file_name;
    // Saved and with a known path: equal paths prove it, unequal ones disprove it. A "full
    // name" without a separator is a title, not a path (the `Path` read failed).
    if let Some(path) = full.filter(|p| p.contains(['\\', '/'])) {
        for doc in items.iter_mut() {
            doc.active = match doc.full_path.as_deref() {
                Some("") => Some(false),
                Some(other) => Some(same(path, other)),
                None => None,
            };
        }
        return;
    }
    // Never saved, or path unknown: only the name is left.
    let never_saved = full == Some("");
    let mut candidates = Vec::new();
    for (at, doc) in items.iter_mut().enumerate() {
        let saved = matches!(doc.full_path.as_deref(), Some(p) if !p.is_empty());
        let names_differ = matches!((name, doc.name.as_deref()), (Some(a), Some(b)) if !same(a, b));
        if names_differ || (never_saved && saved) {
            doc.active = Some(false);
        } else {
            doc.active = None;
            candidates.push(at);
        }
    }
    if let ([only], true) = (candidates.as_slice(), whole)
        && let Some(doc) = items.get_mut(*only)
    {
        let named = name.is_some() && doc.name.is_some();
        let unsaved_too = !never_saved || doc.full_path.as_deref() == Some("");
        if named && unsaved_too {
            doc.active = Some(true);
        }
    }
}

fn read_active_key<A: Automation>(reader: &mut Reader<'_, A>) -> Result<ActiveKey, BackendError> {
    Ok(match reader.object(Target::Root, "ActiveDocument", "Application.ActiveDocument")? {
        Object::Nothing => ActiveKey::None,
        Object::Unknown => ActiveKey::Unknown,
        Object::Some(doc) => {
            let (name, full) = reader.identity(doc, "ActiveDocument")?;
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
                // Name and type from the same object, so they cannot belong to two documents.
                let name = reader.string(doc.into(), "Name", "ActiveDocument.Name")?;
                let kind = reader
                    .integer(doc.into(), "Type", "ActiveDocument.Type")?
                    .map(DocumentKind::from_raw);
                reader.release(doc);
                ActiveDocument::Some { name, kind }
            }
        }
    };
    let dialog = reader.auto.dialog();
    Ok(AppStatus { name, version, visible, document_count, active, dialog })
}

pub(super) fn read_documents<A: Automation>(
    reader: &mut Reader<'_, A>,
    options: ListOptions,
) -> Result<DocumentList, BackendError> {
    let documents = reader.documents()?;
    let total = reader
        .count(documents)?
        .ok_or_else(|| BackendError::Unsupported { what: "Documents.Count".to_owned() })?;
    let start = options.offset.min(total);
    let end = start.saturating_add(options.limit).min(total);
    let active = if start == end { ActiveKey::None } else { read_active_key(reader)? };
    let mut items = Vec::with_capacity(end.saturating_sub(start));
    let mut unreadable = 0usize;
    for index in start..end {
        let info = match reader.item(documents, index.saturating_add(1))? {
            Some(doc) => {
                let info = reader.document(doc)?;
                reader.release(doc);
                info
            }
            None => {
                unreadable = unreadable.saturating_add(1);
                DocumentInfo::default()
            }
        };
        items.push(info);
    }
    reader.release(documents);
    let whole = start == 0 && end == total;
    mark_active(&mut items, &active, whole);
    if !options.with_paths {
        items.iter_mut().for_each(|d| d.full_path = None);
    }
    Ok(DocumentList { total, offset: options.offset, items, unreadable })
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

mod alerts;
mod data_files;
mod document;
mod drawing;
mod drives;
mod export;
mod features;
mod generic;
mod lifecycle;
mod links;
mod modeling;
mod occurrences;
mod properties;
mod selection;
mod variables;
mod view;
use super::data_files::{DataFilesRead, DataFilesRequest};
use super::drawing::{DrawingDone, DrawingSpec};
use super::drives::{DrivesOptions, DrivesRead};
use super::export::{ExportSpec, Exported};
use super::generic::items::{ItemsCheck, ItemsOutcome, ItemsSpec};
use super::generic::{
    GenericOutcome, GenericRequest, MemberCheck, ReleaseOutcome, ReleaseRequest, SetCheck,
    SetOutcome, SetRequest,
};
use super::lifecycle::{CloseSpec, Closed, OpenSpec, Opened, Outcome, SaveSpec, Saved};
use super::modeling::hole::{HoleDone, HoleSpec};
use super::modeling::plane::{MadePlane, PlaneDone, PlaneSpec};
use super::modeling::suppress::{SuppressDone, SuppressSpec};
use super::modeling::sweep::{SectionSketch, SweepDone, SweepSpec};
use super::modeling::{
    CutDone, CutExtrudeSpec, CutRevolveSpec, ExtrudeSpec, FeatureDone, NewPart, Registered,
    RevolveSpec, SketchDone, SketchSpec,
};
use super::variable_set::{VariableSetDone, VariableSetSpec};
use super::view::{ViewImage, ViewSpec};
use super::{
    DocumentRead, DocumentRef, FeatureList, Page, PropertySetList, Selection, SetLookup,
    VariableQuery, VariableTable,
};
use super::{LinkTree, LinksRequest, RepointDone, RepointSpec};
