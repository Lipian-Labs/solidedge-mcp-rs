// SPDX-License-Identifier: MIT OR Apache-2.0
//! The single-threaded-apartment worker and the [`Session`] handle that feeds it.
//!
//! # The idle wait
//!
//! A single-threaded apartment must pump window messages: COM delivers calls into the apartment
//! (callbacks, marshaled calls from other threads, and the replies of its own outgoing calls'
//! modal loop) as messages to a hidden window of the thread, so a thread that blocks without
//! pumping stalls every caller and can deadlock cross-apartment calls (Microsoft Learn,
//! "Single-Threaded Apartments": "the apartment's thread must have a message loop"). A blocking
//! `Receiver::recv` therefore cannot be the idle wait. The worker instead waits in
//! `MsgWaitForMultipleObjectsEx` on an auto-reset event that callers set after queuing a request,
//! with `QS_ALLINPUT` and `MWMO_INPUTAVAILABLE`, so it wakes for a request or for any message,
//! including one already in the queue; it then dispatches every waiting message with
//! `PeekMessageW`/`DispatchMessageW` and runs the queued requests, pumping again between them.
//! The test `idle_worker_serves_marshaled_calls` shows the difference: a call marshaled into the
//! worker's apartment from another thread completes while the worker is idle. An event, rather
//! than `PostThreadMessageW`, carries the wake-up because a thread message can be lost while a
//! modal loop (COM's own, during an outgoing call) runs, and an event cannot.
//!
//! `CoWaitForMultipleHandles` was considered: in an STA it dispatches only a small set of
//! special-cased messages unless asked otherwise, and the plain message loop above is what
//! Microsoft documents for an STA's idle state.
//!
//! # Timeouts, busy and the queue
//!
//! Requests go into a bounded queue ([`SessionOptions::queue_capacity`]); a full queue is
//! [`AutomationError::QueueFull`]. Each caller waits for its own reply up to its timeout. A request
//! still queued when its caller gives up is cancelled and never runs. A request that is already
//! running cannot be stopped: the caller gets [`AutomationError::Timeout`], the call is marked
//! abandoned, and every new request fails at once with [`AutomationError::Busy`] (naming the member
//! and how long it has run) until the server answers. The abandoned call's result is then dropped
//! on the worker thread, objects included, so nothing reaches the handle table.
//!
//! Once a call's result is complete, the worker checks that its objects fit in the handle table
//! before it tells the caller the result is coming ("claims" it). A result that does not fit is
//! released while the caller still waits with its timeout, so a `Release` that stalls in the
//! server can only cost the caller a [`AutomationError::Timeout`]. After the claim the worker only
//! moves the objects into the table (no COM call can fail or stall there), and the caller waits
//! for that without a timeout.
//!
//! A worker thread that ends for any reason, unwinding included, marks the session dead, so later
//! requests fail with [`AutomationError::WorkerGone`] rather than [`AutomationError::Busy`].
//!
//! # One object gone, or the server
//!
//! A server-gone `HRESULT` from a request on the root is a full disconnect: every handle and the
//! root are dropped ([`AutomationError::Disconnected`]). From a request on an object handle it may
//! mean only that this one object went away (a Solid Edge document object after its document was
//! closed, say), so the worker first probes the root once, in the same request, under its
//! deadline and the message filter's call scope (`invoke::probe`, `GetTypeInfoCount`). If the
//! root answers, or refuses as busy, only that handle is released and the request fails with
//! [`AutomationError::ObjectGone`]; if it fails in any other way, the session disconnects fully
//! and the request fails with the original `Disconnected`. A disconnect noticed while converting
//! the result of a call on a handle follows the same rule, but releases nothing: the object that
//! went away was a result without a handle yet, and the target answered the call.
//!
//! A proxy whose object was cut off does not always answer a server-gone code: in the run
//! recorded on the pull request of issue #39, a call through one cut-off proxy answered
//! `E_NOINTERFACE` 31 times in 400 and `RPC_E_DISCONNECTED` the other 369. A healthy object may
//! return `E_NOINTERFACE` from a member too, and nothing in the error tells the two apart. So on
//! a handle a plain `E_NOINTERFACE` from a member call or from `type_name` is only a candidate
//! (`confirm_gone`): the worker probes the handle itself once with the same call. A server-gone
//! answer, or `E_NOINTERFACE` again (which `GetTypeInfoCount` of a live object has no reason to
//! give), goes on as above with the call's `E_NOINTERFACE` as the code; any other answer, busy
//! included, returns the plain [`AutomationError::Com`] and releases nothing, so a live handle is
//! never dropped. The root never takes this path, and neither does the result conversion's
//! `E_NOINTERFACE`, which means "not an automation object".
//!
//! An exception (`DISP_E_EXCEPTION`) whose `scode` is a server-gone code is a candidate too, on
//! the root and on a handle: the server answered the call, and a live Solid Edge 2026 was seen
//! raising such codes as plain refusals (a variable formula that would make a cycle came back as
//! `RPC_E_SERVER_DIED`, an unknown name in a formula as `RPC_E_CONNECTION_TERMINATED`). The
//! worker probes the object that was called; if it answers, refuses as busy or fails otherwise,
//! the request fails with the plain [`AutomationError::Exception`] (its `scode` and description
//! kept) and nothing is released. Only a gone answer goes on as above: on the root a full
//! disconnect, on a handle the root probe, both with the exception's `scode` as the code. A
//! server-gone code returned by `Invoke` itself is not a candidate and keeps the rule above.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_FAILED};
use windows::Win32::System::Com::IDispatch;
use windows::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MSG, MWMO_INPUTAVAILABLE, MsgWaitForMultipleObjectsEx, PM_NOREMOVE,
    PM_REMOVE, PeekMessageW, QS_ALLINPUT, TranslateMessage,
};
use windows::core::PCWSTR;

use super::connect::{ActiveObject, Connector};
use super::error::{Access, AutomationError, StartCause};
use super::filter::{CallScope, FilterRegistration, MessageFilter, RetryPolicy};
use super::handles::{DEFAULT_MAX_HANDLES, HandleTable};
use super::invoke::{self, Liveness, MAX_ARGUMENTS};
use super::value::{Handle, Value};
use super::variant::{self, Budget, Raw};
use super::window::{self, DialogState, MainWindow};
use crate::typelib::com::ComApartment;

/// The default time a request may take, queueing included.
pub const DEFAULT_CALL_TIMEOUT: Duration = Duration::from_secs(30);
/// The default number of requests that may wait for the worker.
pub const DEFAULT_QUEUE_CAPACITY: usize = 64;
/// How long dropping the last [`Session`] waits for the worker to finish by default.
pub const DEFAULT_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);
/// The largest [`SessionOptions::queue_capacity`]; larger values are clamped to it.
pub const MAX_QUEUE_CAPACITY: usize = 4096;
/// The most window messages dispatched in one go before queued requests get a turn.
const MAX_MESSAGES_PER_PUMP: usize = 1000;
/// The most time reading the main window at attach may spend retrying a busy server; the window
/// is optional, the attach is not.
const WINDOW_READ_BUDGET: Duration = Duration::from_secs(2);

static NEXT_SESSION: AtomicU32 = AtomicU32::new(1);

/// Settings of a [`Session`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SessionOptions {
    /// The timeout of requests that do not name one ([`DEFAULT_CALL_TIMEOUT`]).
    pub call_timeout: Duration,
    /// The cap on live handles ([`DEFAULT_MAX_HANDLES`]). Nothing is allocated for it up front;
    /// the table grows with the handles actually held.
    pub max_handles: usize,
    /// How many requests may wait for the worker ([`DEFAULT_QUEUE_CAPACITY`]); clamped to 1 to
    /// [`MAX_QUEUE_CAPACITY`] when the session starts.
    pub queue_capacity: usize,
    /// How long dropping the last handle waits for the worker to stop
    /// ([`DEFAULT_SHUTDOWN_TIMEOUT`]); a worker stuck in a call is left to finish on its own.
    pub shutdown_timeout: Duration,
}

impl Default for SessionOptions {
    fn default() -> Self {
        Self {
            call_timeout: DEFAULT_CALL_TIMEOUT,
            max_handles: DEFAULT_MAX_HANDLES,
            queue_capacity: DEFAULT_QUEUE_CAPACITY,
            shutdown_timeout: DEFAULT_SHUTDOWN_TIMEOUT,
        }
    }
}

impl SessionOptions {
    /// Sets [`SessionOptions::call_timeout`].
    #[must_use]
    pub fn with_call_timeout(mut self, timeout: Duration) -> Self {
        self.call_timeout = timeout;
        self
    }

    /// Sets [`SessionOptions::max_handles`].
    #[must_use]
    pub fn with_max_handles(mut self, max: usize) -> Self {
        self.max_handles = max;
        self
    }

    /// Sets [`SessionOptions::queue_capacity`], clamped to 1 to [`MAX_QUEUE_CAPACITY`].
    #[must_use]
    pub fn with_queue_capacity(mut self, capacity: usize) -> Self {
        self.queue_capacity = capacity.clamp(1, MAX_QUEUE_CAPACITY);
        self
    }

    /// Sets [`SessionOptions::shutdown_timeout`].
    #[must_use]
    pub fn with_shutdown_timeout(mut self, timeout: Duration) -> Self {
        self.shutdown_timeout = timeout;
        self
    }
}

/// What a request addresses: the root object the connector gave, or an object handle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    /// The root object (for Solid Edge, the `Application`). Attaches first when needed.
    Root,
    /// An object from an earlier result.
    Object(Handle),
}

impl From<Handle> for Target {
    fn from(handle: Handle) -> Self {
        Self::Object(handle)
    }
}

/// The handle a request addresses, `None` for the root.
fn handle_of(target: Target) -> Option<Handle> {
    match target {
        Target::Root => None,
        Target::Object(handle) => Some(handle),
    }
}

/// The object a request was made on, and what it addresses, for [`confirm_gone`].
#[derive(Clone, Copy)]
struct Asked<'a> {
    object: &'a IDispatch,
    target: Target,
}

/// Confirms a gone candidate ([`invoke::gone_candidate`]): probes the object the request was made
/// on once. Only [`Liveness::Gone`] turns the error into a [`AutomationError::Disconnected`]
/// naming `member`, for [`Worker::watch`] to decide on (on a handle, the root probe next). Any
/// other answer, busy or failed included, keeps the original error, so a live object loses
/// nothing: no handle is released and the session stays.
fn confirm_gone<T>(
    asked: Asked<'_>,
    member: &str,
    result: Result<T, AutomationError>,
) -> Result<T, AutomationError> {
    let error = match result {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };
    let on_handle = handle_of(asked.target).is_some();
    let hresult = match invoke::gone_candidate(&error, on_handle) {
        Some(hresult) => hresult,
        None => return Err(error),
    };
    match invoke::probe(asked.object) {
        Liveness::Gone => Err(AutomationError::Disconnected { member: member.to_owned(), hresult }),
        Liveness::Alive | Liveness::Busy | Liveness::Failed => Err(error),
    }
}

/// The connection state of a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct Status {
    /// Whether the worker holds a root object.
    pub connected: bool,
    /// The connection epoch; it changes on every attach.
    pub epoch: u32,
    /// The number of live handles.
    pub live_handles: usize,
}

/// An auto-reset event that wakes the worker.
struct WakeEvent(HANDLE);

// SAFETY: an event handle names a kernel object that any thread of the process may signal, wait
// on or close; `SetEvent` and the waits are thread-safe by design. The handle is closed once, in
// `Drop`, when the last owner goes.
unsafe impl Send for WakeEvent {}
// SAFETY: as above; `&WakeEvent` only allows `SetEvent` and waiting.
unsafe impl Sync for WakeEvent {}

impl WakeEvent {
    fn new() -> windows::core::Result<Self> {
        // SAFETY: an unnamed auto-reset event, not signalled, with default security; the handle
        // is owned by the returned value.
        let handle = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }?;
        Ok(Self(handle))
    }

    fn set(&self) {
        // SAFETY: the handle is a live event owned by `self`. A failure leaves the worker to wake
        // for the next message or request; nothing unsound follows.
        let _ = unsafe { SetEvent(self.0) };
    }
}

impl Drop for WakeEvent {
    fn drop(&mut self) {
        // SAFETY: the handle was created by `new` and is closed exactly once, here.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// The call the worker is running.
struct InFlight {
    seq: u64,
    member: String,
    started: Instant,
    /// Its caller timed out; the result is to be dropped.
    abandoned: bool,
    /// The worker is about to hand the result over; the caller must wait for it.
    claimed: bool,
}

#[derive(Default)]
struct Progress {
    next_seq: u64,
    in_flight: Option<InFlight>,
    /// The worker thread has ended; nothing will ever run again.
    dead: bool,
}

/// What the callers and the worker share.
struct State {
    wake: WakeEvent,
    progress: Mutex<Progress>,
    /// The server's main window as read at the last attach: plain integers, so the dialog probe
    /// runs on any thread without the worker. The lock is held only to copy it.
    window: Mutex<MainWindow>,
}

impl State {
    fn lock(&self) -> MutexGuard<'_, Progress> {
        // Nothing panics while holding the lock; if something ever did, the state is still
        // consistent field by field, so recover it rather than fail every later request.
        self.progress.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn window(&self) -> MainWindow {
        *self.window.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn set_window(&self, window: MainWindow) {
        *self.window.lock().unwrap_or_else(PoisonError::into_inner) = window;
    }
}

/// Marks the session dead when the worker thread ends, however it ends (unwinding included), so
/// callers get [`AutomationError::WorkerGone`] instead of a [`AutomationError::Busy`] that never
/// clears.
struct ExitGuard(Arc<State>);

impl Drop for ExitGuard {
    fn drop(&mut self) {
        let mut progress = self.0.lock();
        progress.dead = true;
        progress.in_flight = None;
        drop(progress);
        self.0.set_window(MainWindow::NotAttached);
    }
}

/// Lets a running job check, before it moves objects into the handle table, that its caller still
/// waits. See [`Ticket::claim`].
pub(crate) struct Ticket<'a> {
    state: &'a State,
    seq: u64,
}

impl Ticket<'_> {
    /// Returns `false` when the caller has given up (the result must then be dropped); otherwise
    /// marks the result as being handed over, after which the caller waits for it.
    pub(crate) fn claim(&self) -> bool {
        let mut progress = self.state.lock();
        match progress.in_flight.as_mut() {
            Some(f) if f.seq == self.seq && !f.abandoned => {
                f.claimed = true;
                true
            }
            _ => false,
        }
    }
}

type Work = Box<dyn FnOnce(&mut Worker, &Ticket<'_>) + Send>;

struct Job {
    seq: u64,
    member: String,
    /// Set when the caller gives up: before the job starts, it never runs; while it runs, the
    /// message filter stops retrying.
    cancelled: Arc<AtomicBool>,
    /// When the message filter must stop retrying (see [`RetryPolicy::retry_deadline`]).
    deadline: Option<Instant>,
    work: Work,
}

/// What lives on the worker thread: the connector, the root object and the handle table.
pub(crate) struct Worker {
    connector: Box<dyn Connector>,
    root: Option<IDispatch>,
    pub(crate) table: HandleTable<IDispatch>,
    state: Arc<State>,
}

/// Reads the root object's `hWnd` once, with a retry budget of its own inside the request's.
/// Only a disconnect is an error; anything else leaves the window unknown.
fn read_main_window(root: &IDispatch) -> Result<MainWindow, AutomationError> {
    let _scope = CallScope::narrow(WINDOW_READ_BUDGET);
    let outcome = invoke::dispid(root, "hWnd", Access::Get, 0)
        .and_then(|id| invoke::invoke(root, id, "hWnd", Access::Get, Vec::new(), None));
    let result = match outcome {
        Ok(result) => result,
        Err(AutomationError::MemberNotFound { .. }) => return Ok(MainWindow::NotExposed),
        Err(e @ AutomationError::Disconnected { .. }) => return Err(e),
        Err(_) => return Ok(MainWindow::NotRead),
    };
    match variant::from_variant(result.get(), &mut Budget::new(), "the result of hWnd") {
        // Window handles are 32-bit significant and travel as `VT_I4` (sign-extended back).
        Ok(Raw::Plain(Value::Int(raw))) => {
            Ok(isize::try_from(raw).map_or(MainWindow::NotAWindow, window::identify))
        }
        Err(e @ AutomationError::Disconnected { .. }) => Err(e),
        _ => Ok(MainWindow::NotRead),
    }
}

impl Worker {
    fn status(&self) -> Status {
        Status {
            connected: self.root.is_some(),
            epoch: self.table.epoch(),
            live_handles: self.table.len(),
        }
    }

    /// The root object, attaching when there is none. Every attach starts a new epoch.
    fn root(&mut self) -> Result<IDispatch, AutomationError> {
        if let Some(root) = &self.root {
            return Ok(root.clone());
        }
        let root = self.connector.connect()?;
        self.table.new_epoch();
        self.root = Some(root.clone());
        match read_main_window(&root) {
            Ok(window) => self.state.set_window(window),
            Err(e) => {
                drop(root);
                self.disconnect();
                return Err(e);
            }
        }
        Ok(root)
    }

    pub(crate) fn target(&mut self, target: Target) -> Result<IDispatch, AutomationError> {
        match target {
            Target::Root => self.root(),
            Target::Object(handle) => self.table.get(handle).cloned(),
        }
    }

    /// Drops every handle and the root: their server is gone, or no longer answers. Only an attach
    /// or the next request on the root attaches again.
    fn disconnect(&mut self) {
        self.table.new_epoch();
        self.root = None;
        self.state.set_window(MainWindow::NotAttached);
    }

    /// Notes a disconnect in `result` before passing it on: a full disconnect when the request
    /// was on the root, otherwise the rule of [`Worker::object_gone`], releasing `gone` when the
    /// root still answers.
    fn watch<T>(
        &mut self,
        target: Target,
        gone: Option<Handle>,
        result: Result<T, AutomationError>,
    ) -> Result<T, AutomationError> {
        match result {
            Err(AutomationError::Disconnected { member, hresult }) => match target {
                Target::Root => {
                    self.disconnect();
                    Err(AutomationError::Disconnected { member, hresult })
                }
                Target::Object(_) => Err(self.object_gone(gone, member, hresult)),
            },
            other => other,
        }
    }

    /// A server-gone `HRESULT` from a request on an object handle: it may mean only that one
    /// object went away. Probes the root once ([`invoke::probe`]), inside this request (its
    /// deadline and the message filter's call scope apply). When the root answers, or refuses as
    /// busy, releases `gone` (when given) and keeps everything else:
    /// [`AutomationError::ObjectGone`]. When the root is gone, fails any other way, or there is
    /// none: a full disconnect, with the original error.
    ///
    /// A busy refusal counts as alive: only a running server's message filter refuses, so the
    /// server is there. Treating it as a disconnect would drop every live handle on a merely busy
    /// server; treating it as `ObjectGone` releases only the handle that already reported its
    /// object gone, and a handle never names another object (epochs and generations), so no
    /// handle can end up pointing at a wrong object either way. If the server did die, the next
    /// call on the root or on another handle finds out and disconnects fully.
    fn object_gone(
        &mut self,
        gone: Option<Handle>,
        member: String,
        hresult: i32,
    ) -> AutomationError {
        let probe = self.root.as_ref().map(invoke::probe);
        match probe {
            Some(Liveness::Alive | Liveness::Busy) => {
                if let Some(handle) = gone {
                    // Stale from here on; released while the caller still waits with its timeout.
                    drop(self.table.remove(handle));
                }
                AutomationError::ObjectGone { member, hresult }
            }
            Some(Liveness::Gone | Liveness::Failed) | None => {
                self.disconnect();
                AutomationError::Disconnected { member, hresult }
            }
        }
    }

    fn member(
        &mut self,
        ticket: &Ticket<'_>,
        target: Target,
        name: &str,
        access: Access,
        args: &[Value],
        value: Option<&Value>,
    ) -> Result<Value, AutomationError> {
        let disp = self.target(target)?;
        let mut budget = Budget::new();
        let table = &self.table;
        let resolve = |handle| table.get(handle).cloned();
        let mut built = Vec::with_capacity(args.len());
        for (index, arg) in args.iter().enumerate() {
            built.push(variant::to_variant(
                arg,
                &mut budget,
                &resolve,
                &format!("{name} argument {index}"),
            )?);
        }
        let value = value
            .map(|v| variant::to_variant(v, &mut budget, &resolve, &format!("{name} value")))
            .transpose()?;
        let sent = args.len().saturating_add(usize::from(value.is_some()));
        let outcome = invoke::dispid(&disp, name, access, sent)
            .and_then(|id| invoke::invoke(&disp, id, name, access, built, value));
        // A dead proxy can answer `E_NOINTERFACE`, and a live server can raise a server-gone code
        // as an exception's `scode`: probe the object before treating either as gone.
        let outcome = confirm_gone(Asked { object: &disp, target }, name, outcome);
        drop(disp);
        // On a handle, the handle itself reported its object gone.
        let result = self.watch(target, handle_of(target), outcome)?;
        let raw = variant::from_variant(
            result.get(),
            &mut Budget::new(),
            &format!("the result of {name}"),
        );
        drop(result);
        // A disconnect can show up while converting (an `IUnknown` asked for `IDispatch`). Then
        // the object that went away is one the call returned, which has no handle yet: on a
        // handle target the target answered, so it stays live.
        let raw = self.watch(target, None, raw)?;
        // Check the room before claiming: a result that does not fit is released here, while the
        // caller still waits with its timeout (a `Release` may stall in the server).
        let objects = variant::object_count(&raw);
        if objects > self.table.free() {
            drop(raw);
            return Err(AutomationError::HandleTableFull { limit: self.table.limit() });
        }
        if !ticket.claim() {
            // Nobody waits for this result: drop it here, objects included.
            drop(raw);
            return Err(AutomationError::WorkerGone);
        }
        // Fits (checked above), so this only moves objects into the table: no COM call.
        variant::into_value(raw, &mut self.table)
    }

    fn run_job(&mut self, job: Job, state: &State) {
        let started = Instant::now();
        {
            let mut progress = state.lock();
            if job.cancelled.load(Ordering::Relaxed) {
                return;
            }
            progress.in_flight = Some(InFlight {
                seq: job.seq,
                member: job.member,
                started,
                abandoned: false,
                claimed: false,
            });
        }
        let ticket = Ticket { state, seq: job.seq };
        // Tells the message filter this request's retry budget and whether its caller left.
        let _scope = CallScope::enter(started, job.deadline, Arc::clone(&job.cancelled));
        (job.work)(self, &ticket);
    }
}

/// The worker thread's body.
fn run(
    rx: &Receiver<Job>,
    state: &Arc<State>,
    connector: Box<dyn Connector>,
    (session, max_handles): (u32, usize),
    ready: &SyncSender<Result<(), AutomationError>>,
) {
    // Declared first, so it is dropped last: every COM object below is released inside the
    // apartment.
    let _apartment = match ComApartment::enter() {
        Ok(apartment) => apartment,
        Err(source) => {
            let _ = ready.send(Err(AutomationError::WorkerStart {
                context: "CoInitializeEx".to_owned(),
                source: StartCause::Com(source),
            }));
            return;
        }
    };
    let mut msg = MSG::default();
    // SAFETY: `msg` is a live local. With `PM_NOREMOVE` this only makes sure the thread has its
    // message queue before any caller can wake it.
    let _ = unsafe { PeekMessageW(&raw mut msg, None, 0, 0, PM_NOREMOVE) };
    // The busy-retry filter (`filter.rs`): registered once the apartment exists and before the
    // first call; declared after `_apartment`, so it is revoked (the previous filter restored)
    // before the apartment is left, on every exit path, unwinding included.
    let _filter = match FilterRegistration::register(&MessageFilter::create()) {
        Ok(registration) => registration,
        Err(source) => {
            let _ = ready.send(Err(AutomationError::WorkerStart {
                context: "CoRegisterMessageFilter".to_owned(),
                source: StartCause::Com(source),
            }));
            return;
        }
    };
    let table = HandleTable::new(session, max_handles);
    let mut worker = Worker { connector, root: None, table, state: Arc::clone(state) };
    if ready.send(Ok(())).is_err() {
        return;
    }
    loop {
        pump();
        match rx.try_recv() {
            Ok(job) => worker.run_job(job, state),
            Err(TryRecvError::Disconnected) => break,
            Err(TryRecvError::Empty) => wait(&state.wake),
        }
    }
    // The last session handle is gone: release every object, children first, then the root.
    worker.table.clear();
    worker.root = None;
    drop(worker);
}

/// Dispatches the window messages waiting for this thread.
fn pump() {
    let mut msg = MSG::default();
    for _ in 0..MAX_MESSAGES_PER_PUMP {
        // SAFETY: `msg` is a live local the call fills; no window filter, any message.
        let got = unsafe { PeekMessageW(&raw mut msg, None, 0, 0, PM_REMOVE) };
        if !got.as_bool() {
            break;
        }
        // SAFETY: `msg` was just filled by `PeekMessageW`; these are the standard message-loop
        // calls and only read it.
        unsafe {
            let _ = TranslateMessage(&raw const msg);
            DispatchMessageW(&raw const msg);
        }
    }
}

/// Sleeps until a request is queued or a message arrives (see the module docs).
fn wait(wake: &WakeEvent) {
    let handles = [wake.0];
    // SAFETY: `handles` holds one live event handle that outlives the call.
    let result = unsafe {
        MsgWaitForMultipleObjectsEx(Some(&handles), INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
    };
    if result == WAIT_FAILED {
        // Cannot happen with a live handle; avoid spinning if it ever does.
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// What all clones of a [`Session`] share; dropping it stops the worker.
struct Shared {
    session: u32,
    tx: Option<SyncSender<Job>>,
    state: Arc<State>,
    queue_capacity: usize,
    done: Mutex<Option<Receiver<()>>>,
    thread: Mutex<Option<JoinHandle<()>>>,
    shutdown_timeout: Duration,
}

impl Drop for Shared {
    fn drop(&mut self) {
        // No sender left: the worker sees the queue disconnected once it is empty, releases every
        // object and leaves the apartment.
        drop(self.tx.take());
        self.state.wake.set();
        let stuck = self.state.lock().in_flight.as_ref().is_some_and(|f| f.abandoned);
        let done = self.done.get_mut().unwrap_or_else(PoisonError::into_inner).take();
        let thread = self.thread.get_mut().unwrap_or_else(PoisonError::into_inner).take();
        if stuck {
            // The worker finishes, releases and exits on its own once the server answers.
            return;
        }
        if let Some(done) = done {
            match done.recv_timeout(self.shutdown_timeout) {
                Ok(()) | Err(RecvTimeoutError::Disconnected) => {
                    if let Some(thread) = thread {
                        let _ = thread.join();
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

/// A connection to one automation server through a dedicated STA worker thread.
///
/// Cheap to clone and `Send + Sync`: every clone feeds the same worker, which owns every COM object
/// and makes every COM call. Only plain values ([`Value`], [`Handle`]) cross threads. Dropping the
/// last clone stops the worker, which releases every object and leaves its apartment. See the
/// module docs for the timeout, busy and queueing rules.
#[derive(Clone)]
pub struct Session {
    shared: Arc<Shared>,
    timeout: Duration,
}

impl std::fmt::Debug for Session {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session")
            .field("session", &self.shared.session)
            .field("timeout", &self.timeout)
            .finish()
    }
}

impl Session {
    /// Starts a worker whose root object comes from `connector`. Nothing is attached until the
    /// first request that needs the root ([`Session::attach`] forces it).
    ///
    /// # Errors
    ///
    /// [`AutomationError::WorkerStart`] when the thread, its event or its apartment cannot be
    /// created.
    pub fn start(
        connector: impl Connector,
        options: SessionOptions,
    ) -> Result<Self, AutomationError> {
        let session = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
        let wake = WakeEvent::new().map_err(|source| AutomationError::WorkerStart {
            context: "CreateEventW".to_owned(),
            source: StartCause::Com(source),
        })?;
        let state = Arc::new(State {
            wake,
            progress: Mutex::new(Progress::default()),
            window: Mutex::new(MainWindow::NotAttached),
        });
        let capacity = options.queue_capacity.clamp(1, MAX_QUEUE_CAPACITY);
        let (tx, rx) = mpsc::sync_channel::<Job>(capacity);
        let (ready_tx, ready_rx) = mpsc::sync_channel(1);
        let (done_tx, done_rx) = mpsc::sync_channel::<()>(1);
        let worker_state = Arc::clone(&state);
        let limits = (session, options.max_handles);
        let connector: Box<dyn Connector> = Box::new(connector);
        let thread = std::thread::Builder::new()
            .name(format!("se-com-sta-{session}"))
            .spawn(move || {
                let _exit = ExitGuard(Arc::clone(&worker_state));
                run(&rx, &worker_state, connector, limits, &ready_tx);
                drop(rx);
                let _ = done_tx.send(());
            })
            .map_err(|e| AutomationError::WorkerStart {
                context: "spawning the thread".to_owned(),
                source: StartCause::Spawn(e),
            })?;
        match ready_rx.recv() {
            Ok(Ok(())) => {}
            Ok(Err(e)) => return Err(e),
            Err(_) => return Err(AutomationError::WorkerGone),
        }
        Ok(Self {
            shared: Arc::new(Shared {
                session,
                tx: Some(tx),
                state,
                queue_capacity: capacity,
                done: Mutex::new(Some(done_rx)),
                thread: Mutex::new(Some(thread)),
                shutdown_timeout: options.shutdown_timeout,
            }),
            timeout: options.call_timeout,
        })
    }

    /// A session attached to the running Solid Edge (`SolidEdge.Application`), never launching it.
    ///
    /// # Errors
    ///
    /// As [`Session::start`]. Whether Solid Edge runs is found out by the first request.
    pub fn solid_edge(options: SessionOptions) -> Result<Self, AutomationError> {
        Self::start(ActiveObject::solid_edge(), options)
    }

    /// A clone of this session whose requests use `timeout`.
    #[must_use]
    pub fn with_timeout(&self, timeout: Duration) -> Self {
        Self { shared: Arc::clone(&self.shared), timeout }
    }

    /// The timeout this clone's requests use.
    #[must_use]
    pub fn timeout(&self) -> Duration {
        self.timeout
    }

    /// Runs `work` on the worker thread and waits for its result up to the timeout.
    pub(crate) fn submit<R, F>(&self, member: &str, work: F) -> Result<R, AutomationError>
    where
        R: Send + 'static,
        F: FnOnce(&mut Worker, &Ticket<'_>) -> Result<R, AutomationError> + Send + 'static,
    {
        let tx = self.shared.tx.as_ref().ok_or(AutomationError::WorkerGone)?;
        let state = &self.shared.state;
        let seq = {
            let mut progress = state.lock();
            if progress.dead {
                return Err(AutomationError::WorkerGone);
            }
            if let Some(f) = progress.in_flight.as_ref().filter(|f| f.abandoned) {
                return Err(AutomationError::Busy {
                    member: f.member.clone(),
                    running_for: f.started.elapsed(),
                });
            }
            progress.next_seq = progress.next_seq.wrapping_add(1);
            progress.next_seq
        };
        // The retry budget ends a margin before this caller stops waiting, so a busy server is
        // reported to it as `ServerBusy` rather than a `Timeout`; it is never added to the timeout.
        let deadline = RetryPolicy::retry_deadline(Instant::now(), self.timeout);
        let (reply_tx, reply_rx) = mpsc::sync_channel::<Result<R, AutomationError>>(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_state = Arc::clone(state);
        let job = Job {
            seq,
            member: member.to_owned(),
            cancelled: Arc::clone(&cancelled),
            deadline,
            work: Box::new(move |worker, ticket| {
                let result = work(worker, ticket);
                let mut progress = worker_state.lock();
                let abandoned =
                    progress.in_flight.as_ref().is_some_and(|f| f.seq == seq && f.abandoned);
                if !abandoned {
                    // Capacity 1 and one send: never blocks. A caller that is gone is fine.
                    let _ = reply_tx.send(result);
                }
                // An abandoned result (objects included) is dropped here, on the worker thread.
                progress.in_flight = None;
            }),
        };
        match tx.try_send(job) {
            Ok(()) => {}
            Err(TrySendError::Full(_)) => {
                return Err(AutomationError::QueueFull { capacity: self.shared.queue_capacity });
            }
            Err(TrySendError::Disconnected(_)) => return Err(AutomationError::WorkerGone),
        }
        state.wake.set();
        match reply_rx.recv_timeout(self.timeout) {
            Ok(result) => result,
            Err(RecvTimeoutError::Disconnected) => Err(AutomationError::WorkerGone),
            Err(RecvTimeoutError::Timeout) => {
                let mut progress = state.lock();
                match progress.in_flight.as_mut() {
                    Some(f) if f.seq == seq && f.claimed => {
                        // The result is being handed over right now; take it.
                        drop(progress);
                        reply_rx.recv().unwrap_or(Err(AutomationError::WorkerGone))
                    }
                    Some(f) if f.seq == seq => {
                        f.abandoned = true;
                        // Stops the message filter retrying for nobody.
                        cancelled.store(true, Ordering::Relaxed);
                        Err(AutomationError::Timeout {
                            member: member.to_owned(),
                            waited: self.timeout,
                        })
                    }
                    _ => {
                        // Either finished just now (the reply is in the channel, sent under this
                        // lock) or not started (cancel it so it never runs).
                        if let Ok(result) = reply_rx.try_recv() {
                            return result;
                        }
                        cancelled.store(true, Ordering::Relaxed);
                        Err(AutomationError::Timeout {
                            member: member.to_owned(),
                            waited: self.timeout,
                        })
                    }
                }
            }
        }
    }

    fn checked(name: &str, args: &[Value]) -> Result<(), AutomationError> {
        invoke::validate_name(name)?;
        if args.len() > MAX_ARGUMENTS {
            return Err(AutomationError::TooManyArguments {
                given: args.len(),
                limit: MAX_ARGUMENTS,
            });
        }
        Ok(())
    }

    fn member(
        &self,
        target: Target,
        name: &str,
        access: Access,
        args: &[Value],
        value: Option<Value>,
    ) -> Result<Value, AutomationError> {
        Self::checked(name, args)?;
        let args = args.to_vec();
        let owned = name.to_owned();
        self.submit(name, move |worker, ticket| {
            worker.member(ticket, target, &owned, access, &args, value.as_ref())
        })
    }

    /// Reads property `name` of `target` (`DISPATCH_PROPERTYGET`), with positional `args` for an
    /// indexed property.
    ///
    /// # Errors
    ///
    /// Any [`AutomationError`]; see the module docs for how COM failures map.
    pub fn get(
        &self,
        target: Target,
        name: &str,
        args: &[Value],
    ) -> Result<Value, AutomationError> {
        self.member(target, name, Access::Get, args, None)
    }

    /// Calls method `name` of `target` (`DISPATCH_METHOD`) with positional `args`; a method with
    /// no result returns [`Value::Empty`].
    ///
    /// # Errors
    ///
    /// Any [`AutomationError`]; see the module docs for how COM failures map.
    pub fn call(
        &self,
        target: Target,
        name: &str,
        args: &[Value],
    ) -> Result<Value, AutomationError> {
        self.member(target, name, Access::Call, args, None)
    }

    /// Sets property `name` of `target` to `value` (`DISPATCH_PROPERTYPUT`, the value passed as
    /// the named argument `DISPID_PROPERTYPUT`), with positional `args` for an indexed property.
    ///
    /// # Errors
    ///
    /// [`AutomationError::ObjectPutRefused`] when `value` is an array holding objects; otherwise
    /// any [`AutomationError`]. A single object is passed, also as `DISPATCH_PROPERTYPUT`: Solid
    /// Edge takes its object properties that way and refuses `DISPATCH_PROPERTYPUTREF`.
    pub fn put(
        &self,
        target: Target,
        name: &str,
        args: &[Value],
        value: Value,
    ) -> Result<(), AutomationError> {
        Self::checked(name, args)?;
        if args.len() >= MAX_ARGUMENTS {
            return Err(AutomationError::TooManyArguments {
                given: args.len().saturating_add(1),
                limit: MAX_ARGUMENTS,
            });
        }
        if value.holds_object() && !matches!(value, Value::Object(_)) {
            return Err(AutomationError::ObjectPutRefused { member: name.to_owned() });
        }
        self.member(target, name, Access::Put, args, Some(value)).map(|_| ())
    }

    /// Releases the object behind `handle`; the handle is stale from then on.
    ///
    /// # Errors
    ///
    /// [`AutomationError::StaleHandle`] when it was not live; the worker errors otherwise.
    pub fn release(&self, handle: Handle) -> Result<(), AutomationError> {
        self.submit("release", move |worker, _| worker.table.remove(handle).map(drop))
    }

    /// Releases every object handle (the root stays attached) and returns how many there were.
    ///
    /// # Errors
    ///
    /// Only the worker errors ([`AutomationError::Timeout`], [`AutomationError::Busy`], ...).
    pub fn release_all(&self) -> Result<usize, AutomationError> {
        self.submit("release_all", |worker, _| Ok(worker.table.clear()))
    }

    /// The type name `target` reports through its type information (`IDispatch::GetTypeInfo`),
    /// or `None` when it offers none.
    ///
    /// # Errors
    ///
    /// [`AutomationError::StaleHandle`], [`AutomationError::Disconnected`],
    /// [`AutomationError::ObjectGone`] on a handle whose object went away, the worker errors, or
    /// [`AutomationError::Com`] when the type information fails.
    pub fn type_name(&self, target: Target) -> Result<Option<String>, AutomationError> {
        self.submit("type_name", move |worker, _| {
            let disp = worker.target(target)?;
            let name = invoke::type_name(&disp);
            // The same candidate rule as a member call.
            let asked = Asked { object: &disp, target };
            let name = confirm_gone(asked, invoke::TYPE_INFORMATION, name);
            drop(disp);
            worker.watch(target, handle_of(target), name)
        })
    }

    /// Attaches now when not attached, and returns the state.
    ///
    /// # Errors
    ///
    /// Whatever the connector reports, typically [`AutomationError::NotRunning`].
    pub fn attach(&self) -> Result<Status, AutomationError> {
        self.submit("attach", |worker, _| {
            worker.root()?;
            Ok(worker.status())
        })
    }

    /// The state, without attaching.
    ///
    /// # Errors
    ///
    /// Only the worker errors.
    pub fn status(&self) -> Result<Status, AutomationError> {
        self.submit("status", |worker, _| Ok(worker.status()))
    }

    /// Whether the server's main window is waiting on a modal dialog, disabled, not responding,
    /// or free. Never waits for the worker: it probes, on the calling thread, the window the
    /// worker read from the root's `hWnd` property at the last attach, so it answers while a call
    /// is stuck, for example after [`AutomationError::Timeout`], [`AutomationError::Busy`] or
    /// [`AutomationError::ServerBusy`]. It only reads window-manager state and sends no window a
    /// message. Before an attach, after a disconnect, or when the root has no usable `hWnd`, the
    /// answer is [`DialogState::Unknown`].
    #[must_use]
    pub fn dialog_state(&self) -> DialogState {
        self.shared.state.window().dialog_state()
    }
}
