// SPDX-License-Identifier: MIT OR Apache-2.0
//! One object gone while the server lives (issue #39): a server-gone `HRESULT`, or an
//! `E_NOINTERFACE` a probe of the handle confirmed, from a request on an object handle releases
//! only that handle while the root still answers ([`AutomationError::ObjectGone`]), and is a full
//! disconnect otherwise. An exception whose `scode` is a server-gone code stays an exception
//! unless a probe of the called object says it is gone. A child module of `tests.rs`, so it shares that file's helpers and its
//! `IDispatch` double; kept in its own file so that one does not grow.

use windows::Win32::Foundation::{CO_E_OBJNOTCONNECTED, RPC_E_SERVERCALL_RETRYLATER};

use super::*;

// ---------------------------------------------------------------------------------------------
// Server-gone codes, with the `IDispatch` double

/// A child that reports a server-gone `HRESULT` while the root still answers: only that handle
/// goes, with `ObjectGone`; the root, the other handles and the epoch stay. Every code of the
/// disconnect list takes this path.
#[test]
fn a_child_that_went_away_is_object_gone_and_the_rest_stays() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let before = session.attach().unwrap();
    let a = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let b = handle(session.get(Target::Root, "Child", &[]).unwrap());
    assert_eq!(counters.live(), 3);
    assert_eq!(session.status().unwrap().live_handles, 2);
    let err = session.call(a.into(), "Vanish", &[]).unwrap_err();
    assert!(
        matches!(&err, AutomationError::ObjectGone { member, hresult } if member == "Vanish" && *hresult == RPC_E_DISCONNECTED.0),
        "{err:?}"
    );
    assert_eq!(err.hresult(), Some(RPC_E_DISCONNECTED.0));
    assert!(!err.is_unresponsive());
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 1, "one probe of the root");
    assert_eq!(counters.live(), 2, "root and b; a was released");
    assert!(matches!(
        session.get(a.into(), "Id", &[]),
        Err(AutomationError::StaleHandle { handle }) if handle == a
    ));
    assert!(session.get(b.into(), "Id", &[]).is_ok());
    assert!(session.get(Target::Root, "Id", &[]).is_ok());
    let after = session.status().unwrap();
    assert!(after.connected);
    assert_eq!(after.epoch, before.epoch);
    assert_eq!(after.live_handles, 1);
    assert_eq!(counters.connects.load(Ordering::SeqCst), 1, "no reattach");
    // Every server-gone code of the list, on a fresh child each time.
    for hr in invoke::DISCONNECT_HRESULTS {
        counters.vanish_code.store(hr.0, Ordering::SeqCst);
        let child = handle(session.get(Target::Root, "Child", &[]).unwrap());
        let err = session.get(child.into(), "Vanish", &[]).unwrap_err();
        assert!(
            matches!(err, AutomationError::ObjectGone { hresult, .. } if hresult == hr.0),
            "{hr:?}: {err:?}"
        );
        assert!(session.get(child.into(), "Id", &[]).is_err());
    }
    assert_eq!(counters.live(), 2);
    assert_eq!(session.status().unwrap(), after);
}

/// The root probe fails with a server-gone code: a full disconnect, as before.
#[test]
fn a_child_gone_with_a_dead_root_disconnects_fully() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let before = session.attach().unwrap();
    let a = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let b = handle(session.get(Target::Root, "Child", &[]).unwrap());
    counters.root_answer.store(RPC_E_DISCONNECTED.0, Ordering::SeqCst);
    let err = session.call(a.into(), "Vanish", &[]).unwrap_err();
    assert!(
        matches!(&err, AutomationError::Disconnected { member, hresult } if member == "Vanish" && *hresult == RPC_E_DISCONNECTED.0),
        "{err:?}"
    );
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 1);
    assert_eq!(counters.live(), 0, "root and both children released");
    let status = session.status().unwrap();
    assert!(!status.connected);
    assert_eq!(status.live_handles, 0);
    for h in [a, b] {
        assert!(matches!(
            session.get(h.into(), "Id", &[]),
            Err(AutomationError::StaleHandle { .. })
        ));
    }
    counters.root_answer.store(0, Ordering::SeqCst);
    let again = session.attach().unwrap();
    assert!(again.connected);
    assert_ne!(again.epoch, before.epoch);
    assert_eq!(again.live_handles, 0);
    assert_eq!(counters.connects.load(Ordering::SeqCst), 2);
}

/// The root probe fails some other way: a full disconnect too, keeping the original error (the
/// child's member and `HRESULT`), not the probe's.
#[test]
fn a_root_probe_that_fails_otherwise_disconnects_with_the_original_cause() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let a = handle(session.get(Target::Root, "Child", &[]).unwrap());
    handle(session.get(Target::Root, "Child", &[]).unwrap());
    counters.root_answer.store(E_FAIL.0, Ordering::SeqCst);
    counters.vanish_code.store(CO_E_OBJNOTCONNECTED.0, Ordering::SeqCst);
    let err = session.call(a.into(), "Vanish", &[]).unwrap_err();
    assert!(
        matches!(&err, AutomationError::Disconnected { member, hresult } if member == "Vanish" && *hresult == CO_E_OBJNOTCONNECTED.0),
        "{err:?}"
    );
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 1);
    assert_eq!(counters.live(), 0);
    assert_eq!(session.status().unwrap().live_handles, 0);
    assert!(!session.status().unwrap().connected);
}

/// The root refuses the probe as busy: the server is there, so `ObjectGone`, and no live handle
/// is dropped.
#[test]
fn a_busy_root_probe_is_object_gone() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let before = session.attach().unwrap();
    let a = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let b = handle(session.get(Target::Root, "Child", &[]).unwrap());
    for (busy, gone) in [(RPC_E_CALL_REJECTED, a), (RPC_E_SERVERCALL_RETRYLATER, b)] {
        counters.root_answer.store(busy.0, Ordering::SeqCst);
        let err = session.call(gone.into(), "Vanish", &[]).unwrap_err();
        assert!(
            matches!(err, AutomationError::ObjectGone { hresult, .. } if hresult == RPC_E_DISCONNECTED.0),
            "{busy:?}: {err:?}"
        );
    }
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 2);
    assert_eq!(counters.live(), 1, "only the root");
    let after = session.status().unwrap();
    assert!(after.connected);
    assert_eq!((after.epoch, after.live_handles), (before.epoch, 0));
    counters.root_answer.store(0, Ordering::SeqCst);
    assert!(session.get(Target::Root, "Id", &[]).is_ok());
}

/// A server-gone code from a call on the root is a full disconnect without any probe.
#[test]
fn a_disconnect_on_the_root_makes_no_probe() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let before = session.attach().unwrap();
    handle(session.get(Target::Root, "Child", &[]).unwrap());
    let err = session.call(Target::Root, "Vanish", &[]).unwrap_err();
    assert!(matches!(err, AutomationError::Disconnected { .. }), "{err:?}");
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 0, "no probe");
    assert_eq!(counters.live(), 0);
    let status = session.status().unwrap();
    assert!(!status.connected);
    assert_eq!(status.live_handles, 0);
    // The same through type information: the root's own failure, no probe.
    counters.root_answer.store(RPC_E_DISCONNECTED.0, Ordering::SeqCst);
    session.attach().unwrap();
    let probes = counters.root_probes.load(Ordering::SeqCst);
    let err = session.type_name(Target::Root).unwrap_err();
    assert!(matches!(err, AutomationError::Disconnected { .. }), "{err:?}");
    // `type_name` itself asked once; nothing more.
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), probes.saturating_add(1));
    assert_ne!(session.status().unwrap().epoch, before.epoch);
    assert!(!session.status().unwrap().connected);
}

/// `type_name` on a child whose object went away follows the same rule.
#[test]
fn type_name_on_a_gone_child_is_object_gone() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let a = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let b = handle(session.get(Target::Root, "Child", &[]).unwrap());
    counters.child_answer.store(RPC_E_DISCONNECTED.0, Ordering::SeqCst);
    let err = session.type_name(a.into()).unwrap_err();
    assert!(
        matches!(&err, AutomationError::ObjectGone { member, .. } if member == invoke::TYPE_INFORMATION),
        "{err:?}"
    );
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 1);
    counters.child_answer.store(0, Ordering::SeqCst);
    assert_eq!(counters.live(), 2, "root and b");
    assert!(session.get(b.into(), "Id", &[]).is_ok());
    assert_eq!(session.status().unwrap().live_handles, 1);
}

/// A hook that, on each call, takes the next far session, cuts its root off and returns a bare
/// `IUnknown` proxy to it, so converting the result (asking for `IDispatch`) fails with a
/// server-gone code. Each far root can be cut off once only: the global interface table hands out
/// no proxy to an object already cut off.
fn cut_off_unknown(fars: Vec<(Session, u32)>) -> Hook {
    let fars = Mutex::new(fars);
    Arc::new(move || {
        let (far, cookie) = fars.lock().unwrap().remove(0);
        let mut raw = std::ptr::null_mut();
        // SAFETY: `cookie` names a live entry this test registered and `raw` is a writable local;
        // on success the table writes an AddRef'd `IUnknown` proxy into it, owned below.
        unsafe { global_table().GetInterfaceFromGlobal(cookie, &IUnknown::IID, &raw mut raw) }
            .unwrap();
        // SAFETY: the call above succeeded, so `raw` holds a non-null `IUnknown` whose reference
        // this code owns; `from_raw` takes that reference over and releases it once.
        let proxy = unsafe { IUnknown::from_raw(raw) };
        far.submit("disconnect", move |worker, _| {
            let root = worker.target(Target::Root)?;
            // SAFETY: `root` is a live interface held by this worker, which is the object's own
            // apartment, where `CoDisconnectObject` must run; the call takes no reference.
            unsafe { CoDisconnectObject(&root, None) }.map_err(git_error)?;
            // SAFETY: `cookie` is an entry this test registered and revokes once, here; the table
            // releases its own reference.
            unsafe { global_table().RevokeInterfaceFromGlobal(cookie) }.map_err(git_error)
        })
        .unwrap();
        let mut v = VARIANT::default();
        let header = header_mut(&mut v);
        header.vt = VT_UNKNOWN;
        header.Anonymous.punkVal = ManuallyDrop::new(Some(proxy));
        v
    })
}

/// A disconnect noticed while converting the result of a call on a handle: the root answers,
/// so `ObjectGone`; the object that went away never got a handle, and the target, which
/// answered the call, stays live. With a dead root it is a full disconnect.
#[test]
fn a_disconnect_during_conversion_on_a_handle_is_object_gone() {
    let fars: Vec<(Session, u32)> = (0..2)
        .map(|_| {
            let far = dictionary();
            let cookie = share_root_as(&far, IUnknown::IID);
            (far, cookie)
        })
        .collect();
    let counters = Arc::new(Counters::default());
    let hook = cut_off_unknown(fars);
    let session = probe_session_with(&counters, None, Some(hook), options());
    let before = session.attach().unwrap();
    let child = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let other = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let err = session.get(child.into(), "Hook", &[]).unwrap_err();
    assert!(
        matches!(&err, AutomationError::ObjectGone { member, hresult } if member == "the result of Hook" && invoke::is_disconnect(HRESULT(*hresult))),
        "{err:?}"
    );
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 1);
    assert_eq!(counters.live(), 3, "root and both children");
    assert!(session.get(child.into(), "Id", &[]).is_ok(), "the target stays live");
    assert!(session.get(other.into(), "Id", &[]).is_ok());
    let after = session.status().unwrap();
    assert!(after.connected);
    assert_eq!((after.epoch, after.live_handles), (before.epoch, 2));
    // With the root gone as well: a full disconnect.
    counters.root_answer.store(RPC_E_DISCONNECTED.0, Ordering::SeqCst);
    let err = session.get(child.into(), "Hook", &[]).unwrap_err();
    assert!(matches!(err, AutomationError::Disconnected { .. }), "{err:?}");
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 2);
    assert_eq!(counters.live(), 0);
    assert_eq!(session.status().unwrap().live_handles, 0);
}

// ---------------------------------------------------------------------------------------------
// `E_NOINTERFACE` on a handle: a candidate, confirmed by probing the handle

/// A request on a handle that the `E_NOINTERFACE` rule covers.
struct Ask {
    /// The member its errors name.
    member: &'static str,
    /// The child `GetTypeInfoCount` calls the request makes itself, before the worker's probe.
    own_calls: usize,
    /// Makes the request, with the child answering it `E_NOINTERFACE`.
    run: fn(&Session, &Counters, Handle) -> Result<(), AutomationError>,
}

fn ask_member(session: &Session, _: &Counters, child: Handle) -> Result<(), AutomationError> {
    session.get(child.into(), "NoInterface", &[]).map(drop)
}

fn ask_type_name(
    session: &Session,
    counters: &Counters,
    child: Handle,
) -> Result<(), AutomationError> {
    // Only `type_name`'s own call fails this way; the probe after it gets `child_answer`.
    counters.child_answer_once.store(E_NOINTERFACE.0, Ordering::SeqCst);
    session.type_name(child.into()).map(drop)
}

/// A member call and `type_name`.
const ASKS: [Ask; 2] = [
    Ask { member: "NoInterface", own_calls: 0, run: ask_member },
    Ask { member: invoke::TYPE_INFORMATION, own_calls: 1, run: ask_type_name },
];

/// `E_NOINTERFACE` from a child that answers its probe, refuses it as busy or fails it some
/// other way is that request's own answer: a plain `Com` error, no root probe, nothing released.
#[test]
fn e_nointerface_from_a_live_or_busy_handle_stays_a_com_error() {
    for ask in &ASKS {
        let counters = Arc::new(Counters::default());
        let session = probe_session(&counters, None, options());
        let before = session.attach().unwrap();
        let a = handle(session.get(Target::Root, "Child", &[]).unwrap());
        let answers = [0, RPC_E_SERVERCALL_RETRYLATER.0, RPC_E_CALL_REJECTED.0, E_FAIL.0];
        for answer in answers {
            counters.child_answer.store(answer, Ordering::SeqCst);
            let err = (ask.run)(&session, &counters, a).unwrap_err();
            assert!(
                matches!(&err, AutomationError::Com { hresult, .. } if *hresult == E_NOINTERFACE.0),
                "{}, {answer:#010X}: {err:?}",
                ask.member
            );
        }
        let probes = ask.own_calls.saturating_add(1).saturating_mul(answers.len());
        assert_eq!(counters.child_probes.load(Ordering::SeqCst), probes, "{}", ask.member);
        assert_eq!(counters.root_probes.load(Ordering::SeqCst), 0, "{}", ask.member);
        counters.child_answer.store(0, Ordering::SeqCst);
        assert!(session.get(a.into(), "Id", &[]).is_ok(), "{}: the handle stays live", ask.member);
        assert_eq!(counters.live(), 2);
        let after = session.status().unwrap();
        assert!(after.connected);
        assert_eq!((after.epoch, after.live_handles), (before.epoch, 1));
    }
}

/// `E_NOINTERFACE` from a child whose probe then fails with a server-gone code (or with
/// `E_NOINTERFACE` again), root alive: `ObjectGone` with the request's code, that handle
/// released, the rest kept.
#[test]
fn e_nointerface_from_a_dead_handle_with_a_live_root_is_object_gone() {
    for ask in &ASKS {
        let counters = Arc::new(Counters::default());
        let session = probe_session(&counters, None, options());
        let before = session.attach().unwrap();
        let keep = handle(session.get(Target::Root, "Child", &[]).unwrap());
        for answer in [RPC_E_DISCONNECTED, CO_E_OBJNOTCONNECTED, E_NOINTERFACE] {
            let gone = handle(session.get(Target::Root, "Child", &[]).unwrap());
            let roots = counters.root_probes.load(Ordering::SeqCst);
            counters.child_answer.store(answer.0, Ordering::SeqCst);
            let err = (ask.run)(&session, &counters, gone).unwrap_err();
            counters.child_answer.store(0, Ordering::SeqCst);
            assert!(
                matches!(&err, AutomationError::ObjectGone { member, hresult } if member == ask.member && *hresult == E_NOINTERFACE.0),
                "{}, {answer:?}: {err:?}",
                ask.member
            );
            assert_eq!(counters.root_probes.load(Ordering::SeqCst), roots.saturating_add(1));
            assert!(matches!(
                session.get(gone.into(), "Id", &[]),
                Err(AutomationError::StaleHandle { .. })
            ));
            assert!(session.get(keep.into(), "Id", &[]).is_ok());
            assert_eq!(counters.live(), 2, "root and keep");
        }
        let after = session.status().unwrap();
        assert!(after.connected);
        assert_eq!((after.epoch, after.live_handles), (before.epoch, 1));
    }
}

/// The same with the root gone too: a full disconnect.
#[test]
fn e_nointerface_from_a_dead_handle_with_a_dead_root_disconnects_fully() {
    for ask in &ASKS {
        let counters = Arc::new(Counters::default());
        let session = probe_session(&counters, None, options());
        let a = handle(session.get(Target::Root, "Child", &[]).unwrap());
        handle(session.get(Target::Root, "Child", &[]).unwrap());
        counters.child_answer.store(RPC_E_DISCONNECTED.0, Ordering::SeqCst);
        counters.root_answer.store(RPC_E_DISCONNECTED.0, Ordering::SeqCst);
        let err = (ask.run)(&session, &counters, a).unwrap_err();
        assert!(
            matches!(&err, AutomationError::Disconnected { member, hresult } if member == ask.member && *hresult == E_NOINTERFACE.0),
            "{}: {err:?}",
            ask.member
        );
        assert_eq!(counters.root_probes.load(Ordering::SeqCst), 1, "{}", ask.member);
        assert_eq!(counters.live(), 0, "{}", ask.member);
        let status = session.status().unwrap();
        assert!(!status.connected);
        assert_eq!(status.live_handles, 0);
    }
}

/// `E_NOINTERFACE` on the root, from a member call or from `type_name`, is a plain `Com` error:
/// no probe of any kind.
#[test]
fn e_nointerface_on_the_root_is_a_com_error_without_a_probe() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let before = session.attach().unwrap();
    handle(session.get(Target::Root, "Child", &[]).unwrap());
    let err = session.get(Target::Root, "NoInterface", &[]).unwrap_err();
    assert!(
        matches!(&err, AutomationError::Com { hresult, .. } if *hresult == E_NOINTERFACE.0),
        "{err:?}"
    );
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 0);
    counters.root_answer.store(E_NOINTERFACE.0, Ordering::SeqCst);
    let err = session.type_name(Target::Root).unwrap_err();
    counters.root_answer.store(0, Ordering::SeqCst);
    assert!(
        matches!(&err, AutomationError::Com { hresult, .. } if *hresult == E_NOINTERFACE.0),
        "{err:?}"
    );
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 1, "type_name's own call only");
    assert_eq!(counters.child_probes.load(Ordering::SeqCst), 0);
    assert_eq!(counters.live(), 2);
    let after = session.status().unwrap();
    assert!(after.connected);
    assert_eq!((after.epoch, after.live_handles), (before.epoch, 1));
}

/// The result conversion's `E_NOINTERFACE` (an `IUnknown` that is no `IDispatch`) on a handle is
/// `UnsupportedType`, as before: it is no candidate, so no probe runs and nothing is released.
#[test]
fn a_result_that_is_no_automation_object_is_not_a_gone_candidate() {
    let counters = Arc::new(Counters::default());
    let hook: Hook = Arc::new(|| {
        let plain: IUnknown = Rejector(Arc::new(Rejections::default())).into();
        let mut v = VARIANT::default();
        let header = header_mut(&mut v);
        header.vt = VT_UNKNOWN;
        header.Anonymous.punkVal = ManuallyDrop::new(Some(plain));
        v
    });
    let session = probe_session_with(&counters, None, Some(hook), options());
    let before = session.attach().unwrap();
    let a = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let err = session.get(a.into(), "Hook", &[]).unwrap_err();
    assert!(matches!(err, AutomationError::UnsupportedType { .. }), "{err:?}");
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 0);
    assert_eq!(counters.child_probes.load(Ordering::SeqCst), 0);
    assert!(session.get(a.into(), "Id", &[]).is_ok());
    let after = session.status().unwrap();
    assert!(after.connected);
    assert_eq!((after.epoch, after.live_handles), (before.epoch, 1));
}

// ---------------------------------------------------------------------------------------------
// An exception whose `scode` is a server-gone code: a candidate, confirmed by probing the object

/// The `scode`s a live Solid Edge 2026 raised as plain refusals from `Variables.Edit`,
/// `Variables.Add` and a put of a variable's `Formula`: a formula that would make a cycle, an
/// unknown name in a formula, a duplicate name, and a variable that refers to itself. The first
/// two are in the disconnect list.
const SOLID_EDGE_REFUSALS: [HRESULT; 4] = [
    HRESULT(0x8001_0007_u32 as i32),
    HRESULT(0x8001_0006_u32 as i32),
    HRESULT(0x8001_0005_u32 as i32),
    HRESULT(0x8001_0019_u32 as i32),
];

/// The double's answer to `GetTypeInfoCount` and its call count, for the root or the children.
fn type_info_of(counters: &Counters, target: Target) -> (&AtomicI32, &AtomicUsize) {
    match target {
        Target::Root => (&counters.root_answer, &counters.root_probes),
        Target::Object(_) => (&counters.child_answer, &counters.child_probes),
    }
}

/// Each refusal from the root or a child whose probe answers or refuses as busy is the plain
/// `Exception`, with its `scode` and description: same epoch, same handles, no reattach. Only the
/// server-gone codes make the worker probe the object that was called, once.
#[test]
fn a_server_gone_scode_in_an_exception_from_a_live_object_stays_an_exception() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    session.attach().unwrap();
    let child = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let before = session.status().unwrap();
    for target in [Target::Root, child.into()] {
        let (answer_slot, calls) = type_info_of(&counters, target);
        for answer in [0, RPC_E_SERVERCALL_RETRYLATER.0] {
            for scode in SOLID_EDGE_REFUSALS {
                answer_slot.store(answer, Ordering::SeqCst);
                counters.refuse_scode.store(scode.0, Ordering::SeqCst);
                let probed = calls.load(Ordering::SeqCst);
                let err = session.call(target, "Refuse", &[]).unwrap_err();
                answer_slot.store(0, Ordering::SeqCst);
                assert!(
                    matches!(&err, AutomationError::Exception { scode: got, description: Some(text), .. } if *got == scode.0 && text == "refused"),
                    "{target:?}, {answer:#010X}, {scode:?}: {err:?}"
                );
                let probes = usize::from(invoke::is_disconnect(scode));
                assert_eq!(
                    calls.load(Ordering::SeqCst),
                    probed.saturating_add(probes),
                    "{target:?}, {scode:?}"
                );
                assert_eq!(session.status().unwrap(), before, "{target:?}, {scode:?}");
                assert_eq!(counters.live(), 2, "root and child");
            }
        }
    }
    assert!(session.get(child.into(), "Id", &[]).is_ok());
    assert!(session.get(Target::Root, "Id", &[]).is_ok());
    assert_eq!(counters.connects.load(Ordering::SeqCst), 1, "no reattach");
}

/// `RPC_E_SERVER_DIED` in an exception from a child whose probe says gone, root alive:
/// `ObjectGone` with that code, that handle released, the rest kept.
#[test]
fn a_server_gone_scode_in_an_exception_from_a_gone_child_is_object_gone() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let before = session.attach().unwrap();
    let gone = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let keep = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let [died, ..] = SOLID_EDGE_REFUSALS;
    counters.refuse_scode.store(died.0, Ordering::SeqCst);
    counters.child_answer.store(RPC_E_DISCONNECTED.0, Ordering::SeqCst);
    let err = session.call(gone.into(), "Refuse", &[]).unwrap_err();
    counters.child_answer.store(0, Ordering::SeqCst);
    assert!(
        matches!(&err, AutomationError::ObjectGone { member, hresult } if member == "Refuse" && *hresult == died.0),
        "{err:?}"
    );
    assert_eq!(counters.child_probes.load(Ordering::SeqCst), 1, "one probe of the child");
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), 1, "then one of the root");
    assert!(matches!(
        session.get(gone.into(), "Id", &[]),
        Err(AutomationError::StaleHandle { .. })
    ));
    assert!(session.get(keep.into(), "Id", &[]).is_ok());
    assert_eq!(counters.live(), 2, "root and keep");
    let after = session.status().unwrap();
    assert!(after.connected);
    assert_eq!((after.epoch, after.live_handles), (before.epoch, 1));
}

/// The same with the root gone too, and on a root whose own probe says gone: a full disconnect
/// with the exception's code.
#[test]
fn a_server_gone_scode_in_an_exception_with_a_dead_root_disconnects_fully() {
    let [died, ..] = SOLID_EDGE_REFUSALS;
    for on_child in [true, false] {
        let counters = Arc::new(Counters::default());
        let session = probe_session(&counters, None, options());
        let child = handle(session.get(Target::Root, "Child", &[]).unwrap());
        let target = if on_child { Target::from(child) } else { Target::Root };
        counters.refuse_scode.store(died.0, Ordering::SeqCst);
        counters.child_answer.store(RPC_E_DISCONNECTED.0, Ordering::SeqCst);
        counters.root_answer.store(RPC_E_DISCONNECTED.0, Ordering::SeqCst);
        let err = session.call(target, "Refuse", &[]).unwrap_err();
        assert!(
            matches!(&err, AutomationError::Disconnected { member, hresult } if member == "Refuse" && *hresult == died.0),
            "{target:?}: {err:?}"
        );
        assert_eq!(counters.root_probes.load(Ordering::SeqCst), 1, "{target:?}");
        assert_eq!(counters.live(), 0, "{target:?}");
        let status = session.status().unwrap();
        assert!(!status.connected);
        assert_eq!(status.live_handles, 0);
    }
}
