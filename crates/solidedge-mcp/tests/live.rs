// SPDX-License-Identifier: MIT OR Apache-2.0
//! The live tools (`se_status`, `se_documents`, `se_document`) end to end through rmcp's client,
//! against a stand-in [`Backend`] with scripted answers and failures, so no Solid Edge is
//! needed. Also: the tool list in each mode, and that a slow backend call does not stall the
//! server. Every document name is invented; expected text is written by hand.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::backend::{
    ActiveDocument, AppStatus, Backend, BackendError, DocumentInfo, DocumentKind, DocumentList,
    ListOptions,
};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

const BUILD: &str = "solidedge-mcp index build";

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// What the stand-in answers.
    #[derive(Debug, Default)]
    pub(crate) struct Script {
        pub(crate) app: Option<AppStatus>,
        pub(crate) docs: Vec<DocumentInfo>,
        /// Returned by every call while set.
        pub(crate) fail: Option<BackendError>,
        /// Returned once each, before anything else.
        pub(crate) fail_once: VecDeque<BackendError>,
        /// When set, `status` signals `entered` and waits for `release`.
        pub(crate) gate: Option<(Sender<()>, Receiver<()>)>,
        /// The `limit` and `with_paths` of each `documents` call.
        pub(crate) asked: Vec<ListOptions>,
    }

    /// A [`Backend`] with scripted answers and failures.
    #[derive(Debug, Default)]
    pub(crate) struct StandIn(pub(crate) Mutex<Script>);

    impl StandIn {
        fn failure(&self) -> Option<BackendError> {
            let mut s = self.0.lock().unwrap();
            s.fail_once.pop_front().or_else(|| s.fail.clone())
        }
    }

    impl Backend for StandIn {
        fn status(&self) -> Result<AppStatus, BackendError> {
            let gate = self.0.lock().unwrap().gate.take();
            if let Some((entered, release)) = gate {
                entered.send(()).unwrap();
                release.recv_timeout(Duration::from_secs(20)).unwrap();
            }
            if let Some(e) = self.failure() {
                return Err(e);
            }
            Ok(self.0.lock().unwrap().app.clone().unwrap())
        }

        fn documents(&self, options: ListOptions) -> Result<DocumentList, BackendError> {
            if let Some(e) = self.failure() {
                return Err(e);
            }
            let mut s = self.0.lock().unwrap();
            s.asked.push(options);
            let items = s
                .docs
                .iter()
                .take(options.limit)
                .cloned()
                .map(|mut d| {
                    if !options.with_paths {
                        d.full_path = None;
                    }
                    d
                })
                .collect();
            Ok(DocumentList { total: s.docs.len(), items })
        }

        fn active_document(&self) -> Result<Option<DocumentInfo>, BackendError> {
            if let Some(e) = self.failure() {
                return Err(e);
            }
            Ok(self.0.lock().unwrap().docs.iter().find(|d| d.active == Some(true)).cloned())
        }
    }

    pub(crate) fn doc(name: &str, kind: DocumentKind, active: bool, path: &str) -> DocumentInfo {
        DocumentInfo {
            name: Some(name.to_owned()),
            kind: Some(kind),
            modified: Some(false),
            read_only: Some(false),
            active: Some(active),
            full_path: Some(path.to_owned()),
        }
    }

    /// A stand-in with three invented documents, the second active.
    pub(crate) fn three_documents() -> Arc<StandIn> {
        let mut widget = doc("Widget.par", DocumentKind::Part, false, "C:\\Work\\Widget.par");
        widget.modified = Some(true);
        let frame = doc("Frame.asm", DocumentKind::Assembly, true, "C:\\Work\\Frame.asm");
        let mut plate = doc("Plate.psm", DocumentKind::SheetMetal, false, "C:\\Work\\Plate.psm");
        plate.read_only = Some(true);
        let app = AppStatus {
            name: Some("Solid Edge".to_owned()),
            version: Some("1.2.3".to_owned()),
            visible: Some(true),
            document_count: Some(3),
            active: ActiveDocument::Some {
                name: Some("Frame.asm".to_owned()),
                kind: Some(DocumentKind::Assembly),
            },
        };
        Arc::new(StandIn(Mutex::new(Script {
            app: Some(app),
            docs: vec![widget, frame, plate],
            ..Script::default()
        })))
    }

    pub(crate) fn scratch(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("mcp-live-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// A client connected to an in-process server in `mode` whose live tools use `backend`
    /// (no index: the index file does not exist).
    pub(crate) async fn connect(
        name: &str,
        mode: Mode,
        backend: Arc<dyn Backend>,
    ) -> RunningService<RoleClient, ()> {
        let (client_io, server_io) = tokio::io::duplex(1 << 20);
        let options = ServerOptions {
            index: scratch(name).join("none.db"),
            build_command: BUILD.to_owned(),
            mode,
            sdk: SdkSettings::default(),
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

    /// The text of a normal result.
    pub(crate) async fn ok(
        client: &RunningService<RoleClient, ()>,
        tool: &str,
        args: Value,
    ) -> String {
        let result = call(client, tool, args.clone()).await;
        assert_ne!(result.is_error, Some(true), "{tool} {args}: {}", text(&result));
        text(&result)
    }

    /// The text of an error result.
    pub(crate) async fn err(
        client: &RunningService<RoleClient, ()>,
        tool: &str,
        args: Value,
    ) -> String {
        let result = call(client, tool, args.clone()).await;
        assert_eq!(result.is_error, Some(true), "{tool} {args}: {}", text(&result));
        text(&result)
    }
}

use support::*;

const LOOKUP_AND_SDK: [&str; 6] = [
    "se_api_enum",
    "se_api_guide",
    "se_api_member",
    "se_api_search",
    "se_api_type",
    "se_sdk_status",
];

#[tokio::test]
async fn the_live_tools_are_listed_in_every_mode_and_are_read_only() {
    for (mode, install) in [(Mode::ReadOnly, false), (Mode::Engineer, true), (Mode::Full, true)] {
        let client = connect("list", mode, three_documents()).await;
        let tools = client.list_all_tools().await.unwrap();
        let mut names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
        names.sort_unstable();
        let mut expected: Vec<&str> = LOOKUP_AND_SDK.to_vec();
        expected.extend(["se_document", "se_documents", "se_status"]);
        if install {
            expected.push("se_sdk_install");
        }
        expected.sort_unstable();
        assert_eq!(names, expected, "{mode:?}");
        for name in ["se_status", "se_documents", "se_document"] {
            let tool = tools.iter().find(|t| t.name == name).unwrap();
            assert!(tool.description.as_deref().is_some_and(|d| d.len() > 40), "{name}");
            let a = tool.annotations.as_ref().unwrap();
            assert_eq!(a.read_only_hint, Some(true), "{name}");
            assert_eq!(a.destructive_hint, Some(false), "{name}");
            assert_eq!(a.idempotent_hint, Some(true), "{name}");
            assert_eq!(a.open_world_hint, Some(false), "{name}");
            assert!(a.title.is_some(), "{name}");
        }
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn status_documents_and_document_answer() {
    let client = connect("happy", Mode::ReadOnly, three_documents()).await;
    assert_eq!(
        ok(&client, "se_status", json!({})).await,
        "Solid Edge: running, attached.\n\
         Application: Solid Edge, version 1.2.3\n\
         Visible: yes\n\
         Active document: \"Frame.asm\" (assembly)\n\
         Open documents: 3\n\
         Permission mode: readonly\n\
         API index: not built yet; build it with: solidedge-mcp index build\n\
         Next: se_documents lists the open documents; se_document shows one (the active one by \
         default) with its full path.\n"
    );
    let list = ok(&client, "se_documents", json!({})).await;
    assert_eq!(
        list,
        "3 open documents:\n\
         - \"Widget.par\": part, modified\n\
         - \"Frame.asm\": assembly, active\n\
         - \"Plate.psm\": sheet metal, read-only\n\
         Next: se_document with `name` shows one document with its full path.\n"
    );
    assert!(!list.contains("C:\\"), "se_documents prints no path");
    assert_eq!(
        ok(&client, "se_document", json!({})).await,
        "Document \"Frame.asm\"\n\
         Type: assembly\n\
         Active: yes\n\
         Modified: no\n\
         Read-only: no\n\
         Full path: C:\\Work\\Frame.asm\n"
    );
    assert_eq!(
        ok(&client, "se_document", json!({"name": "plate.PSM"})).await,
        "Document \"Plate.psm\"\n\
         Type: sheet metal\n\
         Active: no\n\
         Modified: no\n\
         Read-only: yes\n\
         Full path: C:\\Work\\Plate.psm\n"
    );
    let by_path = ok(&client, "se_document", json!({"name": "c:/work/widget.par"})).await;
    assert!(by_path.starts_with("Document \"Widget.par\"\n"), "{by_path}");
    // A blank name means the active document.
    let blank = ok(&client, "se_document", json!({"name": "  "})).await;
    assert!(blank.starts_with("Document \"Frame.asm\"\n"), "{blank}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn not_running_is_a_status_and_an_error_for_the_document_tools() {
    let backend = three_documents();
    backend.0.lock().unwrap().fail =
        Some(BackendError::NotRunning { detail: "no running Solid Edge to attach to".into() });
    let client = connect("not-running", Mode::Engineer, backend).await;
    assert_eq!(
        ok(&client, "se_status", json!({})).await,
        "Solid Edge: not running (no running Solid Edge to attach to).\n\
         Start Solid Edge, then call se_status again; this server never starts it.\n\
         Permission mode: engineer\n\
         API index: not built yet; build it with: solidedge-mcp index build\n"
    );
    let expected = "Solid Edge is not running (no running Solid Edge to attach to). Start Solid \
                    Edge, then try again; this server never starts it.";
    assert_eq!(err(&client, "se_documents", json!({})).await, expected);
    assert_eq!(err(&client, "se_document", json!({})).await, expected);
    assert_eq!(err(&client, "se_document", json!({"name": "Widget.par"})).await, expected);
    // The lookup tools still answer.
    let search = ok(&client, "se_api_search", json!({"query": "Widget"})).await;
    assert!(search.contains("has not been built yet"), "{search}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn busy_and_timeout_are_said_plainly() {
    let backend = three_documents();
    backend.0.lock().unwrap().fail = Some(BackendError::Busy {
        detail: "an earlier call (Name) did not return and has been running for 12000 ms".into(),
    });
    let client = connect("busy", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let status = ok(&client, "se_status", json!({})).await;
    assert!(
        status.starts_with(
            "Solid Edge: busy (an earlier call (Name) did not return and has been running for \
             12000 ms).\nIt may be working or showing a dialog."
        ),
        "{status}"
    );
    assert_eq!(
        err(&client, "se_documents", json!({})).await,
        "Solid Edge is busy (an earlier call (Name) did not return and has been running for \
         12000 ms). It may be working or showing a dialog; finish or close what is open in Solid \
         Edge, then try again."
    );
    backend.0.lock().unwrap().fail = Some(BackendError::Timeout {
        what: "Documents.Count".into(),
        waited: Duration::from_millis(10_000),
    });
    let status = ok(&client, "se_status", json!({})).await;
    assert!(
        status.starts_with(
            "Solid Edge: no answer to Documents.Count within 10000 ms (SE_MCP_TIMEOUT_MS).\n"
        ),
        "{status}"
    );
    assert_eq!(
        err(&client, "se_document", json!({})).await,
        "Solid Edge did not answer Documents.Count within 10000 ms (SE_MCP_TIMEOUT_MS). It may \
         be busy or showing a dialog; try again when it is idle."
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_lost_connection_is_reported_once_and_the_next_call_recovers() {
    let backend = three_documents();
    backend.0.lock().unwrap().fail_once.extend([
        BackendError::Disconnected { detail: "while reading Application.Name".into() },
        BackendError::Disconnected { detail: "while reading Documents.Count".into() },
    ]);
    let client = connect("lost", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let status = ok(&client, "se_status", json!({})).await;
    assert!(
        status.starts_with(
            "Solid Edge: connection lost (while reading Application.Name).\nIt may have closed. \
             Call se_status again: it attaches again when Solid Edge is running.\n"
        ),
        "{status}"
    );
    assert_eq!(
        err(&client, "se_documents", json!({})).await,
        "The connection to Solid Edge was lost (while reading Documents.Count); it may have \
         closed. The next call attaches again if it is running."
    );
    assert!(
        ok(&client, "se_status", json!({})).await.starts_with("Solid Edge: running, attached.")
    );
    assert!(ok(&client, "se_documents", json!({})).await.starts_with("3 open documents:\n"));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn failures_that_are_not_a_state_are_errors() {
    let backend = three_documents();
    backend.0.lock().unwrap().fail = Some(BackendError::Failed { cause: "it broke".into() });
    let client = connect("failed", Mode::ReadOnly, backend).await;
    assert_eq!(
        err(&client, "se_status", json!({})).await,
        "The call to Solid Edge failed: it broke."
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn no_documents_open() {
    let backend = three_documents();
    {
        let mut s = backend.0.lock().unwrap();
        s.docs.clear();
        s.app.as_mut().unwrap().document_count = Some(0);
        s.app.as_mut().unwrap().active = ActiveDocument::None;
    }
    let client = connect("empty", Mode::ReadOnly, backend).await;
    let status = ok(&client, "se_status", json!({})).await;
    assert!(status.contains("Active document: none\nOpen documents: 0\n"), "{status}");
    assert_eq!(
        ok(&client, "se_documents", json!({})).await,
        "No documents are open in Solid Edge.\n"
    );
    assert_eq!(
        err(&client, "se_document", json!({})).await,
        "No document is active in Solid Edge. Give `name` (se_documents lists the open \
         documents), or open one in Solid Edge."
    );
    assert_eq!(
        err(&client, "se_document", json!({"name": "Widget.par"})).await,
        "No open document is named \"Widget.par\": no documents are open in Solid Edge."
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_list_is_capped_and_says_so() {
    let backend = three_documents();
    backend.0.lock().unwrap().docs =
        (0..250).map(|i| doc(&format!("Part{i}.par"), DocumentKind::Part, false, "")).collect();
    let client = connect("cap", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let text = ok(&client, "se_documents", json!({})).await;
    assert!(text.starts_with("250 open documents:\n"), "{text}");
    assert_eq!(text.lines().filter(|l| l.starts_with("- ")).count(), 200);
    assert!(text.contains("- \"Part199.par\": part\n"), "{text}");
    assert!(!text.contains("Part200.par"), "{text}");
    assert!(
        text.contains(
            "Showing the first 200 of 250. Call again with a larger `limit` (at most 1000) to see \
             more.\n"
        ),
        "{text}"
    );
    let text = ok(&client, "se_documents", json!({"limit": 5000})).await;
    assert_eq!(text.lines().filter(|l| l.starts_with("- ")).count(), 250);
    let text = ok(&client, "se_documents", json!({"limit": 0})).await;
    assert_eq!(text.lines().filter(|l| l.starts_with("- ")).count(), 1);
    // se_document searches up to the maximum, with paths; se_documents never asks for paths.
    let _ = ok(&client, "se_document", json!({"name": "Part249.par"})).await;
    let asked = backend.0.lock().unwrap().asked.clone();
    assert_eq!(
        asked,
        [
            ListOptions { limit: 200, with_paths: false },
            ListOptions { limit: 1000, with_paths: false },
            ListOptions { limit: 1, with_paths: false },
            ListOptions { limit: 1000, with_paths: true },
        ]
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn odd_names_are_escaped() {
    let backend = three_documents();
    backend.0.lock().unwrap().docs = vec![
        doc("Bell\u{7}\"x\".par", DocumentKind::Part, true, "C:\\Odd\\Bell\u{7}\"x\".par"),
        doc(&format!("{}.par", "L".repeat(300)), DocumentKind::Other(99), false, ""),
        doc("Mirror\u{202e}rap.dft", DocumentKind::Draft, false, ""),
    ];
    let client = connect("odd", Mode::ReadOnly, backend).await;
    let text = ok(&client, "se_documents", json!({})).await;
    assert!(text.contains("- \"Bell\\u{7}\\\"x\\\".par\": part, active\n"), "{text}");
    assert!(
        text.contains(&format!("- \"{}... (304 characters in all)\": type 99\n", "L".repeat(260))),
        "{text}"
    );
    assert!(text.contains("- \"Mirror\\u{202e}rap.dft\": draft\n"), "{text}");
    assert!(text.chars().all(|c| !c.is_control() || c == '\n'), "{text:?}");
    let one = ok(&client, "se_document", json!({"name": "bell\u{7}\"X\".PAR"})).await;
    assert!(one.ends_with("Full path: C:\\Odd\\Bell\\u{7}\\\"x\\\".par\n"), "{one}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn unknown_ambiguous_and_over_long_names() {
    let backend = three_documents();
    backend.0.lock().unwrap().docs.push(doc(
        "frame.ASM",
        DocumentKind::Assembly,
        false,
        "D:\\Old\\frame.ASM",
    ));
    let client = connect("names", Mode::ReadOnly, backend).await;
    assert_eq!(
        err(&client, "se_document", json!({"name": "Bracket.par"})).await,
        "No open document is named \"Bracket.par\". Open documents: \"Widget.par\", \
         \"Frame.asm\", \"Plate.psm\", \"frame.ASM\". Names are compared whole, ignoring case; \
         se_documents lists them."
    );
    assert_eq!(
        err(&client, "se_document", json!({"name": "FRAME.asm"})).await,
        "\"FRAME.asm\" names 2 open documents. Call again with `name` set to one of their full \
         paths:\n- C:\\Work\\Frame.asm\n- D:\\Old\\frame.ASM\n"
    );
    let one = ok(&client, "se_document", json!({"name": "d:\\old\\FRAME.asm"})).await;
    assert!(one.ends_with("Full path: D:\\Old\\frame.ASM\n"), "{one}");
    assert_eq!(
        err(&client, "se_document", json!({"name": "x".repeat(3000)})).await,
        "`name` is 3000 bytes long, over the 2048-byte limit; shorten it."
    );
    // Arguments of the wrong type are an error result, not a protocol error.
    let bad = call(&client, "se_document", json!({"name": 5})).await;
    assert_eq!(bad.is_error, Some(true));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_slow_backend_call_does_not_stall_the_server() {
    let backend = three_documents();
    let (entered_tx, entered_rx) = channel();
    let (release_tx, release_rx) = channel();
    backend.0.lock().unwrap().gate = Some((entered_tx, release_rx));
    let client = Arc::new(connect("slow", Mode::ReadOnly, backend).await);
    let slow = {
        let client = Arc::clone(&client);
        tokio::spawn(async move { ok(&client, "se_status", json!({})).await })
    };
    // Wait (off the runtime thread) until the backend is inside the slow call.
    tokio::task::spawn_blocking(move || entered_rx.recv_timeout(Duration::from_secs(20)))
        .await
        .unwrap()
        .unwrap();
    // The server answers other requests meanwhile, also another live tool.
    assert_eq!(client.list_all_tools().await.unwrap().len(), 9);
    let search = ok(&client, "se_api_search", json!({"query": "Widget"})).await;
    assert!(search.contains("has not been built yet"), "{search}");
    let list = ok(&client, "se_documents", json!({})).await;
    assert!(list.starts_with("3 open documents:"), "{list}");
    assert!(!slow.is_finished(), "the slow call must still be running");
    release_tx.send(()).unwrap();
    let status = slow.await.unwrap();
    assert!(status.starts_with("Solid Edge: running, attached."), "{status}");
    Arc::try_unwrap(client).ok().unwrap().cancel().await.unwrap();
}

#[test]
fn serve_warns_about_a_bad_timeout_and_lists_nine_tools() {
    let dir = scratch("serve-timeout");
    let mut child = Command::new(env!("CARGO_BIN_EXE_solidedge-mcp"))
        .args(["serve", "--index", dir.join("none.db").to_str().unwrap()])
        .env("SE_MCP_MODE", "readonly")
        .env("SE_MCP_TIMEOUT_MS", "soon")
        .env("LOCALAPPDATA", &dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut stdin = child.stdin.take().unwrap();
    for request in [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "test", "version": "0"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
    ] {
        writeln!(stdin, "{request}").unwrap();
    }
    stdin.flush().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let mut collected = String::new();
    let mut buf = [0u8; 4096];
    while !collected.split_inclusive('\n').any(|l| l.ends_with('\n') && l.contains("\"id\":2")) {
        let n = stdout.read(&mut buf).unwrap();
        assert!(n > 0, "stdout closed early: {collected}");
        collected.push_str(std::str::from_utf8(&buf[..n]).unwrap());
    }
    drop(stdin);
    let output = child.wait_with_output().unwrap();
    let line = collected.lines().find(|l| l.contains("\"id\":2")).unwrap();
    let frame: Value = serde_json::from_str(line).unwrap();
    assert_eq!(frame["result"]["tools"].as_array().unwrap().len(), 9);
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr
            .contains("SE_MCP_TIMEOUT_MS=\"soon\" is not a number of milliseconds; using 10000 ms"),
        "{stderr}"
    );
}
