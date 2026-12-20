// SPDX-License-Identifier: MIT OR Apache-2.0
//! The cutout tools (`se_cut_extrude`, `se_cut_revolve`) end to end through rmcp's client,
//! against a stand-in [`Backend`] with a seeded registry that records every cut and answers
//! with a scripted volume, so no Solid Edge is needed. Checks: the tools exist only in `full`
//! mode, dry runs and refused arguments send nothing, depths arrive in metres and angles in
//! radians, and the texts of a cut, a missed cut and a part without a body. Every name is
//! invented; expected text is written by hand.

use std::f64::consts::TAU;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::backend::modeling::VolumeAccuracy;
use solidedge_mcp::backend::{
    AppStatus, Backend, BackendError, Bom, BomOptions, CutDone, CutExtent, CutExtrudeSpec,
    CutRevolveSpec, DialogInfo, DocId, DocumentInfo, DocumentList, DocumentRead, DocumentRef,
    ExtrudeSpec, FeatureDone, FeatureInfo, FeatureList, FeatureStatus, ListOptions, ModelingMode,
    NewPart, OccurrenceOptions, OccurrenceTree, Page, PropertySetList, Registered, RevolveSpec,
    Selection, SetLookup, Side, SketchDone, SketchId, SketchSpec, Text, VariableQuery,
    VariableSetDone, VariableSetSpec, VariableTable, ViewImage, ViewSpec,
};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

/// The body's volume before every cut (cubic metres).
const BEFORE: f64 = 2.0e-5;
/// `Type` numbers of an extruded and a revolved cutout.
const EXTRUDED_CUTOUT: i64 = 462_094_714;
const REVOLVED_CUTOUT: i64 = 462_094_718;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// What the stand-in holds and saw.
    #[derive(Debug, Default)]
    pub(crate) struct Script {
        pub(crate) registry: Registered,
        /// Every cut, in order: `cut_extrude` or `cut_revolve`.
        pub(crate) calls: Vec<&'static str>,
        pub(crate) extrudes: Vec<CutExtrudeSpec>,
        pub(crate) revolves: Vec<CutRevolveSpec>,
        /// The volume after a cut; `None` removes 5e-6 m^3.
        pub(crate) after: Option<f64>,
        /// The status of the new cutout; `None` is OK.
        pub(crate) status: Option<FeatureStatus>,
        /// The part has no body yet.
        pub(crate) no_body: bool,
        /// What `cut_extrude` answers instead of a cutout, after recording the call.
        pub(crate) fail: Option<BackendError>,
    }

    /// A [`Backend`] that only cuts, in memory.
    #[derive(Debug, Default)]
    pub(crate) struct StandIn(pub(crate) Mutex<Script>);

    impl StandIn {
        fn cut(
            &self,
            (call, method, type_number): (&'static str, &'static str, i64),
        ) -> Result<CutDone, BackendError> {
            let mut s = self.0.lock().unwrap();
            if s.no_body {
                return Err(BackendError::NotFound {
                    what: "a body to cut in doc-1 (it has no solid yet)".to_owned(),
                });
            }
            s.calls.push(call);
            let feature = FeatureInfo {
                position: 2,
                read: true,
                name: Some(Text::new("Cutout 1")),
                type_number: Some(type_number),
                status: Some(s.status.unwrap_or(FeatureStatus::Ok)),
                suppressed: Some(false),
                mode: Some(ModelingMode::Ordered),
            };
            let volume = Some(s.after.unwrap_or(BEFORE - 5.0e-6));
            let done = FeatureDone {
                method,
                before: Some(2),
                after: Some(3),
                feature: Some(feature),
                extent_type: None,
                volume,
                volume_accuracy: VolumeAccuracy::Accurate,
                shells: Some(1),
            };
            let before_accuracy = VolumeAccuracy::Accurate;
            Ok(CutDone { volume_before: Some(BEFORE), before_accuracy, feature: done })
        }
    }

    fn unsupported<T>(what: &str) -> Result<T, BackendError> {
        Err(BackendError::Unsupported { what: format!("{what} in this stand-in") })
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

        fn cut_extrude(&self, spec: &CutExtrudeSpec) -> Result<CutDone, BackendError> {
            self.0.lock().unwrap().extrudes.push(*spec);
            // The extent type is read back only from a through-all, through-next or from/to
            // cutout.
            let (method, extent_type) = match spec.extent {
                CutExtent::Finite(_) => ("ExtrudedCutouts.AddFinite", None),
                CutExtent::ThroughAll => ("ExtrudedCutouts.AddThroughAll", Some(16)),
                CutExtent::ThroughNext => ("ExtrudedCutouts.AddThroughNext", Some(14)),
                CutExtent::FromTo { .. } => ("ExtrudedCutouts.AddFromTo", Some(15)),
            };
            let mut done = self.cut(("cut_extrude", method, EXTRUDED_CUTOUT))?;
            if let Some(error) = self.0.lock().unwrap().fail.clone() {
                return Err(error);
            }
            done.feature.extent_type = extent_type;
            Ok(done)
        }

        fn cut_revolve(&self, spec: &CutRevolveSpec) -> Result<CutDone, BackendError> {
            self.0.lock().unwrap().revolves.push(*spec);
            self.cut(("cut_revolve", "RevolvedCutouts.AddFinite", REVOLVED_CUTOUT))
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
            Err(BackendError::Unsupported { what: "se_drives in this stand-in".into() })
        }
    }

    /// A stand-in whose registry holds doc-1 and doc-2, sketch-1 (doc-1, with an axis) and
    /// sketch-2 (doc-1, without).
    pub(crate) fn seeded() -> Arc<StandIn> {
        let registry = Registered {
            documents: vec![DocId(1), DocId(2)],
            opened: Vec::new(),
            sketches: vec![(SketchId(1), DocId(1), true), (SketchId(2), DocId(1), false)],
        };
        Arc::new(StandIn(Mutex::new(Script { registry, ..Script::default() })))
    }

    /// The cuts the stand-in saw.
    pub(crate) fn calls(backend: &StandIn) -> Vec<&'static str> {
        backend.0.lock().unwrap().calls.clone()
    }

    pub(crate) async fn connect(
        mode: Mode,
        backend: Arc<StandIn>,
    ) -> RunningService<RoleClient, ()> {
        let (client_io, server_io) = tokio::io::duplex(1 << 20);
        // No index is needed: the cutout tools never open it.
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mcp-cut");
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

    /// The text of `tool`'s result, checked to be an error result or not.
    pub(crate) async fn answer(
        client: &RunningService<RoleClient, ()>,
        (tool, args): (&str, Value),
        is_error: bool,
    ) -> String {
        let result = call(client, tool, args.clone()).await;
        assert_eq!(result.is_error == Some(true), is_error, "{tool} {args}: {}", text(&result));
        text(&result)
    }
}

use support::*;

#[cfg(test)]
#[path = "live_cutouts/extents.rs"]
mod extents;

const CUTS: [&str; 2] = ["se_cut_extrude", "se_cut_revolve"];

#[tokio::test]
async fn the_cutout_tools_are_listed_only_in_full_mode_and_not_read_only() {
    for mode in [Mode::ReadOnly, Mode::Engineer, Mode::Full] {
        let client = connect(mode, seeded()).await;
        let tools = client.list_all_tools().await.unwrap();
        for name in CUTS {
            let tool = tools.iter().find(|t| t.name == name);
            assert_eq!(tool.is_some(), mode == Mode::Full, "{name} in {mode:?}");
            let Some(tool) = tool else { continue };
            let a = tool.annotations.as_ref().unwrap();
            assert_eq!((a.read_only_hint, a.idempotent_hint), (Some(false), Some(false)), "{name}");
            assert!(tool.description.as_deref().is_some_and(|d| d.contains("volume")), "{name}");
        }
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn dry_runs_send_nothing() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    for (tool, args, expected) in [
        (
            "se_cut_extrude",
            json!({"document": "doc-1", "sketch": "sketch-2", "distance": 5, "units": "mm",
                   "dry_run": true}),
            "Dry run: sketch-2 would cut 0.005 m deep to the right side in doc-1.",
        ),
        (
            "se_cut_extrude",
            json!({"document": "doc-1", "sketch": "sketch-2", "through_all": true,
                   "side": "left", "dry_run": true}),
            "Dry run: sketch-2 would cut through all to the left side in doc-1.",
        ),
        (
            "se_cut_revolve",
            json!({"document": "doc-1", "sketch": "sketch-1", "angle_deg": 360, "dry_run": true}),
            "Dry run: sketch-1 would cut a revolution of 360 degrees to the right side in doc-1.",
        ),
    ] {
        let text = answer(&client, (tool, args), false).await;
        assert!(text.starts_with(expected), "{text}");
        assert!(text.contains("Nothing was sent to Solid Edge"), "{text}");
    }
    assert!(calls(&backend).is_empty(), "{:?}", calls(&backend));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn bad_extents_sides_ids_and_axes_are_refused_with_nothing_sent() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let cut = |extra: Value| {
        let mut args = json!({"document": "doc-1", "sketch": "sketch-2"});
        args.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        ("se_cut_extrude", args)
    };
    for (args, expected) in [
        (
            cut(json!({"distance": 5, "units": "mm", "through_all": true})),
            "Give only one of `distance`, `through_all: true`, `through_next: true` and \
             `from_plane` with `to_plane`.",
        ),
        (cut(json!({})), "Give the cut depth as `distance` with `units`"),
        (cut(json!({"distance": 5})), "`units` is needed with `distance`"),
        (cut(json!({"through_all": true, "side": "symmetric"})), "use a finite symmetric cut"),
        (cut(json!({"through_all": true, "side": "both"})), "unknown variant `both`"),
        (cut(json!({"distance": -1, "units": "in"})), "give a length above zero"),
        (
            (
                "se_cut_extrude",
                json!({"document": "doc-2", "sketch": "sketch-1", "through_all": true}),
            ),
            "Sketch sketch-1 belongs to doc-1, not doc-2.",
        ),
        (
            ("se_cut_revolve", json!({"document": "doc-9", "sketch": "sketch-1", "angle_deg": 90})),
            "No document doc-9 was created in this session",
        ),
        (
            ("se_cut_revolve", json!({"document": "doc-1", "sketch": "sketch-2", "angle_deg": 90})),
            "has no axis of revolution; draw a sketch with `axis` for se_cut_revolve.",
        ),
        (
            ("se_cut_revolve", json!({"document": "doc-1", "sketch": "sketch-1", "angle_deg": 0})),
            "give an angle above 0 and at most 360",
        ),
    ] {
        let text = answer(&client, args, true).await;
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(calls(&backend).is_empty(), "{:?}", calls(&backend));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn depths_arrive_in_metres_and_angles_in_radians() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let finite = json!({"document": "doc-1", "sketch": "sketch-2", "distance": 0.5,
                        "units": "in", "side": "symmetric"});
    answer(&client, ("se_cut_extrude", finite), false).await;
    let through = json!({"document": "doc-1", "sketch": "sketch-2", "through_all": true,
                         "side": "left"});
    answer(&client, ("se_cut_extrude", through), false).await;
    let turn = json!({"document": "doc-1", "sketch": "sketch-1", "angle_deg": 360,
                      "side": "left"});
    answer(&client, ("se_cut_revolve", turn), false).await;
    {
        let s = backend.0.lock().unwrap();
        assert_eq!(s.calls, ["cut_extrude", "cut_extrude", "cut_revolve"]);
        let CutExtent::Finite(depth) = s.extrudes[0].extent else { panic!("{:?}", s.extrudes[0]) };
        assert!((depth - 0.0127).abs() < 1e-12, "{depth}");
        assert_eq!((s.extrudes[0].sketch, s.extrudes[0].side), (SketchId(2), Side::Symmetric));
        assert_eq!((s.extrudes[1].extent, s.extrudes[1].side), (CutExtent::ThroughAll, Side::Left));
        let revolve = s.revolves[0];
        assert_eq!(
            (revolve.document, revolve.sketch, revolve.side),
            (DocId(1), SketchId(1), Side::Left)
        );
        assert!((revolve.angle - TAU).abs() < 1e-12, "{}", revolve.angle);
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_cut_reports_the_feature_and_the_volume_removed() {
    let client = connect(Mode::Full, seeded()).await;
    let args = json!({"document": "doc-1", "sketch": "sketch-2", "through_all": true});
    let text = answer(&client, ("se_cut_extrude", args), false).await;
    for expected in [
        "Extruded cutout in doc-1 through ExtrudedCutouts.AddThroughAll.",
        "Feature list: 2 entries before, 3 after.",
        "Last entry (3): \"Cutout 1\", extruded cutout, status OK, ordered.",
        "Body volume: 1.500000e-5 m^3",
        "Body volume before the cut: 2.000000e-5 m^3",
        "Volume removed: 5.000000e-6 m^3 (0.305119 in^3).",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    let args = json!({"document": "doc-1", "sketch": "sketch-1", "angle_deg": 90});
    let text = answer(&client, ("se_cut_revolve", args), false).await;
    assert!(text.contains("\"Cutout 1\", revolved cutout, status OK"), "{text}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_missed_cut_is_an_error_that_keeps_the_feature_and_says_to_try_the_other_side() {
    let backend = seeded();
    {
        let mut s = backend.0.lock().unwrap();
        s.after = Some(BEFORE);
        s.status = Some(FeatureStatus::Failed);
    }
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let args = json!({"document": "doc-1", "sketch": "sketch-2", "distance": 2, "units": "mm",
                      "side": "left"});
    let text = answer(&client, ("se_cut_extrude", args), true).await;
    for expected in [
        "status failed",
        "Volume removed: none; the body's volume did not go down.",
        "The cut missed the body or went the wrong way. The cutout is still in the feature \
         list (nothing was deleted); try the other `side`",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert_eq!(calls(&backend), ["cut_extrude"]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_part_without_a_body_is_an_error_result() {
    let backend = seeded();
    backend.0.lock().unwrap().no_body = true;
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let args = json!({"document": "doc-1", "sketch": "sketch-1", "angle_deg": 180});
    let text = answer(&client, ("se_cut_revolve", args), true).await;
    assert!(text.contains("Not found: a body to cut in doc-1"), "{text}");
    assert!(calls(&backend).is_empty(), "{:?}", calls(&backend));
    client.cancel().await.unwrap();
}
