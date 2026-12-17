// SPDX-License-Identifier: MIT OR Apache-2.0
//! The modeling tools (`se_part_new`, `se_sketch`, `se_extrude`, `se_revolve`, `se_view`) end
//! to end through rmcp's client, against a stand-in [`Backend`] that keeps a small in-memory
//! registry of documents and sketches and records every changing call, so no Solid Edge is
//! needed. Checks: the tools exist only in `full` mode, dry runs and refused arguments send
//! nothing, units arrive in metres and radians, the sketch and feature texts, and the picture.
//! Every name is invented; expected text is written by hand.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::backend::constraints::{ConstraintReport, DIM_DRIVING, DimensionDone};
use solidedge_mcp::backend::view::PNG_SIGNATURE;
use solidedge_mcp::backend::{
    AppStatus, Backend, BackendError, Bom, BomOptions, CutDone, CutExtrudeSpec, CutRevolveSpec,
    DialogInfo, DocId, DocumentInfo, DocumentKind, DocumentList, DocumentRead, DocumentRef,
    Element, ExtrudeSpec, FeatureDone, FeatureInfo, FeatureList, FeatureStatus, ListOptions,
    ModelingMode, NamedView, NewPart, OccurrenceOptions, OccurrenceTree, Page, PropertySetList,
    Registered, RevolveSpec, Selection, SetLookup, Side, SketchDone, SketchId, SketchSpec, Text,
    VariableQuery, VariableSetDone, VariableSetSpec, VariableTable, ViewImage, ViewSpec,
};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{MODELING_TOOLS, SdkSettings, ServerOptions, SolidEdgeServer};

/// Cubic metres per cubic inch.
const M3_PER_CUBIC_INCH: f64 = 1.0 / 61_023.744_094_732_3;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// What the stand-in holds and saw.
    #[derive(Debug, Default)]
    pub(crate) struct Script {
        /// The documents and sketches "created" so far.
        pub(crate) registry: Registered,
        /// Every changing call, in order: `part_new`, `sketch`, `extrude`, `revolve`, `view`.
        pub(crate) calls: Vec<&'static str>,
        pub(crate) sketches: Vec<SketchSpec>,
        pub(crate) extrudes: Vec<ExtrudeSpec>,
        pub(crate) revolves: Vec<RevolveSpec>,
        pub(crate) views: Vec<ViewSpec>,
        /// What every sketch reports.
        pub(crate) report: ConstraintReport,
        /// The status of every new feature; `None` is OK.
        pub(crate) status: Option<FeatureStatus>,
        /// How many features the part has.
        pub(crate) features: usize,
    }

    /// A [`Backend`] that only models, in memory.
    #[derive(Debug, Default)]
    pub(crate) struct StandIn(pub(crate) Mutex<Script>);

    /// The picture the stand-in returns.
    pub(crate) fn picture() -> Vec<u8> {
        let mut png = PNG_SIGNATURE.to_vec();
        png.extend_from_slice(b"an invented picture, not a real one");
        png
    }

    impl StandIn {
        fn feature(&self, method: &'static str, name: &str) -> FeatureDone {
            let mut s = self.0.lock().unwrap();
            let before = s.features;
            let after = before.checked_add(1).unwrap();
            s.features = after;
            FeatureDone {
                method,
                before: Some(before),
                after: Some(after),
                feature: Some(FeatureInfo {
                    position: before,
                    read: true,
                    name: Some(Text::new(name)),
                    type_number: None,
                    status: Some(s.status.unwrap_or(FeatureStatus::Ok)),
                    suppressed: Some(false),
                    mode: Some(ModelingMode::Ordered),
                }),
                volume: Some(1.196_093 * M3_PER_CUBIC_INCH),
                shells: Some(1),
            }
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
            unsupported("variables (see live_variables.rs)")
        }

        fn part_new(&self) -> Result<NewPart, BackendError> {
            let mut s = self.0.lock().unwrap();
            s.calls.push("part_new");
            let next = s.registry.documents.len().checked_add(1).unwrap();
            let id = DocId(u32::try_from(next).unwrap());
            s.registry.documents.push(id);
            Ok(NewPart {
                id,
                name: Some(format!("Part{}", id.0)),
                kind: Some(DocumentKind::Part),
                mode_before: Some(2),
                switched_to_ordered: false,
            })
        }

        fn sketch(&self, spec: &SketchSpec) -> Result<SketchDone, BackendError> {
            let mut s = self.0.lock().unwrap();
            s.calls.push("sketch");
            s.sketches.push(spec.clone());
            assert!(s.registry.has_document(spec.document), "the server checked the id");
            let next = s.registry.sketches.len().checked_add(1).unwrap();
            let id = SketchId(u32::try_from(next).unwrap());
            s.registry.sketches.push((id, spec.document, spec.axis.is_some()));
            Ok(SketchDone {
                id: Some(id),
                plane_name: Some("Front (xz)".to_owned()),
                elements: spec.elements.len(),
                constraints: s.report.clone(),
                axis: spec.axis.is_some(),
                validation: spec.validation(),
                status: 0,
            })
        }

        fn extrude(&self, spec: &ExtrudeSpec) -> Result<FeatureDone, BackendError> {
            {
                let mut s = self.0.lock().unwrap();
                s.calls.push("extrude");
                s.extrudes.push(*spec);
            }
            Ok(self.feature("Models.AddFiniteExtrudedProtrusion", "Extrude 1"))
        }

        fn revolve(&self, spec: &RevolveSpec) -> Result<FeatureDone, BackendError> {
            {
                let mut s = self.0.lock().unwrap();
                s.calls.push("revolve");
                s.revolves.push(*spec);
            }
            Ok(self.feature("Models.AddFiniteRevolvedProtrusion", "Revolve 1"))
        }

        fn cut_extrude(&self, _: &CutExtrudeSpec) -> Result<CutDone, BackendError> {
            unsupported("cutouts (tests/live_cutouts.rs has them)")
        }

        fn cut_revolve(&self, _: &CutRevolveSpec) -> Result<CutDone, BackendError> {
            unsupported("cutouts (tests/live_cutouts.rs has them)")
        }

        fn view(&self, spec: &ViewSpec) -> Result<ViewImage, BackendError> {
            let mut s = self.0.lock().unwrap();
            s.calls.push("view");
            s.views.push(*spec);
            Ok(ViewImage { png: picture(), width: 1280, height: 960 })
        }
    }

    /// A stand-in whose registry already holds doc-1 and doc-2, sketch-1 (doc-1, with an axis)
    /// and sketch-2 (doc-1, without).
    pub(crate) fn seeded() -> Arc<StandIn> {
        let registry = Registered {
            documents: vec![DocId(1), DocId(2)],
            sketches: vec![(SketchId(1), DocId(1), true), (SketchId(2), DocId(1), false)],
        };
        Arc::new(StandIn(Mutex::new(Script { registry, ..Script::default() })))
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
        // No index is needed: the modeling tools never open it.
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("mcp-mod-{name}"));
        let options = ServerOptions {
            index: dir.join("none.db"),
            build_command: "solidedge-mcp index build".to_owned(),
            mode,
            sdk: SdkSettings::default(),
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

    /// A closed 20 x 10 rectangle from the origin, in the given units.
    pub(crate) fn rectangle() -> Value {
        json!([
            {"type": "line", "x1": 0, "y1": 0, "x2": 20, "y2": 0},
            {"type": "line", "x1": 20, "y1": 0, "x2": 20, "y2": 10},
            {"type": "line", "x1": 20, "y1": 10, "x2": 0, "y2": 10},
            {"type": "line", "x1": 0, "y1": 10, "x2": 0, "y2": 0}
        ])
    }

    /// The elbow's bend section: a tube wall as two circles, and the axis it turns about.
    pub(crate) fn bend_sketch(document: &str) -> Value {
        json!({
            "document": document,
            "plane": 3,
            "units": "in",
            "elements": [
                {"type": "circle", "xc": 1.70, "yc": 0, "r": 0.625},
                {"type": "circle", "xc": 1.70, "yc": 0, "r": 0.593}
            ],
            "axis": {"x1": 0, "y1": 0, "x2": 0, "y2": 1}
        })
    }
}

use support::*;

#[tokio::test]
async fn the_modeling_tools_are_listed_only_in_full_mode() {
    for (mode, count) in [(Mode::ReadOnly, 15), (Mode::Engineer, 16), (Mode::Full, 24)] {
        let client = connect("list", mode, seeded()).await;
        let tools = client.list_all_tools().await.unwrap();
        assert_eq!(tools.len(), count, "{mode:?}");
        for name in MODELING_TOOLS {
            let tool = tools.iter().find(|t| t.name == name);
            assert_eq!(tool.is_some(), mode == Mode::Full, "{name} in {mode:?}");
            let Some(tool) = tool else { continue };
            let a = tool.annotations.as_ref().unwrap();
            assert_eq!(a.read_only_hint, Some(false), "{name}");
            assert_eq!(a.destructive_hint, Some(false), "{name}");
            let idempotent = matches!(name, "se_view" | "se_variable_set");
            assert_eq!(a.idempotent_hint, Some(idempotent), "{name}");
            assert!(a.title.is_some(), "{name}");
        }
        if mode != Mode::Full {
            let refused =
                client.call_tool(CallToolRequestParams::new("se_part_new".to_owned())).await;
            assert!(refused.is_err(), "{mode:?}: {refused:?}");
        }
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn dry_runs_send_nothing_and_the_sketch_dry_run_lists_its_constraints() {
    let backend = seeded();
    let client = connect("dry", Mode::Full, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let part = ok(&client, "se_part_new", json!({"dry_run": true})).await;
    assert!(part.starts_with("Dry run: a new part document would be created."), "{part}");
    let sketch = ok(
        &client,
        "se_sketch",
        json!({"document": "doc-1", "plane": 3, "units": "mm", "elements": rectangle(),
               "dry_run": true}),
    )
    .await;
    for expected in [
        "Dry run: doc-1 on reference plane 3 would get 4 line(s), 0 arc(s) and 0 circle(s)",
        "\nRelations (",
        "\n- horizontal: element 1",
        "\n- vertical: element 2",
        "\nDriving dimensions (",
        "\n- length of element 1",
        "\n- length of element 2",
        "Nothing was sent to Solid Edge and nothing changed.",
    ] {
        assert!(sketch.contains(expected), "{expected}: {sketch}");
    }
    let extrude = ok(
        &client,
        "se_extrude",
        json!({"document": "doc-1", "sketch": "sketch-2", "distance": 5, "units": "mm",
               "dry_run": true}),
    )
    .await;
    assert!(extrude.starts_with("Dry run: sketch-2 would be extruded 0.005 m"), "{extrude}");
    let revolve = ok(
        &client,
        "se_revolve",
        json!({"document": "doc-1", "sketch": "sketch-1", "angle_deg": 90, "dry_run": true}),
    )
    .await;
    assert!(revolve.starts_with("Dry run: sketch-1 would be revolved 90 degrees"), "{revolve}");
    assert!(calls(&backend).is_empty(), "{:?}", calls(&backend));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn bad_ids_sketches_axes_outlines_and_units_are_refused_with_nothing_sent() {
    let backend = seeded();
    let client = connect("refused", Mode::Full, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let unknown = err(&client, "se_sketch", bend_sketch("doc-9")).await;
    assert!(unknown.contains("No document doc-9 was created in this session"), "{unknown}");
    let view = err(&client, "se_view", json!({"document": "doc-9"})).await;
    assert!(view.contains("No document doc-9"), "{view}");
    let malformed = err(&client, "se_view", json!({"document": "Part1.par"})).await;
    assert!(malformed.contains("give an id se_part_new returned"), "{malformed}");
    let other = err(
        &client,
        "se_extrude",
        json!({"document": "doc-2", "sketch": "sketch-1", "distance": 1, "units": "in"}),
    )
    .await;
    assert!(other.contains("Sketch sketch-1 belongs to doc-1, not doc-2."), "{other}");
    let no_axis = err(
        &client,
        "se_revolve",
        json!({"document": "doc-1", "sketch": "sketch-2", "angle_deg": 180}),
    )
    .await;
    assert!(no_axis.contains("has no axis of revolution"), "{no_axis}");
    let open = err(
        &client,
        "se_sketch",
        json!({"document": "doc-1", "plane": 1, "units": "mm", "elements": [
            {"type": "line", "x1": 0, "y1": 0, "x2": 10, "y2": 0},
            {"type": "line", "x1": 10, "y1": 0, "x2": 10, "y2": 10}
        ]}),
    )
    .await;
    assert!(open.contains("The sketch is not closed"), "{open}");
    let mut feet = bend_sketch("doc-1");
    feet["units"] = json!("ft");
    let unit = err(&client, "se_sketch", feet).await;
    assert!(unit.contains("unknown variant `ft`"), "{unit}");
    let unit = err(
        &client,
        "se_extrude",
        json!({"document": "doc-1", "sketch": "sketch-2", "distance": 1, "units": "cm"}),
    )
    .await;
    assert!(unit.contains("unknown variant `cm`"), "{unit}");
    assert!(calls(&backend).is_empty(), "{:?}", calls(&backend));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn lengths_arrive_in_metres_and_angles_in_radians() {
    let backend = Arc::new(StandIn::default());
    let client = connect("units", Mode::Full, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let part = ok(&client, "se_part_new", json!({})).await;
    assert!(part.starts_with("Created a new part document: doc-1 (\"Part1\", part)."), "{part}");
    let sketch = ok(&client, "se_sketch", bend_sketch("doc-1")).await;
    assert!(sketch.starts_with("Sketch sketch-1 on reference plane 3"), "{sketch}");
    let quarter = json!({"document": "doc-1", "sketch": "sketch-1", "angle_deg": 90});
    ok(&client, "se_revolve", quarter).await;
    ok(
        &client,
        "se_sketch",
        json!({"document": "doc-1", "plane": 1, "units": "mm", "elements": rectangle()}),
    )
    .await;
    ok(
        &client,
        "se_extrude",
        json!({"document": "doc-1", "sketch": "sketch-2", "distance": 25, "units": "mm",
               "side": "symmetric"}),
    )
    .await;
    {
        let s = backend.0.lock().unwrap();
        assert_eq!(s.calls, ["part_new", "sketch", "revolve", "sketch", "extrude"]);
        let bend = &s.sketches[0];
        assert_eq!((bend.document, bend.plane), (DocId(1), 3));
        let Element::Circle { centre, radius } = bend.elements[0] else { panic!("a circle") };
        assert!((centre.x - 1.70 * 0.0254).abs() < 1e-12, "{centre:?}");
        assert!(centre.y.abs() < 1e-12, "{centre:?}");
        assert!((radius - 0.625 * 0.0254).abs() < 1e-12, "{radius}");
        let (from, to) = bend.axis.unwrap();
        assert!((to.y - from.y - 0.0254).abs() < 1e-12, "{from:?} {to:?}");
        let Element::Line { end, .. } = s.sketches[1].elements[0] else { panic!("a line") };
        assert!((end.x - 0.020).abs() < 1e-12, "{end:?}");
        let revolve = &s.revolves[0];
        assert_eq!(
            (revolve.document, revolve.sketch, revolve.side),
            (DocId(1), SketchId(1), Side::Right)
        );
        assert!((revolve.angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12, "{}", revolve.angle);
        let extrude = &s.extrudes[0];
        assert_eq!((extrude.sketch, extrude.side), (SketchId(2), Side::Symmetric));
        assert!((extrude.distance - 0.025).abs() < 1e-12, "{}", extrude.distance);
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_sketch_lists_added_and_refused_dimensions_and_whether_it_is_fully_defined() {
    let backend = seeded();
    let client = connect("report", Mode::Full, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let report = ConstraintReport {
        relations: vec!["concentric: element 2 with element 1".to_owned()],
        dimensions: vec![DimensionDone {
            label: "diameter of element 1".to_owned(),
            variable: Some("V101".to_owned()),
            status: Some(DIM_DRIVING),
            value: Some(0.03175),
        }],
        dimensions_refused: vec![(
            "diameter of element 2".to_owned(),
            "redundant: it stayed driven and was removed".to_owned(),
        )],
        ..ConstraintReport::default()
    };
    for (under, expected) in [
        (Some(false), "Solid Edge reports the sketch as fully defined."),
        (Some(true), "Solid Edge reports the sketch as UNDER-DEFINED: something can still move."),
        (None, "Solid Edge did not say whether the sketch is fully defined."),
    ] {
        backend.0.lock().unwrap().report =
            ConstraintReport { under_defined: under, ..report.clone() };
        let text = ok(&client, "se_sketch", bend_sketch("doc-1")).await;
        for part in [
            "\nRelations added (1):\n- concentric: element 2 with element 1",
            "\nDimensions added (1):\n- diameter of element 1: V101 = 0.031750000 (m or rad), \
             driving",
            "\nDimensions refused (1):\n- diameter of element 2: redundant: it stayed driven and \
             was removed",
            expected,
        ] {
            assert!(text.contains(part), "{part}: {text}");
        }
    }
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_feature_with_a_failed_status_is_an_error_result() {
    let backend = seeded();
    let client = connect("failed", Mode::Full, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let args = json!({"document": "doc-1", "sketch": "sketch-1", "angle_deg": 90});
    let fine = ok(&client, "se_revolve", args.clone()).await;
    assert!(fine.contains("status OK"), "{fine}");
    assert!(fine.contains("(1.196093 in^3)"), "{fine}");
    assert!(fine.contains("Body shells: 1 (one connected solid)."), "{fine}");
    backend.0.lock().unwrap().status = Some(FeatureStatus::Failed);
    let failed = err(&client, "se_revolve", args).await;
    assert!(failed.contains("status failed"), "{failed}");
    assert!(failed.contains("Models.AddFiniteRevolvedProtrusion"), "{failed}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_view_returns_a_text_block_and_a_decodable_png() {
    let backend = seeded();
    let client = connect("view", Mode::Full, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let result = call(&client, "se_view", json!({"document": "doc-1", "view": "top"})).await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    assert_eq!(result.content.len(), 2);
    let words = result.content[0].as_text().unwrap().text.clone();
    assert!(words.starts_with("doc-1 from the top view, fitted to the window: a 1280 x 960 PNG"));
    assert!(words.contains("the model did not"), "{words}");
    let image = result.content[1].as_image().unwrap();
    assert_eq!(image.mime_type, "image/png");
    let png = STANDARD.decode(&image.data).unwrap();
    assert!(png.starts_with(&PNG_SIGNATURE));
    assert_eq!(png, picture());
    ok(&client, "se_view", json!({"document": "doc-2"})).await;
    {
        let s = backend.0.lock().unwrap();
        assert_eq!(s.calls, ["view", "view"]);
        assert_eq!(
            s.views,
            [
                ViewSpec { document: DocId(1), view: NamedView::Top },
                ViewSpec { document: DocId(2), view: NamedView::Iso },
            ]
        );
    }
    let bad = err(&client, "se_view", json!({"document": "doc-1", "view": "back"})).await;
    assert!(bad.contains("unknown variant `back`"), "{bad}");
    client.cancel().await.unwrap();
}
