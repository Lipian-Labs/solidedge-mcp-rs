// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_get`, `se_call` and `se_release` end to end through rmcp's client: the server checks
//! each request against an API index built from an invented type library (written below), and
//! a stand-in [`Backend`] plays the COM side (the target's live type, kept handles, answers),
//! so no Solid Edge is needed. Every refusal has a test with its hand-written text; a refusal
//! must send nothing. Every name is invented.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::index_build::{self, BuildPlan, SdkPlan, SignatureSource};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

/// An invented type library in the shape of an IDL dump.
const DEMO_IDL: &str = r#"
[
  uuid(5D1E0000-0000-4000-8000-00000000D001),
  version(1.0),
  helpstring("Demo Type Library")
]
library DemoLib
{
    importlib("stdole2.tlb");

    typedef enum {
        turnLeft = 0,
        turnRight = 1
    } TurnDirection;

    dispinterface Application;
    dispinterface Documents;

    [
      uuid(5D1E0000-0000-4000-8000-00000000D002)
    ]
    dispinterface Application {
        properties:
        methods:
            [id(0x00000001), propget]
            BSTR Name();
            [id(0x00000002), propget]
            IDispatch* Documents();
            [id(0x00000003)]
            void Refresh();
            [id(0x00000004)]
            void SaveAsJT([in] BSTR Path);
            [id(0x00000005)]
            BSTR GetOpenFileName([in] BSTR Filter);
    };

    [
      uuid(5D1E0000-0000-4000-8000-00000000D003)
    ]
    dispinterface Documents {
        properties:
        methods:
            [id(0x00000001), propget]
            long Count();
            [id(0x00000002)]
            IDispatch* Item([in] long Index);
            [id(0x00000003)]
            IDispatch* Add([in] BSTR Template);
            [id(0x00000004)]
            void Measure([in] long Index, [out] double* Size);
            [id(0x00000005)]
            void Bounds([out] SAFEARRAY(double)* Low, [out] SAFEARRAY(double)* High);
            [id(0x00000006)]
            long Neighbours([out] long* Found, [out] SAFEARRAY(IDispatch*)* Items,
                            [out] IDispatch** Owner);
            [id(0x00000007)]
            void Stamp([out] DATE* When);
            [id(0x00000008)]
            void Fit([in, out] SAFEARRAY(double)* Params, [out, optional] VARIANT* Info);
            [id(0x00000009)]
            void Group([in] SAFEARRAY(IDispatch*) Members, [in] BSTR Label);
            [id(0x0000000a)]
            void Scale([in] double* Factor, [in] TurnDirection* Way);
            [id(0x0000000b)]
            void Gather([in, out] SAFEARRAY(IDispatch*)* Members);
            [id(0x0000000c)]
            void Nest([in] SAFEARRAY(IDispatch*)** Members);
            [id(0x0000000d)]
            void Place([in] SAFEARRAY(double)* Point, [in] SAFEARRAY(TurnDirection) Ways,
                       [in] SAFEARRAY(VARIANT) Extra);
    };
};
"#;

#[cfg(test)]
#[path = "live_generic/stand_in.rs"]
mod stand_in;

#[cfg(test)]
#[path = "live_generic/byref.rs"]
mod byref;

#[cfg(test)]
#[path = "live_generic/inputs.rs"]
mod inputs;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// Counts the folders made, so tests that share a name do not share a folder.
    static FOLDERS: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn scratch(name: &str) -> PathBuf {
        let turn = FOLDERS.fetch_add(1, Ordering::Relaxed);
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("mcp-gen-{name}-{turn}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Builds `dir/index.db` from [`DEMO_IDL`].
    pub(crate) fn demo_index(dir: &Path) -> PathBuf {
        let idl = dir.join("idl");
        std::fs::create_dir_all(&idl).unwrap();
        std::fs::write(idl.join("demo.idl"), DEMO_IDL).unwrap();
        let index = dir.join("index.db");
        let plan = BuildPlan {
            index: index.clone(),
            signatures: SignatureSource::Idl { dir: idl },
            sdk: SdkPlan::none(),
        };
        index_build::build(&plan, &mut |_| {}).unwrap();
        index
    }

    /// A client of a server over `backend`; `index` false leaves the index unbuilt.
    pub(crate) async fn connect(
        name: &str,
        mode: Mode,
        backend: Arc<StandIn>,
        index: bool,
    ) -> RunningService<RoleClient, ()> {
        let dir = scratch(name);
        let index = if index { demo_index(&dir) } else { dir.join("none.db") };
        let (client_io, server_io) = tokio::io::duplex(1 << 20);
        let options = ServerOptions {
            index,
            build_command: "solidedge-mcp index build".to_owned(),
            mode,
            sdk: SdkSettings::default(),
            audit: solidedge_mcp::audit::AuditSetting::Off,
        };
        let server = SolidEdgeServer::with_backend(options, backend);
        tokio::spawn(async move {
            if let Ok(running) = server.serve(server_io).await {
                let _ = running.waiting().await;
            }
        });
        ().serve(client_io).await.unwrap()
    }

    pub(crate) async fn call(
        client: &RunningService<RoleClient, ()>,
        tool: &str,
        args: Value,
    ) -> CallToolResult {
        let Value::Object(args) = args else { panic!("arguments must be an object") };
        client
            .call_tool(CallToolRequestParams::new(tool.to_owned()).with_arguments(args))
            .await
            .unwrap()
    }

    pub(crate) fn text(result: &CallToolResult) -> String {
        result
            .content
            .iter()
            .filter_map(|c| c.as_text().map(|t| t.text.clone()))
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(crate) async fn ok(
        client: &RunningService<RoleClient, ()>,
        tool: &str,
        args: Value,
    ) -> String {
        let result = call(client, tool, args.clone()).await;
        assert_ne!(result.is_error, Some(true), "{tool} {args}: {}", text(&result));
        text(&result)
    }

    pub(crate) async fn err(
        client: &RunningService<RoleClient, ()>,
        tool: &str,
        args: Value,
    ) -> String {
        let result = call(client, tool, args.clone()).await;
        assert_eq!(result.is_error, Some(true), "{tool} {args}: {}", text(&result));
        text(&result)
    }

    /// A refusal of `tool` with `args` in `mode`, after which nothing was sent.
    pub(crate) async fn refused(mode: Mode, tool: &str, args: Value) -> String {
        let backend = Arc::new(StandIn::default());
        let client = connect("refused", mode, Arc::clone(&backend), true).await;
        let text = err(&client, tool, args).await;
        assert!(backend.sent().is_empty(), "{:?}", backend.sent());
        client.cancel().await.unwrap();
        text
    }
}

use stand_in::{DOCUMENT_HANDLE, DOCUMENTS_HANDLE, Script, StandIn, object};
use support::*;

#[tokio::test]
async fn the_tools_are_listed_in_every_mode() {
    for mode in [Mode::ReadOnly, Mode::Engineer, Mode::Full] {
        let client = connect("list", mode, Arc::new(StandIn::default()), false).await;
        let tools = client.list_all_tools().await.unwrap();
        for (name, read_only) in [("se_get", true), ("se_call", false), ("se_release", true)] {
            let tool = tools.iter().find(|t| t.name == name).unwrap();
            let a = tool.annotations.as_ref().unwrap();
            assert_eq!(a.read_only_hint, Some(read_only), "{name}");
            assert!(tool.description.as_deref().is_some_and(|d| d.len() > 40), "{name}");
        }
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn a_get_and_a_call_answer_and_keep_objects_until_released() {
    let backend = Arc::new(StandIn::default());
    let client = connect("happy", Mode::ReadOnly, Arc::clone(&backend), true).await;
    assert_eq!(
        ok(&client, "se_get", json!({"target": "application", "member": "Name"})).await,
        "Application.Name (library DemoLib) on the application:\ntext \"Demo\"\n"
    );
    assert_eq!(
        ok(&client, "se_get", json!({"target": "application", "member": "Documents"})).await,
        "Application.Documents (library DemoLib) on the application:\n\
         object obj-1-1-1-1, type Documents (library DemoLib)\n\
         Kept: 1 of 64 handles. Pass a handle as `target`, or as {\"handle\": \"obj-...\"} in \
         `args`; se_release gives handles back.\n"
    );
    let item = json!({"target": DOCUMENTS_HANDLE, "member": "Item", "args": [1]});
    assert_eq!(
        ok(&client, "se_call", item).await,
        "Documents.Item (library DemoLib) on object obj-1-1-1-1:\n\
         object obj-1-1-2-1, type PartDocument (library DemoLib)\n\
         Kept: 2 of 64 handles. Pass a handle as `target`, or as {\"handle\": \"obj-...\"} in \
         `args`; se_release gives handles back.\n"
    );
    assert_eq!(
        ok(&client, "se_release", json!({"handles": [DOCUMENT_HANDLE]})).await,
        "Gave back 1 handle; 1 still kept.\n"
    );
    assert_eq!(
        ok(&client, "se_release", json!({"all": true})).await,
        "Gave back 1 handle; 0 still kept.\n"
    );
    assert_eq!(backend.sent(), ["Name", "Documents", "Item"]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_member_the_index_does_not_know_is_refused() {
    assert_eq!(
        refused(Mode::Full, "se_get", json!({"target": "application", "member": "Colour"})).await,
        "The API index does not know a member \"Colour\" on Application (library DemoLib); \
         nothing was sent. se_api_type with name \"Application\" and library \"DemoLib\" lists \
         its members."
    );
}

#[tokio::test]
async fn a_property_asked_as_a_method_and_back_are_refused() {
    let call = json!({"target": "application", "member": "Name"});
    assert_eq!(
        refused(Mode::Full, "se_call", call).await,
        "Application.Name (library DemoLib) is a property, not a method: use se_get."
    );
    let get = json!({"target": "application", "member": "Refresh"});
    assert_eq!(
        refused(Mode::Full, "se_get", get).await,
        "Application.Refresh (library DemoLib) is a method, not a property: use se_call."
    );
}

#[tokio::test]
async fn wrong_arguments_are_refused_before_anything_is_sent() {
    let documents = || {
        let mut s = Script::default();
        s.kept.insert(DOCUMENTS_HANDLE.to_owned(), object("Documents"));
        Arc::new(StandIn(Mutex::new(s)))
    };
    let cases = [
        (
            json!([]),
            "Documents.Item (library DemoLib) needs at least 1 argument; 0 given. se_api_member \
             shows its parameters.",
        ),
        (
            json!([1, 2]),
            "Documents.Item (library DemoLib) takes at most 1 argument; 2 given. se_api_member \
             shows its parameters.",
        ),
        (
            json!(["first"]),
            "Argument 1 (Index) of Documents.Item (library DemoLib) is declared long and takes \
             an integer; a string was given.",
        ),
        (
            json!([{"missing": true}]),
            "Argument 1 (Index) of Documents.Item (library DemoLib) is required; \
             {\"missing\": true} leaves out optional arguments only.",
        ),
    ];
    for (args, expected) in cases {
        let backend = documents();
        let client = connect("args", Mode::ReadOnly, Arc::clone(&backend), true).await;
        let asked = json!({"target": DOCUMENTS_HANDLE, "member": "Item", "args": args});
        assert_eq!(err(&client, "se_call", asked).await, expected);
        assert!(backend.sent().is_empty());
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn the_mode_decides_which_methods_se_call_runs() {
    let refresh = json!({"target": "application", "member": "Refresh"});
    assert_eq!(
        refused(Mode::Engineer, "se_call", refresh.clone()).await,
        "In engineer mode se_call runs only methods known to change nothing (Item); Refresh is \
         not one of them. Set SE_MCP_MODE=full in the MCP client's configuration to call other \
         methods."
    );
    let save = json!({"target": "application", "member": "saveasjt", "args": ["C:\\out.jt"]});
    assert_eq!(
        refused(Mode::Full, "se_call", save).await,
        "se_call never runs SaveAsJT, and no mode allows it (full mode now). It does not open, \
         save, close, export or print documents, show file dialogs, end Solid Edge, change \
         application settings, or run macros or commands. Use se_open, se_save, se_close and \
         se_export for documents."
    );
    let backend = Arc::new(StandIn::default());
    let client = connect("full", Mode::Full, Arc::clone(&backend), true).await;
    assert_eq!(
        ok(&client, "se_call", refresh).await,
        "Application.Refresh (library DemoLib) on the application:\nempty (no value)\n"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn handles_not_kept_are_refused() {
    assert_eq!(
        refused(Mode::ReadOnly, "se_get", json!({"target": "obj-1-1-9-1", "member": "Count"}))
            .await,
        "obj-1-1-9-1 (given as `target`) is not a handle se_get or se_call kept. Only objects \
         those tools returned are taken here; read the object with se_get or se_call first."
    );
    assert_eq!(
        refused(Mode::ReadOnly, "se_release", json!({"handles": ["obj-1-1-9-1"]})).await,
        "obj-1-1-9-1 is not a handle se_get or se_call kept. Only objects those tools returned \
         are taken here; read the object with se_get or se_call first."
    );
    assert_eq!(
        refused(Mode::ReadOnly, "se_get", json!({"target": "active_document", "member": "Name"}))
            .await,
        "No document is active in Solid Edge, so `active_document` names nothing. Open or \
         activate one, or use `application`."
    );
}

#[tokio::test]
async fn an_answer_past_the_cap_is_refused() {
    let backend = Arc::new(StandIn(Mutex::new(Script { cap_full: true, ..Script::default() })));
    let client = connect("cap", Mode::ReadOnly, Arc::clone(&backend), true).await;
    let asked = json!({"target": "application", "member": "Documents"});
    assert_eq!(
        err(&client, "se_get", asked).await,
        "The answer holds 1 object(s), but 64 of the 64 handles se_get and se_call keep are in \
         use; the objects were given back, not kept. Call se_release (with `handles`, or `all: \
         true`), then try again."
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn requests_of_the_wrong_form_are_refused_before_the_index_is_read() {
    let backend = Arc::new(StandIn::default());
    // No index is built: these never reach it.
    let client = connect("form", Mode::Full, Arc::clone(&backend), false).await;
    let cases = [
        (
            "se_get",
            json!({"target": "application", "member": "Documents.Item"}),
            "`member` must be one member name: 1 to 128 ASCII letters, digits and _, not \
             starting with a digit (no dots, spaces or brackets); \"Documents.Item\" is not.",
        ),
        (
            "se_call",
            json!({"target": "application", "member": "Item", "args": [{"name": "x"}]}),
            "Argument 1 is an object that is not {\"handle\": \"obj-...\"}, {\"missing\": \
             true} or {\"out\": true}; no other object is taken.",
        ),
        (
            "se_release",
            json!({}),
            "Give `handles` (the handles to give back) or `all: true` (every kept handle).",
        ),
    ];
    for (tool, args, expected) in cases {
        assert_eq!(err(&client, tool, args).await, expected);
    }
    assert!(backend.sent().is_empty());
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn without_an_index_the_answer_names_the_build_command() {
    let backend = Arc::new(StandIn::default());
    let client = connect("noindex", Mode::ReadOnly, Arc::clone(&backend), false).await;
    let text = ok(&client, "se_get", json!({"target": "application", "member": "Name"})).await;
    assert!(text.contains("has not been built yet"), "{text}");
    assert!(text.contains("solidedge-mcp index build"), "{text}");
    assert!(backend.sent().is_empty());
    client.cancel().await.unwrap();
}
