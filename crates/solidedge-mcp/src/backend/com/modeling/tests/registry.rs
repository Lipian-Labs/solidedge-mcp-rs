// SPDX-License-Identifier: MIT OR Apache-2.0
//! The registry's kinds and removal: a document `se_open` registered keeps its kind, a tool
//! that needs a part refuses another kind before anything is sent, and taking a document out
//! takes its sketches with it and hands back every handle; ids are never reused.

use se_com::automation::{Handle, Target, Value};

use super::fake::Fake;
use super::{SKETCH, model, sketched, step};
use crate::backend::com::Automation;
use crate::backend::com::modeling::{Registry, extrude};
use crate::backend::modeling::{DocId, ExtrudeSpec, Needs, Side};
use crate::backend::{BackendError, DocumentKind};

/// A new live object of the fake, standing for a document `Documents.Open` returned.
fn opened_handle(fake: &Fake) -> Handle {
    let Value::Object(handle) = fake.get(Target::Root, "Documents", &[]).unwrap() else {
        panic!("the fake answers Documents with an object")
    };
    handle
}

#[test]
fn an_opened_assembly_keeps_its_kind_and_a_part_tool_refuses_it_before_sending() {
    let fake = model();
    let mut registry = sketched(&fake, false);
    let id = registry.add_opened(opened_handle(&fake), DocumentKind::Assembly);
    assert_eq!(id, DocId(2));
    assert_eq!(registry.view().opened, [(DocId(2), DocumentKind::Assembly)]);
    assert_eq!(registry.view().kind(DocId(1)), Some(DocumentKind::Part));
    fake.clear_log();
    let spec =
        ExtrudeSpec { document: id, sketch: SKETCH, extent: 0.01_f64.into(), side: Side::Right };
    let err = step(&fake, &mut registry, |r, g| extrude(r, g, &spec)).unwrap_err();
    assert_eq!(
        err,
        BackendError::Failed {
            cause: "doc-2 is an opened assembly document; this tool works only on a part. \
                    Nothing was sent."
                .to_owned()
        }
    );
    assert!(fake.log().is_empty(), "{:?}", fake.log());
    assert!(registry.doc(id, Needs::Model).is_ok());
}

#[test]
fn removing_a_document_takes_its_sketches_and_gives_back_their_handles() {
    let fake = model();
    let mut registry = sketched(&fake, true);
    let other = registry.add_opened(opened_handle(&fake), DocumentKind::Draft);
    let handles = registry.remove_doc(DocId(1));
    assert_eq!(handles.len(), 3, "document, profile and axis: {handles:?}");
    assert_eq!(registry.view().documents, [other]);
    assert!(registry.view().sketches.is_empty());
    assert!(registry.sections().is_empty());
    assert!(registry.entry(DocId(1)).is_err());
    assert!(registry.remove_doc(DocId(1)).is_empty());
    let next = registry.add_opened(opened_handle(&fake), DocumentKind::Part);
    assert_eq!(next, DocId(3), "ids are never reused");
}

#[test]
fn an_unknown_id_names_both_ways_a_document_gets_registered() {
    let registry = Registry::default();
    let BackendError::NotFound { what } = registry.entry(DocId(4)).unwrap_err() else {
        panic!("not found")
    };
    assert!(what.contains("se_part_new created or se_open opened"), "{what}");
}
