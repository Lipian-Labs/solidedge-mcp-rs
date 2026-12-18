// SPDX-License-Identifier: MIT OR Apache-2.0
//! The worker's COM message filter: busy retry inside the calling request's own deadline.
//!
//! COM asks a thread's message filter (`IMessageFilter`, registered with
//! `CoRegisterMessageFilter`) three questions. The answers, and the Microsoft Learn sentences they
//! rest on:
//!
//! - `RetryRejectedCall`, when the server refused an outgoing call. For `SERVERCALL_RETRYLATER`
//!   the call is retried silently with a bounded back-off ("Applications should silently retry
//!   calls that have returned with SERVERCALL_RETRYLATER"; "the option to wait and retry is
//!   provided for special kinds of calling applications, such as background tasks executing
//!   macros or scripts, so that they can retry the calls in a nonintrusive way"). The busy dialog
//!   the same page suggests after about 30 seconds is never shown: the request's deadline takes
//!   its place, and then the filter returns -1 ("The call should be canceled. COM then returns
//!   RPC_E_CALL_REJECTED from the original method call"), which becomes
//!   [`AutomationError::ServerBusy`](super::AutomationError::ServerBusy). For
//!   `SERVERCALL_REJECTED` ("The object cannot handle the call due to an unforeseen problem, such
//!   as network unavailability", "or if it is in the process of terminating") the call is
//!   cancelled at once: the condition is not one that waiting fixes, and retrying would only spend
//!   the caller's budget.
//! - `MessagePending`, when a window message arrives while an outgoing call waits. The answer is
//!   always `PENDINGMSG_WAITDEFPROCESS` ("Wait and dispatch the message"; keyboard and mouse
//!   messages are not dispatched, `WM_PAINT`, task-switching and activation messages are), so
//!   COM keeps waiting and shows nothing. `PENDINGMSG_CANCELCALL` "should be returned only under
//!   extreme conditions" and "can create orphan transactions and lose resources", and
//!   `PENDINGMSG_WAITNOPROCESS` is documented as "Unused". A call that does not return is the
//!   caller's timeout's business, never the filter's.
//! - `HandleInComingCall`, when a call arrives in the worker's apartment. The answer is always
//!   `SERVERCALL_ISHANDLED` ("The application might be able to process the call"). The client
//!   exposes no object of its own, so the only calls that can arrive are COM's own (reference
//!   counting and interface queries on objects the worker passed out) and nested callbacks a
//!   server makes while serving the worker's outgoing call. Rejecting a nested callback would
//!   deadlock: the server would wait for the worker while the worker waits for the server.
//!   Handling costs nothing because nothing in the apartment can be re-entered unsafely.
//!
//! The deadline comes from the request the worker is running: the worker enters a [`CallScope`]
//! for each request, which tells the filter (through a thread-local, so the callback takes no
//! lock) when the request's retry budget ends and whether its caller has given up. The budget is
//! inside the caller's timeout, never added to it: retrying stops a margin before the caller's
//! own deadline ([`RetryPolicy::retry_deadline`]), so the caller receives `ServerBusy` rather
//! than a `Timeout`. A call made outside any request (the releases at shutdown or after a
//! disconnect) is not retried, which is COM's behaviour without a filter.

use std::cell::RefCell;
use std::ffi::c_void;
use std::marker::PhantomData;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use windows::Win32::Media::Audio::{IMessageFilter, IMessageFilter_Impl};
use windows::Win32::Media::HTASK;
use windows::Win32::System::Com::{
    INTERFACEINFO, PENDINGMSG_WAITDEFPROCESS, SERVERCALL_ISHANDLED, SERVERCALL_RETRYLATER,
};
use windows::core::{HRESULT, Interface, implement};

/// The shortest wait between two attempts of a rejected call. COM retries at once for any answer
/// below 100 ms, so this is also the floor that keeps the retry from spinning.
pub const RETRY_MIN_DELAY: Duration = Duration::from_millis(100);
/// The longest wait between two attempts of a rejected call.
pub const RETRY_MAX_DELAY: Duration = Duration::from_secs(1);
/// The most a request's retry budget stops short of its caller's timeout (a tenth of the timeout,
/// at most this), so the `ServerBusy` reply reaches the caller before it gives up.
pub const MAX_REPLY_MARGIN: Duration = Duration::from_secs(1);

/// `RetryRejectedCall`'s "cancel" answer, -1 as a `DWORD`.
const CANCEL: u32 = u32::MAX;
/// The largest wait `RetryRejectedCall` may answer without it reading as -1.
const MAX_WAIT_MS: u32 = 0xFFFF_FFFE;

/// What to do with a rejected call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Retry {
    /// Wait this long, then send the call again.
    After(Duration),
    /// Give up: the call fails with `RPC_E_CALL_REJECTED`.
    Cancel,
}

impl Retry {
    /// The value `RetryRejectedCall` returns for this decision.
    pub(crate) fn as_answer(self) -> u32 {
        match self {
            Self::Cancel => CANCEL,
            Self::After(delay) => {
                let ms = u32::try_from(delay.as_millis()).unwrap_or(MAX_WAIT_MS);
                // Never below 100 ms (COM would retry at once) and never -1.
                ms.clamp(100, MAX_WAIT_MS)
            }
        }
    }
}

/// The back-off of rejected calls: a pure function of the time the call has been rejected for,
/// the clock and the deadline, so it is tested without COM.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RetryPolicy {
    /// The shortest wait between attempts.
    pub(crate) min_delay: Duration,
    /// The longest wait between attempts.
    pub(crate) max_delay: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self { min_delay: RETRY_MIN_DELAY, max_delay: RETRY_MAX_DELAY }
    }
}

impl RetryPolicy {
    /// When retrying must stop for a request that started at `start` with `timeout`: the
    /// timeout less a margin of a tenth of it (at most [`MAX_REPLY_MARGIN`]), so the reply still
    /// reaches the caller. `None` when the instant is beyond what the clock can represent (the
    /// caller then waits as long as the call takes too).
    pub(crate) fn retry_deadline(start: Instant, timeout: Duration) -> Option<Instant> {
        let margin = timeout.checked_div(10).unwrap_or_default().min(MAX_REPLY_MARGIN);
        start.checked_add(timeout.saturating_sub(margin))
    }

    /// The decision for a call the server rejected. `retry_later` is whether it answered
    /// `SERVERCALL_RETRYLATER` (rather than `SERVERCALL_REJECTED`), `in_call` how long ago the
    /// call was first made (COM's `dwTickCount`), `now` the clock, `deadline` the end of the
    /// retry budget and `gone` whether the caller has given up.
    ///
    /// The wait grows with `in_call`, clamped to `min_delay..=max_delay`, so it doubles from
    /// `min_delay` up to `max_delay`; it never runs past the deadline, and when less than
    /// `min_delay` is left the call is cancelled.
    pub(crate) fn decide(
        &self,
        retry_later: bool,
        in_call: Duration,
        now: Instant,
        deadline: Option<Instant>,
        gone: bool,
    ) -> Retry {
        if gone || !retry_later {
            return Retry::Cancel;
        }
        let delay = in_call.max(self.min_delay).min(self.max_delay);
        let Some(deadline) = deadline else {
            return Retry::After(delay);
        };
        let left = deadline.saturating_duration_since(now);
        if left < self.min_delay {
            return Retry::Cancel;
        }
        Retry::After(delay.min(left))
    }
}

/// What the filter knows about the request the worker is running.
#[derive(Clone)]
struct CallContext {
    started: Instant,
    deadline: Option<Instant>,
    gone: Arc<AtomicBool>,
}

thread_local! {
    /// The running request of this thread, set by [`CallScope`]. A thread-local rather than
    /// shared state: the filter runs on the worker thread, inside the worker's own outgoing call,
    /// and must not take a lock a caller could hold.
    static CURRENT: RefCell<Option<CallContext>> = const { RefCell::new(None) };
}

fn current() -> Option<CallContext> {
    CURRENT.try_with(|cell| cell.try_borrow().ok().and_then(|c| c.clone())).ok().flatten()
}

fn replace(context: Option<CallContext>) -> Option<CallContext> {
    CURRENT
        .try_with(|cell| {
            cell.try_borrow_mut().ok().and_then(|mut c| std::mem::replace(&mut *c, context))
        })
        .ok()
        .flatten()
}

/// How long the running request has run; zero outside a request. Reported by `ServerBusy`.
pub(crate) fn waited() -> Duration {
    current().map_or(Duration::ZERO, |c| c.started.elapsed())
}

/// Whether the caller of the running request has given up (it timed out, so nobody waits for the
/// answer); `false` outside a request.
pub(crate) fn caller_gone() -> bool {
    current().is_some_and(|c| c.gone.load(Ordering::Relaxed))
}

/// Tells the filter, for as long as it lives, which request the worker thread runs: when it
/// started, when its retry budget ends and whether its caller has given up. Restores the
/// enclosing scope when dropped, so scopes nest. Not `Send`: it belongs to the thread.
pub(crate) struct CallScope {
    previous: Option<CallContext>,
    _not_send: PhantomData<*const ()>,
}

impl CallScope {
    /// Enters a request that started at `started`, may retry until `deadline`, and whose caller
    /// has given up once `gone` is set.
    pub(crate) fn enter(
        started: Instant,
        deadline: Option<Instant>,
        gone: Arc<AtomicBool>,
    ) -> Self {
        let previous = replace(Some(CallContext { started, deadline, gone }));
        Self { previous, _not_send: PhantomData }
    }

    /// Narrows the current request's retry budget to at most `limit` from now (for a read the
    /// request can do without, such as the main window at attach). Outside a request the budget
    /// is `limit` and nobody can give up.
    pub(crate) fn narrow(limit: Duration) -> Self {
        let now = Instant::now();
        let outer = current();
        let cap = now.checked_add(limit);
        let deadline = match (outer.as_ref().and_then(|c| c.deadline), cap) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let started = outer.as_ref().map_or(now, |c| c.started);
        let gone = outer.map_or_else(|| Arc::new(AtomicBool::new(false)), |c| c.gone);
        Self::enter(started, deadline, gone)
    }
}

impl Drop for CallScope {
    fn drop(&mut self) {
        replace(self.previous.take());
    }
}

/// The clock the filter reads; injected so tests can drive it.
pub(crate) type Clock = Box<dyn Fn() -> Instant + Send + Sync>;

/// The worker's `IMessageFilter`. See the module docs for its three answers.
#[implement(IMessageFilter)]
pub(crate) struct MessageFilter {
    policy: RetryPolicy,
    clock: Clock,
}

impl MessageFilter {
    /// A filter with the default policy and the real clock.
    pub(crate) fn create() -> IMessageFilter {
        Self::create_with(RetryPolicy::default(), Box::new(Instant::now))
    }

    /// A filter with `policy` and `clock`.
    pub(crate) fn create_with(policy: RetryPolicy, clock: Clock) -> IMessageFilter {
        Self { policy, clock }.into()
    }
}

impl IMessageFilter_Impl for MessageFilter_Impl {
    fn HandleInComingCall(&self, _: u32, _: HTASK, _: u32, _: *const INTERFACEINFO) -> u32 {
        SERVERCALL_ISHANDLED.0.cast_unsigned()
    }

    fn RetryRejectedCall(&self, _: HTASK, tick_count: u32, reject_type: u32) -> u32 {
        let Some(context) = current() else {
            return Retry::Cancel.as_answer();
        };
        let retry_later = reject_type == SERVERCALL_RETRYLATER.0.cast_unsigned();
        let gone = context.gone.load(Ordering::Relaxed);
        let in_call = Duration::from_millis(u64::from(tick_count));
        self.policy.decide(retry_later, in_call, (self.clock)(), context.deadline, gone).as_answer()
    }

    fn MessagePending(&self, _: HTASK, _: u32, _: u32) -> u32 {
        PENDINGMSG_WAITDEFPROCESS.0.cast_unsigned()
    }
}

windows::core::link!("ole32.dll" "system" fn CoRegisterMessageFilter(lpmessagefilter: *mut c_void, lplpmessagefilter: *mut *mut c_void) -> HRESULT);

/// Why registering the filter failed.
pub(crate) fn not_registered() -> windows::core::Error {
    // `CoRegisterMessageFilter` answers `S_FALSE` when it cannot register (in a multithreaded
    // apartment, for one); `E_FAIL` stands for that here.
    windows::core::Error::from(windows::Win32::Foundation::E_FAIL)
}

/// Keeps a message filter registered on this thread and, when dropped, puts back the filter that
/// was there before (possibly none), as `CoRegisterMessageFilter`'s documentation prescribes for
/// revoking. Not `Send`: registration is per thread.
pub(crate) struct FilterRegistration {
    previous: Option<IMessageFilter>,
    _not_send: PhantomData<*const ()>,
}

impl FilterRegistration {
    /// Registers `filter` on the calling thread, which must be in a single-threaded apartment.
    pub(crate) fn register(filter: &IMessageFilter) -> windows::core::Result<Self> {
        let mut previous: *mut c_void = std::ptr::null_mut();
        // SAFETY: `filter` is a live interface (COM AddRefs it); `previous` is a live local that
        // receives the earlier filter with a reference this code then owns, or stays null.
        let hr = unsafe { CoRegisterMessageFilter(filter.as_raw(), &raw mut previous) };
        let previous = if previous.is_null() {
            None
        } else {
            // SAFETY: a non-null out pointer is an AddRef'd `IMessageFilter`, owned from here on.
            Some(unsafe { IMessageFilter::from_raw(previous) })
        };
        if hr != windows::Win32::Foundation::S_OK {
            // Nothing was registered; `previous` (if any) is released as it drops.
            return Err(if hr.is_err() { hr.into() } else { not_registered() });
        }
        #[cfg(test)]
        registry::add();
        Ok(Self { previous, _not_send: PhantomData })
    }
}

impl Drop for FilterRegistration {
    fn drop(&mut self) {
        let previous = self.previous.take();
        let raw = previous.as_ref().map_or(std::ptr::null_mut(), Interface::as_raw);
        // SAFETY: `raw` is the earlier filter (kept alive by `previous` for the call; COM AddRefs
        // it) or null for none; no earlier filter is asked for. Runs on the registering thread,
        // as the guard is not `Send`.
        let _ = unsafe { CoRegisterMessageFilter(raw, std::ptr::null_mut()) };
        #[cfg(test)]
        registry::remove();
    }
}

/// Tests only: which threads hold a registration, so tests can see it revoked after the worker
/// thread has gone.
#[cfg(test)]
pub(crate) mod registry {
    use std::sync::Mutex;
    use std::thread::ThreadId;

    /// One entry per live registration, by thread.
    static HELD: Mutex<Vec<ThreadId>> = Mutex::new(Vec::new());

    pub(crate) fn add() {
        HELD.lock().unwrap().push(std::thread::current().id());
    }

    pub(crate) fn remove() {
        let mut held = HELD.lock().unwrap();
        let id = std::thread::current().id();
        if let Some(at) = held.iter().position(|t| *t == id) {
            held.swap_remove(at);
        }
    }

    /// How many registrations `thread` holds.
    pub(crate) fn count(thread: ThreadId) -> usize {
        HELD.lock().unwrap().iter().filter(|t| **t == thread).count()
    }
}

/// Tests only: the filter registered on this thread now (swapped out and straight back in).
#[cfg(test)]
pub(crate) fn current_filter() -> Option<IMessageFilter> {
    let mut previous: *mut c_void = std::ptr::null_mut();
    // SAFETY: registers no filter and receives the current one, owned below.
    unsafe { CoRegisterMessageFilter(std::ptr::null_mut(), &raw mut previous) }.unwrap();
    if previous.is_null() {
        return None;
    }
    // SAFETY: a non-null out pointer is an AddRef'd `IMessageFilter`.
    let filter = unsafe { IMessageFilter::from_raw(previous) };
    // SAFETY: puts it straight back; COM AddRefs it.
    unsafe { CoRegisterMessageFilter(filter.as_raw(), std::ptr::null_mut()) }.unwrap();
    Some(filter)
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use windows::Win32::System::Com::{
        CALLTYPE_ASYNC, CALLTYPE_NESTED, CALLTYPE_TOPLEVEL, CALLTYPE_TOPLEVEL_CALLPENDING,
        SERVERCALL_REJECTED,
    };

    use super::*;
    use crate::typelib::com::ComApartment;

    const MS: fn(u64) -> Duration = Duration::from_millis;

    #[test]
    fn the_wait_doubles_from_the_floor_to_the_cap() {
        let p = RetryPolicy::default();
        let now = Instant::now();
        let far = Some(now + Duration::from_secs(60));
        let wait = |tick| p.decide(true, MS(tick), now, far, false);
        assert_eq!(wait(0), Retry::After(MS(100)));
        assert_eq!(wait(100), Retry::After(MS(100)));
        // COM's tick count grows by each wait, so the waits run 100, 100, 200, 400, 800, 1000...
        assert_eq!(wait(200), Retry::After(MS(200)));
        assert_eq!(wait(400), Retry::After(MS(400)));
        assert_eq!(wait(800), Retry::After(MS(800)));
        assert_eq!(wait(1600), Retry::After(MS(1000)));
        assert_eq!(wait(u64::from(u32::MAX)), Retry::After(MS(1000)));
        // No deadline: the wait still grows and is capped.
        assert_eq!(p.decide(true, MS(5000), now, None, false), Retry::After(MS(1000)));
    }

    #[test]
    fn the_deadline_bounds_the_wait_then_cancels() {
        let p = RetryPolicy::default();
        let now = Instant::now();
        let at = |ms| Some(now + MS(ms));
        // 300 ms left: the 1 s wait is cut to what is left.
        assert_eq!(p.decide(true, MS(5000), now, at(300), false), Retry::After(MS(300)));
        // Exactly the floor left: one last attempt at the deadline.
        assert_eq!(p.decide(true, MS(0), now, at(100), false), Retry::After(MS(100)));
        // Less than the floor left, none left, or past it: cancel.
        assert_eq!(p.decide(true, MS(0), now, at(99), false), Retry::Cancel);
        assert_eq!(p.decide(true, MS(0), now, at(0), false), Retry::Cancel);
        assert_eq!(p.decide(true, MS(0), now + MS(50), at(0), false), Retry::Cancel);
    }

    #[test]
    fn rejected_and_abandoned_cancel_at_once() {
        let p = RetryPolicy::default();
        let now = Instant::now();
        let far = Some(now + Duration::from_secs(60));
        assert_eq!(p.decide(false, MS(0), now, far, false), Retry::Cancel);
        assert_eq!(p.decide(true, MS(0), now, far, true), Retry::Cancel);
        assert_eq!(p.decide(true, MS(0), now, None, true), Retry::Cancel);
    }

    #[test]
    fn the_retry_deadline_stays_inside_the_timeout() {
        let start = Instant::now();
        let deadline = |t| RetryPolicy::retry_deadline(start, t).unwrap() - start;
        assert_eq!(deadline(MS(1000)), MS(900));
        assert_eq!(deadline(MS(200)), MS(180));
        assert_eq!(deadline(Duration::from_secs(30)), Duration::from_secs(29));
        assert_eq!(deadline(Duration::from_secs(600)), Duration::from_secs(599));
        assert_eq!(deadline(Duration::ZERO), Duration::ZERO);
        assert_eq!(RetryPolicy::retry_deadline(start, Duration::MAX), None);
    }

    #[test]
    fn answers_are_never_minus_one_or_below_the_floor() {
        assert_eq!(Retry::Cancel.as_answer(), u32::MAX);
        assert_eq!(Retry::After(MS(0)).as_answer(), 100);
        assert_eq!(Retry::After(MS(250)).as_answer(), 250);
        assert_eq!(Retry::After(Duration::MAX).as_answer(), 0xFFFF_FFFE);
    }

    /// The test's hand on the filter's clock.
    struct Moved(Arc<Mutex<Instant>>);

    impl Moved {
        fn get(&self) -> Instant {
            *self.0.lock().unwrap()
        }

        fn set(&self, to: Instant) {
            *self.0.lock().unwrap() = to;
        }
    }

    /// A filter whose clock the test moves, and a scope whose deadline is that clock plus `left`.
    fn driven(left: Option<Duration>) -> (IMessageFilter, Moved, Arc<AtomicBool>, CallScope) {
        let base = Instant::now();
        let now = Moved(Arc::new(Mutex::new(base)));
        let clock = Arc::clone(&now.0);
        let filter = MessageFilter::create_with(
            RetryPolicy::default(),
            Box::new(move || *clock.lock().unwrap()),
        );
        let gone = Arc::new(AtomicBool::new(false));
        let scope =
            CallScope::enter(base, left.map(|l| base.checked_add(l).unwrap()), Arc::clone(&gone));
        (filter, now, gone, scope)
    }

    fn retry(filter: &IMessageFilter, tick: u32, kind: u32) -> u32 {
        // SAFETY: a direct call on a live in-process object; the task handle is not used.
        unsafe { filter.RetryRejectedCall(HTASK::default(), tick, kind) }
    }

    const LATER: u32 = SERVERCALL_RETRYLATER.0 as u32;

    #[test]
    fn the_filter_answers_through_its_three_methods() {
        let _apartment = ComApartment::enter().unwrap();
        let (filter, now, gone, scope) = driven(Some(MS(1000)));
        for kind in
            [CALLTYPE_TOPLEVEL, CALLTYPE_NESTED, CALLTYPE_ASYNC, CALLTYPE_TOPLEVEL_CALLPENDING]
        {
            // SAFETY: as in `retry`; a null interface info is what DDE calls pass.
            let answer =
                unsafe { filter.HandleInComingCall(kind.0 as u32, HTASK::default(), 0, None) };
            assert_eq!(answer, SERVERCALL_ISHANDLED.0 as u32, "{kind:?}");
        }
        for tick in [0, 2000, 60_000] {
            for kind in [0, 1] {
                // SAFETY: as in `retry`.
                let answer = unsafe { filter.MessagePending(HTASK::default(), tick, kind) };
                assert_eq!(answer, PENDINGMSG_WAITDEFPROCESS.0 as u32);
            }
        }
        assert_eq!(retry(&filter, 0, LATER), 100);
        assert_eq!(retry(&filter, 400, LATER), 400);
        assert_eq!(retry(&filter, 400, SERVERCALL_REJECTED.0 as u32), u32::MAX);
        // 750 ms later only 250 ms are left.
        now.set(now.get() + MS(750));
        assert_eq!(retry(&filter, 5000, LATER), 250);
        now.set(now.get() + MS(200));
        assert_eq!(retry(&filter, 5000, LATER), u32::MAX);
        // An abandoned caller stops the retries even with time left.
        now.set(now.get() - MS(900));
        assert_eq!(retry(&filter, 0, LATER), 100);
        gone.store(true, Ordering::Relaxed);
        assert_eq!(retry(&filter, 0, LATER), u32::MAX);
        drop(scope);
        // Outside any request: never retried.
        gone.store(false, Ordering::Relaxed);
        assert_eq!(retry(&filter, 0, LATER), u32::MAX);
    }

    #[test]
    fn scopes_nest_and_narrow() {
        let _apartment = ComApartment::enter().unwrap();
        let (filter, now, _gone, outer) = driven(Some(Duration::from_secs(10)));
        {
            // The narrowed cap is taken from the real clock, a moment after the driven clock's
            // base, so a little over 150 ms of budget are left.
            let _inner = CallScope::narrow(MS(150));
            let answer = retry(&filter, 5000, LATER);
            assert!((150..1000).contains(&answer), "{answer}");
            now.set(now.get() + Duration::from_secs(5));
            assert_eq!(retry(&filter, 5000, LATER), u32::MAX);
            now.set(now.get() - Duration::from_secs(5));
        }
        // Back in the outer scope: ten seconds of budget again.
        assert_eq!(retry(&filter, 5000, LATER), 1000);
        drop(outer);
        assert!(current().is_none());
        // Narrowing outside a request gives a bounded budget.
        let _alone = CallScope::narrow(MS(500));
        assert!(current().is_some_and(|c| c.deadline.is_some()));
    }

    #[test]
    fn registration_restores_the_previous_filter() {
        let _apartment = ComApartment::enter().unwrap();
        assert!(current_filter().is_none());
        let first = MessageFilter::create();
        let second = MessageFilter::create();
        let one = FilterRegistration::register(&first).unwrap();
        assert_eq!(current_filter().as_ref(), Some(&first));
        let two = FilterRegistration::register(&second).unwrap();
        assert_eq!(current_filter().as_ref(), Some(&second));
        drop(two);
        assert_eq!(current_filter().as_ref(), Some(&first));
        drop(one);
        assert!(current_filter().is_none());
    }

    #[test]
    fn registration_fails_in_a_multithreaded_apartment() {
        std::thread::spawn(|| {
            use windows::Win32::System::Com::{
                COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize,
            };
            // SAFETY: enters the MTA on this fresh thread, balanced below.
            unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok().unwrap();
            let result = FilterRegistration::register(&MessageFilter::create());
            assert!(result.is_err(), "the MTA cannot have a message filter");
            drop(result);
            // SAFETY: balances the call above on the same thread.
            unsafe { CoUninitialize() };
        })
        .join()
        .unwrap();
    }
}
