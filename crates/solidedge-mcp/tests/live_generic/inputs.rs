// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_call` with input arrays of objects and of plain values, and inputs written with one
//! pointer, end to end
//! against the stand-in: what reaches the backend and the plan the check made, and each
//! refusal with its hand-written text, after which nothing was sent. Every name is invented.

use std::sync::{Arc, Mutex};

use rmcp::RoleClient;
use rmcp::service::RunningService;
use se_com::automation::{ByRefElement, ByRefKind};
use serde_json::{Value, json};
use solidedge_mcp::backend::generic::{CallPlan, GenericArg, InputArray, OutputParam, Scalar};
use solidedge_mcp::mode::Mode;

use super::stand_in::{DOCUMENT_HANDLE, DOCUMENTS_HANDLE, Script, StandIn, handle, object};
use super::support::*;

/// A stand-in that keeps `Documents` and a part document, and a client of a server over it.
async fn on_documents(name: &str) -> (Arc<StandIn>, RunningService<RoleClient, ()>) {
    let mut s = Script::default();
    s.kept.insert(DOCUMENTS_HANDLE.to_owned(), object("Documents"));
    s.kept.insert(DOCUMENT_HANDLE.to_owned(), object("PartDocument"));
    let backend = Arc::new(StandIn(Mutex::new(s)));
    let client = connect(name, Mode::Full, Arc::clone(&backend), true).await;
    (backend, client)
}

/// The arguments of a call of `member` on the kept `Documents`.
fn asked(member: &str, args: Value) -> Value {
    json!({"target": DOCUMENTS_HANDLE, "member": member, "args": args})
}

/// The plan of a call whose input arrays of objects are at `positions`.
fn object_arrays(positions: &[usize]) -> CallPlan {
    CallPlan { object_arrays: positions.to_vec(), ..CallPlan::default() }
}

fn label(text: &str) -> GenericArg {
    GenericArg::Scalar(Scalar::Text(text.to_owned()))
}

#[tokio::test]
async fn an_array_of_objects_takes_handles_or_an_empty_array() {
    let (backend, client) = on_documents("inputs-objects").await;
    let pair = json!([[{"handle": DOCUMENT_HANDLE}, {"handle": DOCUMENTS_HANDLE}], "pair"]);
    assert_eq!(
        ok(&client, "se_call", asked("Group", pair)).await,
        "Documents.Group (library DemoLib) on object obj-1-1-1-1:\nempty (no value)\n"
    );
    assert!(ok(&client, "se_call", asked("Group", json!([[], "none"]))).await.contains("Group"));
    let both = vec![handle(DOCUMENT_HANDLE), handle(DOCUMENTS_HANDLE)];
    assert_eq!(
        backend.args(),
        [
            vec![GenericArg::ObjectArray(both), label("pair")],
            vec![GenericArg::Array(Vec::new()), label("none")],
        ]
    );
    assert_eq!(backend.plans(), [object_arrays(&[0]), object_arrays(&[0])]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn inputs_written_with_a_pointer_take_plain_values() {
    let (backend, client) = on_documents("inputs-pointers").await;
    assert_eq!(
        ok(&client, "se_call", asked("Scale", json!([0.5, 1]))).await,
        "Documents.Scale (library DemoLib) on object obj-1-1-1-1:\nempty (no value)\n"
    );
    ok(&client, "se_call", asked("Scale", json!([2, 0]))).await;
    let int = |n| GenericArg::Scalar(Scalar::Int(n));
    assert_eq!(
        backend.args(),
        [vec![GenericArg::Scalar(Scalar::Number(0.5)), int(1)], vec![int(2), int(0)]]
    );
    // Nothing goes by reference.
    assert_eq!(backend.plans(), [CallPlan::default(), CallPlan::default()]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn an_in_out_array_of_objects_takes_handles_as_its_start() {
    let (backend, client) = on_documents("inputs-start").await;
    let gather = asked("Gather", json!([[{"handle": DOCUMENT_HANDLE}]]));
    let text = ok(&client, "se_call", gather).await;
    assert!(text.contains("Outputs:\n- Members = array of 2 item(s)\n"), "{text}");
    let kind = ByRefKind { element: ByRefElement::Object, array: true };
    let members = OutputParam { position: 0, name: "Members".to_owned(), kind };
    let expected = CallPlan { outputs: vec![members], ..CallPlan::default() };
    assert_eq!(backend.plans(), [expected]);
    assert_eq!(backend.args(), [vec![GenericArg::ObjectArray(vec![handle(DOCUMENT_HANDLE)])]]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn arrays_of_plain_values_are_planned_typed_by_their_element() {
    let (backend, client) = on_documents("inputs-typed").await;
    let place = asked("Place", json!([[1, 2.5, 0], [0, 1], ["a", 1]]));
    assert_eq!(
        ok(&client, "se_call", place).await,
        "Documents.Place (library DemoLib) on object obj-1-1-1-1:\nempty (no value)\n"
    );
    let typed_arrays = vec![
        InputArray { position: 0, element: ByRefElement::F64 },
        InputArray { position: 1, element: ByRefElement::I32 },
    ];
    // The array of VARIANT stays an array of variants.
    assert_eq!(backend.plans(), [CallPlan { typed_arrays, ..CallPlan::default() }]);
    let wrong = asked("Place", json!([[1, "x"], [0], []]));
    assert_eq!(
        err(&client, "se_call", wrong).await,
        "Argument 1 (Point) of Documents.Place (library DemoLib) is declared SAFEARRAY(double)* \
         and takes an array of numbers; an array holding a string was given."
    );
    assert_eq!(backend.sent(), ["Place"], "the wrong call sent nothing");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn each_wrong_input_is_refused_before_anything_is_sent() {
    let group = "Argument 1 (Members) of Documents.Group (library DemoLib) is declared \
                 SAFEARRAY(IDispatch*) and takes an array of object handles ([{\"handle\": \
                 \"obj-...\"}, ...], empty allowed);";
    let mixed = "Argument 1 is an array mixing object handles with other items; an array of \
                 objects takes only object handles ({\"handle\": \"obj-...\"}), with no null \
                 items.";
    let cases = [
        (asked("Group", json!([[1, 2], "x"])), format!("{group} an array was given.")),
        (
            asked("Group", json!([{"handle": DOCUMENT_HANDLE}, "x"])),
            format!("{group} an object handle was given."),
        ),
        (asked("Group", json!([null, "x"])), format!("{group} null was given.")),
        (asked("Group", json!([[{"handle": DOCUMENT_HANDLE}, 1], "x"])), mixed.to_owned()),
        (asked("Group", json!([[{"handle": DOCUMENT_HANDLE}, null], "x"])), mixed.to_owned()),
        (
            asked("Group", json!([[{"handle": DOCUMENT_HANDLE}, {"handle": "obj-1-1-9-1"}], "x"])),
            "obj-1-1-9-1 (given as argument 1) is not a handle se_get or se_call kept. Only \
             objects those tools returned are taken here; read the object with se_get or se_call \
             first."
                .to_owned(),
        ),
        (
            asked("Scale", json!(["half", 1])),
            "Argument 1 (Factor) of Documents.Scale (library DemoLib) is declared double* and \
             takes a number; a string was given."
                .to_owned(),
        ),
        (
            asked("Scale", json!([0.5, 1.5])),
            "Argument 2 (Way) of Documents.Scale (library DemoLib) is declared TurnDirection* \
             and takes an integer; a number was given."
                .to_owned(),
        ),
        (
            asked("Nest", json!([[{"handle": DOCUMENT_HANDLE}]])),
            "Argument 1 (Members) of Documents.Nest (library DemoLib) is declared \
             SAFEARRAY(IDispatch*)**, a type these tools cannot pass yet; nothing was sent."
                .to_owned(),
        ),
    ];
    for (args, expected) in cases {
        let (backend, client) = on_documents("inputs-refused").await;
        assert_eq!(err(&client, "se_call", args).await, expected);
        assert!(backend.sent().is_empty(), "{:?}", backend.sent());
        client.cancel().await.unwrap();
    }
}
