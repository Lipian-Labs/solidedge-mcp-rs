// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_set` end to end through rmcp's client: the server checks each request against an API
//! index built from an invented type library (written below), and a stand-in [`Backend`] plays
//! the COM side (the target's live type, kept handles, the value before and after), so no Solid
//! Edge is needed. Every refusal has a test with its hand-written text; a refusal must read and
//! send nothing. The tool is offered in `full` mode only. Every name is invented.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::index_build::{self, BuildPlan, SdkPlan, SignatureSource};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

/// An invented type library in the shape of an IDL dump.
const DEMO_IDL: &str = r#"
[
  uuid(5D1E0000-0000-4000-8000-00000000E001),
  version(1.0),
  helpstring("Demo Type Library")
]
library DemoLib
{
    importlib("stdole2.tlb");

    typedef enum {
        turnLeft = 0,
        turnRight = 1
    } TurnDirection;

    dispinterface Application;
    dispinterface Gear;
    dispinterface Spoke;

    [
      uuid(5D1E0000-0000-4000-8000-00000000E002)
    ]
    dispinterface Application {
        properties:
        methods:
            [id(0x00000001), propget]
            VARIANT_BOOL Visible();
            [id(0x00000001), propput]
            void Visible([in] VARIANT_BOOL rhs);
    };

    [
      uuid(5D1E0000-0000-4000-8000-00000000E003)
    ]
    dispinterface Gear {
        properties:
        methods:
            [id(0x00000001), propget]
            double Ratio();
            [id(0x00000001), propput]
            void Ratio([in] double rhs);
            [id(0x00000002), propget]
            TurnDirection Turn();
            [id(0x00000002), propput]
            void Turn([in] TurnDirection rhs);
            [id(0x00000003), propget]
            long Teeth();
            [id(0x00000004)]
            void Spin();
            [id(0x00000005), propget]
            double Tooth([in] long Index);
            [id(0x00000005), propput]
            void Tooth([in] long Index, [in] double rhs);
            [id(0x00000006), propget]
            DATE Made();
            [id(0x00000006), propput]
            void Made([in] DATE rhs);
            [id(0x00000007), propget]
            VARIANT_BOOL Dirty();
            [id(0x00000007), propput]
            void Dirty([in] VARIANT_BOOL rhs);
            [id(0x00000008), propget]
            IDispatch* Driver();
            [id(0x00000008), propput]
            void Driver([in] IDispatch* rhs);
    };

    [
      uuid(5D1E0000-0000-4000-8000-00000000E004)
    ]
    dispinterface Spoke {
        properties:
        methods:
            [id(0x00000001), propget]
            double Length();
    };
};
"#;

#[cfg(test)]
#[path = "live_set/stand_in.rs"]
mod stand_in;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// Counts the folders made, so tests that share a name do not share a folder.
    static FOLDERS: AtomicUsize = AtomicUsize::new(0);

    pub(crate) fn scratch(name: &str) -> PathBuf {
        let turn = FOLDERS.fetch_add(1, Ordering::Relaxed);
        let folder = format!("mcp-set-{name}-{turn}");
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(folder);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// Builds `dir/index.db` from [`DEMO_IDL`].
    pub(crate) fn demo_index(dir: &Path) -> PathBuf {
        let idl = dir.join("idl");
        std::fs::create_dir_all(&idl).unwrap();
        std::fs::write(idl.join("demo.idl"), DEMO_IDL).unwrap();
        let index = dir.join("index.db");
        let plan = BuildPlan {
            index: index.clone(),
            signatures: SignatureSource::Idl { dir: idl },
            sdk: SdkPlan::none(),
        };
        index_build::build(&plan, &mut |_| {}).unwrap();
        index
    }

    /// A client of a server in `mode` over `backend`, with the demo index.
    pub(crate) async fn connect(
        name: &str,
        mode: Mode,
        backend: Arc<StandIn>,
    ) -> RunningService<RoleClient, ()> {
        let index = demo_index(&scratch(name));
        let (client_io, server_io) = tokio::io::duplex(1 << 20);
        let options = ServerOptions {
            index,
            build_command: "solidedge-mcp index build".to_owned(),
            mode,
            sdk: SdkSettings::default(),
            audit: solidedge_mcp::audit::AuditSetting::Off,
        };
        let server = SolidEdgeServer::with_backend(options, backend);
        tokio::spawn(async move {
            if let Ok(running) = server.serve(server_io).await {
                let _ = running.waiting().await;
            }
        });
        ().serve(client_io).await.unwrap()
    }

    pub(crate) async fn call(
        client: &RunningService<RoleClient, ()>,
        args: Value,
    ) -> CallToolResult {
        let Value::Object(args) = args else { panic!("arguments must be an object") };
        let params = CallToolRequestParams::new("se_set").with_arguments(args);
        client.call_tool(params).await.unwrap()
    }

    pub(crate) fn text(result: &CallToolResult) -> String {
        result
            .content
            .iter()
            .filter_map(|c| c.as_text().map(|t| t.text.clone()))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// `se_set` with `args` in full mode on a seeded stand-in: the answer, whether it is an
    /// error result, and what the stand-in was asked.
    pub(crate) async fn set(args: Value) -> (String, bool, Vec<String>) {
        let backend = Arc::new(StandIn::seeded());
        let client = connect("set", Mode::Full, Arc::clone(&backend)).await;
        let result = call(&client, args).await;
        client.cancel().await.unwrap();
        (text(&result), result.is_error == Some(true), backend.log())
    }

    /// A refusal of `se_set` with `args` in full mode, after which nothing was read or sent.
    pub(crate) async fn refused(args: Value) -> String {
        let (text, is_error, log) = set(args.clone()).await;
        assert!(is_error, "{args}: {text}");
        assert!(log.is_empty(), "{args}: {log:?}");
        text
    }

    /// `se_set` of `member` on the kept gear to `value`.
    pub(crate) fn on_gear(member: &str, value: Value) -> Value {
        json!({"target": GEAR_HANDLE, "member": member, "value": value})
    }
}

use stand_in::{GEAR_HANDLE, SPOKE_HANDLE, StandIn};
use support::*;

/// How the property is named in the answers.
const RATIO: &str = "Gear.Ratio (library DemoLib)";

#[tokio::test]
async fn the_tool_is_offered_in_full_mode_only() {
    for mode in [Mode::ReadOnly, Mode::Engineer, Mode::Full] {
        let client = connect("list", mode, Arc::new(StandIn::default())).await;
        let tools = client.list_all_tools().await.unwrap();
        let tool = tools.iter().find(|t| t.name == "se_set");
        assert_eq!(tool.is_some(), mode == Mode::Full, "{mode:?}");
        if let Some(tool) = tool {
            let a = tool.annotations.as_ref().unwrap();
            assert_eq!(a.read_only_hint, Some(false));
            assert_eq!(a.destructive_hint, Some(false));
            assert_eq!(a.idempotent_hint, Some(false));
            assert_eq!(a.open_world_hint, Some(false));
            let schema = Value::Object((*tool.input_schema).clone());
            let required = schema["required"].as_array().unwrap();
            for field in ["target", "member", "value"] {
                assert!(required.contains(&json!(field)), "{field}: {schema}");
            }
            assert!(!required.contains(&json!("dry_run")), "{schema}");
            assert!(schema["properties"]["dry_run"].is_object(), "{schema}");
        }
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn a_value_that_took_is_read_before_and_after() {
    let (text, is_error, log) = set(on_gear("Ratio", json!(3))).await;
    assert!(!is_error, "{text}");
    assert_eq!(
        text,
        format!(
            "{RATIO} on object obj-1-1-1-1: set.\n- before: number 2\n- sent: integer 3\n- now: \
             number 3\n"
        )
    );
    assert_eq!(log, ["get Ratio", "put Ratio", "get Ratio"]);
}

#[tokio::test]
async fn a_value_that_reads_back_different_is_an_error() {
    let (text, is_error, log) = set(on_gear("Turn", json!(99))).await;
    assert!(is_error, "{text}");
    assert_eq!(
        text,
        "Gear.Turn (library DemoLib) on object obj-1-1-1-1: not set. Solid Edge accepted the call \
         but the property reads back as integer 0.\n- before: integer 0\n- sent: integer 99\n- \
         now: integer 0\n"
    );
    assert_eq!(log, ["get Turn", "put Turn", "get Turn"]);
}

#[tokio::test]
async fn an_object_value_is_put_and_not_compared() {
    let (text, is_error, _) = set(on_gear("Driver", json!({"handle": SPOKE_HANDLE}))).await;
    assert!(!is_error, "{text}");
    assert_eq!(
        text,
        "Gear.Driver (library DemoLib) on object obj-1-1-1-1: set; an object was sent, so the \
         object read back is not compared.\n- before: an object of type Spoke (library \
         DemoLib)\n- sent: object obj-1-1-2-1\n- now: an object of type Spoke (library DemoLib)\n"
    );
}

#[tokio::test]
async fn a_dry_run_reads_and_sends_no_put() {
    let mut args = on_gear("Ratio", json!(0.5));
    args["dry_run"] = json!(true);
    let (text, is_error, log) = set(args).await;
    assert!(!is_error, "{text}");
    assert_eq!(
        text,
        format!(
            "Dry run: {RATIO} on object obj-1-1-1-1: nothing was sent.\n- now: number 2\n- would \
             send: number 0.5\n"
        )
    );
    assert_eq!(log, ["get Ratio"]);
}

#[tokio::test]
async fn a_value_of_another_type_is_refused() {
    assert_eq!(
        refused(on_gear("Ratio", json!("0.02"))).await,
        format!(
            "{RATIO} is declared double and takes a number; a string was given. Nothing was \
             sent: Solid Edge converts a value of another type instead of refusing it."
        )
    );
    assert_eq!(
        refused(on_gear("Dirty", json!(1))).await,
        "Gear.Dirty (library DemoLib) is declared VARIANT_BOOL and takes a boolean (true or \
         false); an integer was given. Nothing was sent: Solid Edge converts a value of another \
         type instead of refusing it."
    );
    assert_eq!(
        refused(on_gear("Ratio", json!([1, 2]))).await,
        "se_set writes one value: a boolean, a number, a string, an object handle ({\"handle\": \
         \"obj-...\"}) or null (no object); an array was given. Nothing was sent."
    );
}

#[tokio::test]
async fn members_se_set_does_not_write_are_refused() {
    let cases = [
        (
            "Teeth",
            "Gear.Teeth (library DemoLib) has no put accessor in the type library, so se_set \
             does not write it; nothing was sent. se_get reads it.",
        ),
        ("Spin", "Gear.Spin (library DemoLib) is a method, not a property: use se_call."),
        (
            "Tooth",
            "Gear.Tooth (library DemoLib) takes parameters (an indexed property), which se_set \
             does not write in this version; nothing was sent.",
        ),
        (
            "Made",
            "Gear.Made (library DemoLib) is declared DATE, a type se_set cannot pass; nothing \
             was sent.",
        ),
        (
            "Colour",
            "The API index does not know a member \"Colour\" on Gear (library DemoLib); nothing \
             was sent. se_api_type with name \"Gear\" and library \"DemoLib\" lists its members.",
        ),
    ];
    for (member, expected) in cases {
        assert_eq!(refused(on_gear(member, json!(1.5))).await, expected, "{member}");
    }
}

#[tokio::test]
async fn the_deny_rule_refuses_the_application_and_the_denied_names() {
    let visible = json!({"target": "application", "member": "Visible", "value": false});
    assert_eq!(
        refused(visible).await,
        "se_set never writes Visible of Application (library DemoLib): the application's \
         settings (alerts, visibility, interactivity, screen updating and the rest) stay as the \
         user set them, in every mode. Nothing was sent."
    );
    assert_eq!(
        refused(on_gear("dirty", json!(true))).await,
        "se_set never writes Dirty of Gear (library DemoLib): Dirty, ReadOnly and DisplayAlerts \
         are never written on any object, in any mode (se_save and se_close rely on the first \
         two, and alerts are left to the user). Nothing was sent."
    );
}

#[tokio::test]
async fn handles_not_kept_are_refused() {
    assert_eq!(
        refused(on_gear("Driver", json!({"handle": "obj-1-1-9-1"}))).await,
        "obj-1-1-9-1 (given as `value`) is not a handle se_get or se_call kept. Only objects \
         those tools returned are taken here; read the object with se_get or se_call first."
    );
    let target = json!({"target": "obj-1-1-9-1", "member": "Ratio", "value": 1});
    assert_eq!(
        refused(target).await,
        "obj-1-1-9-1 (given as `target`) is not a handle se_get or se_call kept. Only objects \
         those tools returned are taken here; read the object with se_get or se_call first."
    );
}

#[tokio::test]
async fn requests_of_the_wrong_form_are_refused_before_the_index_is_read() {
    let cases = [
        (
            json!({"target": "gear", "member": "Ratio", "value": 1}),
            "`target` must be \"application\", \"active_document\" or a handle such as \
             obj-1-1-2-1 that se_get or se_call returned; \"gear\" is none of them.",
        ),
        (
            on_gear("Ratio", json!({"name": "x"})),
            "`value` is an object that is not {\"handle\": \"obj-...\"}, {\"missing\": true} or \
             {\"out\": true}; no other object is taken.",
        ),
    ];
    for (args, expected) in cases {
        assert_eq!(refused(args).await, expected);
    }
}
