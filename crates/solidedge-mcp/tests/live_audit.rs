// SPDX-License-Identifier: MIT OR Apache-2.0
//! The audit log end to end through rmcp's client, against the stand-in [`Backend`] of
//! `live_modeling.rs` (an in-memory registry that records every changing call), each test with
//! a scratch log folder of its own. Checks: one write call gives exactly two lines (parsed, and
//! the whole start and end lines with the time and duration masked), read tools give none, a dry
//! run, refused arguments and an error result are logged, a folder that cannot be created
//! refuses the write and sends nothing, a long argument is cut, a newline in an argument stays
//! inside its line, a full file rolls over to the next, and every tool that is not annotated
//! read-only is audited. Every name is invented.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::audit::{APPLY_GATED_TOOLS, AuditFolder, AuditSetting, DRY_RUN_TOOLS};
use solidedge_mcp::backend::constraints::ConstraintReport;
use solidedge_mcp::backend::view::PNG_SIGNATURE;
use solidedge_mcp::backend::{
    AppStatus, Backend, BackendError, Bom, BomOptions, CutDone, CutExtrudeSpec, CutRevolveSpec,
    DialogInfo, DocId, DocumentInfo, DocumentKind, DocumentList, DocumentRead, DocumentRef,
    ExtrudeSpec, FeatureDone, FeatureInfo, FeatureList, FeatureStatus, ListOptions, ModelingMode,
    NewPart, OccurrenceOptions, OccurrenceTree, Page, PropertySetList, Registered, RevolveSpec,
    Selection, SetLookup, SketchDone, SketchId, SketchSpec, Text, VariableQuery, VariableSetDone,
    VariableSetSpec, VariableTable, ViewImage, ViewSpec,
};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{
    DOCUMENT_TOOLS, INSTALL_TOOL, LINKS_REPOINT_TOOL, MODELING_TOOLS, SET_TOOL, SdkSettings,
    ServerOptions, SolidEdgeServer,
};

/// Cubic metres per cubic inch (the stand-in reports volumes with it).
const M3_PER_CUBIC_INCH: f64 = 1.0 / 61_023.744_094_732_3;

/// The scratch folder guard of the library's unit tests, included here because an integration
/// test cannot see the library's test-only items.
#[path = "../src/scratch.rs"]
mod scratch;

/// The stand-in backend of `live_modeling.rs`; only some of its helpers are used here.
#[cfg(test)]
#[allow(dead_code)]
#[path = "live_modeling/support.rs"]
mod support;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod helpers {
    use super::*;

    /// The audit folder `scratch/audit`, created by the server on the first line.
    pub(crate) fn audit_dir(scratch: &scratch::Scratch) -> PathBuf {
        scratch.path().join("audit")
    }

    /// A log in `dir` with the normal size cap.
    pub(crate) fn on(dir: &Path) -> AuditSetting {
        AuditSetting::Folder(AuditFolder::new(dir.to_path_buf()))
    }

    pub(crate) async fn connect(
        mode: Mode,
        audit: AuditSetting,
        backend: Arc<support::StandIn>,
    ) -> RunningService<RoleClient, ()> {
        let (client_io, server_io) = tokio::io::duplex(1 << 20);
        // No index is needed: the tools called here never find one.
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mcp-audit");
        let options = ServerOptions {
            index: dir.join("none.db"),
            build_command: "solidedge-mcp index build".to_owned(),
            mode,
            sdk: SdkSettings::default(),
            audit,
        };
        let server = SolidEdgeServer::with_backend(options, backend as Arc<dyn Backend>);
        tokio::spawn(async move {
            if let Ok(running) = server.serve(server_io).await {
                let _ = running.waiting().await;
            }
        });
        ().serve(client_io).await.unwrap()
    }

    pub(crate) async fn call_tool(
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

    pub(crate) fn text_of(result: &CallToolResult) -> String {
        result
            .content
            .iter()
            .filter_map(|c| c.as_text().map(|t| t.text.clone()))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The names of the log files, sorted.
    pub(crate) fn file_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// Every line of the one log file in `dir`, as written.
    pub(crate) fn raw_lines(dir: &Path) -> Vec<String> {
        let names = file_names(dir);
        assert_eq!(names.len(), 1, "one file: {names:?}");
        let name = &names[0];
        assert!(name.starts_with("audit-") && name.ends_with(".jsonl"), "{name}");
        assert_eq!(name.len(), "audit-2026-01.jsonl".len(), "{name}");
        let text = std::fs::read_to_string(dir.join(name)).unwrap();
        assert!(text.ends_with('\n'), "{text}");
        text.lines().map(str::to_owned).collect()
    }

    /// Every line of the one log file in `dir`, parsed.
    pub(crate) fn lines(dir: &Path) -> Vec<Value> {
        raw_lines(dir).iter().map(|line| serde_json::from_str(line).unwrap()).collect()
    }

    /// `line` with its timestamp replaced by `<ts>` and its duration by `<ms>`.
    pub(crate) fn masked(line: &str) -> String {
        let (head, rest) = line.split_once("\"ts\":\"").unwrap();
        let (stamp, rest) = rest.split_once('"').unwrap();
        let bytes = stamp.as_bytes();
        assert_eq!(bytes.len(), 20, "{stamp}");
        assert!(bytes[4] == b'-' && bytes[10] == b'T' && bytes[19] == b'Z', "{stamp}");
        let out = format!("{head}\"ts\":\"<ts>\"{rest}");
        match out.split_once("\"ms\":") {
            None => out.clone(),
            Some((head, rest)) => {
                let digits = rest.chars().take_while(char::is_ascii_digit).count();
                assert!(digits > 0, "{line}");
                format!("{head}\"ms\":<ms>{}", &rest[digits..])
            }
        }
    }

    /// The stand-in's changing calls.
    pub(crate) fn sent(backend: &support::StandIn) -> Vec<&'static str> {
        support::calls(backend)
    }
}

use helpers::*;

#[tokio::test]
async fn one_write_call_writes_exactly_two_lines() {
    let scratch = scratch::Scratch::new("audit-two-lines");
    let dir = audit_dir(&scratch);
    let backend = support::seeded();
    let client = connect(Mode::Full, on(&dir), Arc::clone(&backend)).await;
    let result = call_tool(&client, "se_part_new", json!({})).await;
    assert_ne!(result.is_error, Some(true), "{}", text_of(&result));
    let answer = text_of(&result);
    assert_eq!(sent(&backend), ["part_new"]);

    let raw = raw_lines(&dir);
    assert_eq!(raw.len(), 2, "{raw:?}");
    let pid = std::process::id();
    assert_eq!(
        masked(&raw[0]),
        format!(
            "{{\"ts\":\"<ts>\",\"phase\":\"start\",\"id\":1,\"pid\":{pid},\"tool\":\"se_part_new\",\
             \"mode\":\"full\",\"args\":{{}}}}"
        )
    );
    let first = serde_json::to_string(answer.lines().next().unwrap()).unwrap();
    assert_eq!(
        masked(&raw[1]),
        format!(
            "{{\"ts\":\"<ts>\",\"phase\":\"end\",\"id\":1,\"pid\":{pid},\"tool\":\"se_part_new\",\
             \"mode\":\"full\",\"args\":{{}},\"outcome\":\"done\",\"ms\":<ms>,\"text\":{first}}}"
        )
    );

    let parsed = lines(&dir);
    let (start, end) = (&parsed[0], &parsed[1]);
    assert_eq!(start["phase"], "start");
    assert_eq!(end["phase"], "end");
    assert_eq!(start["id"], end["id"]);
    assert_eq!(end["pid"], pid);
    assert_eq!(end["tool"], "se_part_new");
    assert_eq!(end["mode"], "full");
    assert_eq!(end["outcome"], "done");
    assert!(end["ms"].is_u64());
    assert_eq!(end["text"], answer.lines().next().unwrap());

    // The next call has the next id.
    let _ = call_tool(&client, "se_part_new", json!({"dry_run": true})).await;
    let parsed = lines(&dir);
    assert_eq!(parsed.len(), 4);
    assert_eq!((parsed[2]["id"].as_u64(), parsed[3]["id"].as_u64()), (Some(2), Some(2)));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn read_tools_write_nothing() {
    let scratch = scratch::Scratch::new("audit-reads");
    let dir = audit_dir(&scratch);
    let client = connect(Mode::Full, on(&dir), support::seeded()).await;
    for (tool, args) in [
        ("se_status", json!({})),
        ("se_documents", json!({})),
        ("se_document", json!({"name": "Invented.par"})),
        ("se_sdk_status", json!({})),
        ("se_api_search", json!({"query": "widget"})),
        ("se_release", json!({"all": true})),
        ("se_items", json!({"target": "application"})),
        ("se_data_files", json!({"check": "materials"})),
    ] {
        let _ = call_tool(&client, tool, args).await;
    }
    assert!(!dir.exists(), "no read tool writes the audit log");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_dry_run_is_logged_as_a_dry_run() {
    let scratch = scratch::Scratch::new("audit-dry-run");
    let dir = audit_dir(&scratch);
    let backend = support::seeded();
    let client = connect(Mode::Full, on(&dir), Arc::clone(&backend)).await;
    let result = call_tool(&client, "se_part_new", json!({"dry_run": true})).await;
    assert_ne!(result.is_error, Some(true));
    let parsed = lines(&dir);
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0]["args"], json!({"dry_run": true}));
    assert_eq!(parsed[1]["outcome"], "dry_run");
    assert_eq!(parsed[1]["text"], "Dry run: a new part document would be created.");
    assert!(sent(&backend).is_empty());
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn refused_arguments_and_error_results_are_logged() {
    let scratch = scratch::Scratch::new("audit-refused");
    let dir = audit_dir(&scratch);
    let backend = support::seeded();
    let client = connect(Mode::Full, on(&dir), Arc::clone(&backend)).await;
    // Arguments that do not fit the tool's input: rmcp refuses them before the tool runs.
    let result = call_tool(&client, "se_sketch", json!({"plane": "x"})).await;
    assert_eq!(result.is_error, Some(true));
    // Arguments that fit, for a document that does not exist: the tool's own error result.
    let args = json!({"document": "doc-9", "sketch": "sketch-1", "distance": 1, "units": "mm"});
    let result = call_tool(&client, "se_extrude", args.clone()).await;
    assert_eq!(result.is_error, Some(true));
    let parsed = lines(&dir);
    assert_eq!(parsed.len(), 4);
    assert_eq!(parsed[1]["tool"], "se_sketch");
    assert_eq!(parsed[1]["outcome"], "refused");
    let refused = parsed[1]["text"].as_str().unwrap();
    assert!(refused.starts_with("failed to deserialize parameters:"), "{refused}");
    assert_eq!(parsed[2]["args"], args);
    assert_eq!(parsed[3]["outcome"], "error");
    assert_eq!(parsed[3]["text"], text_of(&result).lines().next().unwrap());
    assert!(sent(&backend).is_empty());
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_folder_that_cannot_be_created_refuses_the_write() {
    let scratch = scratch::Scratch::new("audit-blocked");
    let blocker = scratch.path().join("a-file");
    std::fs::write(&blocker, "not a folder").unwrap();
    let dir = blocker.join("audit");
    let backend = support::seeded();
    let client = connect(Mode::Full, on(&dir), Arc::clone(&backend)).await;
    let result = call_tool(&client, "se_part_new", json!({})).await;
    assert_eq!(result.is_error, Some(true));
    let text = text_of(&result);
    assert!(text.starts_with("Refused, and nothing was done: "), "{text}");
    assert!(text.contains(&dir.display().to_string()), "{text}");
    assert!(text.contains("SE_MCP_AUDIT"), "{text}");
    assert!(sent(&backend).is_empty(), "the stand-in was not touched");
    assert_eq!(backend.0.lock().unwrap().registry.documents.len(), 2);
    // Read tools still answer.
    let status = call_tool(&client, "se_sdk_status", json!({})).await;
    assert!(!text_of(&status).contains("Refused"), "{}", text_of(&status));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_long_argument_is_cut() {
    let scratch = scratch::Scratch::new("audit-long");
    let dir = audit_dir(&scratch);
    let client = connect(Mode::Full, on(&dir), support::seeded()).await;
    let long = "d".repeat(1000);
    let args = json!({"document": long, "sketch": "sketch-1", "distance": 1, "units": "mm"});
    let _ = call_tool(&client, "se_extrude", args).await;
    let parsed = lines(&dir);
    let expected = format!("{}... (1000 characters in all)", "d".repeat(200));
    assert_eq!(parsed[0]["args"]["document"], expected.as_str());
    assert_eq!(parsed[1]["args"]["document"], expected.as_str());
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_newline_in_an_argument_stays_on_its_line() {
    let scratch = scratch::Scratch::new("audit-newline");
    let dir = audit_dir(&scratch);
    let client = connect(Mode::Full, on(&dir), support::seeded()).await;
    let sly = "doc-1\n{\"phase\":\"end\",\"outcome\":\"done\"}\r\n";
    let args = json!({"document": sly, "sketch": "sketch-1", "distance": 1, "units": "mm"});
    let _ = call_tool(&client, "se_extrude", args).await;
    let names = file_names(&dir);
    let text = std::fs::read_to_string(dir.join(&names[0])).unwrap();
    assert_eq!(text.matches('\n').count(), 2, "{text}");
    assert!(!text.contains('\r'), "{text}");
    let parsed = lines(&dir);
    assert_eq!(parsed[0]["args"]["document"], sly);
    assert_eq!(parsed[1]["outcome"], "error");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_full_file_rolls_over_to_the_next() {
    let scratch = scratch::Scratch::new("audit-roll");
    let dir = audit_dir(&scratch);
    // A cap of one byte: every line begins a new file.
    let audit = AuditSetting::Folder(AuditFolder { path: dir.clone(), max_file_bytes: 1 });
    let client = connect(Mode::Full, audit, support::seeded()).await;
    let _ = call_tool(&client, "se_part_new", json!({"dry_run": true})).await;
    let _ = call_tool(&client, "se_part_new", json!({"dry_run": true})).await;
    let names = file_names(&dir);
    assert_eq!(names.len(), 4, "{names:?}");
    // `audit-YYYY-MM.jsonl` sorts after its continuations, `audit-YYYY-MM-2.jsonl` to `-4`.
    let base = names[3].strip_suffix(".jsonl").unwrap();
    for (name, part) in names.iter().take(3).zip(["2", "3", "4"]) {
        assert_eq!(name, &format!("{base}-{part}.jsonl"));
    }
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap();
    for (name, phase, id) in [
        (names[3].as_str(), "start", 1),
        (names[0].as_str(), "end", 1),
        (names[1].as_str(), "start", 2),
        (names[2].as_str(), "end", 2),
    ] {
        let text = read(name);
        assert_eq!(text.lines().count(), 1, "{name}: {text}");
        let line: Value = serde_json::from_str(text.trim_end()).unwrap();
        assert_eq!((line["phase"].as_str(), line["id"].as_u64()), (Some(phase), Some(id)));
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn every_tool_that_is_not_read_only_is_audited_and_no_other() {
    let scratch = scratch::Scratch::new("audit-every-tool");
    let dir = audit_dir(&scratch);
    let client = connect(Mode::Full, on(&dir), support::seeded()).await;
    let tools = client.list_all_tools().await.unwrap();
    let writes: Vec<String> = tools
        .iter()
        .filter(|t| t.annotations.as_ref().and_then(|a| a.read_only_hint) != Some(true))
        .map(|t| t.name.to_string())
        .collect();
    // The tools known to change something must stay annotated so.
    let fixed = [INSTALL_TOOL, LINKS_REPOINT_TOOL, SET_TOOL, "se_call"];
    let known = MODELING_TOOLS.iter().chain(&DOCUMENT_TOOLS).chain(&fixed);
    for name in known {
        assert!(writes.iter().any(|w| w == name), "{name} must not be annotated read-only");
    }
    // Every tool once; a dry run where the tool takes one.
    for tool in &tools {
        let _ = call_tool(&client, &tool.name, json!({"dry_run": true})).await;
    }
    let parsed = lines(&dir);
    for tool in &tools {
        let count = parsed.iter().filter(|line| line["tool"].as_str() == Some(&*tool.name)).count();
        let expected = if writes.contains(&tool.name.to_string()) { 2 } else { 0 };
        assert_eq!(count, expected, "{}", tool.name);
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_dry_run_lists_match_the_tools_inputs() {
    let client = connect(Mode::Full, AuditSetting::Off, support::seeded()).await;
    let tools = client.list_all_tools().await.unwrap();
    let takes = |tool: &rmcp::model::Tool, field: &str| {
        tool.input_schema
            .get("properties")
            .and_then(Value::as_object)
            .is_some_and(|properties| properties.contains_key(field))
    };
    for tool in &tools {
        let name = &*tool.name;
        assert_eq!(takes(tool, "dry_run"), DRY_RUN_TOOLS.contains(&name), "{name}: dry_run");
        assert_eq!(takes(tool, "apply"), APPLY_GATED_TOOLS.contains(&name), "{name}: apply");
    }
    for name in DRY_RUN_TOOLS.iter().chain(&APPLY_GATED_TOOLS) {
        assert!(tools.iter().any(|t| t.name == *name), "{name} is not listed in full mode");
    }
    client.cancel().await.unwrap();
}
