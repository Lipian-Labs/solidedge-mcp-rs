// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: the alerts guard against the Solid Edge running on this machine, if any.
//!
//! `cargo test -p solidedge-mcp --test live_alerts_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and opens, changes, saves or closes no document. It attaches
//! (which turns alerts on when they were off), expects `DisplayAlerts` on, turns it off through
//! the backend as a crashed call could have left it, then makes one harmless write call through
//! the server (`se_part_new` with `dry_run: true`, which sends nothing) and expects the answer
//! to say alerts were turned back on and the backend to read them on. A guard of the test turns
//! alerts on when it ends, also when it fails, so a failing run cannot leave them off. When
//! Solid Edge is not running it says so and passes.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use rmcp::model::CallToolRequestParams;
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::json;
use solidedge_mcp::backend::{Backend, ComBackend, ErrorKind};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

const TIMEOUT: Duration = Duration::from_secs(30);
/// The sentence of a check that found alerts off.
const FOUND_OFF: &str = "DisplayAlerts was off in Solid Edge and has been turned back on.";

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// Turns alerts on when dropped, whatever the test did.
    pub(crate) struct AlertsOn(pub(crate) Arc<ComBackend>);

    impl Drop for AlertsOn {
        fn drop(&mut self) {
            match self.0.set_alerts(true) {
                Ok(()) => println!("alerts turned on at the end"),
                Err(e) => println!("ALERTS COULD NOT BE TURNED ON ({e}); turn them on by hand"),
            }
        }
    }

    pub(crate) async fn connect(backend: Arc<ComBackend>) -> RunningService<RoleClient, ()> {
        let (client_io, server_io) = tokio::io::duplex(1 << 20);
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mcp-alerts-real");
        let options = ServerOptions {
            index: dir.join("none.db"),
            build_command: "solidedge-mcp index build".to_owned(),
            mode: Mode::Full,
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
}

use support::*;

#[tokio::test]
#[ignore = "needs a running Solid Edge"]
async fn alerts_left_off_are_turned_back_on_by_the_next_write_call() {
    let backend = Arc::new(ComBackend::solid_edge(TIMEOUT));
    match backend.status() {
        Ok(status) => println!("attached: {:?} {:?}", status.name, status.version),
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("Solid Edge not running; nothing to check");
            return;
        }
        Err(e) => panic!("status failed ({e}), stopping"),
    }
    let _on_at_end = AlertsOn(Arc::clone(&backend));
    assert_eq!(backend.alerts().unwrap(), Some(true), "alerts are on after attaching");
    backend.set_alerts(false).unwrap();
    assert_eq!(backend.alerts().unwrap(), Some(false));
    println!("alerts turned off through the backend");
    let client = connect(Arc::clone(&backend)).await;
    let args = json!({"dry_run": true}).as_object().unwrap().clone();
    let request = CallToolRequestParams::new("se_part_new".to_owned()).with_arguments(args);
    let result = client.call_tool(request).await.unwrap();
    let texts: Vec<String> =
        result.content.iter().filter_map(|c| c.as_text().map(|t| t.text.clone())).collect();
    println!("se_part_new answered: {texts:?}");
    assert_ne!(result.is_error, Some(true));
    assert!(texts.iter().any(|t| t == FOUND_OFF), "{texts:?}");
    assert_eq!(backend.alerts().unwrap(), Some(true), "alerts are on after the call");
    client.cancel().await.unwrap();
}
