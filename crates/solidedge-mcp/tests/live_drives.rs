// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_drives` end to end through rmcp's client, against a stand-in [`Backend`] that holds
//! the read of three open documents and records the document each call asked for, so no
//! Solid Edge is needed. Checks: the tool is listed read-only in every mode with its limits,
//! the overview puts the loop first and shows file names only, `document` picks the asked
//! document, `name` and `formula` reach the text, refused arguments call nothing, and a
//! backend error is an error result. Every name and path is invented.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::backend::drives::{
    DriveDocument, DriveEntry, DriveStats, DrivesOptions, DrivesRead, TableState,
};
use solidedge_mcp::backend::{
    AppStatus, Backend, BackendError, Bom, BomOptions, CutDone, CutExtrudeSpec, CutRevolveSpec,
    DialogInfo, DocumentInfo, DocumentKind, DocumentList, DocumentRead, DocumentRef, ExtrudeSpec,
    FeatureDone, FeatureList, ListOptions, NewPart, OccurrenceOptions, OccurrenceTree, Page,
    PropertySetList, Registered, RevolveSpec, Selection, SetLookup, SketchDone, SketchSpec,
    VariableQuery, VariableSetDone, VariableSetSpec, VariableTable, ViewImage, ViewSpec,
};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// What the stand-in holds and saw.
    #[derive(Debug)]
    pub(crate) struct Script {
        /// The read every `drives` call answers (its focus set by the target).
        pub(crate) read: DrivesRead,
        /// The documents each `drives` call asked for.
        pub(crate) targets: Vec<DocumentRef>,
        /// An error every `drives` call answers instead.
        pub(crate) fail: Option<BackendError>,
    }

    /// A [`Backend`] that lists documents and answers `drives`, in memory.
    #[derive(Debug)]
    pub(crate) struct StandIn(pub(crate) Mutex<Script>);

    fn unsupported<T>(what: &str) -> Result<T, BackendError> {
        Err(BackendError::Unsupported { what: format!("{what} in this stand-in") })
    }

    type E<'a> = (&'a str, &'a str, &'a str);

    fn doc(index: usize, path: &str, kind: DocumentKind, entries: &[E<'_>]) -> DriveDocument {
        let mut d = DriveDocument::new(Some(index), TableState::Read);
        d.name = Some(path.rsplit('\\').next().unwrap().to_owned());
        d.full_path = Some(path.to_owned());
        d.kind = Some(kind);
        d.total = entries.len();
        d.entries = entries
            .iter()
            .map(|(name, system, formula)| DriveEntry {
                name: Some((*name).to_owned()),
                system_name: Some((*system).to_owned()),
                formula: Some((*formula).to_owned()),
                value: Some(0.25),
                units: Some(1),
            })
            .collect();
        d
    }

    /// Top.asm and Post.par link to each other's variables (a loop across two files);
    /// Plate.psm follows Top.asm's input.
    pub(crate) fn workshop() -> Arc<StandIn> {
        let top = [("Width", "V1", ""), ("A1_Width", "V4454", "@'C:\\Shop\\Post.par'!'10'")];
        let post = [("REF_W", "V16", "@'C:\\Shop\\Top.asm'!'1166' / 2")];
        let plate = [("Edge", "V5", "@'C:\\Shop\\Top.asm'!'1' + 1")];
        let documents = vec![
            doc(0, "C:\\Shop\\Top.asm", DocumentKind::Assembly, &top),
            doc(1, "C:\\Shop\\Post.par", DocumentKind::Part, &post),
            doc(2, "C:\\Shop\\Plate.psm", DocumentKind::SheetMetal, &plate),
        ];
        let read = DrivesRead { open: 3, documents, stopped: None, stats: DriveStats::default() };
        Arc::new(StandIn(Mutex::new(Script { read, targets: Vec::new(), fail: None })))
    }

    /// The documents each `drives` call asked for.
    pub(crate) fn targets(backend: &StandIn) -> Vec<DocumentRef> {
        backend.0.lock().unwrap().targets.clone()
    }

    impl Backend for StandIn {
        fn drawing(
            &self,
            _: &solidedge_mcp::backend::DrawingSpec,
        ) -> Result<solidedge_mcp::backend::DrawingDone, BackendError> {
            Err(BackendError::Unsupported { what: "modeling in this stand-in".into() })
        }

        fn status(&self) -> Result<AppStatus, BackendError> {
            unsupported("the status")
        }

        fn documents(&self, options: ListOptions) -> Result<DocumentList, BackendError> {
            let s = self.0.lock().unwrap();
            let items: Vec<DocumentInfo> = s
                .read
                .documents
                .iter()
                .map(|d| DocumentInfo {
                    name: d.name.clone(),
                    kind: d.kind,
                    modified: Some(false),
                    read_only: Some(false),
                    active: Some(d.index == Some(0)),
                    full_path: if options.with_paths { d.full_path.clone() } else { None },
                })
                .collect();
            Ok(DocumentList { total: items.len(), offset: 0, items, unreadable: 0 })
        }

        fn active_document(&self) -> Result<Option<DocumentInfo>, BackendError> {
            unsupported("the active document")
        }

        fn dialog(&self) -> DialogInfo {
            DialogInfo::None
        }

        fn call_timeout(&self) -> Duration {
            Duration::from_secs(10)
        }

        fn property_sets(
            &self,
            _: &DocumentRef,
            _: Page,
        ) -> Result<DocumentRead<PropertySetList>, BackendError> {
            unsupported("property sets")
        }

        fn properties(
            &self,
            _: &DocumentRef,
            _: &str,
            _: Page,
        ) -> Result<DocumentRead<SetLookup>, BackendError> {
            unsupported("properties")
        }

        fn variables(
            &self,
            _: &DocumentRef,
            _: &VariableQuery,
        ) -> Result<DocumentRead<VariableTable>, BackendError> {
            unsupported("variables")
        }

        fn occurrences(
            &self,
            _: &DocumentRef,
            _: &OccurrenceOptions,
        ) -> Result<DocumentRead<OccurrenceTree>, BackendError> {
            unsupported("occurrences")
        }

        fn bom(&self, _: &DocumentRef, _: &BomOptions) -> Result<DocumentRead<Bom>, BackendError> {
            unsupported("a bill of materials")
        }

        fn selection(
            &self,
            _: &DocumentRef,
            _: Page,
        ) -> Result<DocumentRead<Selection>, BackendError> {
            unsupported("the selection")
        }

        fn features(
            &self,
            _: &DocumentRef,
            _: Page,
        ) -> Result<DocumentRead<FeatureList>, BackendError> {
            unsupported("the feature list")
        }

        fn modeling_registry(&self) -> Registered {
            Registered::default()
        }

        fn variable_set(&self, _: &VariableSetSpec) -> Result<VariableSetDone, BackendError> {
            unsupported("variable_set")
        }

        fn part_new(&self) -> Result<NewPart, BackendError> {
            unsupported("part_new")
        }

        fn sketch(&self, _: &SketchSpec) -> Result<SketchDone, BackendError> {
            unsupported("sketch")
        }

        fn extrude(&self, _: &ExtrudeSpec) -> Result<FeatureDone, BackendError> {
            unsupported("extrude")
        }

        fn revolve(&self, _: &RevolveSpec) -> Result<FeatureDone, BackendError> {
            unsupported("revolve")
        }

        fn cut_extrude(&self, _: &CutExtrudeSpec) -> Result<CutDone, BackendError> {
            unsupported("cut_extrude")
        }

        fn cut_revolve(&self, _: &CutRevolveSpec) -> Result<CutDone, BackendError> {
            unsupported("cut_revolve")
        }

        fn view(&self, _: &ViewSpec) -> Result<ViewImage, BackendError> {
            unsupported("view")
        }

        fn drives(
            &self,
            document: &DocumentRef,
            _: &DrivesOptions,
        ) -> Result<DrivesRead, BackendError> {
            let mut s = self.0.lock().unwrap();
            s.targets.push(document.clone());
            if let Some(e) = s.fail.clone() {
                return Err(e);
            }
            let focus = match document {
                DocumentRef::Active => 0,
                DocumentRef::At { index, .. } => *index,
            };
            let mut read = s.read.clone();
            for d in &mut read.documents {
                d.focus = d.index == Some(focus);
            }
            Ok(read)
        }
    }

    pub(crate) async fn connect(
        name: &str,
        mode: Mode,
        backend: Arc<dyn Backend>,
    ) -> RunningService<RoleClient, ()> {
        let (client_io, server_io) = tokio::io::duplex(1 << 20);
        // No index is needed: this tool never opens it.
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("mcp-drives-{name}"));
        let options = ServerOptions {
            index: dir.join("none.db"),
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

    pub(crate) async fn ok(client: &RunningService<RoleClient, ()>, args: Value) -> String {
        let result = call(client, "se_drives", args.clone()).await;
        assert_ne!(result.is_error, Some(true), "{args}: {}", text(&result));
        text(&result)
    }

    pub(crate) async fn err(client: &RunningService<RoleClient, ()>, args: Value) -> String {
        let result = call(client, "se_drives", args.clone()).await;
        assert_eq!(result.is_error, Some(true), "{args}: {}", text(&result));
        text(&result)
    }
}

use support::*;

#[tokio::test]
async fn the_tool_is_listed_read_only_in_every_mode_with_its_limits() {
    for (mode, count) in [(Mode::ReadOnly, 20), (Mode::Engineer, 24), (Mode::Full, 37)] {
        let client = connect("list", mode, workshop()).await;
        let tools = client.list_all_tools().await.unwrap();
        assert_eq!(tools.len(), count, "{mode:?}");
        let tool = tools.iter().find(|t| t.name == "se_drives").unwrap();
        let a = tool.annotations.as_ref().unwrap();
        assert_eq!(
            (a.read_only_hint, a.destructive_hint, a.idempotent_hint, a.open_world_hint),
            (Some(true), Some(false), Some(true), Some(false))
        );
        assert!(a.title.is_some());
        let schema = Value::Object((*tool.input_schema).clone());
        assert_eq!(schema["properties"]["limit"]["maximum"], json!(1000));
        assert_eq!(schema["properties"]["depth"]["maximum"], json!(10));
        assert_eq!(schema["properties"]["document"]["maxLength"], json!(2048));
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn the_overview_puts_the_loop_first_with_file_names_only() {
    let backend = workshop();
    let client = connect("overview", Mode::ReadOnly, backend.clone()).await;
    let out = ok(&client, json!({})).await;
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(
        lines[0],
        "What drives what among the variables and dimensions of 3 open documents."
    );
    assert!(lines[1].starts_with("LOOPS: 1 found."), "{out}");
    assert!(out.contains("Top.asm: A1_Width -> Post.par: REF_W -> Top.asm: A1_Width"), "{out}");
    assert!(out.contains("- Top.asm: Width = 0.25 (distance), used by 1\n"), "{out}");
    assert!(!out.contains("C:\\"), "{out}");
    assert_eq!(targets(&backend), [DocumentRef::Active]);
    let out = ok(&client, json!({"paths": true})).await;
    assert!(out.contains("C:\\Shop\\Top.asm: A1_Width"), "{out}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_named_document_and_entry_show_the_trees_and_the_check() {
    let backend = workshop();
    let client = connect("name", Mode::ReadOnly, backend.clone()).await;
    let out = ok(&client, json!({"document": "post.PAR", "name": "ref_w", "depth": 2})).await;
    let first = "Post.par: REF_W = 0.25 (distance); formula \"@'Top.asm'!'1166' / 2\"\n";
    assert!(out.starts_with(first), "{out}");
    assert!(out.contains("What drives it (what its formula uses), 2 level(s):\n"), "{out}");
    let target = &targets(&backend)[0];
    assert!(matches!(target, DocumentRef::At { index: 1, .. }), "{target:?}");
    let args = json!({"name": "Width", "formula": "@'C:\\Shop\\Plate.psm'!'5' * 2"});
    let out = ok(&client, args).await;
    assert!(out.contains("CHECK: Giving Top.asm: Width the formula"), "{out}");
    assert!(out.contains("Solid Edge would accept it without a word"), "{out}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn refused_arguments_call_nothing_and_errors_are_error_results() {
    let backend = workshop();
    let client = connect("refused", Mode::ReadOnly, backend.clone()).await;
    let text = err(&client, json!({"formula": "Width"})).await;
    assert!(text.contains("`formula` needs `name`"), "{text}");
    let text = err(&client, json!({"name": "Width", "formula": "  "})).await;
    assert!(text.contains("blank"), "{text}");
    assert!(targets(&backend).is_empty());
    let text = err(&client, json!({"name": "Nope"})).await;
    assert!(text.starts_with("No variable or dimension named \"Nope\""), "{text}");
    backend.0.lock().unwrap().fail =
        Some(BackendError::NotRunning { detail: "no running Solid Edge to attach to".into() });
    let text = err(&client, json!({})).await;
    assert!(text.starts_with("Solid Edge is not running"), "{text}");
    client.cancel().await.unwrap();
}
