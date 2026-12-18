// SPDX-License-Identifier: MIT OR Apache-2.0
//! The alerts guard end to end through rmcp's client, against a stand-in [`Backend`] with a
//! scripted `DisplayAlerts`, so no Solid Edge is needed. Checks, through real calls of
//! `se_open` and `se_call`: alerts on are left alone, alerts found off are turned on and said,
//! `alerts: "off"` is off while the tool runs and on after, also when the tool fails, a restore
//! that fails is said and paid by the next call, a start check that cannot read changes nothing,
//! alerts that cannot be turned off refuse the call, a bad value is refused; and `se_status`'s
//! line, and which tools declare `alerts`. Every name is invented.

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::backend::{Backend, DocId, DocumentKind, Registered};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

/// The scratch folder guard of the library's unit tests, included here because an integration
/// test cannot see the library's test-only items.
#[path = "../src/scratch.rs"]
mod scratch;

#[cfg(test)]
#[path = "live_alerts/stand_in.rs"]
mod stand_in;

/// The sentence of a check that found alerts off.
const FOUND_OFF: &str = "DisplayAlerts was off in Solid Edge and has been turned back on.";
/// The end of the answer of a call with alerts off.
const OFF_FOR_CALL: &str = "Alerts were off for this call and are on again.";
/// The sentence of a restore that failed with the stand-in's busy error.
const NOT_RESTORED: &str = "DisplayAlerts could not be turned back on (Solid Edge is busy (an \
                            invented call)); the next write call turns it on.";

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;
    use crate::scratch::Scratch;
    use crate::stand_in::{Script, StandIn};

    /// A stand-in with `alerts` (`None`: not attached) and doc-1, a part, registered.
    pub(crate) fn stand_in(alerts: Option<bool>) -> Arc<StandIn> {
        let registry = Registered {
            documents: vec![DocId(1)],
            opened: vec![(DocId(1), DocumentKind::Part)],
            sketches: Vec::new(),
        };
        Arc::new(StandIn(Mutex::new(Script { registry, alerts, ..Script::default() })))
    }

    /// A scratch folder holding `cover.par`, and the file's path.
    pub(crate) fn part_file(name: &str) -> (Scratch, String) {
        let scratch = Scratch::new(&format!("live-alerts-{name}"));
        let file = scratch.path().join("cover.par");
        fs::write(&file, b"invented").unwrap();
        let path = file.to_str().unwrap().to_owned();
        (scratch, path)
    }

    pub(crate) async fn connect(
        mode: Mode,
        backend: Arc<StandIn>,
    ) -> RunningService<RoleClient, ()> {
        let (client_io, server_io) = tokio::io::duplex(1 << 20);
        // No index: se_call answers that it is missing, after the guard turned alerts off.
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mcp-alerts");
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
        let Value::Object(map) = args.clone() else { panic!("arguments must be an object") };
        let request = CallToolRequestParams::new(tool.to_owned()).with_arguments(map);
        let result = client.call_tool(request).await.unwrap();
        assert_eq!(result.is_error == Some(true), is_error, "{tool} {args}: {}", text(&result));
        text(&result)
    }

    /// The `Alerts:` line of `se_status`.
    pub(crate) async fn status_line(client: &RunningService<RoleClient, ()>) -> String {
        let status = answer(client, "se_status", json!({}), false).await;
        status.lines().find(|l| l.starts_with("Alerts: ")).unwrap_or_default().to_owned()
    }

    pub(crate) fn writes(backend: &StandIn) -> Vec<bool> {
        backend.0.lock().unwrap().writes.clone()
    }

    pub(crate) fn opened_with(backend: &StandIn) -> Vec<Option<bool>> {
        backend.0.lock().unwrap().opened_with.clone()
    }
}

use support::*;

#[tokio::test]
async fn alerts_on_at_the_start_are_left_alone_and_nothing_is_said() {
    let (_scratch, file) = part_file("on");
    let backend = stand_in(Some(true));
    let client = connect(Mode::Engineer, Arc::clone(&backend)).await;
    let text = answer(&client, "se_open", json!({"path": file}), false).await;
    assert!(text.ends_with("Kind: part. Read-only: no.\n"), "{text}");
    assert_eq!(opened_with(&backend), [Some(true)]);
    assert!(writes(&backend).is_empty());
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn alerts_found_off_are_turned_on_before_the_tool_runs_and_said() {
    let (_scratch, file) = part_file("found-off");
    let backend = stand_in(Some(false));
    let client = connect(Mode::Engineer, Arc::clone(&backend)).await;
    let text = answer(&client, "se_open", json!({"path": file}), false).await;
    assert!(text.ends_with(&format!("Read-only: no.\n\n{FOUND_OFF}")), "{text}");
    assert_eq!(opened_with(&backend), [Some(true)]);
    assert_eq!(writes(&backend), [true]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn se_open_with_alerts_off_opens_with_them_off_and_turns_them_on_after() {
    let (_scratch, file) = part_file("open-off");
    let backend = stand_in(Some(true));
    let client = connect(Mode::Engineer, Arc::clone(&backend)).await;
    let text = answer(&client, "se_open", json!({"path": file, "alerts": "off"}), false).await;
    assert!(text.starts_with("Opened "), "{text}");
    assert!(text.ends_with(&format!("\n{OFF_FOR_CALL}")), "{text}");
    assert_eq!(opened_with(&backend), [Some(false)]);
    assert_eq!(writes(&backend), [false, true]);
    assert_eq!(status_line(&client).await, "Alerts: on");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn se_call_with_alerts_off_turns_them_on_again_in_every_mode() {
    for mode in [Mode::ReadOnly, Mode::Full] {
        let backend = stand_in(Some(true));
        let client = connect(mode, Arc::clone(&backend)).await;
        let args = json!({"target": "application", "member": "Refresh", "alerts": "off"});
        let text = answer(&client, "se_call", args, false).await;
        assert!(text.contains("has not been built yet"), "the index is missing: {text}");
        assert!(text.ends_with(&format!("\n{OFF_FOR_CALL}")), "{mode:?}: {text}");
        assert_eq!(writes(&backend), [false, true], "{mode:?}");
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn a_tool_that_fails_still_gets_alerts_back_on() {
    let (_scratch, file) = part_file("fails");
    let backend = stand_in(Some(true));
    backend.0.lock().unwrap().open_fails = true;
    let client = connect(Mode::Engineer, Arc::clone(&backend)).await;
    let text = answer(&client, "se_open", json!({"path": file, "alerts": "off"}), true).await;
    assert!(text.starts_with("Solid Edge is busy (an invented call)."), "{text}");
    assert!(text.ends_with(&format!("\n{OFF_FOR_CALL}")), "{text}");
    assert_eq!(opened_with(&backend), [Some(false)]);
    assert_eq!(writes(&backend), [false, true]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_restore_that_fails_is_said_shown_in_se_status_and_paid_by_the_next_call() {
    let (_scratch, file) = part_file("owed");
    let backend = stand_in(Some(true));
    backend.0.lock().unwrap().refuse_on = 1;
    let client = connect(Mode::Engineer, Arc::clone(&backend)).await;
    let text = answer(&client, "se_open", json!({"path": file, "alerts": "off"}), false).await;
    assert!(text.ends_with(&format!("\n{NOT_RESTORED}")), "{text}");
    assert_eq!(status_line(&client).await, "Alerts: off (a write call turns them back on)");
    backend.0.lock().unwrap().read_fails = true;
    assert_eq!(
        status_line(&client).await,
        "Alerts: unknown (Solid Edge is busy (an invented call)); a restore failed earlier, so \
         the next write call turns them on"
    );
    backend.0.lock().unwrap().read_fails = false;
    let args = json!({"target": "application", "member": "Refresh"});
    let text = answer(&client, "se_call", args, false).await;
    assert!(text.ends_with(&format!("\n{FOUND_OFF}")), "{text}");
    assert_eq!(status_line(&client).await, "Alerts: on");
    assert_eq!(writes(&backend), [false, true]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_start_check_that_cannot_read_lets_the_call_go_on_unchanged() {
    let (_scratch, file) = part_file("unread");
    let backend = stand_in(Some(false));
    backend.0.lock().unwrap().read_fails = true;
    let client = connect(Mode::Engineer, Arc::clone(&backend)).await;
    let text = answer(&client, "se_open", json!({"path": file}), false).await;
    assert!(text.ends_with("Kind: part. Read-only: no.\n"), "{text}");
    assert!(writes(&backend).is_empty());
    let line = status_line(&client).await;
    assert_eq!(line, "Alerts: unknown (Solid Edge is busy (an invented call))");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn alerts_that_cannot_be_turned_off_refuse_the_call_before_it_sends() {
    let (_scratch, file) = part_file("refused");
    let backend = stand_in(Some(true));
    backend.0.lock().unwrap().refuse_off = true;
    let client = connect(Mode::Engineer, Arc::clone(&backend)).await;
    let text = answer(&client, "se_open", json!({"path": file, "alerts": "off"}), true).await;
    assert_eq!(
        text,
        "Alerts could not be turned off (Solid Edge is busy (an invented call)); nothing was sent."
    );
    assert!(opened_with(&backend).is_empty(), "the tool must not run");
    // The put may have got through, so alerts are turned on to be sure.
    assert_eq!(writes(&backend), [true]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_bad_value_is_refused_before_anything_is_sent() {
    let (_scratch, file) = part_file("bad-value");
    let backend = stand_in(Some(true));
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let text = answer(&client, "se_open", json!({"path": file, "alerts": "OFF"}), true).await;
    assert_eq!(text, "`alerts` must be \"on\" or \"off\", not \"OFF\"; nothing was sent.");
    let args = json!({"target": "application", "member": "Refresh", "alerts": true});
    let text = answer(&client, "se_call", args, true).await;
    assert_eq!(text, "`alerts` must be \"on\" or \"off\", not true; nothing was sent.");
    assert!(opened_with(&backend).is_empty());
    assert!(writes(&backend).is_empty());
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn se_save_ignores_alerts_off() {
    let backend = stand_in(Some(true));
    let client = connect(Mode::Engineer, Arc::clone(&backend)).await;
    let args = json!({"document": "doc-1", "dry_run": true, "alerts": "off"});
    let text = answer(&client, "se_save", args, false).await;
    assert!(text.starts_with("Dry run: doc-1 would be saved"), "{text}");
    assert!(writes(&backend).is_empty());
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn se_status_says_on_off_or_not_attached_and_changes_nothing() {
    for (alerts, line) in [
        (Some(true), "Alerts: on"),
        (Some(false), "Alerts: off (a write call turns them back on)"),
        (None, "Alerts: unknown (not attached to Solid Edge)"),
    ] {
        let backend = stand_in(alerts);
        let client = connect(Mode::ReadOnly, Arc::clone(&backend)).await;
        assert_eq!(status_line(&client).await, line);
        assert!(writes(&backend).is_empty(), "se_status changes nothing");
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn only_write_tools_take_alerts_and_save_and_export_never_do() {
    let client = connect(Mode::Full, stand_in(Some(true))).await;
    let tools = client.list_all_tools().await.unwrap();
    let mut declaring = Vec::new();
    for tool in &tools {
        let schema = Value::Object((*tool.input_schema).clone());
        if schema["properties"].get("alerts").is_none() {
            continue;
        }
        let read_only = tool.annotations.as_ref().and_then(|a| a.read_only_hint);
        assert_ne!(read_only, Some(true), "{} takes alerts but is read-only", tool.name);
        declaring.push(tool.name.to_string());
    }
    declaring.sort();
    assert_eq!(declaring, ["se_call", "se_open", "se_set"]);
    for name in ["se_save", "se_export", "se_get"] {
        let tool = tools.iter().find(|t| t.name == name).unwrap();
        let schema = Value::Object((*tool.input_schema).clone());
        assert!(schema["properties"].get("alerts").is_none(), "{name} must never take alerts");
    }
    client.cancel().await.unwrap();
}
