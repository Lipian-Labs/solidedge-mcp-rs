// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_call` with by-reference outputs, end to end against the stand-in: the outputs by
//! parameter name in the answer, the plan the check made from each declared type, and each
//! refusal with its hand-written text, after which nothing was sent. Every name is invented.

use std::sync::{Arc, Mutex};

use rmcp::RoleClient;
use rmcp::service::RunningService;
use se_com::automation::{ByRefElement, ByRefKind};
use serde_json::{Value, json};
use solidedge_mcp::backend::generic::{CallPlan, OutputParam};
use solidedge_mcp::mode::Mode;

use super::stand_in::{DOCUMENTS_HANDLE, Script, StandIn, object};
use super::support::*;

/// A stand-in that keeps `Documents`, and a client of a server over it in `mode`.
async fn on_documents(name: &str, mode: Mode) -> (Arc<StandIn>, RunningService<RoleClient, ()>) {
    let mut s = Script::default();
    s.kept.insert(DOCUMENTS_HANDLE.to_owned(), object("Documents"));
    let backend = Arc::new(StandIn(Mutex::new(s)));
    let client = connect(name, mode, Arc::clone(&backend), true).await;
    (backend, client)
}

/// The arguments of a call of `member` on the kept `Documents`.
fn asked(member: &str, args: Value) -> Value {
    json!({"target": DOCUMENTS_HANDLE, "member": member, "args": args})
}

/// The plan of a call with `outputs` and no array of objects.
fn with_outputs(outputs: Vec<OutputParam>) -> CallPlan {
    CallPlan { outputs, ..CallPlan::default() }
}

fn planned(position: usize, name: &str, element: ByRefElement, array: bool) -> OutputParam {
    OutputParam { position, name: name.to_owned(), kind: ByRefKind { element, array } }
}

#[tokio::test]
async fn outputs_come_back_by_parameter_name() {
    let (backend, client) = on_documents("byref-numbers", Mode::Full).await;
    let measure = asked("Measure", json!([1, {"out": true}]));
    assert_eq!(
        ok(&client, "se_call", measure).await,
        "Documents.Measure (library DemoLib) on object obj-1-1-1-1:\n\
         empty (no value)\n\
         Outputs:\n\
         - Size = number 0.25\n"
    );
    let bounds = asked("Bounds", json!([{"out": true}, {"out": true}]));
    assert_eq!(
        ok(&client, "se_call", bounds).await,
        "Documents.Bounds (library DemoLib) on object obj-1-1-1-1:\n\
         empty (no value)\n\
         Outputs:\n\
         - Low = array of 3 item(s)\n  \
         - 1: number 0.5\n  \
         - 2: number 0.5\n  \
         - 3: number 0.5\n\
         - High = array of 3 item(s)\n  \
         - 1: number 0.5\n  \
         - 2: number 0.5\n  \
         - 3: number 0.5\n"
    );
    let size = with_outputs(vec![planned(1, "Size", ByRefElement::F64, false)]);
    let low = planned(0, "Low", ByRefElement::F64, true);
    let range = with_outputs(vec![low, planned(1, "High", ByRefElement::F64, true)]);
    assert_eq!(backend.plans(), [size, range]);
    assert_eq!(backend.sent(), ["Measure", "Bounds"]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn object_outputs_are_kept_and_a_null_one_is_nothing() {
    let (backend, client) = on_documents("byref-objects", Mode::Full).await;
    let neighbours = asked("Neighbours", json!([{"out": true}, {"out": true}, {"out": true}]));
    assert_eq!(
        ok(&client, "se_call", neighbours).await,
        "Documents.Neighbours (library DemoLib) on object obj-1-1-1-1:\n\
         integer 2\n\
         Outputs:\n\
         - Found = integer 2\n\
         - Items = array of 2 item(s)\n  \
         - 1: object obj-1-1-3-1, type Face (library DemoLib)\n  \
         - 2: object obj-1-1-4-1, type Face (library DemoLib)\n\
         - Owner = nothing (no object)\n\
         Kept: 3 of 64 handles. Pass a handle as `target`, or as {\"handle\": \"obj-...\"} in \
         `args`; se_release gives handles back.\n"
    );
    let outputs = vec![
        planned(0, "Found", ByRefElement::I32, false),
        planned(1, "Items", ByRefElement::Object, true),
        planned(2, "Owner", ByRefElement::Object, false),
    ];
    assert_eq!(backend.plans(), [with_outputs(outputs)]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn an_in_out_parameter_takes_a_start_value_and_an_optional_output_may_be_left_out() {
    let (backend, client) = on_documents("byref-start", Mode::Full).await;
    let fit = asked("Fit", json!([[0.5, 1], {"missing": true}]));
    assert_eq!(
        ok(&client, "se_call", fit).await,
        "Documents.Fit (library DemoLib) on object obj-1-1-1-1:\n\
         empty (no value)\n\
         Outputs:\n\
         - Params = array of 3 item(s)\n  \
         - 1: number 0.5\n  \
         - 2: number 0.5\n  \
         - 3: number 0.5\n"
    );
    let params = with_outputs(vec![planned(0, "Params", ByRefElement::F64, true)]);
    assert_eq!(backend.plans(), [params]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn each_output_mistake_is_refused_before_anything_is_sent() {
    let cases = [
        (
            asked("Measure", json!([{"out": true}, {"out": true}])),
            "Argument 1 (Index) of Documents.Measure (library DemoLib) is not an output; \
             {\"out\": true} is taken only for out and in out parameters.",
        ),
        (
            asked("Measure", json!([1, 0.5])),
            "Argument 2 (Size) of Documents.Measure (library DemoLib) is an output: give \
             {\"out\": true} for it ({\"missing\": true} when it is optional); its value comes \
             back in the answer.",
        ),
        (
            asked("Measure", json!([1, {"missing": true}])),
            "Argument 2 (Size) of Documents.Measure (library DemoLib) is required; \
             {\"missing\": true} leaves out optional arguments only.",
        ),
        (
            asked("Stamp", json!([{"out": true}])),
            "Argument 1 (When) of Documents.Stamp (library DemoLib) is an output declared DATE*, \
             a type these tools cannot pass by reference; nothing was sent.",
        ),
        (
            asked("Fit", json!(["x"])),
            "Argument 1 (Params) of Documents.Fit (library DemoLib) is declared \
             SAFEARRAY(double)* and takes {\"out\": true} or an array of numbers; a string was \
             given.",
        ),
        (
            asked("Item", json!([{"out": true}])),
            "Argument 1 (Index) of Documents.Item (library DemoLib) is not an output; \
             {\"out\": true} is taken only for out and in out parameters.",
        ),
    ];
    for (args, expected) in cases {
        let (backend, client) = on_documents("byref-refused", Mode::Full).await;
        assert_eq!(err(&client, "se_call", args).await, expected);
        assert!(backend.sent().is_empty(), "{:?}", backend.sent());
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn outputs_need_full_mode_and_file_dialogs_are_never_called() {
    let (backend, client) = on_documents("byref-mode", Mode::Engineer).await;
    let measure = asked("Measure", json!([1, {"out": true}]));
    assert_eq!(
        err(&client, "se_call", measure).await,
        "In engineer mode se_call runs only methods known to change nothing (Item); Measure is \
         not one of them. Set SE_MCP_MODE=full in the MCP client's configuration to call other \
         methods."
    );
    assert!(backend.sent().is_empty());
    client.cancel().await.unwrap();
    let dialog = json!({"target": "application", "member": "GetOpenFileName", "args": ["*.par"]});
    assert_eq!(
        refused(Mode::Full, "se_call", dialog).await,
        "se_call never runs GetOpenFileName, and no mode allows it (full mode now). It does not \
         open, save, close, export or print documents, show file dialogs, end Solid Edge, change \
         application settings, or run macros or commands. Use se_open, se_save, se_close and \
         se_export for documents."
    );
}
