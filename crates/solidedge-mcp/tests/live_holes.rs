// SPDX-License-Identifier: MIT OR Apache-2.0
//! The hole tool (`se_hole`) end to end through rmcp's client, against a stand-in [`Backend`]
//! with a seeded registry that records every call and answers with scripted holes, so no Solid
//! Edge is needed. Checks: the tool exists only in `full` mode, a dry run and refused arguments
//! send nothing, sizes and centres arrive in metres and angles in degrees, and the texts of
//! placed holes, of a hole that only partly met material and of a hole that removed nothing.
//! The through-next form is in `live_holes/next.rs` and the from/to form in
//! `live_holes/between.rs`.
//! The tapped form is in `live_holes/tapped.rs` (pipe thread sizes in `live_holes/pipe.rs`), the
//! tapered form in `live_holes/tapered.rs`,
//! a counterdrill and the options (chamfers and the like) in `live_holes/options.rs`, the
//! tolerances in `live_holes/tolerances.rs`. Every name is invented; expected text is written
//! by hand.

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
    DialogInfo, DocId, DocumentInfo, DocumentList, DocumentRead, DocumentRef, ExtrudeSpec,
    FeatureDone, FeatureList, FeatureStatus, FitRead, HoleDone, HoleExtent, HoleKind, HoleMade,
    HoleSpec, ListOptions, Located, NewPart, OccurrenceOptions, OccurrenceTree, Page,
    PropertySetList, Registered, RevolveSpec, Selection, SetLookup, Side, SketchDone, SketchSpec,
    ThreadRead, VariableQuery, VariableSetDone, VariableSetSpec, VariableTable, ViewImage,
    ViewSpec,
};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

/// The body's volume before the first hole (cubic metres).
const BEFORE: f64 = 2.0e-5;
/// What a 6 mm hole 10 mm deep removes from solid material (cubic metres).
const CYLINDER: f64 = 2.827_433_388_230_814e-7;
/// What the stand-in's hole database gives for a tapped hole's size (metres).
const NOMINAL: f64 = 0.00635;
const TAP_DRILL: f64 = 0.005_105_4;
const MINOR: f64 = 0.004_975_9;
/// The limits the stand-in reads back for any fit class (metres): those of H7 on 6 mm.
const FIT_UPPER: f64 = 1.27e-5;
const FIT_LOWER: f64 = 0.0;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// What the stand-in holds and saw.
    #[derive(Debug, Default)]
    pub(crate) struct Script {
        pub(crate) registry: Registered,
        /// Every hole call, in order.
        pub(crate) holes: Vec<HoleSpec>,
        /// The volume every hole removes; `None` removes [`CYLINDER`].
        pub(crate) removes: Option<f64>,
        /// The cause the backend fails with, when set.
        pub(crate) failure: Option<String>,
    }

    /// A [`Backend`] that only places holes, in memory.
    #[derive(Debug, Default)]
    pub(crate) struct StandIn(pub(crate) Mutex<Script>);

    /// The thread a tapped hole's data reads back in the stand-in: the size asked for, with
    /// the diameters of 1/4-20 UNC, modelled when asked, and the family and table data its
    /// name stands for (`live_holes/pipe.rs`); `None` for other kinds.
    fn thread_of(spec: &HoleSpec) -> Option<ThreadRead> {
        let HoleKind::Tapped(thread) = &spec.shape.kind else { return None };
        let (nominal, tap_drill, minor) = (Some(NOMINAL), Some(TAP_DRILL), Some(MINOR));
        let (description, physical) = (thread.size.clone(), thread.physical);
        let (family, pipe) = crate::pipe::family_of(&thread.size);
        Some(ThreadRead { description, nominal, tap_drill, minor, physical, family, pipe })
    }

    /// The limits a fit class reads back in the stand-in; `None` for a hole without a fit.
    fn fit_of(spec: &HoleSpec) -> Option<FitRead> {
        let read = FitRead { upper: Some(FIT_UPPER), lower: Some(FIT_LOWER) };
        spec.options.tolerances.fit().map(|_| read)
    }

    /// How the stand-in holds one coordinate: on the axis at zero, else driven.
    fn located(name: String, coordinate: f64) -> Located {
        if coordinate == 0.0 {
            return Located::OnAxis;
        }
        Located::Driven { variable: Some(name), value: Some(coordinate.abs()) }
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

        fn cut_extrude(&self, _: &CutExtrudeSpec) -> Result<CutDone, BackendError> {
            unsupported("cutouts")
        }

        fn cut_revolve(&self, _: &CutRevolveSpec) -> Result<CutDone, BackendError> {
            unsupported("cutouts")
        }

        fn hole(&self, spec: &HoleSpec) -> Result<HoleDone, BackendError> {
            let mut s = self.0.lock().unwrap();
            s.holes.push(spec.clone());
            if let Some(cause) = s.failure.clone() {
                return Err(BackendError::Failed { cause });
            }
            let each = s.removes.unwrap_or(CYLINDER);
            let depth = match spec.shape.extent {
                HoleExtent::Finite { depth, .. } => Some(depth),
                HoleExtent::ThroughAll | HoleExtent::ThroughNext | HoleExtent::FromTo { .. } => {
                    None
                }
            };
            let mut volume = BEFORE;
            let mut holes = Vec::new();
            for (index, centre) in spec.centres.iter().enumerate() {
                let number = index.saturating_add(1);
                volume -= each;
                holes.push(HoleMade {
                    centre: *centre,
                    name: Some(format!("Hole_{number}")),
                    status: Some(FeatureStatus::Ok),
                    x: located(format!("HoleX{number}"), centre.x),
                    y: located(format!("HoleY{number}"), centre.y),
                    depth,
                    volume_after: Some(volume),
                    thread: thread_of(spec),
                    fit: fit_of(spec),
                });
            }
            let plane_name = Some("Top".to_owned());
            Ok(HoleDone {
                plane_name,
                volume_before: Some(BEFORE),
                volume_accuracy: VolumeAccuracy::Accurate,
                holes,
                shells: Some(1),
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

    /// The hole calls the stand-in saw.
    pub(crate) fn sent(backend: &StandIn) -> Vec<HoleSpec> {
        backend.0.lock().unwrap().holes.clone()
    }

    pub(crate) async fn connect(
        mode: Mode,
        backend: Arc<StandIn>,
    ) -> RunningService<RoleClient, ()> {
        let (client_io, server_io) = tokio::io::duplex(1 << 20);
        // No index is needed: the hole tool never opens it.
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mcp-hole");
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
            .call_tool(CallToolRequestParams::new("se_hole".to_owned()).with_arguments(args))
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

    /// The text of `se_hole`'s result, checked to be an error result or not.
    pub(crate) async fn answer(
        client: &RunningService<RoleClient, ()>,
        args: Value,
        is_error: bool,
    ) -> String {
        let result = call(client, args.clone()).await;
        assert_eq!(result.is_error == Some(true), is_error, "{args}: {}", text(&result));
        text(&result)
    }

    /// A 6 mm hole in doc-1 on plane 1 in millimetres at (10, 5), with `extra` on top.
    pub(crate) fn hole(extra: Value) -> Value {
        let mut args = json!({"document": "doc-1", "plane": 1, "units": "mm", "diameter": 6,
                              "at": [{"x": 10, "y": 5}]});
        args.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        args
    }
}

use support::*;

#[cfg(test)]
#[path = "live_holes/between.rs"]
mod between;
#[cfg(test)]
#[path = "live_holes/next.rs"]
mod next;
#[cfg(test)]
#[path = "live_holes/options.rs"]
mod options;
#[cfg(test)]
#[path = "live_holes/pipe.rs"]
mod pipe;
#[cfg(test)]
#[path = "live_holes/tapered.rs"]
mod tapered;
#[cfg(test)]
#[path = "live_holes/tapped.rs"]
mod tapped;
#[cfg(test)]
#[path = "live_holes/tolerances.rs"]
mod tolerances;

#[tokio::test]
async fn the_hole_tool_is_listed_only_in_full_mode_and_not_read_only() {
    for (mode, count) in [(Mode::ReadOnly, 23), (Mode::Engineer, 28), (Mode::Full, 43)] {
        let client = connect(mode, seeded()).await;
        let tools = client.list_all_tools().await.unwrap();
        assert_eq!(tools.len(), count, "{mode:?}");
        let tool = tools.iter().find(|t| t.name == "se_hole");
        assert_eq!(tool.is_some(), mode == Mode::Full, "{mode:?}");
        if let Some(tool) = tool {
            let a = tool.annotations.as_ref().unwrap();
            assert_eq!((a.read_only_hint, a.idempotent_hint), (Some(false), Some(false)));
            assert_eq!(a.destructive_hint, Some(false));
            let description = tool.description.as_deref().unwrap();
            assert!(description.contains("volume"), "{description}");
            assert!(description.contains("an unknown size is refused"), "{description}");
        }
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn a_call_outside_full_mode_is_refused_and_sends_nothing() {
    for mode in [Mode::ReadOnly, Mode::Engineer] {
        let backend = seeded();
        let client = connect(mode, Arc::clone(&backend)).await;
        let Value::Object(args) = hole(json!({"through_all": true})) else { panic!() };
        let request = CallToolRequestParams::new("se_hole".to_owned()).with_arguments(args);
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
    let args = hole(json!({"depth": 10, "side": "left", "dry_run": true}));
    let text = answer(&client, args, false).await;
    let expected = "Dry run: doc-1 would get 1 simple hole(s) of diameter 6 mm, 10 mm deep with \
                    a flat bottom on reference plane 1, into its left side, at (10 mm, 5 mm). \
                    Calculated: a hole of this shape removes 2.827433e-7 m^3";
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
        (json!({}), "Give the hole's depth as `depth`, or `through_all: true`, or"),
        (json!({"depth": 10, "through_all": true}), "Give only one of `depth`, `through_all"),
        (json!({"through_all": true, "kind": "tapped"}), "`diameter` given for a tapped hole"),
        (json!({"through_all": true, "kind": "slot"}), "`kind` is \"slot\""),
        (json!({"through_all": true, "document": "doc-9"}), "No document doc-9 was created"),
        (json!({"through_all": true, "side": "symmetric"}), "give `side` \"right\" or \"left\""),
        (json!({"through_all": true, "side": "both"}), "unknown variant `both`"),
        (json!({"through_all": true, "bottom_angle": 118}), "`bottom_angle` is for a hole with"),
        (json!({"through_all": true, "diameter": -6}), "`diameter` is -6 mm"),
        (
            json!({"through_all": true, "kind": "counterbore", "counterbore_diameter": 10}),
            "A counterbore needs `counterbore_diameter` and `counterbore_depth`.",
        ),
        (
            json!({"depth": 10, "kind": "counterbore", "counterbore_diameter": 5,
                   "counterbore_depth": 3}),
            "`counterbore_diameter` is 5 mm, not larger than `diameter` (6 mm)",
        ),
        (
            json!({"through_all": true, "kind": "countersink", "countersink_diameter": 12,
                   "countersink_angle": 150}),
            "`countersink_angle` is 150 degrees; give an angle from 60 to 120",
        ),
        (
            json!({"through_all": true, "at": [{"x": 0, "y": 0}, {"x": 3, "y": 4}]}),
            "Centres 1 and 2 are 5 mm apart, closer than the largest diameter (6 mm)",
        ),
        (json!({"through_all": true, "at": []}), "`at` holds 0 centres; give 1 to 16"),
    ] {
        let text = answer(&client, hole(extra), true).await;
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(sent(&backend).is_empty(), "{:?}", sent(&backend));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn sizes_and_centres_arrive_in_metres_and_angles_in_degrees() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let counterbore = json!({"document": "doc-1", "plane": 3, "units": "in", "diameter": 0.25,
                             "at": [{"x": 1, "y": 0}, {"x": -1, "y": 0.5}], "depth": 0.75,
                             "kind": "counterbore", "counterbore_diameter": 0.5,
                             "counterbore_depth": 0.25, "bottom_angle": 118, "side": "left"});
    answer(&client, counterbore, false).await;
    let countersink = hole(json!({"through_all": true, "kind": "countersink",
                                  "countersink_diameter": 12}));
    answer(&client, countersink, false).await;
    let close = |a: f64, b: f64| (a - b).abs() < 1e-12;
    let specs = sent(&backend);
    assert_eq!(specs.len(), 2);
    let first = &specs[0];
    assert_eq!((first.document, first.plane, first.side), (DocId(1), 3, Side::Left));
    assert!(close(first.centres[0].x, 0.0254) && close(first.centres[0].y, 0.0));
    assert!(close(first.centres[1].x, -0.0254) && close(first.centres[1].y, 0.0127));
    assert!(close(first.shape.diameter, 0.00635));
    let HoleKind::Counterbore { diameter, depth } = first.shape.kind else { panic!("{first:?}") };
    assert!(close(diameter, 0.0127) && close(depth, 0.00635));
    let HoleExtent::Finite { depth, bottom_angle_deg } = first.shape.extent else { panic!() };
    assert!(close(depth, 0.01905));
    assert_eq!(bottom_angle_deg, Some(118.0));
    let second = &specs[1];
    assert_eq!((second.shape.extent, second.side), (HoleExtent::ThroughAll, Side::Right));
    let HoleKind::Countersink { diameter, angle_deg } = second.shape.kind else { panic!() };
    assert!(close(diameter, 0.012));
    assert_eq!(angle_deg, 82.0);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn placed_holes_report_names_variables_and_volumes() {
    let client = connect(Mode::Full, seeded()).await;
    let args = hole(json!({"depth": 10, "at": [{"x": 10, "y": 5}, {"x": 30, "y": 0}]}));
    let text = answer(&client, args, false).await;
    for expected in [
        "Placed 2 simple hole(s) of diameter 6 mm, 10 mm deep with a flat bottom in doc-1 on \
         reference plane 1 (\"Top\"), into its right side.",
        "Calculated: a hole of this shape removes 2.827433e-7 m^3 (0.017254 in^3) from solid \
         material.",
        "1. \"Hole_1\" at (10 mm, 5 mm), status OK, depth 10 mm: x is driven by \"HoleX1\" = \
         0.010000000 m; y is driven by \"HoleY1\" = 0.005000000 m.",
        "2. \"Hole_2\" at (30 mm, 0 mm), status OK, depth 10 mm: x is driven by \"HoleX2\" = \
         0.030000000 m; y is not driven: the centre lies on the base x axis, where a distance \
         of zero cannot be dimensioned.",
        "   Volume removed: 2.827433e-7 m^3 (0.017254 in^3).",
        "Body volume before: 2.000000e-5 m^3",
        "Body volume after: 1.943451e-5 m^3",
        "Volume removed in all: 5.654867e-7 m^3",
        "Body shells: 1 (one connected solid).",
        "Look at the part with se_view.",
    ] {
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(!text.contains("only partly met material"), "{text}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_hole_that_removes_less_than_calculated_is_said_to_have_partly_met_material() {
    let backend = seeded();
    backend.0.lock().unwrap().removes = Some(CYLINDER / 2.0);
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let text = answer(&client, hole(json!({"depth": 10})), false).await;
    assert!(text.contains("   Volume removed: 1.413717e-7 m^3"), "{text}");
    assert!(text.contains("the hole only partly met material"), "{text}");
    // A through-all hole has no calculated volume to fall short of.
    let text = answer(&client, hole(json!({"through_all": true})), false).await;
    assert!(text.contains("no volume is calculated to compare with"), "{text}");
    assert!(!text.contains("only partly met material"), "{text}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_hole_whose_volume_did_not_go_down_is_an_error_that_says_it_stays() {
    let backend = seeded();
    backend.0.lock().unwrap().removes = Some(0.0);
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let text = answer(&client, hole(json!({"through_all": true})), true).await;
    assert!(text.contains("Volume removed: none; the body's volume did not go down."), "{text}");
    assert!(text.contains("The holes listed were added and stay"), "{text}");
    assert_eq!(sent(&backend).len(), 1);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_backend_failure_is_an_error_result_with_its_cause() {
    let backend = seeded();
    let cause = "the hole at centre 1 of 1 (10 mm, 5 mm) removed no material";
    backend.0.lock().unwrap().failure = Some(cause.to_owned());
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let text = answer(&client, hole(json!({"through_all": true, "side": "left"})), true).await;
    assert!(text.contains(cause), "{text}");
    assert_eq!(sent(&backend).len(), 1);
    client.cancel().await.unwrap();
}
