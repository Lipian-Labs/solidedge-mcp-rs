// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_links` and `se_links_repoint` end to end through rmcp's client, against a stand-in
//! [`Backend`] that answers link trees and repoints from a script, so neither Solid Edge nor
//! Design Manager is needed. The path checks run for real on small files the tests make in a
//! fresh folder (their content is not a model; nothing opens them). Names are invented.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::backend::links::{
    ChangeDone, LinkInfo, LinkTree, LinksRequest, RepointDone, RepointOutcome, RepointSpec,
    WalkStats, plan_changes,
};
use solidedge_mcp::backend::{
    AppStatus, Backend, BackendError, Bom, BomOptions, DialogInfo, DocumentInfo, DocumentList,
    DocumentRead, DocumentRef, FeatureList, ListOptions, OccurrenceOptions, OccurrenceTree, Page,
    PropertySetList, Selection, SetLookup, VariableQuery, VariableTable,
};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{LINKS_REPOINT_TOOL, SdkSettings, ServerOptions, SolidEdgeServer};

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// What the stand-in holds and what it was asked.
    #[derive(Default)]
    pub(crate) struct Script {
        /// The direct links of the one document, as Design Manager would give them.
        pub(crate) links: Vec<Option<String>>,
        /// Answer `links` with this error instead.
        pub(crate) fail: Option<BackendError>,
        pub(crate) asked: Vec<LinksRequest>,
        pub(crate) repoints: Vec<RepointSpec>,
    }

    #[derive(Default)]
    pub(crate) struct StandIn(pub(crate) Mutex<Script>);

    fn none<T>(what: &str) -> Result<T, BackendError> {
        Err(BackendError::Unsupported { what: format!("{what} in this stand-in") })
    }

    impl std::fmt::Debug for StandIn {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("StandIn")
        }
    }

    impl Backend for StandIn {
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

        fn status(&self) -> Result<AppStatus, BackendError> {
            none("the status")
        }

        fn documents(&self, _: ListOptions) -> Result<DocumentList, BackendError> {
            none("documents")
        }

        fn active_document(&self) -> Result<Option<DocumentInfo>, BackendError> {
            none("documents")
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
            none("property sets")
        }

        fn properties(
            &self,
            _: &DocumentRef,
            _: &str,
            _: Page,
        ) -> Result<DocumentRead<SetLookup>, BackendError> {
            none("properties")
        }

        fn variables(
            &self,
            _: &DocumentRef,
            _: &VariableQuery,
        ) -> Result<DocumentRead<VariableTable>, BackendError> {
            none("variables")
        }

        fn occurrences(
            &self,
            _: &DocumentRef,
            _: &OccurrenceOptions,
        ) -> Result<DocumentRead<OccurrenceTree>, BackendError> {
            none("occurrences")
        }

        fn bom(&self, _: &DocumentRef, _: &BomOptions) -> Result<DocumentRead<Bom>, BackendError> {
            none("the bill of materials")
        }

        fn selection(
            &self,
            _: &DocumentRef,
            _: Page,
        ) -> Result<DocumentRead<Selection>, BackendError> {
            none("the selection")
        }

        fn features(
            &self,
            _: &DocumentRef,
            _: Page,
        ) -> Result<DocumentRead<FeatureList>, BackendError> {
            none("features")
        }

        fn modeling_registry(&self) -> solidedge_mcp::backend::Registered {
            solidedge_mcp::backend::Registered::default()
        }

        fn variable_set(
            &self,
            _: &solidedge_mcp::backend::VariableSetSpec,
        ) -> Result<solidedge_mcp::backend::VariableSetDone, BackendError> {
            none("modeling")
        }

        fn part_new(&self) -> Result<solidedge_mcp::backend::NewPart, BackendError> {
            none("modeling")
        }

        fn sketch(
            &self,
            _: &solidedge_mcp::backend::SketchSpec,
        ) -> Result<solidedge_mcp::backend::SketchDone, BackendError> {
            none("modeling")
        }

        fn extrude(
            &self,
            _: &solidedge_mcp::backend::ExtrudeSpec,
        ) -> Result<solidedge_mcp::backend::FeatureDone, BackendError> {
            none("modeling")
        }

        fn revolve(
            &self,
            _: &solidedge_mcp::backend::RevolveSpec,
        ) -> Result<solidedge_mcp::backend::FeatureDone, BackendError> {
            none("modeling")
        }

        fn cut_extrude(
            &self,
            _: &solidedge_mcp::backend::CutExtrudeSpec,
        ) -> Result<solidedge_mcp::backend::CutDone, BackendError> {
            none("modeling")
        }

        fn cut_revolve(
            &self,
            _: &solidedge_mcp::backend::CutRevolveSpec,
        ) -> Result<solidedge_mcp::backend::CutDone, BackendError> {
            none("modeling")
        }

        fn view(
            &self,
            _: &solidedge_mcp::backend::ViewSpec,
        ) -> Result<solidedge_mcp::backend::ViewImage, BackendError> {
            none("modeling")
        }

        fn links(&self, request: &LinksRequest) -> Result<LinkTree, BackendError> {
            let mut script = self.0.lock().unwrap();
            script.asked.push(request.clone());
            if let Some(e) = script.fail.clone() {
                return Err(e);
            }
            let items = script
                .links
                .iter()
                .enumerate()
                .map(|(at, name)| LinkInfo {
                    path: vec![at.wrapping_add(1)],
                    read: true,
                    full_name: name.clone(),
                    status: Some(0),
                    on_disk: Some(true),
                    outside: name.as_deref().is_some_and(|n| n.contains(r"\Orig\")),
                    ..LinkInfo::default()
                })
                .collect();
            Ok(LinkTree {
                root: request.file.clone(),
                root_status: Some(0),
                root_links: Some(script.links.len()),
                items,
                stop: None,
                stats: WalkStats { files: 3, calls: 12, elapsed: Duration::from_millis(9) },
                notes: Vec::new(),
            })
        }

        fn links_repoint(&self, spec: &RepointSpec) -> Result<RepointDone, BackendError> {
            let mut script = self.0.lock().unwrap();
            script.repoints.push(spec.clone());
            let planned = match plan_changes(&spec.file, &script.links, &spec.changes) {
                Ok(planned) => planned,
                Err(reasons) => {
                    let links = script.links.clone();
                    let outcome = RepointOutcome::Refused { reasons, links };
                    return Ok(RepointDone { outcome, notes: Vec::new() });
                }
            };
            if !spec.apply {
                let outcome = RepointOutcome::DryRun { planned };
                return Ok(RepointDone { outcome, notes: Vec::new() });
            }
            let mut done = Vec::new();
            for plan in planned {
                script.links[plan.index] = Some(plan.to.clone());
                done.push(ChangeDone { now: Some(plan.to.clone()), planned: plan });
            }
            let outcome = RepointOutcome::Applied { done, failed: None, not_sent: Vec::new() };
            Ok(RepointDone { outcome, notes: Vec::new() })
        }
    }

    /// A fresh folder with a copied assembly: `Copy\Top.asm`, `Copy\Bracket.par`,
    /// `Copy\Plate.psm`, and the original `Orig\Bracket.par`.
    pub(crate) fn folder(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("mcp-links-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in ["Copy", "Orig"] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        for file in [r"Copy\Top.asm", r"Copy\Bracket.par", r"Copy\Plate.psm", r"Orig\Bracket.par"] {
            std::fs::write(dir.join(file), b"not a model").unwrap();
        }
        dir
    }

    /// The canonical form the tools give `path`, without `\\?\`.
    pub(crate) fn real(path: &Path) -> String {
        let canonical = std::fs::canonicalize(path).unwrap();
        let text = canonical.to_str().unwrap();
        text.strip_prefix(r"\\?\").unwrap_or(text).to_owned()
    }

    /// The stand-in with the copy's two links, the bracket still pointing at the original.
    pub(crate) fn copied(dir: &Path) -> Arc<StandIn> {
        let script = Script {
            links: vec![
                Some(real(&dir.join(r"Orig\Bracket.par"))),
                Some(real(&dir.join(r"Copy\Plate.psm"))),
            ],
            ..Script::default()
        };
        Arc::new(StandIn(Mutex::new(script)))
    }

    pub(crate) async fn connect(
        dir: &Path,
        mode: Mode,
        backend: Arc<dyn Backend>,
    ) -> RunningService<RoleClient, ()> {
        let (client_io, server_io) = tokio::io::duplex(1 << 20);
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

    pub(crate) fn path(dir: &Path, rest: &str) -> String {
        dir.join(rest).to_str().unwrap().to_owned()
    }
}

use support::*;

#[tokio::test]
async fn se_links_is_read_only_everywhere_and_the_repoint_only_in_full_mode() {
    let dir = folder("list");
    for (mode, count) in [(Mode::ReadOnly, 21), (Mode::Engineer, 26), (Mode::Full, 39)] {
        let client = connect(&dir, mode, copied(&dir)).await;
        let tools = client.list_all_tools().await.unwrap();
        assert_eq!(tools.len(), count, "{mode:?}");
        let links = tools.iter().find(|t| t.name == "se_links").unwrap();
        let a = links.annotations.as_ref().unwrap();
        assert_eq!(
            (a.read_only_hint, a.destructive_hint, a.idempotent_hint, a.open_world_hint),
            (Some(true), Some(false), Some(true), Some(false))
        );
        assert!(links.description.as_deref().is_some_and(|d| d.contains("ORIGINAL")));
        let schema = Value::Object((*links.input_schema).clone());
        assert_eq!(schema["properties"]["depth"]["maximum"], json!(10));
        assert_eq!(schema["properties"]["limit"]["maximum"], json!(2000));
        let repoint = tools.iter().find(|t| t.name == LINKS_REPOINT_TOOL);
        assert_eq!(repoint.is_some(), mode == Mode::Full, "{mode:?}");
        if let Some(repoint) = repoint {
            let a = repoint.annotations.as_ref().unwrap();
            assert_eq!(
                (a.read_only_hint, a.destructive_hint, a.idempotent_hint),
                (Some(false), Some(true), Some(false))
            );
            let schema = Value::Object((*repoint.input_schema).clone());
            assert_eq!(schema["properties"]["changes"]["maxItems"], json!(200));
            assert_eq!(schema["properties"]["changes"]["minItems"], json!(1));
        }
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn se_links_shows_the_copy_trap_with_paths_relative_to_the_folder() {
    let dir = folder("tree");
    let backend = copied(&dir);
    let client = connect(&dir, Mode::ReadOnly, backend.clone()).await;
    let args = json!({
        "file": path(&dir, r"Copy\Top.asm"),
        "folder": path(&dir, "Copy"),
        "depth": 2,
        "limit": 50,
    });
    let text = ok(&client, "se_links", args).await;
    let original = real(&dir.join(r"Orig\Bracket.par"));
    assert!(text.contains(&format!("- 1 \"{original}\": found, OUTSIDE the folder")), "{text}");
    assert!(text.contains("- 2 \"Plate.psm\": found\n"), "{text}");
    assert!(text.contains("ORIGINALS"), "{text}");
    assert!(text.contains("1 outside the folder"), "{text}");
    let asked = backend.0.lock().unwrap().asked.clone();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].file, real(&dir.join(r"Copy\Top.asm")));
    assert_eq!(asked[0].folder.as_deref(), Some(real(&dir.join("Copy")).as_str()));
    assert_eq!((asked[0].depth, asked[0].max_files), (2, 51));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn bad_paths_are_refused_before_design_manager_is_asked() {
    let dir = folder("bad");
    let backend = copied(&dir);
    let client = connect(&dir, Mode::Full, backend.clone()).await;
    let relative = err(&client, "se_links", json!({"file": r"Copy\Top.asm"})).await;
    assert!(relative.contains("not an absolute path"), "{relative}");
    let gone = err(&client, "se_links", json!({"file": path(&dir, r"Copy\Gone.asm")})).await;
    assert!(gone.contains("does not exist"), "{gone}");
    let outside = err(
        &client,
        "se_links_repoint",
        json!({
            "file": path(&dir, r"Copy\Top.asm"),
            "folder": path(&dir, "Copy"),
            "changes": [{"from": "Bracket.par", "to": path(&dir, r"Orig\Bracket.par")}],
            "apply": true,
        }),
    )
    .await;
    assert!(outside.starts_with("Nothing was changed"), "{outside}");
    assert!(outside.contains("not inside `folder`"), "{outside}");
    {
        let script = backend.0.lock().unwrap();
        assert!(script.asked.is_empty() && script.repoints.is_empty());
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_repoint_is_a_dry_run_unless_applied() {
    let dir = folder("repoint");
    let backend = copied(&dir);
    let client = connect(&dir, Mode::Full, backend.clone()).await;
    let mut args = json!({
        "file": path(&dir, r"Copy\Top.asm"),
        "folder": path(&dir, "Copy"),
        "changes": [{"from": "Bracket.par", "to": path(&dir, r"Copy\Bracket.par")}],
    });
    let dry = ok(&client, "se_links_repoint", args.clone()).await;
    assert!(dry.starts_with("Dry run: nothing was written."), "{dry}");
    let unchanged = backend.0.lock().unwrap().links[0].clone();
    assert_eq!(unchanged, Some(real(&dir.join(r"Orig\Bracket.par"))));
    args["apply"] = json!(true);
    let applied = ok(&client, "se_links_repoint", args).await;
    let copy = real(&dir.join(r"Copy\Bracket.par"));
    assert!(applied.starts_with("Changed 1 of 1 link"), "{applied}");
    assert!(applied.contains(&format!("-> \"{copy}\"")), "{applied}");
    assert!(applied.contains("To go back"), "{applied}");
    let repoints = backend.0.lock().unwrap().repoints.clone();
    assert_eq!(repoints.iter().map(|r| r.apply).collect::<Vec<_>>(), [false, true]);
    assert_eq!(repoints[1].changes[0].to, copy);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_change_that_names_no_link_is_refused_with_the_links() {
    let dir = folder("refused");
    let client = connect(&dir, Mode::Full, copied(&dir)).await;
    let text = err(
        &client,
        "se_links_repoint",
        json!({
            "file": path(&dir, r"Copy\Top.asm"),
            "folder": path(&dir, "Copy"),
            "changes": [{"from": "Nut.par", "to": path(&dir, r"Copy\Bracket.par")}],
            "apply": true,
        }),
    )
    .await;
    assert!(text.contains("\"Nut.par\" names none"), "{text}");
    assert!(text.contains("The file's 2 links:"), "{text}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_missing_design_manager_is_said_in_words() {
    let dir = folder("missing");
    let backend = copied(&dir);
    backend.0.lock().unwrap().fail = Some(BackendError::Unsupported {
        what: "Design Manager (DesignManager.Application), which is not registered".to_owned(),
    });
    let client = connect(&dir, Mode::ReadOnly, backend).await;
    let text = err(&client, "se_links", json!({"file": path(&dir, r"Copy\Top.asm")})).await;
    assert!(text.contains("Design Manager"), "{text}");
    client.cancel().await.unwrap();
}
