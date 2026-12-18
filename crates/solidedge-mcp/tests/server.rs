// SPDX-License-Identifier: MIT OR Apache-2.0
//! The MCP server end to end, through rmcp's own client: in process over an in-memory duplex
//! pipe, and as the real binary over stdio (where nothing but protocol frames may reach stdout).
//! Includes the SDK tools in `readonly` and `engineer` mode, on invented downloads.
//! The index is built from the synthetic fixtures of `se-index`; expected values are written by
//! hand from the fixture text and the documented rendering rules.

mod common;

use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::index_build::{self, BuildPlan, SdkPlan, SignatureSource};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::render::NO_GUIDE;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

use common::{build_index, scratch};

const BUILD: &str = "solidedge-mcp index build";

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// A client connected to an in-process server answering from `index`.
    pub(crate) async fn connect(index: PathBuf) -> RunningService<RoleClient, ()> {
        let (client_io, server_io) = tokio::io::duplex(1 << 20);
        let server = SolidEdgeServer::new(index, BUILD.to_owned());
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

    pub(crate) fn text_of(result: &CallToolResult) -> String {
        text(result)
    }

    pub(crate) fn text(result: &CallToolResult) -> String {
        result
            .content
            .iter()
            .filter_map(|c| c.as_text().map(|t| t.text.clone()))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Call a tool and return its text, asserting it is not an error result.
    pub(crate) async fn ok(
        client: &RunningService<RoleClient, ()>,
        tool: &str,
        args: Value,
    ) -> String {
        let result = call(client, tool, args.clone()).await;
        assert_ne!(result.is_error, Some(true), "{tool} {args}: {}", text(&result));
        text(&result)
    }

    pub(crate) fn full_index(name: &str) -> PathBuf {
        build_index(&scratch(name), true).0
    }
}

use support::*;

#[tokio::test]
async fn initialize_announces_the_server_and_its_instructions() {
    let client = connect(scratch("srv-init").join("none.db")).await;
    let info = client.peer_info().unwrap();
    assert_eq!(info.server_info.as_ref().unwrap().name, "solidedge-mcp");
    assert_eq!(info.server_info.as_ref().unwrap().version, env!("CARGO_PKG_VERSION"));
    assert!(info.capabilities.tools.is_some());
    let instructions = info.instructions.as_deref().unwrap();
    assert!(instructions.contains("se_api_search first"), "{instructions}");
    assert!(instructions.contains("case-insensitive"), "{instructions}");
    assert!(instructions.contains("local index"), "{instructions}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn tools_list_has_only_read_only_tools_with_schemas() {
    let client = connect(scratch("srv-list").join("none.db")).await;
    let tools = client.list_all_tools().await.unwrap();
    let mut names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "se_api_enum",
            "se_api_guide",
            "se_api_member",
            "se_api_search",
            "se_api_type",
            "se_bom",
            "se_call",
            "se_data_files",
            "se_document",
            "se_documents",
            "se_drives",
            "se_features",
            "se_get",
            "se_items",
            "se_links",
            "se_occurrences",
            "se_properties",
            "se_release",
            "se_sdk_status",
            "se_selection",
            "se_status",
            "se_update_status",
            "se_variables"
        ]
    );
    for tool in &tools {
        assert!(tool.description.as_deref().is_some_and(|d| d.len() > 40), "{}", tool.name);
        let a = tool.annotations.as_ref().unwrap();
        // se_call is listed in every mode; the mode limits it to Item here (see live_generic).
        let read_only = tool.name != "se_call";
        assert_eq!(a.read_only_hint, Some(read_only), "{}", tool.name);
        assert_eq!(a.destructive_hint, Some(!read_only), "{}", tool.name);
        assert_eq!(a.idempotent_hint, Some(read_only), "{}", tool.name);
        // se_update_status asks the project's release feed; every other tool stays local.
        let open_world = tool.name == "se_update_status";
        assert_eq!(a.open_world_hint, Some(open_world), "{}", tool.name);
        assert!(a.title.is_some());
        assert_eq!(tool.input_schema.get("type"), Some(&json!("object")), "{}", tool.name);
    }
    let search = tools.iter().find(|t| t.name == "se_api_search").unwrap();
    let schema = Value::Object((*search.input_schema).clone());
    assert_eq!(schema["required"], json!(["query"]));
    assert_eq!(schema["properties"]["query"]["maxLength"], json!(1024));
    let kinds = schema.to_string();
    for kind in ["\"type\"", "\"member\"", "\"enum\"", "\"enum_value\"", "\"topic\"", "\"sample\""]
    {
        assert!(kinds.contains(kind), "{kind} missing from {kinds}");
    }
    let member = tools.iter().find(|t| t.name == "se_api_member").unwrap();
    let schema = Value::Object((*member.input_schema).clone());
    let mut required: Vec<String> = serde_json::from_value(schema["required"].clone()).unwrap();
    required.sort();
    assert_eq!(required, ["member", "type"]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn every_tool_answers_from_the_fixture_index() {
    let client = connect(full_index("srv-tools")).await;

    // Search: the exact member first, its signature qualified, the help string as summary.
    let text = ok(&client, "se_api_search", json!({"query": "Turn"})).await;
    let lines: Vec<&str> = text.lines().collect();
    assert!(
        lines[0].ends_with(" hits for \"Turn\" (showing 1-")
            || lines[0].contains("hits for \"Turn\" (showing 1-"),
        "{text}"
    );
    assert_eq!(
        lines[1],
        "- member Gizmo.Turn(Turns: double, [Direction: TurnDirection = 1]) -> double — Turns the gizmo [GizmoLib]"
    );
    assert_eq!(lines[2], "- enum TurnDirection [GizmoLib]");

    // Paging and the kinds filter.
    let text =
        ok(&client, "se_api_search", json!({"query": "turn", "kinds": ["enum_value"], "limit": 2}))
            .await;
    assert!(text.starts_with("4 hits for \"turn\" (showing 1-2):\n"), "{text}");
    assert!(
        text.lines().skip(1).take(2).all(|l| l.starts_with("- enum_value TurnDirection.turn")),
        "{text}"
    );
    assert!(text.ends_with("More hits: call again with offset=2.\n"), "{text}");
    let text = ok(
        &client,
        "se_api_search",
        json!({"query": "turn", "kinds": ["enum_value"], "limit": 2, "offset": 2}),
    )
    .await;
    // Three TurnDirection values by name, then spinLeft, whose help text says "Turn to the left".
    assert!(text.starts_with("4 hits for \"turn\" (showing 3-4):\n"), "{text}");
    assert!(
        text.contains("- enum_value SpinDirection.spinLeft = 1 — Turn to the left [FixtureLib]\n"),
        "{text}"
    );
    assert!(!text.contains("More hits"), "{text}");
    let text = ok(&client, "se_api_search", json!({"query": "zzzqqq"})).await;
    assert!(text.starts_with("No hits for \"zzzqqq\"."), "{text}");

    // Type: ambiguous, then narrowed, then paged.
    let text = ok(&client, "se_api_type", json!({"name": "gizmo"})).await;
    assert_eq!(
        text,
        "\"gizmo\" names 2 types. Call again with `library` set to one of:\n\
         - dispinterface Gizmo [GizmoLib] — A gizmo that turns\n\
         - dispinterface Gizmo [OtherLib] — Another gizmo\n"
    );
    let text = ok(&client, "se_api_type", json!({"name": "Gizmo", "library": "OtherLib"})).await;
    assert_eq!(
        text,
        "dispinterface Gizmo [OtherLib]\nAnother gizmo\n\nMethods (1):\n- Fold() — Folds the other gizmo\n"
    );
    let text = ok(
        &client,
        "se_api_type",
        json!({"name": "Gizmo", "library": "GizmoLib", "members": ["methods"], "limit": 2}),
    )
    .await;
    assert!(
        text.starts_with(
            "dispinterface Gizmo [GizmoLib] — also answers as _IGizmoAuto\nA gizmo that turns\n"
        ),
        "{text}"
    );
    assert!(text.contains("\nMethods (3):\n- Turn(Turns: double, [Direction: TurnDirection = 1]) -> double — Turns the gizmo\n"), "{text}");
    assert!(
        text.ends_with(
            "\nShowing member lines 1-2 of 3. More members: call again with offset=2.\n"
        ),
        "{text}"
    );
    let text = ok(&client, "se_api_type", json!({"name": "NoSuchType"})).await;
    assert_eq!(text, "No type named \"NoSuchType\". Use se_api_search to find the right name.");

    // Member: signatures only for this one (no page documents it in the fixtures).
    let text = ok(
        &client,
        "se_api_member",
        json!({"type": "gizmo", "member": "TURN", "library": "GizmoLib"}),
    )
    .await;
    assert_eq!(
        text,
        "method Gizmo.Turn [GizmoLib]\n\
         Signature: Turn(Turns: double, [Direction: TurnDirection = 1]) -> double\n\
         (dispid 4)\n\
         Description: Turns the gizmo\n\
         Parameters:\n\
         - Turns: double (in)\n\
         - Direction: TurnDirection (in, optional, default 1)\n\
         Returns: double\n\
         (No help page documents this member.)\n"
    );
    // A member known only from its help page: remarks and examples come through.
    let text = ok(&client, "se_api_member", json!({"type": "Widget", "member": "Spin"})).await;
    assert!(text.starts_with("method Widget.Spin [FixtureLib]\nSignature: unknown"), "{text}");
    assert!(text.contains("Remarks: Spinning a locked widget has no effect."), "{text}");
    assert!(text.contains("var angle = widget.Spin(2.0);"), "{text}");
    assert!(text.contains("```csharp\n"), "{text}");
    let text = ok(
        &client,
        "se_api_member",
        json!({"type": "Gizmo", "member": "Nope", "library": "GizmoLib"}),
    )
    .await;
    assert!(text.starts_with("\"Gizmo\" has no member \"Nope\"."), "{text}");

    // Enum by name (descriptions from the fixture help page) and by value.
    let text = ok(&client, "se_api_enum", json!({"name": "spindirection"})).await;
    assert_eq!(
        text,
        // The help page's description wins over the type library's help string.
        "enum SpinDirection [FixtureLib] — Which way to spin.\n\
         - spinLeft = 1 — Turn to the left\n\
         - spinRight = 16\n\
         - spinNone = -1\n\
         - spinNext = 0\n\
         - spinHigh = -2\n\
         - spinAlias = 16 — Same as right\n"
    );
    let text = ok(&client, "se_api_enum", json!({"value": "0x10"})).await;
    assert_eq!(
        text,
        "Enumeration constants matching \"0x10\":\n\
         - SpinDirection.spinRight = 16 [FixtureLib]\n\
         - SpinDirection.spinAlias = 16 [FixtureLib] — Same as right\n"
    );
    let text = ok(&client, "se_api_enum", json!({"name": "SpinDirection", "value": "16"})).await;
    assert!(text.ends_with("- spinRight = 16\n- spinAlias = 16 — Same as right\n"), "{text}");

    // Guide: contents, children, a topic, samples.
    let text = ok(&client, "se_api_guide", json!({})).await;
    assert!(
        text.starts_with(
            "Programmer's guide contents (top level):\n\
             - Welcome (page: Welcome.html)\n\
             - Guide [has children]\n\
             - Reference (page: FixtureLib_P.html)\n"
        ),
        "{text}"
    );
    assert!(text.ends_with("Sample projects (2):\n- Fixture.Spinner (csharp): 1 files\n- Fixture.Spinner (vbnet): 1 files\nList a project's files with `sample` set to the project name.\n"), "{text}");
    let text = ok(&client, "se_api_guide", json!({"parent": "guide"})).await;
    assert!(
        text.starts_with(
            "Contents under \"guide\":\n\
             - Getting Started's Guide (id: Getting Started's Guide) [has children]\n\
             - Widget Object (page: FixtureLib~Widget.html)\n"
        ),
        "{text}"
    );
    let text = ok(&client, "se_api_guide", json!({"id": "getting started's guide"})).await;
    assert!(text.starts_with("# Getting Started's Guide\nIn: Guide\n(id: Getting Started's Guide)\n\nWelcome to the gizmo guide."), "{text}");
    assert!(text.ends_with("See also: Next Steps\n"), "{text}");
    let paged =
        ok(&client, "se_api_guide", json!({"title": "Getting Started's Guide", "limit": 1})).await;
    assert!(paged.contains("(Lines 1-1 of "), "{paged}");
    assert!(paged.contains("More: call again with offset=1.)"), "{paged}");
    let text = ok(&client, "se_api_guide", json!({"sample": "fixture.spinner"})).await;
    assert!(text.starts_with("Sample project fixture.spinner (2 files):\n- cs/Fixture.Spinner/Fixture.Spinner/Program.cs ("), "{text}");
    let text = ok(
        &client,
        "se_api_guide",
        json!({"sample": "CS/fixture.spinner/Fixture.Spinner/Program.cs"}),
    )
    .await;
    assert!(text.starts_with("Sample cs/Fixture.Spinner/Fixture.Spinner/Program.cs (project Fixture.Spinner, file Fixture.Spinner/Program.cs)\n```csharp\n"), "{text}");

    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_signatures_only_index_says_help_is_missing() {
    let (index, _) = build_index(&scratch("srv-plain"), false);
    let client = connect(index).await;
    let text = ok(&client, "se_api_guide", json!({})).await;
    assert_eq!(text, NO_GUIDE);
    let text = ok(
        &client,
        "se_api_member",
        json!({"type": "Gizmo", "member": "Turn", "library": "GizmoLib"}),
    )
    .await;
    assert!(text.ends_with("(This index has signatures only: descriptions are the type library's one-liners; remarks, examples and guides need the optional Solid Edge SDK: set it up with `solidedge-mcp sdk install <downloaded archive>...` (se_sdk_status says what is missing), then run `solidedge-mcp index build`.)\n"), "{text}");
    assert_eq!(text.matches("signatures only").count(), 1);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_missing_index_gives_a_helpful_normal_answer_and_is_picked_up_later() {
    let dir = scratch("srv-missing");
    let index = dir.join("index.db");
    let client = connect(index.clone()).await;
    for (tool, args) in [
        ("se_api_search", json!({"query": "widget"})),
        ("se_api_type", json!({"name": "Widget"})),
        ("se_api_member", json!({"type": "Widget", "member": "Spin"})),
        ("se_api_enum", json!({"name": "SpinDirection"})),
        ("se_api_guide", json!({})),
    ] {
        let text = ok(&client, tool, args).await;
        assert!(
            text.starts_with("The Solid Edge API index has not been built yet"),
            "{tool}: {text}"
        );
        assert!(text.contains(&format!("\n  {BUILD}\n")), "{tool}: {text}");
    }
    // Build it while the server runs: the next call answers from it, no restart.
    let (built, _) = build_index(&dir, false);
    assert_eq!(built, index);
    let text = ok(&client, "se_api_type", json!({"name": "Bracket"})).await;
    assert!(text.starts_with("dispinterface Bracket [GizmoLib]"), "{text}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn bad_input_is_a_clean_error_and_the_server_keeps_running() {
    let client = connect(full_index("srv-bad")).await;
    let long = "x".repeat(2000);
    let result = call(&client, "se_api_search", json!({"query": long})).await;
    assert_eq!(result.is_error, Some(true));
    assert_eq!(text(&result), "`query` is 2000 bytes long, over the 1024-byte limit; shorten it.");
    let result =
        call(&client, "se_api_member", json!({"type": "x".repeat(300), "member": "Turn"})).await;
    assert_eq!(result.is_error, Some(true));
    assert_eq!(text(&result), "`type` is 300 bytes long, over the 256-byte limit; shorten it.");
    let result = call(&client, "se_api_enum", json!({})).await;
    assert_eq!(result.is_error, Some(true));
    let result = call(&client, "se_api_search", json!({"query": "  "})).await;
    assert_eq!(result.is_error, Some(true));
    // A limit far over the cap is clamped, not refused.
    let text_ok = ok(
        &client,
        "se_api_search",
        json!({"query": "turn", "limit": 100000, "offset": 4000000000u32}),
    )
    .await;
    assert!(text_ok.contains("none at offset 10000"), "{text_ok}");

    // Arguments that do not fit the schema, and an unknown tool.
    // rmcp answers arguments that do not deserialize with an error result, not a protocol error.
    let bad_kind = call(&client, "se_api_search", json!({"query": "x", "kinds": ["planet"]})).await;
    assert_eq!(bad_kind.is_error, Some(true));
    assert!(text(&bad_kind).contains("unknown variant `planet`"), "{}", text(&bad_kind));
    let unknown = client.call_tool(CallToolRequestParams::new("se_api_launch")).await;
    assert!(unknown.is_err(), "{unknown:?}");

    // Still answering.
    let text = ok(&client, "se_api_enum", json!({"value": "turnNone"})).await;
    assert!(text.contains("TurnDirection.turnNone = 0 [GizmoLib] — Stay put"), "{text}");
    client.cancel().await.unwrap();
}

#[test]
fn serve_writes_only_protocol_frames_to_stdout() {
    let (index, _) = build_index(&scratch("srv-stdio"), true);
    let mut child = Command::new(env!("CARGO_BIN_EXE_solidedge-mcp"))
        .args(["serve", "--index", index.to_str().unwrap()])
        // Not inherited from the shell running the tests.
        .env("SE_MCP_MODE", "readonly")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let requests = [
        json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "test", "version": "0"}}}),
        json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {
            "name": "se_api_enum", "arguments": {"value": "spinLeft"}}}),
        json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {
            "name": "se_api_search", "arguments": {"query": "y".repeat(5000)}}}),
        json!({"jsonrpc": "2.0", "id": 5, "method": "tools/call", "params": {
            "name": "se_api_type", "arguments": {"name": "Bracket"}}}),
    ];
    let mut stdin = child.stdin.take().unwrap();
    for request in &requests {
        writeln!(stdin, "{request}").unwrap();
    }
    stdin.flush().unwrap();
    // Collect until every response arrived, then close stdin so the server exits.
    let mut stdout = child.stdout.take().unwrap();
    let mut collected = String::new();
    let mut buf = [0u8; 4096];
    while collected.lines().filter(|l| l.contains("\"id\":5")).count() == 0 {
        let n = stdout.read(&mut buf).unwrap();
        assert!(n > 0, "stdout closed early: {collected}");
        collected.push_str(std::str::from_utf8(&buf[..n]).unwrap());
    }
    drop(stdin);
    let status = child.wait().unwrap();
    let mut rest = String::new();
    stdout.read_to_string(&mut rest).unwrap();
    collected.push_str(&rest);
    assert!(status.success(), "{status:?}");

    let frames: Vec<Value> = collected
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("not JSON ({e}): {line}")))
        .collect();
    assert!(frames.iter().all(|f| f["jsonrpc"] == "2.0"), "{collected}");
    let by_id = |id: u64| {
        frames
            .iter()
            .find(|f| f["id"] == json!(id))
            .unwrap_or_else(|| panic!("no response {id}: {collected}"))
    };
    assert_eq!(by_id(1)["result"]["serverInfo"]["name"], "solidedge-mcp");
    assert_eq!(by_id(2)["result"]["tools"].as_array().unwrap().len(), 23);
    let enum_text = by_id(3)["result"]["content"][0]["text"].as_str().unwrap();
    assert_eq!(
        enum_text,
        "Enumeration constants matching \"spinLeft\":\n- SpinDirection.spinLeft = 1 [FixtureLib] — Turn to the left\n"
    );
    assert_eq!(by_id(4)["result"]["isError"], true);
    assert!(
        by_id(5)["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("dispinterface Bracket [GizmoLib]")
    );
}

/// A server in `mode` whose per-user SDK home is `user_home`, with no installation known.
#[cfg(test)]
async fn connect_with(
    index: PathBuf,
    mode: Mode,
    sdk: SdkSettings,
) -> RunningService<RoleClient, ()> {
    let (client_io, server_io) = tokio::io::duplex(1 << 20);
    let server = SolidEdgeServer::with_options(ServerOptions {
        index,
        build_command: BUILD.to_owned(),
        mode,
        sdk,
        audit: solidedge_mcp::audit::AuditSetting::Off,
    });
    tokio::spawn(async move {
        if let Ok(running) = server.serve(server_io).await {
            let _ = running.waiting().await;
        }
    });
    ().serve(client_io).await.unwrap()
}

#[tokio::test]
async fn readonly_mode_neither_lists_nor_runs_the_install_tool() {
    let dir = scratch("srv-readonly-install");
    let user = dir.join("user").join("SDK");
    let settings = SdkSettings { user_home: Some(user.clone()), ..SdkSettings::default() };
    let client = connect_with(dir.join("none.db"), Mode::ReadOnly, settings).await;
    let tools = client.list_all_tools().await.unwrap();
    assert_eq!(tools.len(), 23);
    assert!(tools.iter().all(|t| t.name != "se_sdk_install"));
    let zip = common::sdk_archive(&dir.join("one.zip"));
    let Value::Object(args) = json!({"sources": [zip.to_str().unwrap()]}) else {
        panic!("arguments must be an object")
    };
    let refused =
        client.call_tool(CallToolRequestParams::new("se_sdk_install").with_arguments(args)).await;
    assert!(refused.is_err(), "{refused:?}");
    assert!(!user.exists());
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn engineer_mode_installs_into_the_sdk_home_and_status_shows_it() {
    let dir = scratch("srv-engineer-install");
    let user = dir.join("user").join("SDK");
    let settings = SdkSettings { user_home: Some(user.clone()), ..SdkSettings::default() };
    let client = connect_with(dir.join("none.db"), Mode::Engineer, settings).await;
    let tools = client.list_all_tools().await.unwrap();
    assert_eq!(tools.len(), 28);
    let install = tools.iter().find(|t| t.name == "se_sdk_install").unwrap();
    let a = install.annotations.as_ref().unwrap();
    assert_eq!(a.read_only_hint, Some(false));
    assert_eq!(a.destructive_hint, Some(false));
    assert_eq!(a.idempotent_hint, Some(false));
    assert_eq!(a.open_world_hint, Some(false));
    let schema = Value::Object((*install.input_schema).clone());
    assert_eq!(schema["required"], json!(["sources"]));
    assert_eq!(schema["properties"]["sources"]["maxItems"], json!(16));
    let status = tools.iter().find(|t| t.name == "se_sdk_status").unwrap();
    assert_eq!(status.annotations.as_ref().unwrap().read_only_hint, Some(true));

    // Before: nothing there; the tool names the per-user home it would look in.
    let text = ok(&client, "se_sdk_status", json!({})).await;
    assert!(text.starts_with("No SDK home found."), "{text}");
    assert!(text.contains(&format!("Looked in: {}\n", user.display())), "{text}");
    assert!(
        text.contains("the se_sdk_install tool (needs SE_MCP_MODE=engineer or full)"),
        "{text}"
    );

    // Bad input is refused before anything is read.
    let result = call(&client, "se_sdk_install", json!({"sources": ["relative.zip"]})).await;
    assert_eq!(result.is_error, Some(true));
    assert_eq!(
        text_of(&result),
        "\"relative.zip\" is not an absolute path; give the full path of the download."
    );
    let result = call(&client, "se_sdk_install", json!({"sources": []})).await;
    assert_eq!(result.is_error, Some(true));
    assert!(!user.exists());

    let sdk_zip = common::sdk_archive(&dir.join("one.zip"));
    let programs_zip = common::programs_archive(&dir.join("two.zip"));
    let text = ok(
        &client,
        "se_sdk_install",
        json!({"sources": [sdk_zip.to_str().unwrap(), programs_zip.to_str().unwrap()]}),
    )
    .await;
    let expected = format!(
        "SDK home: {u} (the per-user SDK folder)\n\
         The per-user SDK folder is used because no Solid Edge installation was found (pass \
         --install <folder> or set SE_MCP_INSTALL to use its SDK folder).\n\
         {a}: the SDK archive\n  placed API_Samples\n  placed Advanced\n  placed sesdk.chm\n  \
         Left out (not SDK parts): Readme.txt\n\
         {b}: the sample-programs archive\n  placed Sample_Programs\n\
         Next step: run `solidedge-mcp index build` to index the SDK (the first build decompiles \
         the help file, about a minute).\n",
        u = user.display(),
        a = sdk_zip.display(),
        b = programs_zip.display()
    );
    assert_eq!(text, expected);

    // Again without replace: kept; with replace: replaced.
    let text = ok(&client, "se_sdk_install", json!({"sources": [sdk_zip.to_str().unwrap()]})).await;
    assert!(
        text.contains(
            "  skipped sesdk.chm: already in the SDK home (use `replace: true` to replace it)\n"
        ),
        "{text}"
    );
    let text = ok(
        &client,
        "se_sdk_install",
        json!({"sources": [sdk_zip.to_str().unwrap()], "replace": true}),
    )
    .await;
    assert!(text.contains("  replaced sesdk.chm\n"), "{text}");

    // A file that is not a download: an error result, the server keeps running.
    let note = dir.join("note.txt");
    std::fs::write(&note, "invented note").unwrap();
    let result =
        call(&client, "se_sdk_install", json!({"sources": [note.to_str().unwrap()]})).await;
    assert_eq!(result.is_error, Some(true));
    assert!(text_of(&result).contains("is not a Solid Edge SDK source"), "{}", text_of(&result));

    // The status shows the home and the part names, no other path.
    let text = ok(&client, "se_sdk_status", json!({})).await;
    let with_path: Vec<&str> =
        text.lines().filter(|l| l.contains(dir.to_str().unwrap()) || l.contains(":\\")).collect();
    assert_eq!(with_path, [format!("SDK home: {} (the per-user SDK folder)", user.display())]);
    assert_eq!(
        text,
        format!(
            "SDK home: {} (the per-user SDK folder)\n\
             Found the SDK help file (sesdk.chm)\n\
             Found the API samples (API_Samples)\n\
             Found the advanced SDK material (Advanced)\n\
             Found the sample programs (Sample_Programs)\n\
             Next step: run `solidedge-mcp index build` to index it (the first build decompiles \
             the help file, about a minute).\n",
            user.display()
        )
    );
    client.cancel().await.unwrap();

    // SE_MCP_INSTALL names an installation whose SDK folder holds only a readme, so the
    // per-user home is used: the tool names no path of that installation, only the variable.
    let install = dir.join("install");
    common::put(&install.join("SDK"), "Readme.txt", b"invented readme");
    let settings = SdkSettings {
        explicit: None,
        install_root: Some(install.clone()),
        install_from_env: true,
        user_home: Some(user.clone()),
    };
    let client = connect_with(dir.join("none.db"), Mode::ReadOnly, settings).await;
    let text = ok(&client, "se_sdk_status", json!({})).await;
    let with_path: Vec<&str> =
        text.lines().filter(|l| l.contains(dir.to_str().unwrap()) || l.contains(":\\")).collect();
    assert_eq!(with_path, [format!("SDK home: {} (the per-user SDK folder)", user.display())]);
    assert!(
        text.ends_with(
            "Next step: run `solidedge-mcp index build` with SE_MCP_INSTALL still set to index it \
             (the first build decompiles the help file, about a minute).\n"
        ),
        "{text}"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn sdk_status_names_a_missing_sdk_variable() {
    let dir = scratch("srv-status-missing");
    let settings = SdkSettings { explicit: Some(dir.join("typo")), ..SdkSettings::default() };
    let client = connect_with(dir.join("none.db"), Mode::ReadOnly, settings).await;
    let result = call(&client, "se_sdk_status", json!({})).await;
    assert_eq!(result.is_error, Some(true));
    assert!(text_of(&result).starts_with("SE_MCP_SDK names "), "{}", text_of(&result));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn sample_programs_are_listed_read_and_searched() {
    let dir = scratch("srv-programs");
    let src = common::sources(&dir);
    let home = dir.join("SDK");
    common::sdk_home(&home, true, true, false, true);
    let index = dir.join("index.db");
    let plan = BuildPlan {
        index: index.clone(),
        signatures: SignatureSource::Idl { dir: src.idl },
        sdk: SdkPlan::at(&home, Some(dir.join("cache"))),
    };
    index_build::build_with(&plan, &mut |_| {}, &common::fixture_decompiler).unwrap();
    let client = connect(index).await;

    let text = ok(&client, "se_api_guide", json!({})).await;
    assert!(
        text.ends_with(
            "Sample projects (2):\n- Fixture.Spinner (csharp): 1 files\n- Fixture.Spinner (vbnet): 1 files\n\
             Sample programs (3 projects):\n- Alpha (csharp): 1 files\n- Beta (vb): 1 files\n- Gamma (cpp): 1 files\n\
             List a project's files with `sample` set to the project name.\n"
        ),
        "{text}"
    );
    let text = ok(&client, "se_api_guide", json!({"sample": "gamma"})).await;
    assert_eq!(
        text,
        "Sample project gamma (1 files):\n- programs/Gamma/main.cpp (2 lines)\n\
         Open a file with `sample` set to its id.\n"
    );
    let text = ok(&client, "se_api_guide", json!({"sample": "programs/Gamma/main.cpp"})).await;
    assert!(
        text.starts_with(
            "Sample programs/Gamma/main.cpp (project Gamma, file main.cpp)\n```cpp\n// Turns a gizmo.\n"
        ),
        "{text}"
    );
    let text = ok(&client, "se_api_search", json!({"query": "Module1", "kinds": ["sample"]})).await;
    assert!(text.contains("programs/Beta/Module1.bas"), "{text}");
    assert!(text.contains("Visual Basic 6 sample program, project Beta"), "{text}");
    client.cancel().await.unwrap();
}

#[test]
fn serve_lists_the_install_tool_only_in_engineer_mode_and_warns_on_an_unknown_mode() {
    let dir = scratch("srv-modes");
    let index = dir.join("none.db");
    for (mode, tools, warns) in [("engineer", 28, false), ("bogus", 23, true), ("", 23, false)] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_solidedge-mcp"))
            .args(["serve", "--index", index.to_str().unwrap()])
            .env("SE_MCP_MODE", mode)
            .env("LOCALAPPDATA", &dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        for request in [
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
                "protocolVersion": "2025-06-18", "capabilities": {},
                "clientInfo": {"name": "test", "version": "0"}}}),
            json!({"jsonrpc": "2.0", "method": "notifications/initialized"}),
            json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        ] {
            writeln!(stdin, "{request}").unwrap();
        }
        stdin.flush().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let mut collected = String::new();
        let mut buf = [0u8; 4096];
        // Until the whole response line arrived.
        while !collected.split_inclusive('\n').any(|l| l.ends_with('\n') && l.contains("\"id\":2"))
        {
            let n = stdout.read(&mut buf).unwrap();
            assert!(n > 0, "stdout closed early: {collected}");
            collected.push_str(std::str::from_utf8(&buf[..n]).unwrap());
        }
        drop(stdin);
        let output = child.wait_with_output().unwrap();
        let line = collected.lines().find(|l| l.contains("\"id\":2")).unwrap();
        let frame: Value = serde_json::from_str(line).unwrap();
        assert_eq!(frame["result"]["tools"].as_array().unwrap().len(), tools, "{mode}");
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert_eq!(stderr.contains("running in readonly mode"), warns, "{mode}: {stderr}");
    }
}

#[tokio::test]
async fn every_listed_sample_id_can_be_opened() {
    let dir = scratch("srv-long-ids");
    let src = common::sources(&dir);
    let home = dir.join("SDK");
    common::sdk_home(&home, false, false, false, true);
    // "programs/Delta/" is 15 bytes: a 241-byte path makes a 256-byte id, 242 one over.
    let deep = format!("{}/{}", "d".repeat(120), "e".repeat(100));
    let fits = format!("{deep}/{}.cs", "f".repeat(241 - 221 - 3 - 1));
    let over = format!("{deep}/{}.cs", "g".repeat(241 - 221 - 3));
    assert_eq!(fits.len(), 241);
    assert_eq!(over.len(), 242);
    let programs = home.join("Sample_Programs").join("Delta");
    common::put(&programs, &fits, b"class Fits {}");
    common::put(&programs, &over, b"class Over {}\n");
    let index = dir.join("index.db");
    let plan = BuildPlan {
        index: index.clone(),
        signatures: SignatureSource::Idl { dir: src.idl },
        sdk: SdkPlan::at(&home, None),
    };
    let summary = index_build::build_with(&plan, &mut |_| {}, &common::fixture_decompiler).unwrap();
    assert_eq!(summary.help.as_ref().unwrap().programs_id_too_long, 1);
    let report = index_build::report_lines(&summary).join("\n");
    assert!(
        report.contains(
            "Sample programs: 4 files: C# 2, C++ 1, Visual Basic 6 1 (left out 0; 1 more whose id \
             would be over 256 bytes)"
        ),
        "{report}"
    );
    let client = connect(index).await;
    let id = format!("programs/Delta/{fits}");
    assert_eq!(id.len(), 256);
    let text = ok(&client, "se_api_guide", json!({"sample": "delta"})).await;
    assert_eq!(
        text,
        format!(
            "Sample project delta (1 files):\n- {id} (1 lines)\nOpen a file with `sample` set to \
             its id.\n"
        )
    );
    let text = ok(&client, "se_api_guide", json!({"sample": id})).await;
    assert!(text.contains("class Fits {}"), "{text}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn sdk_status_uses_the_same_lookup_rule() {
    let dir = scratch("srv-status-rule");
    let install = dir.join("install");
    let user = dir.join("user").join("SDK");
    common::put(&install.join("SDK"), "Readme.txt", b"invented readme");
    common::sdk_home(&user, false, true, false, false);
    let settings = SdkSettings {
        explicit: None,
        install_root: Some(install.clone()),
        install_from_env: false,
        user_home: Some(user.clone()),
    };
    let client = connect_with(dir.join("none.db"), Mode::ReadOnly, settings).await;
    let text = ok(&client, "se_sdk_status", json!({})).await;
    assert!(
        text.starts_with(&format!("SDK home: {} (the per-user SDK folder)\n", user.display())),
        "{text}"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_install_tool_refuses_a_file_valued_sdk_setting() {
    let dir = scratch("srv-install-file");
    common::put(&dir, "sesdk.chm", &common::fake_chm());
    let chm = dir.join("sesdk.chm");
    let settings = SdkSettings { explicit: Some(chm.clone()), ..SdkSettings::default() };
    let client = connect_with(dir.join("none.db"), Mode::Engineer, settings).await;
    let zip = common::sdk_archive(&dir.join("one.zip"));
    let result = call(&client, "se_sdk_install", json!({"sources": [zip.to_str().unwrap()]})).await;
    assert_eq!(result.is_error, Some(true));
    assert_eq!(
        text_of(&result),
        format!(
            "SE_MCP_SDK names the file {}, but installing needs the SDK folder: name the folder \
             the SDK goes into, or unset SE_MCP_SDK to use the installation's SDK folder",
            chm.display()
        )
    );
    assert!(!dir.join("API_Samples").exists());
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_install_tool_needs_no_data_folder_for_a_writable_installation() {
    let dir = scratch("srv-install-no-data");
    let install = dir.join("install");
    std::fs::create_dir_all(install.join("Program")).unwrap();
    let settings = SdkSettings {
        explicit: None,
        install_root: Some(install.clone()),
        install_from_env: false,
        user_home: None,
    };
    let client = connect_with(dir.join("none.db"), Mode::Engineer, settings).await;
    let zip = common::sdk_archive(&dir.join("one.zip"));
    let text = ok(&client, "se_sdk_install", json!({"sources": [zip.to_str().unwrap()]})).await;
    assert!(
        text.starts_with(&format!(
            "SDK home: {} (the installation's SDK folder, created now)\n",
            install.join("SDK").display()
        )),
        "{text}"
    );
    assert!(install.join("SDK").join("sesdk.chm").is_file());
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_install_tool_reports_a_home_that_cannot_be_locked() {
    let dir = scratch("srv-install-lock");
    let home = dir.join("home");
    std::fs::create_dir_all(home.join(".se-mcp-install.lock")).unwrap();
    let settings = SdkSettings { explicit: Some(home.clone()), ..SdkSettings::default() };
    let client = connect_with(dir.join("none.db"), Mode::Engineer, settings).await;
    let zip = common::sdk_archive(&dir.join("one.zip"));
    let result = call(&client, "se_sdk_install", json!({"sources": [zip.to_str().unwrap()]})).await;
    assert_eq!(result.is_error, Some(true));
    let text = text_of(&result);
    assert!(
        text.contains("The SDK home could not be used: cannot lock the SDK home with "),
        "{text}"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_install_tool_names_the_build_that_finds_an_sdk_mcp_sdk_home() {
    let dir = scratch("srv install next step");
    let home = dir.join("my home");
    std::fs::create_dir_all(&home).unwrap();
    let settings = SdkSettings { explicit: Some(home.clone()), ..SdkSettings::default() };
    let client = connect_with(dir.join("none.db"), Mode::Engineer, settings).await;
    let zip = common::sdk_archive(&dir.join("one.zip"));
    let text = ok(&client, "se_sdk_install", json!({"sources": [zip.to_str().unwrap()]})).await;
    assert!(
        text.ends_with(&format!(
            "Next step: run `solidedge-mcp index build` with SE_MCP_SDK still set (or \
             `solidedge-mcp index build --sdk \"{}\"`) to index the SDK (the first build \
             decompiles the help file, about a minute).\n",
            home.display()
        )),
        "{text}"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_sdk_tools_name_the_build_that_finds_an_se_mcp_install_home() {
    let dir = scratch("srv install root next step");
    let install = dir.join("my install");
    std::fs::create_dir_all(install.join("Program")).unwrap();
    let settings = SdkSettings {
        explicit: None,
        install_root: Some(install.clone()),
        install_from_env: true,
        user_home: None,
    };
    let client = connect_with(dir.join("none.db"), Mode::Engineer, settings).await;
    let zip = common::sdk_archive(&dir.join("one.zip"));
    let text = ok(&client, "se_sdk_install", json!({"sources": [zip.to_str().unwrap()]})).await;
    let build = format!(
        "`solidedge-mcp index build` with SE_MCP_INSTALL still set (or `solidedge-mcp index build \
         --install \"{}\"`)",
        install.display()
    );
    assert!(
        text.ends_with(&format!(
            "Next step: run {build} to index the SDK (the first build decompiles the help file, \
             about a minute).\n"
        )),
        "{text}"
    );
    let text = ok(&client, "se_sdk_status", json!({})).await;
    assert!(text.contains(&format!("then run {build}. What is there is already")), "{text}");
    client.cancel().await.unwrap();
}
