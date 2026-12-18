// SPDX-License-Identifier: MIT OR Apache-2.0
//! A new part stays registered when a call after `Documents.Add` fails (issue 60): a timeout or
//! a busy refusal keeps its kind and says that the part exists, its id and that `se_close`
//! closes it; a lost connection clears the registry and says nothing of the part.

use super::fake::{busy, disconnected, timeout};
use super::{model, step};
use crate::backend::ErrorKind;
use crate::backend::com::modeling::{Registry, part_new};
use crate::backend::modeling::{DocId, Registered};

/// What every error after the add says.
const NOTE: &str = "(the part was created and is registered as doc-1; se_close closes it)";

#[test]
fn a_timeout_after_the_add_says_the_part_is_registered_and_names_it() {
    let mut fake = model();
    fake.fail("doc", "Name", timeout);
    let mut registry = Registry::default();
    let err = step(&fake, &mut registry, part_new).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Timeout);
    assert!(err.to_string().contains(NOTE), "{err}");
    assert_eq!(registry.view().documents, [DocId(1)]);
    assert_eq!(fake.live_names(), ["doc"]);
}

#[test]
fn a_busy_refusal_after_the_add_says_the_part_is_registered_and_names_it() {
    let mut fake = model();
    fake.fail_put("doc", "ModelingMode", busy);
    let mut registry = Registry::default();
    let err = step(&fake, &mut registry, part_new).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Busy);
    assert!(err.to_string().contains(NOTE), "{err}");
    assert_eq!(registry.view().documents, [DocId(1)]);
}

#[test]
fn a_lost_connection_after_the_add_clears_the_registry_and_names_no_part() {
    let mut fake = model();
    fake.fail("doc", "Type", disconnected);
    let mut registry = Registry::default();
    let err = step(&fake, &mut registry, part_new).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Disconnected);
    assert!(!err.to_string().contains("registered as"), "{err}");
    assert_eq!(registry.view(), Registered::default());
    assert!(fake.live_names().is_empty(), "{:?}", fake.live_names());
}
