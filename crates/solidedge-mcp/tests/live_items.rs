// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_items` end to end through rmcp's client: the server checks each listing against an API
//! index built from an invented type library (written below), and a stand-in [`Backend`] plays
//! the COM side (the target's live type, kept handles, three items of two types), so no Solid
//! Edge is needed. Every refusal has a test with its hand-written text; a refusal must send
//! nothing (only `Count` for a start past the end, which needs it). Every name is invented.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::index_build::{self, BuildPlan, SdkPlan, SignatureSource};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

/// An invented type library in the shape of an IDL dump: `Lines` is a collection of `Line`
/// and `Arc` items (`Arc` has no `Name`); `Faces` has `Count` and an `Item` that takes a
/// number, so it is not a collection here.
const DEMO_IDL: &str = r#"
[
  uuid(5D1E0000-0000-4000-8000-00000000E001),
  version(1.0),
  helpstring("Demo Type Library")
]
library DemoLib
{
    importlib("stdole2.tlb");

    dispinterface Application;
    dispinterface Lines;
    dispinterface Line;
    dispinterface Arc;
    dispinterface Faces;

    [
      uuid(5D1E0000-0000-4000-8000-00000000E002)
    ]
    dispinterface Application {
        properties:
        methods:
            [id(0x00000001), propget]
            BSTR Name();
            [id(0x00000002), propget]
            IDispatch* Lines();
    };

    [
      uuid(5D1E0000-0000-4000-8000-00000000E003)
    ]
    dispinterface Lines {
        properties:
        methods:
            [id(0x00000001), propget]
            long Count();
            [id(0x00000002)]
            IDispatch* Item([in] VARIANT Index);
    };

    [
      uuid(5D1E0000-0000-4000-8000-00000000E004)
    ]
    dispinterface Line {
        properties:
        methods:
            [id(0x00000001), propget]
            BSTR Name();
            [id(0x00000002), propget]
            double Length();
            [id(0x00000003), propget]
            IDispatch* Parent();
    };

    [
      uuid(5D1E0000-0000-4000-8000-00000000E005)
    ]
    dispinterface Arc {
        properties:
        methods:
            [id(0x00000002), propget]
            double Length();
    };

    [
      uuid(5D1E0000-0000-4000-8000-00000000E006)
    ]
    dispinterface Faces {
        properties:
        methods:
            [id(0x00000001), propget]
            long Count();
            [id(0x00000002)]
            IDispatch* Item([in] double At);
    };
};
"#;

#[cfg(test)]
#[path = "live_items/stand_in.rs"]
mod stand_in;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// Counts the folders made, so tests that share a name do not share a folder.
    static FOLDERS: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn scratch(name: &str) -> PathBuf {
        let turn = FOLDERS.fetch_add(1, Ordering::Relaxed);
        let dir =
            PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("mcp-items-{name}-{turn}"));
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
        args: Value,
    ) -> CallToolResult {
        let Value::Object(args) = args else { panic!("arguments must be an object") };
        client
            .call_tool(CallToolRequestParams::new("se_items").with_arguments(args))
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

    /// The answer of a listing with `args`, and what was sent for it.
    pub(crate) async fn listed(backend: Arc<StandIn>, args: Value) -> (String, Vec<String>) {
        let client = connect("listed", Mode::ReadOnly, Arc::clone(&backend), true).await;
        let result = call(&client, args.clone()).await;
        assert_ne!(result.is_error, Some(true), "{args}: {}", text(&result));
        client.cancel().await.unwrap();
        (text(&result), backend.sent())
    }

    /// The refusal of a listing with `args` from `backend`, and what was sent for it.
    pub(crate) async fn refused_by(backend: Arc<StandIn>, args: Value) -> (String, Vec<String>) {
        let client = connect("refused", Mode::ReadOnly, Arc::clone(&backend), true).await;
        let result = call(&client, args.clone()).await;
        assert_eq!(result.is_error, Some(true), "{args}: {}", text(&result));
        client.cancel().await.unwrap();
        (text(&result), backend.sent())
    }

    /// The refusal of a listing with `args`, after which nothing was sent.
    pub(crate) async fn refused(args: Value) -> String {
        let (text, sent) = refused_by(Arc::new(StandIn::default()), args).await;
        assert!(sent.is_empty(), "{sent:?}");
        text
    }
}

use stand_in::{FACES_HANDLE, LINES_HANDLE, StandIn};
use support::*;

#[tokio::test]
async fn the_tool_is_listed_read_only_in_every_mode() {
    for mode in [Mode::ReadOnly, Mode::Engineer, Mode::Full] {
        let client = connect("list", mode, Arc::new(StandIn::default()), false).await;
        let tools = client.list_all_tools().await.unwrap();
        let tool = tools.iter().find(|t| t.name == "se_items").unwrap();
        let a = tool.annotations.as_ref().unwrap();
        assert_eq!(a.read_only_hint, Some(true), "{mode:?}");
        assert_eq!(a.destructive_hint, Some(false), "{mode:?}");
        assert!(tool.description.as_deref().is_some_and(|d| d.len() > 40));
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn items_of_two_types_are_listed_with_their_properties() {
    let asked = json!({"target": LINES_HANDLE, "properties": ["Name", "Length", "Parent"]});
    let (text, sent) = listed(Arc::new(StandIn::default()), asked).await;
    assert_eq!(
        text,
        "Lines (library DemoLib) on object obj-1-1-1-1: 3 items; showing 1 to 3.\n\
         - 1: Line (library DemoLib), Name = text \"Line 1\", Length = number 0.5, Parent = not \
         on this type\n\
         - 2: Arc (library DemoLib), Name = not on this type, Length = number 0.25, Parent = not \
         on this type\n\
         - 3: Line (library DemoLib), Name = text \"Line 3\", Length = failed (Length raised an \
         exception: invented failure (code 7)), Parent = not on this type\n"
    );
    assert_eq!(
        sent,
        ["Count", "Item 1", "Name", "Length", "Item 2", "Length", "Item 3", "Name", "Length"]
    );
}

#[tokio::test]
async fn a_page_reads_names_and_says_where_to_go_on() {
    let asked = json!({"target": LINES_HANDLE, "limit": 2});
    let (text, sent) = listed(Arc::new(StandIn::default()), asked).await;
    assert_eq!(
        text,
        "Lines (library DemoLib) on object obj-1-1-1-1: 3 items; showing 1 to 2.\n\
         - 1: Line (library DemoLib), Name = text \"Line 1\"\n\
         - 2: Arc (library DemoLib), Name = not on this type\n\
         Next: se_items with start 3 shows more.\n"
    );
    assert_eq!(sent, ["Count", "Item 1", "Name", "Item 2"]);
    let asked = json!({"target": LINES_HANDLE, "start": 3});
    let (text, _) = listed(Arc::new(StandIn::default()), asked).await;
    assert_eq!(
        text,
        "Lines (library DemoLib) on object obj-1-1-1-1: 3 items; showing 3 to 3.\n\
         - 3: Line (library DemoLib), Name = text \"Line 3\"\n"
    );
}

#[tokio::test]
async fn with_keep_each_line_shows_its_handle() {
    let asked = json!({"target": LINES_HANDLE, "limit": 2, "keep": true});
    let (text, _) = listed(Arc::new(StandIn::default()), asked).await;
    assert_eq!(
        text,
        "Lines (library DemoLib) on object obj-1-1-1-1: 3 items; showing 1 to 2.\n\
         - 1: object obj-1-1-11-1, Line (library DemoLib), Name = text \"Line 1\"\n\
         - 2: object obj-1-1-12-1, Arc (library DemoLib), Name = not on this type\n\
         Kept: 4 of 64 handles. Pass a handle as `target`, or as {\"handle\": \"obj-...\"} in \
         `args`; se_release gives handles back.\n\
         Next: se_items with start 3 shows more.\n"
    );
}

#[tokio::test]
async fn a_type_without_count_and_item_is_refused() {
    assert_eq!(
        refused(json!({"target": "application"})).await,
        "Application (library DemoLib) is not a collection the index knows (no Count and \
         Item); nothing was sent. se_api_type with name \"Application\" and library \
         \"DemoLib\" lists its members."
    );
}

#[tokio::test]
async fn an_item_that_takes_no_integer_is_refused() {
    assert_eq!(
        refused(json!({"target": FACES_HANDLE})).await,
        "Faces (library DemoLib) is not a collection the index knows (no Count and Item); \
         nothing was sent. se_api_type with name \"Faces\" and library \"DemoLib\" lists its \
         members."
    );
}

#[tokio::test]
async fn a_handle_not_kept_is_refused() {
    assert_eq!(
        refused(json!({"target": "obj-1-1-9-1"})).await,
        "obj-1-1-9-1 (given as `target`) is not a handle se_get or se_call kept. Only objects \
         those tools returned are taken here; read the object with se_get or se_call first."
    );
}

#[tokio::test]
async fn keep_with_too_little_room_is_refused() {
    let backend = Arc::new(StandIn::default());
    // The two collections and 61 more: one handle is free.
    backend.fill(61);
    let asked = json!({"target": LINES_HANDLE, "keep": true});
    let (text, sent) = refused_by(backend, asked).await;
    assert_eq!(
        text,
        "With `keep`, each listed item is kept as a handle, and only 1 more fit (63 of 64 in \
         use), so `limit` 20 does not fit; nothing was sent. Give `limit` 1 or less, or call \
         se_release first."
    );
    assert!(sent.is_empty(), "{sent:?}");
}

#[tokio::test]
async fn a_start_past_the_end_is_refused_with_the_count() {
    let asked = json!({"target": LINES_HANDLE, "start": 4});
    let (text, sent) = refused_by(Arc::new(StandIn::default()), asked).await;
    assert_eq!(text, "`start` is 4, but the collection holds 3 items; give a start from 1 to 3.");
    assert_eq!(sent, ["Count"], "only the count was read");
}

#[tokio::test]
async fn requests_of_the_wrong_form_are_refused_before_the_index_is_read() {
    let backend = Arc::new(StandIn::default());
    // No index is built: these never reach it.
    let client = connect("form", Mode::ReadOnly, Arc::clone(&backend), false).await;
    let cases = [
        (
            json!({"target": "Application.Lines"}),
            "`target` must be \"application\", \"active_document\" or a handle such as \
             obj-1-1-2-1 that se_get or se_call returned; \"Application.Lines\" is none of them.",
        ),
        (
            json!({"target": "application", "properties": ["A", "B", "C", "D", "E", "F"]}),
            "`properties` holds 6 names; at most 5 are read on each item.",
        ),
        (
            json!({"target": "application", "properties": ["Parent.Name"]}),
            "\"Parent.Name\" in `properties` is not a property name: give 1 to 128 ASCII \
             letters, digits and _, not starting with a digit.",
        ),
    ];
    for (args, expected) in cases {
        let result = call(&client, args.clone()).await;
        assert_eq!(result.is_error, Some(true), "{args}");
        assert_eq!(text(&result), expected);
    }
    assert!(backend.sent().is_empty());
    client.cancel().await.unwrap();
}
