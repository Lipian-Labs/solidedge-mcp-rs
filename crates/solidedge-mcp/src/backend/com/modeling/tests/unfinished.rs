// SPDX-License-Identifier: MIT OR Apache-2.0
//! A failed sketch removes the profile set it added (issue 60): `ProfileSet.Delete` is called
//! once on the set `ProfileSets.Add` answered when `Profile.End` refuses the profile or a later
//! call fails; its own failure is told next to the original error; after a lost connection
//! nothing more is sent; before the add there is nothing to delete.

use se_com::automation::Value;

use super::fake::{Fake, disconnected, refused, timeout};
use super::{model, sketch_ring};
use crate::backend::modeling::{DocId, Leftover};
use crate::backend::{BackendError, ErrorKind};

/// The line the fake logs for a delete of the sketch's profile set.
const DELETE: &str = "call set.Delete";

fn deletes(fake: &Fake) -> usize {
    fake.log().iter().filter(|line| *line == DELETE).count()
}

/// The cause of a failed call.
fn cause(error: BackendError) -> String {
    match error {
        BackendError::Failed { cause } => cause,
        other => panic!("not a failure: {other:?}"),
    }
}

#[test]
fn a_refused_profile_deletes_its_profile_set_once_and_says_so() {
    let mut fake = model();
    fake.val("profile", "End", Value::Int(1));
    let (done, registry) = sketch_ring(&fake);
    let done = done.unwrap();
    assert_eq!((done.id, done.status), (None, 1));
    assert_eq!(done.leftover, Some(Leftover::Removed));
    assert_eq!(deletes(&fake), 1, "{:?}", fake.log());
    assert!(registry.view().sketches.is_empty());
    assert_eq!(registry.view().documents, [DocId(1)]);
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_valid_profile_deletes_nothing() {
    let fake = model();
    let done = sketch_ring(&fake).0.unwrap();
    assert_eq!(done.leftover, None);
    assert_eq!(deletes(&fake), 0, "{:?}", fake.log());
}

#[test]
fn a_refused_profile_whose_set_cannot_be_deleted_names_the_reason() {
    let mut fake = model();
    fake.val("profile", "End", Value::Int(1));
    fake.fail("set", "Delete", refused);
    let done = sketch_ring(&fake).0.unwrap();
    let Some(Leftover::Kept(reason)) = &done.leftover else { panic!("{:?}", done.leftover) };
    assert!(reason.starts_with("ProfileSet.Delete failed"), "{reason}");
    assert_eq!(deletes(&fake), 1, "{:?}", fake.log());
}

#[test]
fn a_failure_after_the_add_deletes_the_profile_set_and_keeps_the_original_error() {
    let mut fake = model();
    fake.fail("circles", "AddByCenterRadius", refused);
    let (done, registry) = sketch_ring(&fake);
    let cause = cause(done.unwrap_err());
    assert!(cause.starts_with("Circles2d.AddByCenterRadius failed"), "{cause}");
    assert!(cause.ends_with("(the unfinished sketch was removed)"), "{cause}");
    assert_eq!(deletes(&fake), 1, "{:?}", fake.log());
    assert!(registry.view().sketches.is_empty());
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_delete_that_fails_too_adds_its_reason_to_the_original_error() {
    let mut fake = model();
    fake.fail("circles", "AddByCenterRadius", refused);
    fake.fail("set", "Delete", refused);
    let cause = cause(sketch_ring(&fake).0.unwrap_err());
    assert!(cause.starts_with("Circles2d.AddByCenterRadius failed"), "{cause}");
    assert!(
        cause.contains("(the unfinished sketch could not be removed (ProfileSet.Delete failed"),
        "{cause}"
    );
    assert_eq!(deletes(&fake), 1, "{:?}", fake.log());
}

#[test]
fn a_timeout_after_the_add_keeps_its_kind_and_still_deletes_the_profile_set() {
    let mut fake = model();
    fake.fail("profile", "End", timeout);
    let err = sketch_ring(&fake).0.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Timeout);
    assert!(err.to_string().contains("the unfinished sketch was removed"), "{err}");
    assert_eq!(deletes(&fake), 1, "{:?}", fake.log());
}

#[test]
fn a_lost_connection_deletes_nothing() {
    let mut fake = model();
    fake.fail("circles", "AddByCenterRadius", disconnected);
    let err = sketch_ring(&fake).0.unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Disconnected);
    assert!(!err.to_string().contains("unfinished sketch"), "{err}");
    assert_eq!(deletes(&fake), 0, "{:?}", fake.log());
}

#[test]
fn a_failure_while_the_profile_is_added_to_the_new_set_deletes_the_set() {
    let mut fake = model();
    fake.fail("profiles", "Add", refused);
    let cause = cause(sketch_ring(&fake).0.unwrap_err());
    assert!(cause.starts_with("Profiles.Add failed"), "{cause}");
    assert!(cause.ends_with("(the unfinished sketch was removed)"), "{cause}");
    assert_eq!(deletes(&fake), 1, "{:?}", fake.log());
}

#[test]
fn a_refused_profile_set_add_has_nothing_to_delete() {
    let mut fake = model();
    fake.fail("sets", "Add", refused);
    let cause = cause(sketch_ring(&fake).0.unwrap_err());
    assert!(!cause.contains("unfinished sketch"), "{cause}");
    assert!(!fake.log().iter().any(|line| line.ends_with(".Delete")), "{:?}", fake.log());
}
