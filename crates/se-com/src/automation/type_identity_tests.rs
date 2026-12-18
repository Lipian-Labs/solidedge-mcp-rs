// SPDX-License-Identifier: MIT OR Apache-2.0
//! [`Session::type_identity`]: the type name and its library from type information, with the
//! same rules as `type_name`. A child module of `tests.rs`, so it shares its helpers and its
//! `IDispatch` double.

use super::*;

/// The library of the Microsoft Scripting Runtime, as its type library names itself.
const SCRIPTING_LIBRARY: &str = "Scripting";

#[test]
fn file_system_object_reports_its_type_and_library() {
    let fso = Session::start(|| create("Scripting.FileSystemObject"), options()).unwrap();
    let root = fso.type_identity(Target::Root).unwrap().unwrap();
    assert_eq!(
        root,
        TypeIdentity { name: "IFileSystem3".to_owned(), library: SCRIPTING_LIBRARY.to_owned() }
    );
    let drives = handle(fso.get(Target::Root, "Drives", &[]).unwrap());
    let identity = fso.type_identity(drives.into()).unwrap().unwrap();
    // The name is the one `type_name` reads.
    assert_eq!(Some(identity.name), fso.type_name(drives.into()).unwrap());
    assert_eq!(identity.library, SCRIPTING_LIBRARY);
    fso.release(drives).unwrap();
    assert!(matches!(
        fso.type_identity(drives.into()),
        Err(AutomationError::StaleHandle { handle }) if handle == drives
    ));
    assert_eq!(fso.status().unwrap().live_handles, 0);
}

#[test]
fn an_object_without_type_information_has_no_identity() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    assert_eq!(session.type_identity(Target::Root).unwrap(), None);
    let child = handle(session.get(Target::Root, "Child", &[]).unwrap());
    assert_eq!(session.type_identity(child.into()).unwrap(), None);
    // Asking changes nothing: the handle is still there.
    assert_eq!(session.status().unwrap().live_handles, 1);
}

/// A child whose object went away is `ObjectGone`, as for `type_name`; the other handle stays.
#[test]
fn type_identity_on_a_gone_child_is_object_gone() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let a = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let b = handle(session.get(Target::Root, "Child", &[]).unwrap());
    counters.child_answer.store(RPC_E_DISCONNECTED.0, Ordering::SeqCst);
    let err = session.type_identity(a.into()).unwrap_err();
    assert!(
        matches!(&err, AutomationError::ObjectGone { member, .. } if member == invoke::TYPE_INFORMATION),
        "{err:?}"
    );
    counters.child_answer.store(0, Ordering::SeqCst);
    assert!(session.get(b.into(), "Id", &[]).is_ok());
    assert_eq!(session.status().unwrap().live_handles, 1);
}

/// A plain `E_NOINTERFACE` from a live child is that request's own answer: no handle released.
#[test]
fn e_nointerface_from_a_live_child_keeps_its_handle() {
    let counters = Arc::new(Counters::default());
    let session = probe_session(&counters, None, options());
    let child = handle(session.get(Target::Root, "Child", &[]).unwrap());
    let roots = counters.root_probes.load(Ordering::SeqCst);
    counters.child_answer_once.store(E_NOINTERFACE.0, Ordering::SeqCst);
    let err = session.type_identity(child.into()).unwrap_err();
    assert!(matches!(err, AutomationError::Com { hresult, .. } if hresult == E_NOINTERFACE.0));
    assert_eq!(counters.root_probes.load(Ordering::SeqCst), roots, "no root probe");
    assert_eq!(session.status().unwrap().live_handles, 1);
}
