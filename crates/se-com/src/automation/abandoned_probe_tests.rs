// SPDX-License-Identifier: MIT OR Apache-2.0
//! No probe for a caller that has timed out (issue #61): a call on a handle that outlives its
//! caller's timeout and then fails in a way that may mean "the object is gone" probes neither the
//! handle nor the root, and the worker answers the next request. The same failures with a caller
//! that still waits are probed, which `object_gone_tests.rs` covers. A child module of
//! `tests.rs`, like that file, so it shares its helpers and its `IDispatch` double.

use super::*;

/// How long the caller of the blocked call waits, as in the other timeout tests.
const CALLER_TIMEOUT: Duration = Duration::from_millis(200);

/// A session after one abandoned call on a handle.
struct Abandoned {
    session: Session,
    counters: Arc<Counters>,
    /// The handle the abandoned call was made on.
    called: Handle,
    /// Another handle of the same session.
    other: Handle,
    /// The state before the call.
    before: Status,
    /// The state the first request after the call reported.
    after: Status,
}

/// Calls `SlowVanish` on a child, lets the caller time out while the call runs, then lets the
/// call fail with `code` and waits for the worker to answer a request again. `root_answer` is
/// what a probe of the root would fail with (0 to answer); a probe of the child would say gone.
fn abandon_a_call_failing_with(code: HRESULT, root_answer: HRESULT) -> Abandoned {
    let counters = Arc::new(Counters::default());
    let (gate, entered, release) = gate();
    let session = probe_session(&counters, Some(gate), options());
    let before = session.attach().unwrap();
    let called = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let other = handle(session.get(Target::Root, "Child", &[]).unwrap());
    counters.vanish_code.store(code.0, Ordering::SeqCst);
    counters.child_answer.store(RPC_E_DISCONNECTED.0, Ordering::SeqCst);
    counters.root_answer.store(root_answer.0, Ordering::SeqCst);
    let short = session.with_timeout(CALLER_TIMEOUT);
    let caller = std::thread::spawn(move || short.call(called.into(), "SlowVanish", &[]));
    entered.recv_timeout(Duration::from_secs(10)).expect("the call never started");
    let err = caller.join().unwrap().unwrap_err();
    assert!(
        matches!(&err, AutomationError::Timeout { member, .. } if member == "SlowVanish"),
        "{err:?}"
    );
    assert!(matches!(session.status(), Err(AutomationError::Busy { .. })));
    // The call fails only now, when nobody waits for it.
    release.send(()).unwrap();
    let after = eventually(Duration::from_secs(10), || session.status().ok());
    Abandoned { session, counters, called, other, before, after }
}

/// A server-gone code from a handle whose caller timed out: the root is not probed. Only the
/// handle that reported its object gone is released, as after a busy probe, although a probe of
/// this root would have failed and dropped everything.
#[test]
fn an_abandoned_call_on_a_gone_handle_makes_no_root_probe() {
    let run = abandon_a_call_failing_with(RPC_E_DISCONNECTED, E_FAIL);
    let (session, counters) = (&run.session, &run.counters);
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 0, "no probe of the root");
    assert_eq!(counters.child_probes.load(Ordering::SeqCst), 0, "no probe of the handle");
    assert!(run.after.connected);
    assert_eq!((run.after.epoch, run.after.live_handles), (run.before.epoch, 1));
    assert_eq!(counters.live(), 2, "the root and the other child");
    assert!(matches!(
        session.get(run.called.into(), "Id", &[]),
        Err(AutomationError::StaleHandle { handle }) if handle == run.called
    ));
    assert!(session.get(run.other.into(), "Id", &[]).is_ok());
    assert!(session.get(Target::Root, "Id", &[]).is_ok());
    assert_eq!(counters.connects.load(Ordering::SeqCst), 1, "no reattach");
}

/// A gone candidate (`E_NOINTERFACE`) from a handle whose caller timed out: the handle is not
/// probed, so nothing is released, as after an inconclusive probe, although a probe of this
/// handle would have said gone.
#[test]
fn an_abandoned_gone_candidate_makes_no_probe_and_keeps_its_handle() {
    let run = abandon_a_call_failing_with(E_NOINTERFACE, HRESULT(0));
    let (session, counters) = (&run.session, &run.counters);
    assert_eq!(counters.child_probes.load(Ordering::SeqCst), 0, "no probe of the handle");
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 0, "no probe of the root");
    assert!(run.after.connected);
    assert_eq!((run.after.epoch, run.after.live_handles), (run.before.epoch, 2));
    assert_eq!(counters.live(), 3, "the root and both children");
    assert!(session.get(run.called.into(), "Id", &[]).is_ok());
    assert!(session.get(run.other.into(), "Id", &[]).is_ok());
    assert!(session.get(Target::Root, "Id", &[]).is_ok());
}
