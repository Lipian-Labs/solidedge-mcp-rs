// SPDX-License-Identifier: MIT OR Apache-2.0
//! Which tools are audited, how an answer becomes an outcome, and the texts of a refusal and of
//! an end line that could not be written. The wrapper itself is tested through the server in
//! `tests/live_audit.rs`.

use std::io;
use std::path::PathBuf;

use rmcp::model::ToolAnnotations;
use serde_json::json;

use super::*;
use crate::audit::target::AuditFolder;
use crate::server::LINKS_REPOINT_TOOL;

fn tool(annotations: Option<ToolAnnotations>) -> Tool {
    let tool = Tool::new("se_invented", "An invented tool.", Arc::new(Map::new()));
    match annotations {
        Some(annotations) => tool.with_annotations(annotations),
        None => tool,
    }
}

fn args(value: Value) -> Map<String, Value> {
    value.as_object().unwrap().clone()
}

fn complete(result: CallToolResult) -> Response {
    Ok(result.into())
}

fn texts(response: &Response) -> Vec<String> {
    match response {
        Ok(CallToolResponse::Complete(result)) => result
            .content
            .iter()
            .filter_map(|c| c.as_text().map(|t| t.text.clone()))
            .collect(),
        Ok(other) => panic!("not a complete result: {other:?}"),
        Err(error) => vec![error.message.to_string()],
    }
}

fn log() -> AuditLog {
    AuditLog::new(&AuditFolder::new(PathBuf::from(r"C:\Invented\audit")), Mode::Full)
}

fn denied() -> AuditError {
    AuditError::Folder(io::Error::new(io::ErrorKind::PermissionDenied, "access denied"))
}

#[test]
fn every_tool_not_annotated_read_only_is_audited() {
    assert!(!is_audited(&tool(Some(ToolAnnotations::new().read_only(true)))));
    assert!(is_audited(&tool(Some(ToolAnnotations::new().read_only(false)))));
    assert!(is_audited(&tool(Some(ToolAnnotations::new()))), "no read-only hint");
    assert!(is_audited(&tool(None)), "no annotations at all");
}

#[test]
fn a_normal_answer_is_done_or_a_dry_run() {
    let answer =
        complete(CallToolResult::success(vec![ContentBlock::text("Created doc-1.\nNext.")]));
    assert_eq!(
        ending("se_part_new", &args(json!({})), &answer),
        Ending { outcome: Outcome::Done, text: "Created doc-1.".to_owned() }
    );
    let dry = ending("se_part_new", &args(json!({"dry_run": true})), &answer);
    assert_eq!(dry.outcome, Outcome::DryRun);
    let repoint = ending(LINKS_REPOINT_TOOL, &args(json!({"apply": false})), &answer);
    assert_eq!(repoint.outcome, Outcome::DryRun);
    let applied = ending(LINKS_REPOINT_TOOL, &args(json!({"apply": true})), &answer);
    assert_eq!(applied.outcome, Outcome::Done);
}

#[test]
fn an_error_result_is_an_error_even_for_a_dry_run() {
    let answer = complete(CallToolResult::error(vec![ContentBlock::text("No document doc-9.")]));
    let ended = ending("se_extrude", &args(json!({"dry_run": true})), &answer);
    assert_eq!(ended, Ending { outcome: Outcome::Error, text: "No document doc-9.".to_owned() });
}

#[test]
fn arguments_rmcp_rejects_are_refused() {
    let answer: Response =
        Err(ErrorData::invalid_params("failed to deserialize parameters: missing field", None));
    let ended = ending("se_sketch", &args(json!({"plane": "x"})), &answer);
    assert_eq!(ended.outcome, Outcome::Refused);
    assert_eq!(ended.text, "failed to deserialize parameters: missing field");
}

#[test]
fn an_answer_with_no_text_has_an_empty_text() {
    let answer = complete(CallToolResult::success(vec![ContentBlock::image("AAAA", "image/png")]));
    assert_eq!(ending("se_view", &args(json!({})), &answer).text, "");
}

#[test]
fn a_refusal_names_the_folder_and_the_variable() {
    let result = refusal(&log(), &denied());
    assert_eq!(result.is_error, Some(true));
    assert_eq!(
        texts(&Ok(result.into())),
        [
            "Refused, and nothing was done: this call could not be recorded in the audit log in \
             C:\\Invented\\audit (the folder cannot be created: access denied). Make that folder \
             writable, or set SE_MCP_AUDIT to a folder that can be written and restart the server."
        ]
    );
}

#[test]
fn an_unfinished_log_adds_one_sentence_to_the_answer() {
    let note = unfinished(&log(), &denied());
    assert_eq!(
        note,
        "The call ran, but the audit log in C:\\Invented\\audit could not record how it ended \
         (the folder cannot be created: access denied)."
    );
    let answer = complete(CallToolResult::success(vec![ContentBlock::text("Created doc-1.")]));
    let noted = with_note(answer, &note);
    assert_eq!(texts(&noted), ["Created doc-1.".to_owned(), note.clone()]);
    let failed: Response = Err(ErrorData::invalid_params("bad arguments", None));
    assert_eq!(texts(&with_note(failed, &note)), [format!("bad arguments {note}")]);
}
