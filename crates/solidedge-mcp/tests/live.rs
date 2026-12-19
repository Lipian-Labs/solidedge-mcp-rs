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
    ActiveDocument, AppStatus, Backend, BackendError, DialogInfo, DocumentInfo, DocumentKind,
    DocumentList, ListOptions,
};
use solidedge_mcp::backend::{
    Bom, BomOptions, DocumentRead, DocumentRef, FeatureList, OccurrenceOptions, OccurrenceTree,
    Page, PropertySetList, Selection, SetLookup, VariableQuery, VariableTable,
};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{
    DOCUMENT_TOOLS, MODELING_TOOLS, SdkSettings, ServerOptions, SolidEdgeServer,
};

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
        /// When set, the next call signals `entered` and waits for `release`.
        pub(crate) gate: Option<(Sender<()>, Receiver<()>)>,
        /// The `offset`, `limit` and `with_paths` of each `documents` call.
        pub(crate) asked: Vec<ListOptions>,
        /// What the dialog probe answers (no dialog when unset).
        pub(crate) dialog: Option<DialogInfo>,
        /// The call timeout (10 s when unset).
        pub(crate) timeout: Option<Duration>,
        /// Documents `documents` reports as unreadable, by position.
        pub(crate) unreadable: Vec<usize>,
    }

    /// A [`Backend`] with scripted answers and failures.
    #[derive(Debug, Default)]
    pub(crate) struct StandIn(pub(crate) Mutex<Script>);

    impl StandIn {
        /// Wait at the gate when one is set, then return the scripted failure, if any.
        fn enter(&self) -> Option<BackendError> {
            let gate = self.0.lock().unwrap().gate.take();
            if let Some((entered, release)) = gate {
                entered.send(()).unwrap();
                release.recv_timeout(Duration::from_secs(20)).unwrap();
            }
            let mut s = self.0.lock().unwrap();
            s.fail_once.pop_front().or_else(|| s.fail.clone())
        }
    }

    impl Backend for StandIn {
        fn status(&self) -> Result<AppStatus, BackendError> {
            if let Some(e) = self.enter() {
                return Err(e);
            }
            Ok(self.0.lock().unwrap().app.clone().unwrap())
        }

        fn documents(&self, options: ListOptions) -> Result<DocumentList, BackendError> {
            if let Some(e) = self.enter() {
                return Err(e);
            }
            let mut s = self.0.lock().unwrap();
            s.asked.push(options);
            let mut unreadable = 0;
            let items = s
                .docs
                .iter()
                .enumerate()
                .skip(options.offset)
                .take(options.limit)
                .map(|(at, d)| {
                    if s.unreadable.contains(&at) {
                        unreadable = usize::saturating_add(unreadable, 1);
                        return DocumentInfo::default();
                    }
                    let mut d = d.clone();
                    if !options.with_paths {
                        d.full_path = None;
                    }
                    d
                })
                .collect();
            Ok(DocumentList { total: s.docs.len(), offset: options.offset, items, unreadable })
        }

        fn active_document(&self) -> Result<Option<DocumentInfo>, BackendError> {
            if let Some(e) = self.enter() {
                return Err(e);
            }
            Ok(self.0.lock().unwrap().docs.iter().find(|d| d.active == Some(true)).cloned())
        }

        fn dialog(&self) -> DialogInfo {
            self.0.lock().unwrap().dialog.clone().unwrap_or(DialogInfo::None)
        }

        fn call_timeout(&self) -> Duration {
            self.0.lock().unwrap().timeout.unwrap_or(Duration::from_secs(10))
        }

        fn alerts(&self) -> Result<Option<bool>, BackendError> {
            Ok(Some(true))
        }

        // se_properties and se_variables are tested end to end in `live_properties.rs`; here
        // they only need to exist.
        fn property_sets(
            &self,
            _: &DocumentRef,
            _: Page,
        ) -> Result<DocumentRead<PropertySetList>, BackendError> {
            Err(BackendError::Unsupported { what: "property sets in this stand-in".into() })
        }

        fn properties(
            &self,
            _: &DocumentRef,
            _: &str,
            _: Page,
        ) -> Result<DocumentRead<SetLookup>, BackendError> {
            Err(BackendError::Unsupported { what: "properties in this stand-in".into() })
        }

        fn variables(
            &self,
            _: &DocumentRef,
            _: &VariableQuery,
        ) -> Result<DocumentRead<VariableTable>, BackendError> {
            Err(BackendError::Unsupported { what: "variables in this stand-in".into() })
        }

        // se_occurrences and se_bom are tested end to end in `live_occurrences.rs`.
        fn occurrences(
            &self,
            _: &DocumentRef,
            _: &OccurrenceOptions,
        ) -> Result<DocumentRead<OccurrenceTree>, BackendError> {
            Err(BackendError::Unsupported { what: "occurrences in this stand-in".into() })
        }

        fn bom(&self, _: &DocumentRef, _: &BomOptions) -> Result<DocumentRead<Bom>, BackendError> {
            Err(BackendError::Unsupported { what: "a bill of materials in this stand-in".into() })
        }

        fn selection(
            &self,
            _: &DocumentRef,
            _: Page,
        ) -> Result<DocumentRead<Selection>, BackendError> {
            Err(BackendError::Unsupported { what: "the selection in this stand-in".into() })
        }

        fn features(
            &self,
            _: &DocumentRef,
            _: Page,
        ) -> Result<DocumentRead<FeatureList>, BackendError> {
            Err(BackendError::Unsupported { what: "features in this stand-in".into() })
        }

        // The modeling tools are tested end to end in `live_modeling.rs`.
        fn modeling_registry(&self) -> solidedge_mcp::backend::Registered {
            solidedge_mcp::backend::Registered::default()
        }

        fn variable_set(
            &self,
            _: &solidedge_mcp::backend::VariableSetSpec,
        ) -> Result<solidedge_mcp::backend::VariableSetDone, BackendError> {
            Err(BackendError::Unsupported { what: "modeling in this stand-in".into() })
        }

        fn part_new(&self) -> Result<solidedge_mcp::backend::NewPart, BackendError> {
            Err(BackendError::Unsupported { what: "modeling in this stand-in".into() })
        }

        fn sketch(
            &self,
            _: &solidedge_mcp::backend::SketchSpec,
        ) -> Result<solidedge_mcp::backend::SketchDone, BackendError> {
            Err(BackendError::Unsupported { what: "modeling in this stand-in".into() })
        }

        fn extrude(
            &self,
            _: &solidedge_mcp::backend::ExtrudeSpec,
        ) -> Result<solidedge_mcp::backend::FeatureDone, BackendError> {
            Err(BackendError::Unsupported { what: "modeling in this stand-in".into() })
        }

        fn revolve(
            &self,
            _: &solidedge_mcp::backend::RevolveSpec,
        ) -> Result<solidedge_mcp::backend::FeatureDone, BackendError> {
            Err(BackendError::Unsupported { what: "modeling in this stand-in".into() })
        }

        fn cut_extrude(
            &self,
            _: &solidedge_mcp::backend::CutExtrudeSpec,
        ) -> Result<solidedge_mcp::backend::CutDone, BackendError> {
            Err(BackendError::Unsupported { what: "modeling in this stand-in".into() })
        }

        fn cut_revolve(
            &self,
            _: &solidedge_mcp::backend::CutRevolveSpec,
        ) -> Result<solidedge_mcp::backend::CutDone, BackendError> {
            Err(BackendError::Unsupported { what: "modeling in this stand-in".into() })
        }

        fn view(
            &self,
            _: &solidedge_mcp::backend::ViewSpec,
        ) -> Result<solidedge_mcp::backend::ViewImage, BackendError> {
            Err(BackendError::Unsupported { what: "modeling in this stand-in".into() })
        }

        fn drawing(
            &self,
            _: &solidedge_mcp::backend::DrawingSpec,
        ) -> Result<solidedge_mcp::backend::DrawingDone, BackendError> {
            Err(BackendError::Unsupported { what: "modeling in this stand-in".into() })
        }

        fn drives(
            &self,
            _: &DocumentRef,
            _: &solidedge_mcp::backend::drives::DrivesOptions,
        ) -> Result<solidedge_mcp::backend::drives::DrivesRead, BackendError> {
            Err(BackendError::Unsupported { what: "se_drives in this stand-in".into() })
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
            dialog: DialogInfo::None,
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
        expected.extend([
            "se_bom",
            "se_call",
            "se_data_files",
            "se_document",
            "se_documents",
            "se_drives",
            "se_features",
            "se_get",
            "se_items",
            "se_links",
            "se_occurrences",
            "se_properties",
            "se_release",
            "se_selection",
            "se_status",
            "se_update_status",
            "se_variables",
        ]);
        if install {
            expected.push("se_sdk_install");
            expected.extend(DOCUMENT_TOOLS);
        }
        if mode == Mode::Full {
            expected.extend(MODELING_TOOLS);
            expected.extend(["se_links_repoint", "se_set"]);
        }
        expected.sort_unstable();
        assert_eq!(names, expected, "{mode:?}");
        for name in [
            "se_status",
            "se_documents",
            "se_document",
            "se_properties",
            "se_variables",
            "se_occurrences",
            "se_bom",
            "se_selection",
            "se_features",
            "se_drives",
            "se_links",
            "se_items",
            "se_data_files",
        ] {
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
         Dialog: none open\n\
         Permission mode: readonly\n\
         API index: not built yet; build it with: solidedge-mcp index build\n\
         Audit log: off\n\
         Alerts: on\n\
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
         API index: not built yet; build it with: solidedge-mcp index build\n\
         Audit log: off\n\
         Alerts: unknown (not attached to Solid Edge)\n"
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
async fn busy_and_timeout_say_what_the_dialog_probe_found() {
    let backend = three_documents();
    {
        let mut s = backend.0.lock().unwrap();
        s.fail =
            Some(BackendError::Busy { detail: "it refused Application.Name for 9000 ms".into() });
        s.dialog = Some(DialogInfo::Modal {
            title: "Unsaved\u{7} changes".into(),
            title_cut: false,
            class: "#32770".into(),
        });
    }
    let client = connect("busy", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let status = ok(&client, "se_status", json!({})).await;
    assert!(
        status.starts_with(
            "Solid Edge: busy (it refused Application.Name for 9000 ms).\nSolid Edge is showing a \
             dialog titled \"Unsaved\\u{7} changes\" (window class #32770); close it, then try \
             again.\n"
        ),
        "{status}"
    );
    assert_eq!(
        err(&client, "se_documents", json!({})).await,
        "Solid Edge is busy (it refused Application.Name for 9000 ms). Solid Edge is showing a \
         dialog titled \"Unsaved\\u{7} changes\" (window class #32770); close it, then try again."
    );
    {
        let mut s = backend.0.lock().unwrap();
        s.fail = Some(BackendError::Timeout {
            what: "Documents.Count".into(),
            waited: Duration::from_millis(10_000),
        });
        s.dialog = Some(DialogInfo::None);
    }
    let status = ok(&client, "se_status", json!({})).await;
    assert!(
        status.starts_with(
            "Solid Edge: no answer to Documents.Count within 10000 ms (SE_MCP_TIMEOUT_MS).\nNo \
             dialog was detected; it may be busy with a long operation. Try again when it is \
             idle.\n"
        ),
        "{status}"
    );
    assert_eq!(
        err(&client, "se_document", json!({})).await,
        "Solid Edge did not answer Documents.Count within 10000 ms (SE_MCP_TIMEOUT_MS). No dialog \
         was detected; it may be busy with a long operation. Try again when it is idle."
    );
    backend.0.lock().unwrap().dialog = Some(DialogInfo::Disabled);
    assert!(
        err(&client, "se_document", json!({"name": "x.par"}))
            .await
            .ends_with("Its main window is disabled, though no dialog of it was found; finish what is open in Solid Edge, then try again.")
    );
    // A successful status shows the probe too.
    {
        let mut s = backend.0.lock().unwrap();
        s.fail = None;
        s.app.as_mut().unwrap().dialog = DialogInfo::Hung;
    }
    let status = ok(&client, "se_status", json!({})).await;
    assert!(status.contains("\nDialog: unknown; the main window is not responding\n"), "{status}");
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
    assert!(text.starts_with("250 open documents; documents 1 to 200 (offset 0):\n"), "{text}");
    assert_eq!(text.lines().filter(|l| l.starts_with("- ")).count(), 200);
    assert!(text.contains("- \"Part199.par\": part\n"), "{text}");
    assert!(!text.contains("Part200.par"), "{text}");
    assert!(
        text.contains("More: documents 201 to 250 are not shown; call again with offset=200.\n"),
        "{text}"
    );
    let text = ok(&client, "se_documents", json!({"offset": 200})).await;
    assert!(text.starts_with("250 open documents; documents 201 to 250 (offset 200):\n"), "{text}");
    assert!(text.contains("- \"Part200.par\": part\n"), "{text}");
    assert!(!text.contains("More:"), "{text}");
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
            ListOptions { offset: 0, limit: 200, with_paths: false },
            ListOptions { offset: 200, limit: 200, with_paths: false },
            ListOptions { offset: 0, limit: 1000, with_paths: false },
            ListOptions { offset: 0, limit: 1, with_paths: false },
            ListOptions { offset: 0, limit: 1000, with_paths: true },
        ]
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn long_names_page_by_offset_on_row_boundaries() {
    let backend = three_documents();
    let names: Vec<String> = (0..200).map(|i| format!("{i:03}{}", "W".repeat(197))).collect();
    backend.0.lock().unwrap().docs =
        names.iter().map(|n| doc(n, DocumentKind::Part, false, "")).collect();
    let client = connect("pages", Mode::ReadOnly, backend).await;
    let mut seen = Vec::new();
    let mut offset = 0usize;
    let mut pages = 0;
    loop {
        let text = ok(&client, "se_documents", json!({"offset": offset})).await;
        pages += 1;
        assert!(text.chars().count() <= 24_000, "page {pages}: {}", text.chars().count());
        assert!(!text.contains("[Result cut"), "the generic cap must not cut it");
        let rows: Vec<&str> = text.lines().filter(|l| l.starts_with("- ")).collect();
        assert!(rows.iter().all(|r| r.ends_with("\": part")), "a row was cut");
        let first = offset + 1;
        let last = offset + rows.len();
        assert!(
            text.starts_with(&format!(
                "200 open documents; documents {first} to {last} (offset {offset}):\n"
            )),
            "{}",
            text.lines().next().unwrap()
        );
        seen.extend(rows.iter().map(|r| r[3..203].to_owned()));
        assert!(
            text.ends_with(
                "Next: se_document with `name` shows one document with its full path.\n"
            )
        );
        if last == 200 {
            assert!(!text.contains("More:"));
            break;
        }
        assert!(
            text.contains(&format!(
                "More: documents {} to 200 are not shown (this answer reached its size limit); \
                 call again with offset={last}.\n",
                last + 1
            )),
            "{text}"
        );
        offset = last;
    }
    assert!(pages >= 2, "{pages}");
    assert_eq!(seen, names, "every document exactly once, in order");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_bare_name_needs_a_complete_search() {
    let backend = three_documents();
    {
        let mut s = backend.0.lock().unwrap();
        for i in 0..1002 {
            s.docs.push(doc(
                &format!("P{i}.par"),
                DocumentKind::Part,
                false,
                &format!("C:\\P\\P{i}.par"),
            ));
        }
    }
    let client =
        connect("incomplete", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    assert_eq!(
        err(&client, "se_document", json!({"name": "widget.par"})).await,
        "\"widget.par\" matches one open document, but only 1000 of the 1005 open documents were \
         searched, so another may have the same name. Call again with `name` set to its full \
         path: C:\\Work\\Widget.par"
    );
    let one = ok(&client, "se_document", json!({"name": "C:\\Work\\Widget.par"})).await;
    assert!(one.starts_with("Document \"Widget.par\"\n"), "{one}");
    let none = err(&client, "se_document", json!({"name": "P1001.par"})).await;
    assert!(none.contains(" Only 1000 of the 1005 open documents were searched."), "{none}");
    // A complete list with an unreadable document is incomplete too.
    {
        let mut s = backend.0.lock().unwrap();
        s.docs.truncate(3);
        s.unreadable = vec![2];
    }
    assert_eq!(
        err(&client, "se_document", json!({"name": "Frame.asm"})).await,
        "\"Frame.asm\" matches one open document, but only 2 of the 3 open documents were \
         searched (1 could not be read), so another may have the same name. Call again with \
         `name` set to its full path: C:\\Work\\Frame.asm"
    );
    backend.0.lock().unwrap().unreadable.clear();
    assert!(
        ok(&client, "se_document", json!({"name": "Frame.asm"}))
            .await
            .starts_with("Document \"Frame.asm\"")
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
    // The server answers other requests meanwhile.
    assert_eq!(client.list_all_tools().await.unwrap().len(), 23);
    let search = ok(&client, "se_api_search", json!({"query": "Widget"})).await;
    assert!(search.contains("has not been built yet"), "{search}");
    // Another live call waits for its turn (live calls run one at a time) ...
    let queued = {
        let client = Arc::clone(&client);
        tokio::spawn(async move { ok(&client, "se_documents", json!({})).await })
    };
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!queued.is_finished(), "a second live call must wait for the first");
    assert!(!slow.is_finished(), "the slow call must still be running");
    // ... and runs once the first is done.
    release_tx.send(()).unwrap();
    let status = slow.await.unwrap();
    assert!(status.starts_with("Solid Edge: running, attached."), "{status}");
    assert!(queued.await.unwrap().starts_with("3 open documents:"));
    Arc::try_unwrap(client).ok().unwrap().cancel().await.unwrap();
}

#[tokio::test]
async fn overlapping_live_calls_are_bounded_and_the_rest_answer_busy() {
    let backend = three_documents();
    let (entered_tx, entered_rx) = channel();
    let (release_tx, release_rx) = channel();
    {
        let mut s = backend.0.lock().unwrap();
        s.gate = Some((entered_tx, release_rx));
        s.timeout = Some(Duration::from_millis(1500));
        s.dialog = Some(DialogInfo::Modal {
            title: "Options".into(),
            title_cut: false,
            class: "#32770".into(),
        });
    }
    let client = Arc::new(connect("admission", Mode::Engineer, backend).await);
    let first = {
        let client = Arc::clone(&client);
        tokio::spawn(async move { ok(&client, "se_status", json!({})).await })
    };
    tokio::task::spawn_blocking(move || entered_rx.recv_timeout(Duration::from_secs(20)))
        .await
        .unwrap()
        .unwrap();
    // Four more live calls while the first is stuck.
    let more: Vec<_> = (0..4)
        .map(|_| {
            let client = Arc::clone(&client);
            tokio::spawn(async move { err(&client, "se_documents", json!({})).await })
        })
        .collect();
    // The lookup tools and the install tool (blocking pool) still answer at once.
    let search = ok(&client, "se_api_search", json!({"query": "Widget"})).await;
    assert!(search.contains("has not been built yet"), "{search}");
    let install =
        call(&client, "se_sdk_install", json!({"sources": ["C:\\se-mcp-test-missing\\sdk.zip"]}))
            .await;
    assert!(!text(&install).is_empty());
    // Two are refused at once, two wait for the call timeout; all four say busy and what the
    // dialog probe found, while the first call still holds Solid Edge.
    let mut answers = Vec::new();
    for task in more {
        answers.push(tokio::time::timeout(Duration::from_secs(10), task).await.unwrap().unwrap());
    }
    assert!(!first.is_finished());
    let probe = "Solid Edge is showing a dialog titled \"Options\" (window class #32770); close \
                 it, then try again.";
    let refused = format!(
        "Solid Edge is busy (this server is already reading it for another request and 2 more \
         are waiting). {probe}"
    );
    let waited = format!(
        "Solid Edge is busy (this server's read for another request was still running after \
         1500 ms). {probe}"
    );
    assert_eq!(answers.iter().filter(|a| **a == refused).count(), 2, "{answers:#?}");
    assert_eq!(answers.iter().filter(|a| **a == waited).count(), 2, "{answers:#?}");
    release_tx.send(()).unwrap();
    assert!(first.await.unwrap().starts_with("Solid Edge: running, attached."));
    // Every slot was given back.
    for _ in 0..3 {
        assert!(ok(&client, "se_documents", json!({})).await.starts_with("3 open documents:"));
    }
    Arc::try_unwrap(client).ok().unwrap().cancel().await.unwrap();
}

#[test]
fn serve_warns_about_a_bad_timeout_and_lists_every_read_only_tool() {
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
    assert_eq!(frame["result"]["tools"].as_array().unwrap().len(), 23);
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr
            .contains("SE_MCP_TIMEOUT_MS=\"soon\" is not a number of milliseconds; using 10000 ms"),
        "{stderr}"
    );
}
