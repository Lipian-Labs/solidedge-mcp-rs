// SPDX-License-Identifier: MIT OR Apache-2.0
//! Registered documents the user closed in Solid Edge (issue 60). When a cap would refuse,
//! each registered document's `Name` is read; one whose object went away is dropped with its
//! sketches and the cap is tested again. A document that answers busy is kept, and ends the
//! check. A tool that fails on a closed document drops it and says so.

use super::fake::{Fake, busy, gone};
use super::{DOC, SKETCH, changed, model, ring, sketched, step};
use crate::backend::com::OBJECT_WENT_AWAY;
use crate::backend::com::modeling::{Registry, extrude, part_new, sketch};
use crate::backend::modeling::{DocId, ExtrudeSpec, MAX_DOCUMENTS, MAX_SKETCHES, Registered, Side};
use crate::backend::{BackendError, ErrorKind};

/// The member `Documents.Add` is scripted under for a part.
const ADD_PART: &str = "Add(SolidEdge.PartDocument)";
/// What a sketch reads from its document, and the objects `model` answers for `doc`.
const SKETCHED_THROUGH: [(&str, &str); 3] =
    [("RefPlanes", "planes"), ("ProfileSets", "sets"), ("Windows", "windows")];

/// A full registry whose first document is `first` and the others `doc`; the log starts empty.
fn full_with_first(fake: &mut Fake, first: &str) -> Registry {
    let mut registry = Registry::default();
    fake.obj("docs", ADD_PART, first);
    step(fake, &mut registry, part_new).unwrap();
    fake.obj("docs", ADD_PART, "doc");
    for _ in 1..MAX_DOCUMENTS {
        step(fake, &mut registry, part_new).unwrap();
    }
    fake.clear_log();
    registry
}

#[test]
fn a_full_registry_drops_a_document_closed_by_hand_and_takes_the_new_part() {
    let mut fake = model();
    let mut registry = full_with_first(&mut fake, "closed");
    fake.fail("closed", "Name", gone);
    let part = step(&fake, &mut registry, part_new).unwrap();
    let last = u32::try_from(MAX_DOCUMENTS).unwrap().checked_add(1).unwrap();
    assert_eq!(part.id, DocId(last));
    assert_eq!(registry.view().documents, (2..=last).map(DocId).collect::<Vec<_>>());
    assert!(!fake.live_names().contains(&"closed".to_owned()), "{:?}", fake.live_names());
}

#[test]
fn a_document_that_answers_busy_is_kept_and_the_cap_refuses() {
    let mut fake = model();
    let mut registry = full_with_first(&mut fake, "slow");
    fake.fail("slow", "Name", busy);
    let err = step(&fake, &mut registry, part_new).unwrap_err();
    assert_eq!(err.kind(), ErrorKind::Failed);
    assert!(err.to_string().contains("close one with se_close first"), "{err}");
    assert_eq!(fake.log(), ["get slow.Name"], "the first busy answer ends the check");
    assert_eq!(registry.view().documents.len(), MAX_DOCUMENTS);
}

#[test]
fn a_full_sketch_registry_drops_the_sketches_of_a_document_closed_by_hand() {
    let mut fake = model();
    let mut registry = Registry::default();
    step(&fake, &mut registry, part_new).unwrap();
    for _ in 0..MAX_SKETCHES {
        step(&fake, &mut registry, |r, g| sketch(r, g, &ring(DocId(1), false))).unwrap();
    }
    fake.obj("docs", ADD_PART, "other");
    for (member, object) in SKETCHED_THROUGH {
        fake.obj("other", member, object);
    }
    step(&fake, &mut registry, part_new).unwrap();
    fake.fail("doc", "Name", gone);
    let done = step(&fake, &mut registry, |r, g| sketch(r, g, &ring(DocId(2), false))).unwrap();
    let id = done.id.unwrap();
    assert_eq!(registry.view().documents, [DocId(2)]);
    assert_eq!(registry.view().sketches, [(id, DocId(2), false)]);
}

#[test]
fn a_tool_on_a_document_closed_by_hand_answers_not_found_and_drops_it() {
    let mut fake = model();
    let mut registry = sketched(&fake, false);
    fake.fail("doc", "Name", gone);
    fake.fail("doc", "DesignEdgebarFeatures", gone);
    let spec =
        ExtrudeSpec { document: DOC, sketch: SKETCH, extent: 0.01_f64.into(), side: Side::Right };
    let err = step(&fake, &mut registry, |r, g| extrude(r, g, &spec)).unwrap_err();
    let what = "document doc-1: it was closed in Solid Edge and is no longer registered";
    assert_eq!(err, BackendError::NotFound { what: what.to_owned() });
    assert_eq!(registry.view(), Registered::default());
    assert!(fake.live_names().is_empty(), "{:?}", fake.live_names());
    assert!(!changed(&fake), "{:?}", fake.log());
}

#[test]
fn an_object_that_went_away_in_an_open_document_drops_nothing() {
    let mut fake = model();
    let mut registry = sketched(&fake, false);
    fake.fail("feats", "Count", gone);
    let spec =
        ExtrudeSpec { document: DOC, sketch: SKETCH, extent: 0.01_f64.into(), side: Side::Right };
    let err = step(&fake, &mut registry, |r, g| extrude(r, g, &spec)).unwrap_err();
    let BackendError::NotFound { what } = &err else { panic!("{err:?}") };
    assert!(what.contains(OBJECT_WENT_AWAY), "{what}");
    assert_eq!(registry.view().documents, [DOC]);
    assert_eq!(registry.view().sketches.len(), 1);
}
