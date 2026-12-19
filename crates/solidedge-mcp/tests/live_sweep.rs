// SPDX-License-Identifier: MIT OR Apache-2.0
//! The sweep tool (`se_sweep`) end to end through rmcp's client, against a stand-in [`Backend`]
//! with a seeded registry that records every call and answers with a scripted sweep, so no
//! Solid Edge is needed. Checks: the tool exists only in `full` mode, a dry run and refused
//! arguments send nothing, the path arrives in metres with its joints, and the texts of a
//! sweep, of a path with a corner, of a sweep that is not confirmed and of a backend failure.
//! Every name is invented; expected text is written by hand.

use std::f64::consts::PI;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::backend::modeling::VolumeAccuracy;
use solidedge_mcp::backend::{
    AppStatus, Backend, BackendError, Bom, BomOptions, CutDone, CutExtrudeSpec, CutRevolveSpec,
    DialogInfo, DocId, DocumentInfo, DocumentList, DocumentRead, DocumentRef, Element, ExtrudeSpec,
    FeatureDone, FeatureInfo, FeatureList, FeatureStatus, ListOptions, ModelingMode, NewPart,
    OccurrenceOptions, OccurrenceTree, Page, PropertySetList, Registered, RevolveSpec,
    SectionSketch, Selection, SetLookup, SketchDone, SketchId, SketchSpec, SweepDone, SweepSpec,
    Text, VariableQuery, VariableSetDone, VariableSetSpec, VariableTable, ViewImage, ViewSpec,
};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

/// The volume of the scripted swept body (cubic metres).
const SWEPT: f64 = 6.0e-6;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// What the stand-in holds and saw.
    #[derive(Debug, Default)]
    pub(crate) struct Script {
        pub(crate) registry: Registered,
        /// The plane and loops of the registered sketches.
        pub(crate) sections: Vec<SectionSketch>,
        /// Every sweep call, in order.
        pub(crate) sweeps: Vec<SweepSpec>,
        /// The status the swept feature gets; `None` is OK.
        pub(crate) status: Option<FeatureStatus>,
        /// The cause the backend fails with, when set.
        pub(crate) failure: Option<String>,
    }

    /// A [`Backend`] that only sweeps, in memory.
    #[derive(Debug, Default)]
    pub(crate) struct StandIn(pub(crate) Mutex<Script>);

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

        fn cut_extrude(&self, _: &CutExtrudeSpec) -> Result<CutDone, BackendError> {
            unsupported("cutouts")
        }

        fn cut_revolve(&self, _: &CutRevolveSpec) -> Result<CutDone, BackendError> {
            unsupported("cutouts")
        }

        fn section_sketches(&self) -> Vec<SectionSketch> {
            self.0.lock().unwrap().sections.clone()
        }

        fn sweep(&self, spec: &SweepSpec) -> Result<SweepDone, BackendError> {
            let mut s = self.0.lock().unwrap();
            s.sweeps.push(spec.clone());
            if let Some(cause) = s.failure.clone() {
                return Err(BackendError::Failed { cause });
            }
            let info = FeatureInfo {
                position: 0,
                read: true,
                name: Some(Text::new("Sweep 1")),
                type_number: None,
                status: Some(s.status.unwrap_or(FeatureStatus::Ok)),
                suppressed: Some(false),
                mode: Some(ModelingMode::Ordered),
            };
            let feature = FeatureDone {
                method: "Models.AddSweptProtrusion",
                before: Some(0),
                after: Some(1),
                feature: Some(info),
                extent_type: None,
                volume: Some(SWEPT),
                volume_accuracy: VolumeAccuracy::Accurate,
                shells: Some(1),
            };
            Ok(SweepDone {
                plane_name: Some("Top".to_owned()),
                volume_before: None,
                before_accuracy: VolumeAccuracy::Accurate,
                had_body: false,
                tangents_refused: Vec::new(),
                feature,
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

    /// A stand-in whose registry holds doc-1 with sketch-1 (one loop on plane 2), sketch-2
    /// (one loop on plane 3) and sketch-3 (two loops on plane 2).
    pub(crate) fn seeded() -> Arc<StandIn> {
        let sketch = |id: u32| (SketchId(id), DocId(1), false);
        let registry = Registered {
            documents: vec![DocId(1)],
            opened: Vec::new(),
            sketches: (1..=3).map(sketch).collect(),
        };
        let sections = vec![
            SectionSketch { id: SketchId(1), plane: 2, loops: 1 },
            SectionSketch { id: SketchId(2), plane: 3, loops: 1 },
            SectionSketch { id: SketchId(3), plane: 2, loops: 2 },
        ];
        Arc::new(StandIn(Mutex::new(Script { registry, sections, ..Script::default() })))
    }

    /// The sweep calls the stand-in saw.
    pub(crate) fn sent(backend: &StandIn) -> Vec<SweepSpec> {
        backend.0.lock().unwrap().sweeps.clone()
    }

    pub(crate) async fn connect(
        mode: Mode,
        backend: Arc<StandIn>,
    ) -> RunningService<RoleClient, ()> {
        let (client_io, server_io) = tokio::io::duplex(1 << 20);
        // No index is needed: the sweep tool never opens it.
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mcp-sweep");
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
        args: Value,
    ) -> CallToolResult {
        let Value::Object(args) = args else { panic!("arguments must be an object") };
        client
            .call_tool(CallToolRequestParams::new("se_sweep".to_owned()).with_arguments(args))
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

    /// The text of `se_sweep`'s result, checked to be an error result or not.
    pub(crate) async fn answer(
        client: &RunningService<RoleClient, ()>,
        args: Value,
        is_error: bool,
    ) -> String {
        let result = call(client, args.clone()).await;
        assert_eq!(result.is_error == Some(true), is_error, "{args}: {}", text(&result));
        text(&result)
    }

    pub(crate) fn line(x1: f64, y1: f64, x2: f64, y2: f64) -> Value {
        json!({"type": "line", "x1": x1, "y1": y1, "x2": x2, "y2": y2})
    }

    /// Line 30, arc R20 a quarter turn, arc R20 a quarter turn back, line 30 (millimetres).
    pub(crate) fn s_bend() -> Value {
        json!([
            line(0.0, 0.0, 30.0, 0.0),
            {"type": "arc", "xc": 30, "yc": 20, "xs": 30, "ys": 0, "xe": 50, "ye": 20},
            {"type": "arc", "xc": 70, "yc": 20, "xs": 70, "ys": 40, "xe": 50, "ye": 20},
            line(70.0, 40.0, 100.0, 40.0),
        ])
    }

    /// sketch-1 of doc-1 swept along `elements` on plane 1 in millimetres, with `extra` on
    /// top.
    pub(crate) fn sweep(elements: Value, extra: Value) -> Value {
        let mut args = json!({"document": "doc-1", "section": "sketch-1", "units": "mm",
                              "path": {"plane": 1, "elements": elements}});
        args.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        args
    }
}

use support::*;

#[tokio::test]
async fn the_sweep_tool_is_listed_only_in_full_mode_and_not_read_only() {
    for (mode, count) in [(Mode::ReadOnly, 23), (Mode::Engineer, 28), (Mode::Full, 42)] {
        let client = connect(mode, seeded()).await;
        let tools = client.list_all_tools().await.unwrap();
        assert_eq!(tools.len(), count, "{mode:?}");
        let tool = tools.iter().find(|t| t.name == "se_sweep");
        assert_eq!(tool.is_some(), mode == Mode::Full, "{mode:?}");
        if let Some(tool) = tool {
            let a = tool.annotations.as_ref().unwrap();
            assert_eq!((a.read_only_hint, a.idempotent_hint), (Some(false), Some(false)));
            assert_eq!(a.destructive_hint, Some(false));
            let description = tool.description.as_deref().unwrap();
            assert!(description.contains("square to the path"), "{description}");
            assert!(description.contains("not driven by named dimensions"), "{description}");
        }
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn a_call_outside_full_mode_is_refused_and_sends_nothing() {
    for mode in [Mode::ReadOnly, Mode::Engineer] {
        let backend = seeded();
        let client = connect(mode, Arc::clone(&backend)).await;
        let Value::Object(args) = sweep(s_bend(), json!({})) else { panic!() };
        let request = CallToolRequestParams::new("se_sweep".to_owned()).with_arguments(args);
        let refused = client.call_tool(request).await;
        assert!(refused.is_err(), "{mode:?}: {refused:?}");
        assert!(sent(&backend).is_empty(), "{mode:?}");
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn a_dry_run_sends_nothing() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let text = answer(&client, sweep(s_bend(), json!({"dry_run": true})), false).await;
    let expected = "Dry run: sketch-1 (on reference plane 2) would be swept in doc-1 along a \
                    path of 2 line(s) and 2 arc(s) on reference plane 1, 122.831853 mm long. 3 \
                    joint(s) tied, all tangent.";
    assert!(text.starts_with(expected), "{text}");
    assert!(text.contains("Nothing was sent to Solid Edge"), "{text}");
    assert!(sent(&backend).is_empty());
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn bad_arguments_are_refused_with_nothing_sent() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let closed =
        json!([line(0.0, 0.0, 10.0, 0.0), line(10.0, 0.0, 0.0, 10.0), line(0.0, 10.0, 0.0, 0.0)]);
    let gap = json!([line(0.0, 0.0, 10.0, 0.0), line(12.0, 0.0, 20.0, 0.0)]);
    let circle = json!([line(0.0, 0.0, 10.0, 0.0), {"type": "circle", "xc": 0, "yc": 0, "r": 5}]);
    let branch =
        json!([line(0.0, 0.0, 10.0, 0.0), line(10.0, 0.0, 20.0, 0.0), line(10.0, 0.0, 10.0, 10.0)]);
    let spline = json!([{"type": "spline", "x1": 0, "y1": 0, "x2": 10, "y2": 0}]);
    for (elements, extra, expected) in [
        (closed, json!({}), "The path is closed"),
        (gap, json!({}), "The path has a gap: 4 ends meet no other end"),
        (circle, json!({}), "Element 2 of the path is a circle"),
        (branch, json!({}), "The path branches"),
        (spline, json!({}), "unknown variant `spline`"),
        (json!([line(0.0, 0.0, 30.0, 30.0)]), json!({}), "must leave along an axis of its plane"),
        (
            s_bend(),
            json!({"section": "sketch-2"}),
            "Sketch sketch-2 lies on plane 3, which is not square to the path",
        ),
        (
            s_bend(),
            json!({"path": {"plane": 2, "elements": s_bend()}}),
            "Sketch sketch-1 lies on plane 2, the path's own plane",
        ),
        (s_bend(), json!({"section": "sketch-3"}), "Sketch sketch-3 has 2 closed loops"),
        (s_bend(), json!({"section": "sketch-9"}), "No sketch sketch-9 was ended"),
        (s_bend(), json!({"section": "circle"}), "`section` is \"circle\""),
        (s_bend(), json!({"document": "doc-9"}), "No document doc-9 was created"),
        (s_bend(), json!({"units": "cm"}), "unknown variant `cm`"),
    ] {
        let text = answer(&client, sweep(elements, extra), true).await;
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(sent(&backend).is_empty(), "{:?}", sent(&backend));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_path_arrives_in_metres_with_its_joints() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    answer(&client, sweep(s_bend(), json!({})), false).await;
    let along_y = json!([line(0.0, 0.0, 0.0, 2.0)]);
    let inch = sweep(along_y, json!({"units": "in", "section": "sketch-2"}));
    answer(&client, inch, false).await;
    let close = |a: f64, b: f64| (a - b).abs() < 1e-12;
    let specs = sent(&backend);
    assert_eq!(specs.len(), 2);
    let first = &specs[0];
    assert_eq!((first.document, first.section), (DocId(1), SketchId(1)));
    assert_eq!((first.section_plane, first.plane), (2, 1));
    assert_eq!(first.joints.len(), 3);
    assert!(first.joints.iter().all(|j| j.tangent), "{:?}", first.joints);
    assert!(close(first.length, 0.06 + 0.02 * PI), "{}", first.length);
    let Element::Arc { centre, end, .. } = first.elements[1] else { panic!("{first:?}") };
    assert!(close(centre.x, 0.03) && close(centre.y, 0.02) && close(end.x, 0.05));
    let second = &specs[1];
    assert_eq!((second.section, second.section_plane), (SketchId(2), 3));
    assert!(close(second.length, 0.0508), "{}", second.length);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_sweep_reports_its_name_length_volume_and_shells() {
    let client = connect(Mode::Full, seeded()).await;
    let text = answer(&client, sweep(s_bend(), json!({})), false).await;
    for expected in [
        "Swept protrusion in doc-1 through Models.AddSweptProtrusion.",
        "Feature list: 0 entries before, 1 after.",
        "\"Sweep 1\"",
        "status OK",
        "Body volume: 6.000000e-6 m^3 (0.366142 in^3).",
        "Body shells: 1 (one connected solid).",
        "Swept sketch-1 (on reference plane 2) along a path of 2 line(s) and 2 arc(s) on \
         reference plane 1, 122.831853 mm long (plane \"Top\").",
        "3 joint(s) tied, all tangent.",
        "The part had no body before: the sweep is its first feature.",
        "Volume gained: 6.000000e-6 m^3 (0.366142 in^3).",
        "The path is not driven by named dimensions yet, so se_variable_set cannot change it. \
         Look at the part with se_view.",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_corner_is_named_with_the_note_about_the_volume() {
    let client = connect(Mode::Full, seeded()).await;
    let bent = json!([line(0.0, 0.0, 30.0, 0.0), line(30.0, 0.0, 30.0, 40.0)]);
    let text = answer(&client, sweep(bent, json!({})), false).await;
    let expected = "1 joint(s) tied; corner(s), not tangent, between elements 1 and 2. The sweep \
                    is mitred at a corner, so its volume is not the section's area times the \
                    path's length.";
    assert!(text.contains(expected), "{text}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_sweep_whose_status_is_not_ok_is_an_error_that_says_it_stays() {
    let backend = seeded();
    backend.0.lock().unwrap().status = Some(FeatureStatus::Warned);
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let text = answer(&client, sweep(s_bend(), json!({})), true).await;
    assert!(text.contains("status warned"), "{text}");
    assert!(text.contains("The sweep is not confirmed"), "{text}");
    assert!(text.contains("stays in the feature list"), "{text}");
    assert_eq!(sent(&backend).len(), 1);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_backend_failure_is_an_error_result_with_its_cause() {
    let backend = seeded();
    let cause = "the sweep of sketch-1 along the path made no body";
    backend.0.lock().unwrap().failure = Some(cause.to_owned());
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let text = answer(&client, sweep(s_bend(), json!({})), true).await;
    assert!(text.contains(cause), "{text}");
    assert_eq!(sent(&backend).len(), 1);
    client.cancel().await.unwrap();
}
