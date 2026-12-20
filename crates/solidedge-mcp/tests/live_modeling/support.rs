// SPDX-License-Identifier: MIT OR Apache-2.0
//! The stand-in backend and the client helpers of `live_modeling.rs`.

use super::*;

/// What the stand-in holds and saw.
#[derive(Debug, Default)]
pub(crate) struct Script {
    /// The documents and sketches "created" so far.
    pub(crate) registry: Registered,
    /// Every changing call, in order: `part_new`, `plane`, `sketch`, `extrude`, `revolve`,
    /// `view`.
    pub(crate) calls: Vec<&'static str>,
    /// The reference planes "made" so far.
    pub(crate) made_planes: Vec<solidedge_mcp::backend::MadePlane>,
    pub(crate) planes: Vec<solidedge_mcp::backend::PlaneSpec>,
    /// The status and `Global` every new plane reads back; `None` is a good plane.
    pub(crate) plane_reads: Option<(Option<i64>, Option<bool>)>,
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
    /// What `extrude` answers instead of a feature, and `plane` instead of a plane, after
    /// recording the call.
    pub(crate) fail: Option<BackendError>,
}

/// The `Status` number a good plane reads back: the number of an OK feature.
pub(crate) const PLANE_STATUS_OK: i64 = 1_216_476_310;
/// The normal every angled plane reads back.
pub(crate) const ANGLED_NORMAL: [f64; 3] = [0.5, 0.0, 0.866];
/// The frame every sketch on a made plane reads back: origin (metres), x and y directions.
pub(crate) const MADE_PLANE_FRAME: solidedge_mcp::backend::SketchFrame =
    solidedge_mcp::backend::SketchFrame {
        origin: [0.0, 0.0, 0.0],
        x: [0.0, -1.0, 0.0],
        y: [0.866, 0.0, -0.5],
    };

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
            extent_type: None,
            volume: Some(1.196_093 * M3_PER_CUBIC_INCH),
            volume_accuracy: solidedge_mcp::backend::modeling::VolumeAccuracy::Accurate,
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

    fn selection(&self, _: &DocumentRef, _: Page) -> Result<DocumentRead<Selection>, BackendError> {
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

    fn made_planes(&self) -> Vec<solidedge_mcp::backend::MadePlane> {
        self.0.lock().unwrap().made_planes.clone()
    }

    fn plane(
        &self,
        spec: &solidedge_mcp::backend::PlaneSpec,
    ) -> Result<solidedge_mcp::backend::PlaneDone, BackendError> {
        let mut s = self.0.lock().unwrap();
        s.calls.push("plane");
        s.planes.push(spec.clone());
        assert!(s.registry.has_document(spec.document), "the server checked the id");
        if let Some(error) = s.fail.clone() {
            return Err(error);
        }
        let next = u32::try_from(s.made_planes.len().checked_add(1).unwrap()).unwrap();
        // The three base planes come first, so the first made plane is the fourth.
        let count = i64::from(next).checked_add(3).unwrap();
        let (status, global) = s.plane_reads.unwrap_or((Some(PLANE_STATUS_OK), Some(true)));
        let mut done = solidedge_mcp::backend::PlaneDone {
            id: None,
            made_name: Some(format!("RefPlane_{count}")),
            name: Some(format!("RefPlane_{count}")),
            name_refused: None,
            status,
            global,
            count_before: count.checked_sub(1),
            count_after: Some(count),
            removal: None,
            normal: spec.is_angled().then_some(ANGLED_NORMAL),
        };
        if !done.reads_good() {
            done.removal = Some(Ok(()));
            return Ok(done);
        }
        let id = solidedge_mcp::backend::PlaneId(next);
        let (document, base) = (spec.document, spec.base);
        s.made_planes.push(solidedge_mcp::backend::MadePlane { id, document, base });
        done.id = Some(id);
        if let Some(name) = &spec.name {
            done.name = Some(name.clone());
        }
        Ok(done)
    }

    fn sketch(&self, spec: &SketchSpec) -> Result<SketchDone, BackendError> {
        let mut s = self.0.lock().unwrap();
        s.calls.push("sketch");
        s.sketches.push(spec.clone());
        assert!(s.registry.has_document(spec.document), "the server checked the id");
        let next = s.registry.sketches.len().checked_add(1).unwrap();
        let id = SketchId(u32::try_from(next).unwrap());
        s.registry.sketches.push((id, spec.document, spec.axis.is_some()));
        // A sketch on an angled plane is located against construction lines.
        let construction_axes = spec.plane.is_none();
        Ok(SketchDone {
            id: Some(id),
            plane_name: Some("Front (xz)".to_owned()),
            elements: spec.elements.len(),
            constraints: ConstraintReport { construction_axes, ..s.report.clone() },
            axis: spec.axis.is_some(),
            validation: spec.validation(),
            status: 0,
            leftover: None,
            frame: spec.on.map(|_| MADE_PLANE_FRAME),
        })
    }

    fn extrude(&self, spec: &ExtrudeSpec) -> Result<FeatureDone, BackendError> {
        {
            let mut s = self.0.lock().unwrap();
            s.calls.push("extrude");
            s.extrudes.push(*spec);
            if let Some(error) = s.fail.clone() {
                return Err(error);
            }
        }
        // The extent type is read back only from a through-all, through-next or from/to
        // feature.
        let (method, extent_type) = match spec.extent {
            solidedge_mcp::backend::Extent::Finite(_) => {
                ("Models.AddFiniteExtrudedProtrusion", None)
            }
            solidedge_mcp::backend::Extent::ThroughAll => {
                ("ExtrudedProtrusions.AddThroughAll", Some(16))
            }
            solidedge_mcp::backend::Extent::ThroughNext => {
                ("ExtrudedProtrusions.AddThroughNext", Some(14))
            }
            solidedge_mcp::backend::Extent::FromTo { .. } => {
                ("ExtrudedProtrusions.AddFromTo", Some(15))
            }
        };
        Ok(FeatureDone { extent_type, ..self.feature(method, "Extrude 1") })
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

/// A stand-in whose registry already holds doc-1 and doc-2, sketch-1 (doc-1, with an axis)
/// and sketch-2 (doc-1, without).
pub(crate) fn seeded() -> Arc<StandIn> {
    let registry = Registered {
        documents: vec![DocId(1), DocId(2)],
        opened: Vec::new(),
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

pub(crate) async fn ok(client: &RunningService<RoleClient, ()>, tool: &str, args: Value) -> String {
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
