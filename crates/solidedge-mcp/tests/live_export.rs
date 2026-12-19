// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_export` end to end through rmcp's client, against the stand-in `Backend` of
//! `live_lifecycle.rs`, which keeps a registry in memory, records every request, and on an
//! export writes scripted bytes to the new file and checks it as the real backend does, so no
//! Solid Edge is needed. Checks: the tool exists only in `engineer` and `full` mode, every
//! refusal has its hand-written text and sends nothing, a dry run sends nothing, the answer's
//! text, and that a native copy under a foreign name is an error that leaves the file. Every
//! name is invented; the files are made in a scratch folder of each test.

use std::fs;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use solidedge_mcp::backend::export::file_check::NATIVE_SIGNATURE;
use solidedge_mcp::backend::{DocId, DocumentKind, DocumentRefusal, Registered};
use solidedge_mcp::mode::Mode;

/// The scratch folder guard of the library's unit tests, included here because an integration
/// test cannot see the library's test-only items.
#[path = "../src/scratch.rs"]
mod scratch;

#[cfg(test)]
#[path = "live_lifecycle/stand_in.rs"]
mod stand_in;

/// The client helpers of `live_lifecycle.rs`; not every one is used here.
#[cfg(test)]
#[allow(dead_code)]
#[path = "live_lifecycle/support.rs"]
mod support;

/// The start of a STEP file the stand-in writes.
const STEP_FILE: &[u8] = b"ISO-10303-21;\nHEADER;\nENDSEC;\n";

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod helpers {
    use super::stand_in::{Script, StandIn};
    use super::*;

    /// A stand-in holding doc-1 (a part se_part_new created) and, opened, doc-2 (an
    /// assembly), doc-3 (a draft) and doc-4 (a weldment); an export writes `written`.
    pub(crate) fn documents(written: Option<&[u8]>) -> Arc<StandIn> {
        let opened = vec![
            (DocId(2), DocumentKind::Assembly),
            (DocId(3), DocumentKind::Draft),
            (DocId(4), DocumentKind::Weldment),
        ];
        let documents = vec![DocId(1), DocId(2), DocId(3), DocId(4)];
        let registry = Registered { documents, opened, sketches: Vec::new() };
        let written = written.map(<[u8]>::to_vec);
        Arc::new(StandIn(Mutex::new(Script { registry, written, ..Script::default() })))
    }

    /// Call `se_export` with `args` and check that it is refused with `reason` about `path`
    /// (or, when `path` is `None`, with `reason` alone) and that nothing reached the backend.
    pub(crate) async fn refused(args: Value, path: Option<&str>, reason: &str) {
        let backend = documents(Some(STEP_FILE));
        let client = support::connect(Mode::Engineer, Arc::clone(&backend)).await;
        let text = support::answer(&client, "se_export", args, true).await;
        let expected = match path {
            Some(path) => format!("{reason} (`path` was \"{path}\"; nothing was sent.)"),
            None => reason.to_owned(),
        };
        assert_eq!(text, expected);
        assert!(support::sent(&backend).is_empty(), "{:?}", support::sent(&backend));
        client.cancel().await.unwrap();
    }
}

use helpers::*;

#[tokio::test]
async fn the_tool_is_listed_in_engineer_and_full_mode_only_and_not_read_only() {
    for (mode, count) in [(Mode::ReadOnly, 23), (Mode::Engineer, 28), (Mode::Full, 43)] {
        let client = support::connect(mode, documents(None)).await;
        let tools = client.list_all_tools().await.unwrap();
        assert_eq!(tools.len(), count, "{mode:?}");
        let tool = tools.iter().find(|t| t.name == "se_export");
        assert_eq!(tool.is_some(), mode != Mode::ReadOnly, "{mode:?}");
        if let Some(tool) = tool {
            let a = tool.annotations.as_ref().unwrap();
            let hints = (a.read_only_hint, a.destructive_hint, a.idempotent_hint);
            assert_eq!(hints, (Some(false), Some(false), Some(false)));
            assert_eq!(a.open_world_hint, Some(false));
            let description = tool.description.as_deref().unwrap_or_default();
            assert!(description.contains("IGES takes about 7 s"), "{description}");
            let schema = Value::Object((*tool.input_schema).clone());
            assert_eq!(schema["properties"]["path"]["maxLength"], json!(1024));
            assert_eq!(schema["required"], json!(["document", "path"]));
        }
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn in_readonly_mode_a_call_is_refused_and_sends_nothing() {
    let backend = documents(Some(STEP_FILE));
    let client = support::connect(Mode::ReadOnly, Arc::clone(&backend)).await;
    let args = json!({"document": "doc-1", "path": "C:\\Work\\block.stp"});
    let refused = client.call_tool(support::request("se_export", args)).await;
    assert!(refused.is_err(), "{refused:?}");
    assert!(support::sent(&backend).is_empty());
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_step_export_reports_each_check() {
    let (_scratch, dir) = support::folder("export-step");
    let backend = documents(Some(STEP_FILE));
    let client = support::connect(Mode::Engineer, Arc::clone(&backend)).await;
    let args = json!({"document": "doc-1", "path": format!("{dir}\\block.stp")});
    let text = support::answer(&client, "se_export", args, false).await;
    let target = format!("{}\\block.stp", support::canonical(&dir));
    assert_eq!(
        text,
        format!(
            "Exported doc-1 as STEP to \"{target}\". The open document keeps its name; the file \
             is a copy.\nChecks after exporting:\n- file: {} bytes on disk\n- format signature: \
             found (ISO-10303-21)\n- native copy: no\n- document full path: unchanged \
             (\"C:\\Work\\cover.par\")\n- unsaved changes flag: unchanged (Dirty is false)\n",
            STEP_FILE.len()
        )
    );
    assert_eq!(support::sent(&backend), [format!("export doc-1 to {target}")]);
    assert_eq!(fs::read(&target).unwrap(), STEP_FILE);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_dry_run_sends_nothing_and_writes_nothing() {
    let (_scratch, dir) = support::folder("export-dry");
    let backend = documents(Some(STEP_FILE));
    let client = support::connect(Mode::Full, Arc::clone(&backend)).await;
    let path = format!("{dir}\\sheet.pdf");
    let args = json!({"document": "doc-3", "path": path, "dry_run": true});
    let text = support::answer(&client, "se_export", args, false).await;
    let target = format!("{}\\sheet.pdf", support::canonical(&dir));
    assert_eq!(
        text,
        format!(
            "Dry run: doc-3 would be exported as PDF to the new file \"{target}\".\nNothing was \
             sent to Solid Edge and nothing changed.\n"
        )
    );
    assert!(support::sent(&backend).is_empty());
    assert!(fs::metadata(&target).is_err(), "nothing was written");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_native_copy_under_a_foreign_name_is_an_error_that_leaves_the_file() {
    let (_scratch, dir) = support::folder("export-native");
    let mut native = NATIVE_SIGNATURE.to_vec();
    native.extend_from_slice(b"invented native content");
    let backend = documents(Some(&native));
    let client = support::connect(Mode::Engineer, Arc::clone(&backend)).await;
    let args = json!({"document": "doc-1", "path": format!("{dir}\\block.stl")});
    let text = support::answer(&client, "se_export", args, true).await;
    let target = format!("{}\\block.stl", support::canonical(&dir));
    assert!(text.contains("- format signature: none is fixed for STL; not checked\n"), "{text}");
    assert!(text.contains("- native copy: YES; the file starts as a Solid Edge document"));
    assert!(
        text.ends_with(&format!(
            "Not every check passed. The file \"{target}\" was left on disk (this server never \
             deletes files); look at it and at se_documents before relying on either.\n"
        )),
        "{text}"
    );
    assert_eq!(fs::read(&target).unwrap(), native, "the file is left as written");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn an_existing_file_is_refused_and_kept() {
    let (_scratch, dir) = support::folder("export-taken");
    let path = format!("{dir}\\block.stp");
    fs::write(&path, b"kept").unwrap();
    let reason = "The file exists already; this server never overwrites a file, so give a new \
                  file name.";
    refused(json!({"document": "doc-1", "path": path}), Some(&path), reason).await;
    assert_eq!(fs::read(&path).unwrap(), b"kept");
}

#[tokio::test]
async fn a_file_that_appears_right_before_the_call_is_refused_by_the_backend() {
    let (_scratch, dir) = support::folder("export-late");
    let backend = documents(Some(STEP_FILE));
    let cause = "The file exists already; this server never overwrites a file, so give a new \
                 file name.";
    support::refuse_next(&backend, DocumentRefusal::ExportTargetTaken(cause.to_owned()));
    let client = support::connect(Mode::Engineer, Arc::clone(&backend)).await;
    let args = json!({"document": "doc-1", "path": format!("{dir}\\block.stp")});
    let text = support::answer(&client, "se_export", args, true).await;
    assert_eq!(text, format!("Nothing was exported. {cause}"));
    assert_eq!(support::sent(&backend).len(), 1, "it reached the backend, not Solid Edge");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_dwg_for_a_part_is_refused_with_what_a_part_takes() {
    let (_scratch, dir) = support::folder("export-part-dwg");
    let path = format!("{dir}\\block.dwg");
    let reason = "This part document is exported only to .stp, .step, .x_t, .igs, .stl, .jt, \
                  .pdf or .dxf; Solid Edge writes other formats as a copy in its own format \
                  under the foreign name, or shows a dialog.";
    refused(json!({"document": "doc-1", "path": path}), Some(&path), reason).await;
}

#[tokio::test]
async fn a_picture_is_refused_with_a_pointer_to_se_view() {
    let (_scratch, dir) = support::folder("export-png");
    let path = format!("{dir}\\block.png");
    let reason = "This part document is exported only to .stp, .step, .x_t, .igs, .stl, .jt, \
                  .pdf or .dxf; Solid Edge writes other formats as a copy in its own format \
                  under the foreign name, or shows a dialog. For a picture, use se_view.";
    refused(json!({"document": "doc-1", "path": path}), Some(&path), reason).await;
}

#[tokio::test]
async fn a_dxf_for_an_assembly_is_refused() {
    let (_scratch, dir) = support::folder("export-asm-dxf");
    let path = format!("{dir}\\frame.dxf");
    let reason = "This assembly document is exported only to .stp, .step, .x_t, .igs, .stl, .jt \
                  or .pdf; Solid Edge writes other formats as a copy in its own format under \
                  the foreign name, or shows a dialog.";
    refused(json!({"document": "doc-2", "path": path}), Some(&path), reason).await;
}

#[tokio::test]
async fn a_step_for_a_draft_is_refused() {
    let (_scratch, dir) = support::folder("export-dft-stp");
    let path = format!("{dir}\\sheet.stp");
    let reason = "This draft document is exported only to .pdf, .dxf or .dwg; Solid Edge writes \
                  other formats as a copy in its own format under the foreign name, or shows a \
                  dialog.";
    refused(json!({"document": "doc-3", "path": path}), Some(&path), reason).await;
}

#[tokio::test]
async fn a_weldment_is_refused_as_not_measured() {
    let (_scratch, dir) = support::folder("export-weldment");
    let path = format!("{dir}\\frame.stp");
    let reason = "This weldment document is not exported: its formats were not measured. \
                  se_export takes part, sheet metal, assembly and draft documents.";
    refused(json!({"document": "doc-4", "path": path}), Some(&path), reason).await;
}

#[tokio::test]
async fn a_relative_path_is_refused() {
    let reason = "`path` must be an absolute path on a drive, like C:\\Work\\bracket.stp (no \
                  relative, UNC or device path).";
    refused(json!({"document": "doc-1", "path": "block.stp"}), Some("block.stp"), reason).await;
}

#[tokio::test]
async fn a_missing_folder_is_refused() {
    let (_scratch, dir) = support::folder("export-no-folder");
    let path = format!("{dir}\\missing\\block.stp");
    let reason = "`path`'s folder does not exist; give a folder that exists.";
    refused(json!({"document": "doc-1", "path": path}), Some(&path), reason).await;
}

#[tokio::test]
async fn an_unknown_id_is_refused() {
    let reason = "No document doc-9 is registered in this session (known: doc-1, doc-2, doc-3, \
                  doc-4). se_save, se_close and se_export work only on documents se_part_new \
                  created or se_open opened.";
    refused(json!({"document": "doc-9", "path": "C:\\Work\\block.stp"}), None, reason).await;
}
