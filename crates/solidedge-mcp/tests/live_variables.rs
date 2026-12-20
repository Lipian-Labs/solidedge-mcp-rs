// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_variable_set` and the `dimension_names` of `se_sketch` end to end through rmcp's
//! client, against a stand-in [`Backend`] that holds one registered document, records every
//! changing call and answers what the test scripts, so no Solid Edge is needed. Checks: the
//! tool exists only in `full` mode with its annotations, dry runs and refused arguments send
//! nothing, the request arrives as checked data, and the texts of a change, a refusal and a
//! failed feature. The exposure and comment are in `live_variables/marks.rs`, the limit in
//! `live_variables/limits.rs`. Every name is invented; expected text is written by hand.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::backend::constraints::ConstraintReport;
use solidedge_mcp::backend::formula::FormulaRefusal;
use solidedge_mcp::backend::modeling::VolumeAccuracy;
use solidedge_mcp::backend::variable_set::{
    Change, EntryState, NameDone, NameKind, Named, Scan, SetAction, SetResult, UNITS_DISTANCE,
    ValueUnits, VariableRefusal,
};
use solidedge_mcp::backend::{
    AppStatus, Backend, BackendError, Bom, BomOptions, CutDone, CutExtrudeSpec, CutRevolveSpec,
    DialogInfo, DocId, DocumentInfo, DocumentList, DocumentRead, DocumentRef, ExtrudeSpec,
    FeatureDone, FeatureList, ListOptions, NewPart, OccurrenceOptions, OccurrenceTree, Page,
    PropertySetList, Registered, RevolveSpec, Selection, SetLookup, SketchDone, SketchId,
    SketchSpec, VariableQuery, VariableSetDone, VariableSetSpec, VariableTable, ViewImage,
    ViewSpec,
};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

/// Metres per inch.
const IN: f64 = 0.0254;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// What the stand-in holds and saw.
    #[derive(Debug)]
    pub(crate) struct Script {
        pub(crate) registry: Registered,
        /// Every changing call, in order: `variable_set`, `sketch`.
        pub(crate) calls: Vec<&'static str>,
        pub(crate) sets: Vec<VariableSetSpec>,
        pub(crate) sketches: Vec<SketchSpec>,
        /// What `variable_set` answers.
        pub(crate) outcome: Result<SetResult, VariableRefusal>,
        /// What every sketch reports.
        pub(crate) report: ConstraintReport,
    }

    /// A [`Backend`] that only sets variables and sketches, in memory.
    #[derive(Debug)]
    pub(crate) struct StandIn(pub(crate) Mutex<Script>);

    fn unsupported<T>(what: &str) -> Result<T, BackendError> {
        Err(BackendError::Unsupported { what: format!("{what} in this stand-in") })
    }

    /// Width edited from 2 in to 3 in, TubeOD following it, the body growing.
    pub(crate) fn edited() -> SetResult {
        let entry = |name: &str, formula: &str| EntryState {
            name: name.to_owned(),
            value: Some(3.0 * IN),
            formula: Some(formula.to_owned()),
            units: Some(UNITS_DISTANCE),
        };
        SetResult {
            entry: Some(entry("Width", "")),
            dependents: vec![entry("TubeOD", "Width")],
            more_dependents: 0,
            volume_before: Some(1.0e-5),
            volume_after: Some(2.25e-5),
            volume_accuracy: VolumeAccuracy::Accurate,
            failed: Vec::new(),
            features_read: true,
            marks: None,
            limit: None,
            held: Vec::new(),
        }
    }

    impl Backend for StandIn {
        fn status(&self) -> Result<AppStatus, BackendError> {
            unsupported("the status")
        }

        fn documents(&self, _: ListOptions) -> Result<DocumentList, BackendError> {
            unsupported("the document list")
        }

        fn active_document(&self) -> Result<Option<DocumentInfo>, BackendError> {
            Ok(None)
        }

        fn dialog(&self) -> DialogInfo {
            DialogInfo::None
        }

        fn call_timeout(&self) -> Duration {
            Duration::from_secs(10)
        }

        fn property_sets(
            &self,
            _: &DocumentRef,
            _: Page,
        ) -> Result<DocumentRead<PropertySetList>, BackendError> {
            unsupported("property sets")
        }

        fn properties(
            &self,
            _: &DocumentRef,
            _: &str,
            _: Page,
        ) -> Result<DocumentRead<SetLookup>, BackendError> {
            unsupported("properties")
        }

        fn variables(
            &self,
            _: &DocumentRef,
            _: &VariableQuery,
        ) -> Result<DocumentRead<VariableTable>, BackendError> {
            unsupported("variables")
        }

        fn occurrences(
            &self,
            _: &DocumentRef,
            _: &OccurrenceOptions,
        ) -> Result<DocumentRead<OccurrenceTree>, BackendError> {
            unsupported("occurrences")
        }

        fn bom(&self, _: &DocumentRef, _: &BomOptions) -> Result<DocumentRead<Bom>, BackendError> {
            unsupported("a bill of materials")
        }

        fn selection(
            &self,
            _: &DocumentRef,
            _: Page,
        ) -> Result<DocumentRead<Selection>, BackendError> {
            unsupported("the selection")
        }

        fn features(
            &self,
            _: &DocumentRef,
            _: Page,
        ) -> Result<DocumentRead<FeatureList>, BackendError> {
            unsupported("the feature list")
        }

        fn modeling_registry(&self) -> Registered {
            self.0.lock().unwrap().registry.clone()
        }

        fn variable_set(&self, spec: &VariableSetSpec) -> Result<VariableSetDone, BackendError> {
            let mut s = self.0.lock().unwrap();
            s.calls.push("variable_set");
            s.sets.push(spec.clone());
            let action = if spec.name == "Width" { SetAction::Edited } else { SetAction::Added };
            Ok(VariableSetDone {
                name: spec.name.clone(),
                action,
                scan: Scan { read: 2, total: Some(2), dimensions: true },
                outcome: s.outcome.clone(),
            })
        }

        fn part_new(&self) -> Result<NewPart, BackendError> {
            unsupported("part_new")
        }

        fn sketch(&self, spec: &SketchSpec) -> Result<SketchDone, BackendError> {
            let mut s = self.0.lock().unwrap();
            s.calls.push("sketch");
            s.sketches.push(spec.clone());
            Ok(SketchDone {
                id: Some(SketchId(1)),
                plane_name: Some("Front (xz)".to_owned()),
                elements: spec.elements.len(),
                constraints: s.report.clone(),
                axis: spec.axis.is_some(),
                validation: spec.validation(),
                status: 0,
                leftover: None,
                frame: None,
            })
        }

        fn extrude(&self, _: &ExtrudeSpec) -> Result<FeatureDone, BackendError> {
            unsupported("extrude")
        }

        fn revolve(&self, _: &RevolveSpec) -> Result<FeatureDone, BackendError> {
            unsupported("revolve")
        }

        fn cut_extrude(&self, _: &CutExtrudeSpec) -> Result<CutDone, BackendError> {
            unsupported("cut_extrude")
        }

        fn cut_revolve(&self, _: &CutRevolveSpec) -> Result<CutDone, BackendError> {
            unsupported("cut_revolve")
        }

        fn view(&self, _: &ViewSpec) -> Result<ViewImage, BackendError> {
            unsupported("view")
        }

        fn drawing(
            &self,
            _: &solidedge_mcp::backend::DrawingSpec,
        ) -> Result<solidedge_mcp::backend::DrawingDone, BackendError> {
            unsupported("drawings")
        }

        fn drives(
            &self,
            _: &DocumentRef,
            _: &solidedge_mcp::backend::drives::DrivesOptions,
        ) -> Result<solidedge_mcp::backend::drives::DrivesRead, BackendError> {
            Err(BackendError::Unsupported { what: "se_drives in this stand-in".into() })
        }
    }

    /// A stand-in whose registry holds doc-1 and whose changes answer [`edited`].
    pub(crate) fn seeded() -> Arc<StandIn> {
        let registry = Registered { documents: vec![DocId(1)], ..Registered::default() };
        Arc::new(StandIn(Mutex::new(Script {
            registry,
            calls: Vec::new(),
            sets: Vec::new(),
            sketches: Vec::new(),
            outcome: Ok(edited()),
            report: ConstraintReport::default(),
        })))
    }

    /// The changing calls the stand-in saw.
    pub(crate) fn calls(backend: &StandIn) -> Vec<&'static str> {
        backend.0.lock().unwrap().calls.clone()
    }

    pub(crate) async fn connect(
        name: &str,
        mode: Mode,
        backend: Arc<dyn Backend>,
    ) -> RunningService<RoleClient, ()> {
        let (client_io, server_io) = tokio::io::duplex(1 << 20);
        // No index is needed: these tools never open it.
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("mcp-var-{name}"));
        let options = ServerOptions {
            index: dir.join("none.db"),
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

    pub(crate) async fn ok(
        client: &RunningService<RoleClient, ()>,
        tool: &str,
        args: Value,
    ) -> String {
        let result = call(client, tool, args.clone()).await;
        assert_ne!(result.is_error, Some(true), "{tool} {args}: {}", text(&result));
        text(&result)
    }

    pub(crate) async fn err(
        client: &RunningService<RoleClient, ()>,
        tool: &str,
        args: Value,
    ) -> String {
        let result = call(client, tool, args.clone()).await;
        assert_eq!(result.is_error, Some(true), "{tool} {args}: {}", text(&result));
        text(&result)
    }

    /// A closed 20 x 10 mm rectangle from the origin: lines 1 and 3 horizontal.
    pub(crate) fn rectangle() -> Value {
        json!([
            {"type": "line", "x1": 0, "y1": 0, "x2": 20, "y2": 0},
            {"type": "line", "x1": 20, "y1": 0, "x2": 20, "y2": 10},
            {"type": "line", "x1": 20, "y1": 10, "x2": 0, "y2": 10},
            {"type": "line", "x1": 0, "y1": 10, "x2": 0, "y2": 0}
        ])
    }

    /// The rectangle on plane 1 of doc-1 with `names` for its dimensions.
    pub(crate) fn named_rectangle(names: &Value, dry_run: bool) -> Value {
        json!({"document": "doc-1", "plane": 1, "units": "mm", "elements": rectangle(),
               "dimension_names": names, "dry_run": dry_run})
    }
}

use support::*;

#[cfg(test)]
#[path = "live_variables/limits.rs"]
mod limits;
#[cfg(test)]
#[path = "live_variables/marks.rs"]
mod marks;

#[tokio::test]
async fn the_tool_is_listed_only_in_full_mode_and_is_idempotent() {
    for mode in [Mode::ReadOnly, Mode::Engineer, Mode::Full] {
        let client = connect("list", mode, seeded()).await;
        let tools = client.list_all_tools().await.unwrap();
        let tool = tools.iter().find(|t| t.name == "se_variable_set");
        assert_eq!(tool.is_some(), mode == Mode::Full, "{mode:?}");
        if let Some(tool) = tool {
            let a = tool.annotations.as_ref().unwrap();
            assert_eq!(
                (a.read_only_hint, a.destructive_hint, a.idempotent_hint),
                (Some(false), Some(false), Some(true))
            );
            assert!(a.title.is_some());
        }
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn dry_runs_and_refused_arguments_send_nothing() {
    let backend = seeded();
    let client = connect("dry", Mode::Full, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let dry = ok(
        &client,
        "se_variable_set",
        json!({"document": "doc-1", "name": "Width", "value": 3, "units": "in", "dry_run": true}),
    )
    .await;
    assert!(dry.starts_with("Dry run: Width in doc-1 would get the value 3 in"), "{dry}");
    assert!(dry.contains("Nothing was sent to Solid Edge and nothing changed."), "{dry}");
    let cases = [
        (json!({"document": "doc-9", "name": "Width", "formula": "1 in"}), "No document doc-9"),
        (json!({"document": "doc-1", "name": "1st", "formula": "1 in"}), "start with a letter"),
        (
            json!({"document": "doc-1", "name": "Width", "formula": "@'base.par'!Width"}),
            "links between files are not supported yet",
        ),
        (
            json!({"document": "doc-1", "name": "Width", "formula": "Width + 1 in"}),
            "uses Width itself",
        ),
        (
            json!({"document": "doc-1", "name": "W", "formula": "1", "value": 1, "units": "in"}),
            "not both",
        ),
        (json!({"document": "doc-1", "name": "Width", "value": 1}), "`value` needs `units`"),
        (json!({"document": "doc-1", "name": "Width", "value": 1, "units": "cm"}), "`cm`"),
    ];
    for (args, expected) in cases {
        let text = err(&client, "se_variable_set", args).await;
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(calls(&backend).is_empty(), "{:?}", calls(&backend));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn an_edit_arrives_as_checked_data_and_reports_what_followed() {
    let backend = seeded();
    let client = connect("edit", Mode::Full, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let text = ok(
        &client,
        "se_variable_set",
        json!({"document": "doc-1", "name": " Width ", "value": 3, "units": "in"}),
    )
    .await;
    for part in [
        "Edited Width in doc-1 with the value 3 in.\n",
        "Now: Width = 0.076200000 m (3.000000 in), distance, no formula.\n",
        "Follows it directly (1):\n- TubeOD = 0.076200000 m (3.000000 in), distance, formula \
         \"Width\"\n",
        "Body volume: 1.000000e-5 m^3 (0.610237 in^3) before, 2.250000e-5 m^3 (1.373034 in^3) \
         after.\n",
    ] {
        assert!(text.contains(part), "{part}: {text}");
    }
    ok(
        &client,
        "se_variable_set",
        json!({"document": "doc-1", "name": "Half", "formula": "Width/2"}),
    )
    .await;
    {
        let s = backend.0.lock().unwrap();
        assert_eq!(s.calls, ["variable_set", "variable_set"]);
        assert_eq!(s.sets[0].document, DocId(1));
        assert_eq!(s.sets[0].name, "Width");
        assert_eq!(s.sets[0].change, Change::Value { value: 3.0, units: ValueUnits::Inch });
        assert_eq!(s.sets[1].change, Change::Formula("Width/2".to_owned()));
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn refusals_and_failed_features_are_error_results() {
    let backend = seeded();
    let client = connect("refused", Mode::Full, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let args = json!({"document": "doc-1", "name": "Width", "formula": "TubeOD"});
    let path = ["Width", "TubeOD", "Width"].map(str::to_owned).to_vec();
    let cases = [
        (
            Err(VariableRefusal::Loop(path)),
            "would close a loop: Width -> TubeOD -> Width. Nothing was sent to Solid Edge",
        ),
        (
            Err(VariableRefusal::SolidEdge(FormulaRefusal::UsesItself)),
            "Solid Edge refused to edit Width with the formula \"TubeOD\": the formula of Width \
             uses Width itself (0x80010019). It keeps the old formula.",
        ),
        (
            Err(VariableRefusal::HasFormula("Width".to_owned())),
            "has the formula \"Width\", so Solid Edge would accept a value and change nothing",
        ),
        (
            Ok(SetResult { failed: vec!["Extrude 1".to_owned()], ..edited() }),
            "Failed features (1):\n- Extrude 1\n",
        ),
    ];
    for (outcome, expected) in cases {
        backend.0.lock().unwrap().outcome = outcome;
        let text = err(&client, "se_variable_set", args.clone()).await;
        assert!(text.contains(expected), "{expected}: {text}");
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn sketch_dimension_names_are_checked_listed_and_reported() {
    let backend = seeded();
    let client = connect("names", Mode::Full, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let names = json!([
        {"element": 1, "kind": "length", "name": "Top"},
        {"element": 3, "kind": "length", "name": "Bottom", "formula": "Top"},
        {"element": 2, "kind": "length", "name": "Side"}
    ]);
    let dry = ok(&client, "se_sketch", named_rectangle(&names, true)).await;
    for part in [
        "\nDimension names (3):",
        "\n- length of element 1: Top",
        "\n- length of element 3: Bottom = Top (will not be named: its length is fixed by its \
         loop's closure",
        "\n- length of element 2: Side\n",
    ] {
        assert!(dry.contains(part), "{part}: {dry}");
    }
    assert!(calls(&backend).is_empty());
    let named = Named { drawn: Some(0.02), value: Some(0.02), formula_refused: None };
    backend.0.lock().unwrap().report = ConstraintReport {
        names: vec![NameDone {
            label: "length of element 1".to_owned(),
            name: "Top".to_owned(),
            formula: None,
            outcome: Ok(named),
        }],
        ..ConstraintReport::default()
    };
    let text = ok(&client, "se_sketch", named_rectangle(&names, false)).await;
    assert!(text.contains("\nDimensions named (1):\n- length of element 1: Top"), "{text}");
    {
        let s = backend.0.lock().unwrap();
        let spec = &s.sketches[0];
        let kinds: Vec<(usize, NameKind, &str)> =
            spec.names.iter().map(|n| (n.element, n.kind, n.name.as_str())).collect();
        let expected = [
            (0, NameKind::Length, "Top"),
            (2, NameKind::Length, "Bottom"),
            (1, NameKind::Length, "Side"),
        ];
        assert_eq!(kinds, expected);
        assert_eq!(spec.names[1].formula.as_deref(), Some("Top"));
    }
    let wrong = json!({"document": "doc-1", "plane": 1, "units": "mm", "elements": rectangle(),
                       "dimension_names": [{"element": 2, "kind": "diameter", "name": "D"}]});
    let refused = err(&client, "se_sketch", wrong).await;
    assert!(refused.contains("element 2 is a line; a diameter belongs to a circle"), "{refused}");
    assert_eq!(calls(&backend), ["sketch"]);
    client.cancel().await.unwrap();
}
