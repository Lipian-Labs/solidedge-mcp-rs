// SPDX-License-Identifier: MIT OR Apache-2.0
//! The client helpers of `live_lifecycle.rs`, also used by `live_export.rs`: a server on the
//! stand-in backend of `stand_in.rs`, scratch folders, and the calls and their texts.

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::Value;
use solidedge_mcp::backend::links::paths::plain;
use solidedge_mcp::backend::{Backend, DocId, DocumentKind, DocumentRefusal, Registered};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

use super::scratch::Scratch;
use super::stand_in::{Script, StandIn};

/// A stand-in whose registry holds doc-1 (a part se_part_new created) and doc-2 (an
/// assembly se_open opened).
pub(crate) fn seeded() -> Arc<StandIn> {
    let registry = Registered {
        documents: vec![DocId(1), DocId(2)],
        opened: vec![(DocId(2), DocumentKind::Assembly)],
        sketches: Vec::new(),
    };
    Arc::new(StandIn(Mutex::new(Script { registry, ..Script::default() })))
}

/// Script the refusal of the next document call.
pub(crate) fn refuse_next(backend: &StandIn, refusal: DocumentRefusal) {
    backend.0.lock().unwrap().refusal = Some(refusal);
}

/// What reached the stand-in.
pub(crate) fn sent(backend: &StandIn) -> Vec<String> {
    backend.0.lock().unwrap().sent.clone()
}

/// A scratch folder of one test and its path as text.
pub(crate) fn folder(name: &str) -> (Scratch, String) {
    let scratch = Scratch::new(&format!("live-lifecycle-{name}"));
    let text = scratch.path().to_str().unwrap().to_owned();
    (scratch, text)
}

/// The canonical form of `path` (the temporary folder may be given in short names).
pub(crate) fn canonical(path: &str) -> String {
    plain(&fs::canonicalize(path).unwrap()).unwrap()
}

pub(crate) async fn connect(mode: Mode, backend: Arc<StandIn>) -> RunningService<RoleClient, ()> {
    let (client_io, server_io) = tokio::io::duplex(1 << 20);
    // No index is needed: the document tools never open it.
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mcp-lifecycle");
    let options = ServerOptions {
        index: dir.join("none.db"),
        build_command: "solidedge-mcp index build".to_owned(),
        mode,
        sdk: SdkSettings::default(),
        audit: solidedge_mcp::audit::AuditSetting::Off,
    };
    let server = SolidEdgeServer::with_backend(options, backend as Arc<dyn Backend>);
    tokio::spawn(async move {
        if let Ok(running) = server.serve(server_io).await {
            let _ = running.waiting().await;
        }
    });
    ().serve(client_io).await.unwrap()
}

pub(crate) fn request(tool: &str, args: Value) -> CallToolRequestParams {
    let Value::Object(args) = args else { panic!("arguments must be an object") };
    CallToolRequestParams::new(tool.to_owned()).with_arguments(args)
}

pub(crate) fn text(result: &CallToolResult) -> String {
    result
        .content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The text of `tool`'s result, checked to be an error result or not.
pub(crate) async fn answer(
    client: &RunningService<RoleClient, ()>,
    tool: &str,
    args: Value,
    is_error: bool,
) -> String {
    let result = client.call_tool(request(tool, args.clone())).await.unwrap();
    assert_eq!(result.is_error == Some(true), is_error, "{tool} {args}: {}", text(&result));
    text(&result)
}
