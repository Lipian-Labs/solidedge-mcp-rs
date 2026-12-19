// SPDX-License-Identifier: MIT OR Apache-2.0
//! The suppress tool (`se_feature_suppress`) end to end through rmcp's client, against a
//! stand-in [`Backend`] with a seeded registry that records every call and answers with a
//! scripted feature, so no Solid Edge is needed. Checks: the tool exists only in `full` mode,
//! a dry run and refused arguments send nothing, the request arrives as given, and the texts
//! of a suppression by hand, of a formula, of a refusal, of a feature in trouble and of a
//! backend failure. Every name is invented; expected text is written by hand.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::backend::variable_set::{EntryState, Scan};
use solidedge_mcp::backend::{
    AppStatus, Backend, BackendError, Bom, BomOptions, CutDone, CutExtrudeSpec, CutRevolveSpec,
    DialogInfo, DocId, DocumentInfo, DocumentList, DocumentRead, DocumentRef, ExtrudeSpec,
    FeatureDone, FeatureList, FeatureState, FeatureStatus, ListOptions, NewPart, OccurrenceOptions,
    OccurrenceTree, Page, PropertySetList, Registered, RevolveSpec, Selection, SetLookup,
    SketchDone, SketchSpec, SuppressChange, SuppressDone, SuppressRefusal, SuppressResult,
    SuppressSpec, Troubled, VariableQuery, VariableSetDone, VariableSetSpec, VariableTable,
    ViewImage, ViewSpec,
};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

/// The body's volume with the hole and without it (cubic metres).
const WITH_HOLE: f64 = 1.0e-5;
const SOLID: f64 = 2.0e-5;
/// The units type of a number without a unit.
const SCALAR: i64 = 58;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// What the stand-in holds and saw.
    #[derive(Debug, Default)]
    pub(crate) struct Script {
        pub(crate) registry: Registered,
        /// Every suppress call, in order.
        pub(crate) calls: Vec<SuppressSpec>,
        /// Why the change is refused, when set.
        pub(crate) refusal: Option<SuppressRefusal>,
        /// The features in trouble after the change.
        pub(crate) troubled: Vec<Troubled>,
        /// The cause the backend fails with, when set.
        pub(crate) failure: Option<String>,
    }

    /// A [`Backend`] that only suppresses features, in memory.
    #[derive(Debug, Default)]
    pub(crate) struct StandIn(pub(crate) Mutex<Script>);

    fn unsupported<T>(what: &str) -> Result<T, BackendError> {
        Err(BackendError::Unsupported { what: format!("{what} in this stand-in") })
    }

    /// A scalar entry of the variable table.
    fn entry(name: &str, value: f64, formula: &str) -> EntryState {
        EntryState {
            name: name.to_owned(),
            value: Some(value),
            formula: Some(formula.to_owned()),
            units: Some(SCALAR),
        }
    }

    fn state(suppressed: bool) -> FeatureState {
        let status = if suppressed { FeatureStatus::Suppressed } else { FeatureStatus::Ok };
        FeatureState { suppressed: Some(suppressed), status: Some(status) }
    }

    /// What follows `change` on Hole_1, present before: a state by hand takes effect, a
    /// formula is kept and uses NoHole (0), so the feature stays present.
    fn result(change: &SuppressChange, troubled: Vec<Troubled>) -> SuppressResult {
        let (suppressed, formula) = match change {
            SuppressChange::State(suppressed) => (*suppressed, ""),
            SuppressChange::Formula(f) => (false, f.as_str()),
            SuppressChange::ClearFormula => (false, ""),
        };
        let value = SuppressChange::state_value(suppressed);
        let uses = if formula.is_empty() { Vec::new() } else { vec![entry("NoHole", 0.0, "")] };
        SuppressResult {
            after: state(suppressed),
            variable: Some(entry("Hole_1_Suppress", value, formula)),
            uses,
            volume_before: Some(WITH_HOLE),
            volume_after: Some(if suppressed { SOLID } else { WITH_HOLE }),
            troubled,
            features_read: true,
            ..SuppressResult::default()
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

        fn variable_set(&self, _: &VariableSetSpec) -> Result<VariableSetDone, BackendError> {
            unsupported("variables")
        }

        fn part_new(&self) -> Result<NewPart, BackendError> {
            unsupported("new parts")
        }

        fn sketch(&self, _: &SketchSpec) -> Result<SketchDone, BackendError> {
            unsupported("sketches")
        }

        fn extrude(&self, _: &ExtrudeSpec) -> Result<FeatureDone, BackendError> {
            unsupported("protrusions")
        }

        fn revolve(&self, _: &RevolveSpec) -> Result<FeatureDone, BackendError> {
            unsupported("protrusions")
        }

        fn cut_extrude(&self, _: &CutExtrudeSpec) -> Result<CutDone, BackendError> {
            unsupported("cutouts")
        }

        fn cut_revolve(&self, _: &CutRevolveSpec) -> Result<CutDone, BackendError> {
            unsupported("cutouts")
        }

        fn feature_suppress(&self, spec: &SuppressSpec) -> Result<SuppressDone, BackendError> {
            let mut s = self.0.lock().unwrap();
            s.calls.push(spec.clone());
            if let Some(cause) = s.failure.clone() {
                return Err(BackendError::Failed { cause });
            }
            let outcome = match s.refusal.clone() {
                Some(refusal) => Err(refusal),
                None => Ok(result(&spec.change, s.troubled.clone())),
            };
            Ok(SuppressDone {
                feature: "Hole_1".to_owned(),
                variable: "Hole_1_Suppress".to_owned(),
                before: state(false),
                scan: Scan { read: 2, total: Some(2), dimensions: true },
                outcome,
            })
        }

        fn view(&self, _: &ViewSpec) -> Result<ViewImage, BackendError> {
            unsupported("pictures")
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
            unsupported("se_drives")
        }
    }

    /// A stand-in whose registry holds doc-1.
    pub(crate) fn seeded() -> Arc<StandIn> {
        let registry = Registered { documents: vec![DocId(1)], ..Registered::default() };
        Arc::new(StandIn(Mutex::new(Script { registry, ..Script::default() })))
    }

    /// The suppress calls the stand-in saw.
    pub(crate) fn sent(backend: &StandIn) -> Vec<SuppressSpec> {
        backend.0.lock().unwrap().calls.clone()
    }

    pub(crate) async fn connect(
        mode: Mode,
        backend: Arc<StandIn>,
    ) -> RunningService<RoleClient, ()> {
        let (client_io, server_io) = tokio::io::duplex(1 << 20);
        // No index is needed: the suppress tool never opens it.
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mcp-suppress");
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

    /// A request for `se_feature_suppress` with `args`.
    pub(crate) fn request(args: Value) -> CallToolRequestParams {
        let Value::Object(args) = args else { panic!("arguments must be an object") };
        CallToolRequestParams::new("se_feature_suppress".to_owned()).with_arguments(args)
    }

    pub(crate) fn text(result: &CallToolResult) -> String {
        result
            .content
            .iter()
            .filter_map(|c| c.as_text().map(|t| t.text.clone()))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The text of `se_feature_suppress`'s result, checked to be an error result or not.
    pub(crate) async fn answer(
        client: &RunningService<RoleClient, ()>,
        args: Value,
        is_error: bool,
    ) -> String {
        let result = client.call_tool(request(args.clone())).await.unwrap();
        assert_eq!(result.is_error == Some(true), is_error, "{args}: {}", text(&result));
        text(&result)
    }

    /// Hole_1 of doc-1, with `extra` on top.
    pub(crate) fn hole(extra: Value) -> Value {
        let mut args = json!({"document": "doc-1", "feature": "Hole_1"});
        args.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        args
    }
}

use support::*;

#[tokio::test]
async fn the_suppress_tool_is_listed_only_in_full_mode() {
    for (mode, count) in [(Mode::ReadOnly, 23), (Mode::Engineer, 28), (Mode::Full, 43)] {
        let client = connect(mode, seeded()).await;
        let tools = client.list_all_tools().await.unwrap();
        assert_eq!(tools.len(), count, "{mode:?}");
        let tool = tools.iter().find(|t| t.name == "se_feature_suppress");
        assert_eq!(tool.is_some(), mode == Mode::Full, "{mode:?}");
        if let Some(tool) = tool {
            let a = tool.annotations.as_ref().unwrap();
            assert_eq!((a.read_only_hint, a.idempotent_hint), (Some(false), Some(true)));
            assert_eq!(a.destructive_hint, Some(false));
            let description = tool.description.as_deref().unwrap();
            assert!(description.contains("suppress variable"), "{description}");
            assert!(description.contains("plain numbers in metres"), "{description}");
        }
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn a_call_outside_full_mode_is_refused_and_sends_nothing() {
    for mode in [Mode::ReadOnly, Mode::Engineer] {
        let backend = seeded();
        let client = connect(mode, Arc::clone(&backend)).await;
        let refused = client.call_tool(request(hole(json!({"suppressed": true})))).await;
        assert!(refused.is_err(), "{mode:?}: {refused:?}");
        assert!(sent(&backend).is_empty(), "{mode:?}");
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn a_dry_run_sends_nothing() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let args = hole(json!({"suppressed": true, "name": "NoHole1", "dry_run": true}));
    let text = answer(&client, args, false).await;
    let expected = "Dry run: Hole_1 in doc-1 would be suppressed by hand through its suppress \
                    variable (refused when that variable has a formula). The suppress variable \
                    would be renamed to NoHole1.";
    assert!(text.starts_with(expected), "{text}");
    assert!(text.contains("Nothing was sent to Solid Edge"), "{text}");
    assert!(sent(&backend).is_empty());
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn bad_arguments_are_refused_with_nothing_sent() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    for (extra, expected) in [
        (json!({}), "Give `suppressed` (true or false), or `formula`"),
        (json!({"suppressed": true, "formula": "NoHole"}), "not both"),
        (json!({"suppressed": true, "document": "doc-9"}), "No document doc-9 was created"),
        (json!({"suppressed": true, "feature": "  "}), "`feature` must be a feature's name"),
        (json!({"suppressed": true, "name": "No Hole"}), "`name` must start with a letter"),
        (json!({"formula": "@other.par!Width"}), "`formula` links to another file"),
        (
            json!({"formula": "IF(NoHole1 > 0, 1, 0)", "name": "NoHole1"}),
            "The formula uses NoHole1, the name asked for the suppress variable itself",
        ),
    ] {
        let text = answer(&client, hole(extra), true).await;
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(sent(&backend).is_empty(), "{:?}", sent(&backend));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_request_arrives_as_given() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let cases = [
        (json!({"suppressed": false}), SuppressChange::State(false), None),
        (
            json!({"formula": " IF(Width < 0.025, 1, 0) ", "name": "NoHole1"}),
            SuppressChange::Formula("IF(Width < 0.025, 1, 0)".to_owned()),
            Some("NoHole1"),
        ),
        (json!({"formula": ""}), SuppressChange::ClearFormula, None),
    ];
    for (extra, change, rename) in cases {
        answer(&client, hole(extra), false).await;
        let seen = sent(&backend).pop().unwrap();
        assert_eq!((seen.document, seen.feature.as_str()), (DocId(1), "Hole_1"));
        assert_eq!((seen.change, seen.rename.as_deref()), (change, rename));
    }
    assert_eq!(sent(&backend).len(), 3);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_suppression_by_hand_reports_the_states_the_variable_and_the_volumes() {
    let client = connect(Mode::Full, seeded()).await;
    let text = answer(&client, hole(json!({"suppressed": true})), false).await;
    for expected in [
        "Suppressed Hole_1 in doc-1 by hand.",
        "Feature before: present, status OK. Now: suppressed, status suppressed.",
        "Suppress variable: Hole_1_Suppress = 1, scalar, no formula.",
        "Body volume: 1.000000e-5 m^3 (0.610237 in^3) before, 2.000000e-5 m^3 (1.220475 in^3) \
         after.",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(!text.contains("se_drives"), "{text}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_formula_reports_what_it_uses_and_names_the_tools_that_follow() {
    let client = connect(Mode::Full, seeded()).await;
    let text = answer(&client, hole(json!({"formula": "NoHole"})), false).await;
    for expected in [
        "Gave the suppress variable of Hole_1 in doc-1 the formula \"NoHole\"",
        "Suppress variable: Hole_1_Suppress = 0, scalar, formula \"NoHole\".",
        "Its formula uses (1):\n- NoHole = 0, scalar, no formula",
        "se_variable_set on the variables the formula uses now switches the feature; se_drives \
         shows the chain.",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_state_by_hand_over_a_formula_is_an_error_that_names_the_formula() {
    let backend = seeded();
    backend.0.lock().unwrap().refusal = Some(SuppressRefusal::HasFormula("NoHole".to_owned()));
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let text = answer(&client, hole(json!({"suppressed": false})), true).await;
    let expected = "Refused: the suppress variable of Hole_1 (Hole_1_Suppress) has the formula \
                    \"NoHole\".";
    assert!(text.starts_with(expected), "{text}");
    assert!(text.contains("give `formula: \"\"` first to remove the formula"), "{text}");
    assert_eq!(sent(&backend).len(), 1);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_feature_in_trouble_afterwards_is_an_error_that_says_the_change_was_made() {
    let backend = seeded();
    let failed = Troubled { name: "Round_1".to_owned(), status: FeatureStatus::Failed };
    backend.0.lock().unwrap().troubled = vec![failed];
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let text = answer(&client, hole(json!({"suppressed": true})), true).await;
    assert!(text.starts_with("Suppressed Hole_1 in doc-1 by hand."), "{text}");
    assert!(text.contains("Features now in trouble (1):\n- Round_1: failed"), "{text}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_backend_failure_is_an_error_result_with_its_cause() {
    let backend = seeded();
    let cause = "Feature.SuppressVariable failed: the feature did not answer";
    backend.0.lock().unwrap().failure = Some(cause.to_owned());
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let text = answer(&client, hole(json!({"suppressed": true})), true).await;
    assert!(text.contains(cause), "{text}");
    assert_eq!(sent(&backend).len(), 1);
    client.cancel().await.unwrap();
}
