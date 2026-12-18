// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_open`, `se_save` and `se_close` end to end through rmcp's client, against a stand-in
//! [`Backend`] that keeps a registry in memory and records every request, so no Solid Edge is
//! needed. Checks: the tools exist only in `engineer` and `full` mode, every refusal has its
//! hand-written text and sends nothing, a dry run sends nothing, the answers' texts, and that
//! a tool needing a part refuses an opened document of another kind. Every name is invented;
//! the files the checks look at are made in a scratch folder of each test.

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::backend::links::paths::plain;
use solidedge_mcp::backend::{Backend, DocId, DocumentKind, DocumentRefusal, Registered};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{DOCUMENT_TOOLS, SdkSettings, ServerOptions, SolidEdgeServer};

/// The scratch folder guard of the library's unit tests, included here because an integration
/// test cannot see the library's test-only items.
#[path = "../src/scratch.rs"]
mod scratch;

#[cfg(test)]
#[path = "live_lifecycle/stand_in.rs"]
mod stand_in;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::scratch::Scratch;
    use super::stand_in::{Script, StandIn};
    use super::*;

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

    pub(crate) async fn connect(
        mode: Mode,
        backend: Arc<StandIn>,
    ) -> RunningService<RoleClient, ()> {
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
}

use support::*;

#[tokio::test]
async fn the_document_tools_are_listed_in_engineer_and_full_mode_only() {
    for (mode, count) in [(Mode::ReadOnly, 20), (Mode::Engineer, 24), (Mode::Full, 37)] {
        let client = connect(mode, seeded()).await;
        let tools = client.list_all_tools().await.unwrap();
        assert_eq!(tools.len(), count, "{mode:?}");
        for name in DOCUMENT_TOOLS {
            let tool = tools.iter().find(|t| t.name == name);
            assert_eq!(tool.is_some(), mode != Mode::ReadOnly, "{mode:?} {name}");
            let Some(tool) = tool else { continue };
            let a = tool.annotations.as_ref().unwrap();
            assert_eq!(a.read_only_hint, Some(false), "{name}");
            assert_eq!(a.destructive_hint, Some(name == "se_close"), "{name}");
            assert_eq!(a.open_world_hint, Some(false), "{name}");
            assert!(a.title.is_some(), "{name}");
        }
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn the_schemas_cap_the_paths_and_name_the_new_file_as() {
    let client = connect(Mode::Engineer, seeded()).await;
    let tools = client.list_all_tools().await.unwrap();
    let schema = |name: &str| {
        let tool = tools.iter().find(|t| t.name == name).unwrap();
        Value::Object((*tool.input_schema).clone())
    };
    assert_eq!(schema("se_open")["properties"]["path"]["maxLength"], json!(1024));
    assert_eq!(schema("se_save")["properties"]["as"]["maxLength"], json!(1024));
    assert_eq!(schema("se_save")["required"], json!(["document"]));
    assert_eq!(schema("se_close")["required"], json!(["document"]));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn in_readonly_mode_a_call_is_refused_and_sends_nothing() {
    let backend = seeded();
    let client = connect(Mode::ReadOnly, Arc::clone(&backend)).await;
    for (tool, args) in [
        ("se_open", json!({"path": "C:\\Work\\cover.par"})),
        ("se_save", json!({"document": "doc-1"})),
        ("se_close", json!({"document": "doc-1", "discard": true})),
    ] {
        let refused = client.call_tool(request(tool, args)).await;
        assert!(refused.is_err(), "{tool}: {refused:?}");
    }
    assert!(sent(&backend).is_empty());
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn an_existing_file_is_opened_by_its_canonical_path() {
    let (_scratch, dir) = folder("open");
    let file = format!("{dir}\\cover.par");
    fs::write(&file, b"invented").unwrap();
    let backend = seeded();
    let client = connect(Mode::Engineer, Arc::clone(&backend)).await;
    let text = answer(&client, "se_open", json!({"path": file}), false).await;
    let full = canonical(&file);
    assert_eq!(text, format!("Opened \"{full}\" as doc-3.\nKind: part. Read-only: no.\n"));
    assert_eq!(sent(&backend), [format!("open {full}")]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn every_path_that_would_make_solid_edge_show_a_dialog_is_refused_before_sending() {
    let (_scratch, dir) = folder("open-refused");
    fs::write(format!("{dir}\\empty.par"), b"").unwrap();
    fs::write(format!("{dir}\\notes.txt"), b"invented").unwrap();
    let cases = [
        (
            format!("{dir}\\missing.par"),
            "`path` does not exist (Solid Edge would show a dialog for a missing file); check the \
             name and the folder.",
        ),
        (
            format!("{dir}\\notes.txt"),
            "`path` must name a Solid Edge file ending in .par, .psm, .asm, .dft or .pwd (Solid \
             Edge shows a dialog for other files).",
        ),
        (format!("{dir}\\empty.par"), "`path` is an empty file; Solid Edge cannot open it."),
        (
            "\\\\server\\share\\cover.par".to_owned(),
            "`path` must be an absolute path on a drive, like C:\\Work\\bracket.par (no \
             relative, UNC or device path).",
        ),
        (
            format!("{dir}\\con.par"),
            "`path` uses the reserved device name con; choose another name.",
        ),
    ];
    let backend = seeded();
    let client = connect(Mode::Engineer, Arc::clone(&backend)).await;
    for (path, reason) in cases {
        let text = answer(&client, "se_open", json!({"path": path}), true).await;
        assert_eq!(text, format!("{reason} (`path` was \"{path}\"; nothing was sent.)"));
    }
    assert!(sent(&backend).is_empty(), "{:?}", sent(&backend));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_file_open_in_solid_edge_but_not_by_this_session_is_refused() {
    let (_scratch, dir) = folder("open-elsewhere");
    let file = format!("{dir}\\theirs.asm");
    fs::write(&file, b"invented").unwrap();
    let backend = seeded();
    refuse_next(&backend, DocumentRefusal::OpenElsewhere);
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let text = answer(&client, "se_open", json!({"path": file}), true).await;
    assert_eq!(
        text,
        "The file is already open in Solid Edge; this server only handles documents it opened \
         itself, so it was not opened again or registered."
    );
    assert_eq!(backend.0.lock().unwrap().registry.documents, [DocId(1), DocId(2)]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_save_reports_its_checks_and_a_dry_run_sends_nothing() {
    let backend = seeded();
    let client = connect(Mode::Engineer, Arc::clone(&backend)).await;
    let dry = answer(&client, "se_save", json!({"document": "doc-1", "dry_run": true}), false);
    assert_eq!(
        dry.await,
        "Dry run: doc-1 would be saved to its own file.\nNothing was sent to Solid Edge and \
         nothing changed.\n"
    );
    assert!(sent(&backend).is_empty());
    let text = answer(&client, "se_save", json!({"document": "doc-1"}), false).await;
    assert_eq!(
        text,
        "Saved doc-1 to \"C:\\Work\\cover.par\".\nChecks after saving:\n- unsaved changes: none \
         (Dirty is false)\n- full path: \"C:\\Work\\cover.par\", as expected\n- file: 4096 bytes \
         on disk\n"
    );
    assert_eq!(sent(&backend), ["save doc-1 to its own file"]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn save_refusals_have_their_own_text_and_send_nothing_more() {
    let cases = [
        (
            DocumentRefusal::NeverSaved,
            "The document was never saved, so it has no file yet (Solid Edge would show its Save \
             As dialog); give `as` with a new file name.",
        ),
        (
            DocumentRefusal::ReadOnly { known: true },
            "The document is read-only (Solid Edge would show \"Cannot save the file\"); give \
             `as` with a new file name.",
        ),
        (
            DocumentRefusal::OnNetwork,
            "The document's file is on a network drive; this server does not write there. Give \
             `as` with a new file in a local folder.",
        ),
    ];
    for (refusal, expected) in cases {
        let backend = seeded();
        refuse_next(&backend, refusal);
        let client = connect(Mode::Engineer, Arc::clone(&backend)).await;
        let text = answer(&client, "se_save", json!({"document": "doc-1"}), true).await;
        assert_eq!(text, expected);
        assert_eq!(sent(&backend), ["save doc-1 to its own file"]);
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn save_as_refuses_an_existing_file_another_extension_and_an_unknown_id() {
    let (_scratch, dir) = folder("save-as");
    let taken = format!("{dir}\\taken.par");
    fs::write(&taken, b"kept").unwrap();
    let part = format!("{dir}\\copy.par");
    let cases = [
        (
            json!({"document": "doc-1", "as": taken}),
            format!(
                "The file exists already; this server never overwrites a file, so give a new \
                 file name. (`as` was \"{taken}\"; nothing was sent.)"
            ),
        ),
        (
            json!({"document": "doc-2", "as": part}),
            format!(
                "`as` must end in .asm for this assembly document. (`as` was \"{part}\"; \
                 nothing was sent.)"
            ),
        ),
        (
            json!({"document": "doc-9", "as": part}),
            "No document doc-9 is registered in this session (known: doc-1, doc-2). se_save and \
             se_close work only on documents se_part_new created or se_open opened."
                .to_owned(),
        ),
    ];
    let backend = seeded();
    let client = connect(Mode::Engineer, Arc::clone(&backend)).await;
    for (args, expected) in cases {
        assert_eq!(answer(&client, "se_save", args, true).await, expected);
    }
    assert!(sent(&backend).is_empty(), "{:?}", sent(&backend));
    assert_eq!(fs::read(&taken).unwrap(), b"kept");
    let asm = format!("{dir}\\copy.asm");
    let text = answer(&client, "se_save", json!({"document": "doc-2", "as": asm}), false).await;
    let target = format!("{}\\copy.asm", canonical(&dir));
    assert!(text.starts_with(&format!("Saved doc-2 as \"{target}\".")), "{text}");
    assert_eq!(sent(&backend), [format!("save doc-2 to {target}")]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_changed_document_is_closed_only_with_discard() {
    let backend = seeded();
    refuse_next(&backend, DocumentRefusal::Unsaved { known: true });
    let client = connect(Mode::Engineer, Arc::clone(&backend)).await;
    let text = answer(&client, "se_close", json!({"document": "doc-1"}), true).await;
    assert_eq!(
        text,
        "The document has changes that are not saved; save them with se_save first, or pass \
         `discard: true` to close it without them."
    );
    let text = answer(&client, "se_close", json!({"document": "doc-1", "discard": true}), false);
    assert_eq!(
        text.await,
        "Closed doc-1 (\"C:\\Work\\cover.par\") without saving; its unsaved changes were \
         discarded.\nOpen documents: 2 before, 1 after.\ndoc-1 and its sketches are no longer \
         registered; the id is not used again.\n"
    );
    assert_eq!(sent(&backend), ["close doc-1 discard false", "close doc-1 discard true"]);
    let gone = answer(&client, "se_close", json!({"document": "doc-1"}), true).await;
    assert!(gone.starts_with("No document doc-1 is registered in this session"), "{gone}");
    assert_eq!(sent(&backend).len(), 2, "an unknown id sends nothing");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_tool_that_needs_a_part_refuses_an_opened_assembly_before_sending() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let circle = json!([{"type": "circle", "xc": 0.0, "yc": 0.0, "r": 1.0}]);
    let sketch = json!({"document": "doc-2", "plane": 1, "units": "mm", "elements": circle});
    assert_eq!(
        answer(&client, "se_sketch", sketch, true).await,
        "doc-2 is an opened assembly document; this tool works only on a part. Nothing was sent."
    );
    let set = json!({"document": "doc-2", "name": "Width", "formula": "20 mm", "dry_run": true});
    let text = answer(&client, "se_variable_set", set, false).await;
    assert!(text.starts_with("Dry run:"), "an assembly has variables: {text}");
    assert!(sent(&backend).is_empty(), "{:?}", sent(&backend));
    client.cancel().await.unwrap();
}
