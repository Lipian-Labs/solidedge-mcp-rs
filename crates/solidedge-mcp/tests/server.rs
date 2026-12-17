// SPDX-License-Identifier: MIT OR Apache-2.0
//! The MCP server end to end, through rmcp's own client: in process over an in-memory duplex
//! pipe, and as the real binary over stdio (where nothing but protocol frames may reach stdout).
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
use solidedge_mcp::render::NO_GUIDE;
use solidedge_mcp::server::SolidEdgeServer;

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
async fn tools_list_has_six_read_only_tools_with_schemas() {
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
            "se_sdk_status"
        ]
    );
    for tool in &tools {
        assert!(tool.description.as_deref().is_some_and(|d| d.len() > 40), "{}", tool.name);
        let a = tool.annotations.as_ref().unwrap();
        assert_eq!(a.read_only_hint, Some(true), "{}", tool.name);
        assert_eq!(a.destructive_hint, Some(false), "{}", tool.name);
        assert_eq!(a.idempotent_hint, Some(true), "{}", tool.name);
        assert_eq!(a.open_world_hint, Some(false), "{}", tool.name);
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
    assert_eq!(by_id(2)["result"]["tools"].as_array().unwrap().len(), 6);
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
