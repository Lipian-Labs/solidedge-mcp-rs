// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: `se_data_files` through the server and the COM backend against the Solid Edge
//! running on this machine, if any, and the real disk.
//!
//! `cargo test -p solidedge-mcp --test live_data_files_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and changes nothing: the tool reads `GetGlobalParameter` for its
//! closed list of settings and the material table, and only reads files. The test checks that
//! the answer has a Locations section and is no error; it asserts nothing about the content and
//! prints only the answer's length and its summary line (which holds counts, no names). When
//! Solid Edge is not running it says so and passes.

use std::sync::Arc;
use std::time::Duration;

use rmcp::model::CallToolRequestParams;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::backend::ComBackend;
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

const TIMEOUT: Duration = Duration::from_secs(10);

#[tokio::test]
#[ignore = "needs a running Solid Edge; reads settings and files only"]
async fn the_tool_answers_with_a_locations_section_from_the_running_solid_edge() {
    let dir = std::env::temp_dir();
    let options = ServerOptions {
        index: dir.join("solidedge-mcp-data-files-real-none.db"),
        build_command: "solidedge-mcp index build".to_owned(),
        mode: Mode::ReadOnly,
        sdk: SdkSettings::default(),
        audit: solidedge_mcp::audit::AuditSetting::Off,
    };
    let server = SolidEdgeServer::with_backend(options, Arc::new(ComBackend::solid_edge(TIMEOUT)));
    let (client_io, server_io) = tokio::io::duplex(1 << 22);
    tokio::spawn(async move {
        if let Ok(running) = server.serve(server_io).await {
            let _ = running.waiting().await;
        }
    });
    let client: rmcp::service::RunningService<RoleClient, ()> = ().serve(client_io).await.unwrap();
    let Value::Object(args) = json!({"check": "all"}) else {
        panic!("arguments must be an object")
    };
    let request = CallToolRequestParams::new("se_data_files".to_owned()).with_arguments(args);
    let result = client.call_tool(request).await.unwrap();
    let text: String = result
        .content
        .iter()
        .filter_map(|c| c.as_text().map(|t| t.text.clone()))
        .collect::<Vec<_>>()
        .join("\n");
    if result.is_error == Some(true) && text.starts_with("Solid Edge is not running") {
        println!("Solid Edge not running; nothing else is read");
        client.cancel().await.unwrap();
        return;
    }
    assert_ne!(result.is_error, Some(true), "the tool answered an error");
    assert!(text.contains("\nLocations:\n"), "no Locations section");
    println!("answer: {} characters", text.chars().count());
    println!("{}", text.lines().last().unwrap_or_default());
    client.cancel().await.unwrap();
}
