// SPDX-License-Identifier: MIT OR Apache-2.0
//! One object gone while the server lives (issue #39), with real proxies: dictionaries on other
//! sessions reached through the global interface table and cut off with `CoDisconnectObject`.
//! A call on a cut-off proxy answers a server-gone code or, at times, `E_NOINTERFACE`, so these
//! tests assert the outcome, never which code came back. A child module of `tests.rs`, like
//! `object_gone_tests.rs`, so it shares that file's helpers.

use super::*;

/// Registers `object` in the global interface table as `IDispatch`.
fn share(object: &IDispatch) -> Result<u32, AutomationError> {
    // SAFETY: `object` is a live `IDispatch` on the calling thread, its own apartment, so the IID
    // matches and the table can marshal it; the table takes a reference of its own.
    unsafe { global_table().RegisterInterfaceInGlobal(object, &IDispatch::IID) }.map_err(git_error)
}

/// Adds the object `make` gives, on `far`'s worker, to `far`'s root dictionary under `key`, and
/// shares it in the global interface table; returns the cookie.
fn far_add(
    far: &Session,
    key: &str,
    make: impl FnOnce() -> Result<IDispatch, AutomationError> + Send + 'static,
) -> u32 {
    let key = key.to_owned();
    far.submit("add", move |worker, _| {
        let root = worker.target(Target::Root)?;
        let object = make()?;
        let cookie = share(&object)?;
        let args = vec![owned(plain_variant(&s(&key))), owned(object_variant(object))];
        let id = invoke::dispid(&root, "Add", Access::Call, 2)?;
        invoke::invoke(&root, id, "Add", Access::Call, args, None)?;
        Ok(cookie)
    })
    .unwrap()
}

/// Cuts every proxy to the object shared under `cookie` off; runs on `owner`, the session whose
/// worker is the object's apartment.
fn cut_off(owner: &Session, cookie: u32) {
    owner
        .submit("cut off", move |_, _| {
            // On its own apartment the table hands out the object itself, not a proxy.
            let object = proxy(cookie)?;
            // SAFETY: `object` is a live interface held for the call, on the object's own
            // apartment thread, where `CoDisconnectObject` must run; the call takes no reference.
            unsafe { CoDisconnectObject(&object, None) }.map_err(git_error)
        })
        .unwrap();
}

/// Revokes `cookies` from the global interface table, on `owner`'s worker.
fn revoke_all(owner: &Session, cookies: Vec<u32>) {
    owner
        .submit("revoke", move |_, _| {
            for cookie in cookies {
                // SAFETY: each cookie is an entry this test registered and revokes once, here;
                // the table releases its own reference.
                unsafe { global_table().RevokeInterfaceFromGlobal(cookie) }.map_err(git_error)?;
            }
            Ok(())
        })
        .unwrap();
}

/// A far session's root dictionary holds two more dictionaries; the near session reaches all
/// three through proxies. Cutting one child off while the root stays: `ObjectGone`, that handle
/// stale, the other works, same epoch, one handle fewer. Cutting the root and the other child
/// off too: a full disconnect, and the next attach starts a new epoch. A call on a cut-off proxy
/// answers a server-gone code or, at times, `E_NOINTERFACE`, so the assertions are on the
/// outcome, not on the code.
#[test]
fn cutting_one_object_off_is_object_gone_and_cutting_the_root_off_disconnects() {
    let far = dictionary();
    let root_cookie = share_root(&far);
    let b_cookie = far_add(&far, "b", || create("Scripting.Dictionary"));
    let c_cookie = far_add(&far, "c", || create("Scripting.Dictionary"));
    let connects = Arc::new(AtomicUsize::new(0));
    let seen = Arc::clone(&connects);
    // The first attach gets the proxy; later ones a fresh in-process dictionary.
    let connector = move || {
        if seen.fetch_add(1, Ordering::SeqCst) == 0 {
            proxy(root_cookie)
        } else {
            create("Scripting.Dictionary")
        }
    };
    let near = Session::start(connector, options()).unwrap();
    let before = near.attach().unwrap();
    let b = handle(near.get(Target::Root, "Item", &[s("b")]).unwrap());
    let c = handle(near.get(Target::Root, "Item", &[s("c")]).unwrap());
    near.call(b.into(), "Add", &[s("k"), Value::Int(1)]).unwrap();
    assert_eq!(near.get(b.into(), "Count", &[]).unwrap(), Value::Int(1));
    assert_eq!(near.get(c.into(), "Count", &[]).unwrap(), Value::Int(0));
    assert_eq!(near.status().unwrap().live_handles, 2);

    cut_off(&far, b_cookie);
    let err = near.get(b.into(), "Count", &[]).unwrap_err();
    assert!(
        matches!(&err, AutomationError::ObjectGone { member, .. } if member == "Count"),
        "{err:?}"
    );
    assert!(matches!(near.get(b.into(), "Count", &[]), Err(AutomationError::StaleHandle { .. })));
    assert_eq!(near.get(c.into(), "Count", &[]).unwrap(), Value::Int(0));
    assert_eq!(near.get(Target::Root, "Count", &[]).unwrap(), Value::Int(2));
    let after = near.status().unwrap();
    assert!(after.connected);
    assert_eq!((after.epoch, after.live_handles), (before.epoch, 1));
    assert_eq!(connects.load(Ordering::SeqCst), 1, "no reattach");

    cut_off(&far, root_cookie);
    cut_off(&far, c_cookie);
    let err = near.get(c.into(), "Count", &[]).unwrap_err();
    assert!(matches!(err, AutomationError::Disconnected { .. }), "{err:?}");
    let gone = near.status().unwrap();
    assert!(!gone.connected);
    assert_eq!(gone.live_handles, 0);
    assert!(matches!(near.get(c.into(), "Count", &[]), Err(AutomationError::StaleHandle { .. })));
    let again = near.attach().unwrap();
    assert!(again.connected);
    assert_ne!(again.epoch, before.epoch);
    assert_eq!(again.live_handles, 0);
    assert_eq!(connects.load(Ordering::SeqCst), 2);
    drop(near);
    revoke_all(&far, vec![root_cookie, b_cookie, c_cookie]);
}

/// The root probe is a real round trip: a server that refuses calls counts it, and the worker's
/// filter retries it like any call, giving up as busy within the request's budget.
#[test]
fn the_root_probe_crosses_the_apartment() {
    let server = busy_server();
    let near = near(&server, Duration::from_secs(30));
    let probe = |near: &Session| {
        near.submit("probe", |worker, _| Ok(invoke::probe(&worker.target(Target::Root)?))).unwrap()
    };
    server.rejections.arm(1, LATER);
    assert_eq!(probe(&near), invoke::Liveness::Alive);
    assert_eq!(server.rejections.count(), 1, "refused once, retried, answered");
    // Refused for good: busy, not a `Timeout` (the `unwrap` in `probe` would fail on one).
    let short = near.with_timeout(Duration::from_millis(1500));
    server.rejections.arm(-1, LATER);
    assert_eq!(probe(&short), invoke::Liveness::Busy);
    assert!(server.rejections.count() >= 2, "{}", server.rejections.count());
    server.rejections.disarm();
    assert_eq!(probe(&near), invoke::Liveness::Alive);
}

/// On a cut-off root the probe says gone.
#[test]
fn the_root_probe_fails_on_a_disconnected_root() {
    let far = dictionary();
    let cookie = share_root(&far);
    let near = Session::start(move || proxy(cookie), options()).unwrap();
    near.attach().unwrap();
    let probe = |near: &Session| {
        near.submit("probe", |worker, _| Ok(invoke::probe(&worker.target(Target::Root)?))).unwrap()
    };
    assert_eq!(probe(&near), invoke::Liveness::Alive);
    cut_off(&far, cookie);
    assert_eq!(probe(&near), invoke::Liveness::Gone);
    drop(near);
    revoke(&far, cookie);
}

/// The probe runs inside the caller's request: a root that keeps refusing as busy makes the
/// probe give up inside the caller's short timeout (a `Timeout` would not be `ObjectGone`), and
/// the answer is `ObjectGone` (the server is there), keeping the other handles.
#[test]
fn a_root_that_stays_busy_during_the_probe_is_object_gone_inside_the_timeout() {
    let server = busy_server();
    // The child lives in another apartment than the root, so only the root refuses.
    let other = dictionary();
    let b_cookie = share_root(&other);
    let b_in_far = far_add(&server.far, "b", move || proxy(b_cookie));
    let c_cookie = far_add(&server.far, "c", || create("Scripting.Dictionary"));
    let near = near(&server, Duration::from_millis(1500));
    let before = near.status().unwrap();
    let b = handle(near.get(Target::Root, "Item", &[s("b")]).unwrap());
    let c = handle(near.get(Target::Root, "Item", &[s("c")]).unwrap());
    assert_eq!(near.get(b.into(), "Count", &[]).unwrap(), Value::Int(0));
    cut_off(&other, b_cookie);
    server.rejections.arm(-1, LATER);
    let err = near.get(b.into(), "Count", &[]).unwrap_err();
    let refused = server.rejections.count();
    server.rejections.disarm();
    assert!(
        matches!(&err, AutomationError::ObjectGone { member, .. } if member == "Count"),
        "{err:?}"
    );
    assert!(refused >= 1, "the probe reached the busy root");
    assert!(matches!(near.get(b.into(), "Count", &[]), Err(AutomationError::StaleHandle { .. })));
    let after = near.status().unwrap();
    assert!(after.connected);
    assert_eq!((after.epoch, after.live_handles), (before.epoch, 1));
    assert_eq!(near.get(c.into(), "Count", &[]).unwrap(), Value::Int(0));
    drop(near);
    revoke_all(&server.far, vec![b_in_far, c_cookie]);
    revoke(&other, b_cookie);
}
