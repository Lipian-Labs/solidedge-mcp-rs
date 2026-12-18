// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_drawing` end to end through rmcp's client, against a stand-in [`Backend`] with a seeded
//! registry that records every drawing asked for and answers with a scripted draft, so no
//! Solid Edge is needed. Checks: the tool exists only in `full` mode, dry runs and refused
//! arguments (an existing PDF file among them) send nothing, the arguments arrive checked, the
//! answer is a text and a PNG image block, and an error after the draft was added says so.
//! Every name is invented; expected text is written by hand.

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::backend::drawing::DRAFT_LEFT_OPEN;
use solidedge_mcp::backend::view::PNG_SIGNATURE;
use solidedge_mcp::backend::{
    AppStatus, Backend, BackendError, Background, Bom, BomOptions, CutDone, CutExtrudeSpec,
    CutRevolveSpec, DialogInfo, DimensionsDone, DocId, DocumentInfo, DocumentList, DocumentRead,
    DocumentRef, DrawingDone, DrawingSpec, ExtrudeSpec, FeatureDone, FeatureList, ListOptions,
    NewPart, OccurrenceOptions, OccurrenceTree, Page, Placement, PropertySetList, Registered,
    RevolveSpec, Selection, SetLookup, SheetSize, SketchDone, SketchSpec, VariableQuery,
    VariableSetDone, VariableSetSpec, VariableTable, ViewDone, ViewImage, ViewKind, ViewSpec,
};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

/// The scratch folder guard of the library's unit tests, included here because an integration
/// test cannot see the library's test-only items.
#[path = "../src/scratch.rs"]
mod scratch;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::scratch::Scratch;
    use super::*;

    /// What the stand-in holds and saw.
    #[derive(Debug, Default)]
    pub(crate) struct Script {
        pub(crate) registry: Registered,
        /// Every drawing asked for, in order.
        pub(crate) drawings: Vec<DrawingSpec>,
        /// Fail every drawing after its draft was "added".
        pub(crate) fails: bool,
    }

    /// A [`Backend`] that only draws, in memory.
    #[derive(Debug, Default)]
    pub(crate) struct StandIn(pub(crate) Mutex<Script>);

    fn unsupported<T>(what: &str) -> Result<T, BackendError> {
        Err(BackendError::Unsupported { what: format!("{what} in this stand-in") })
    }

    /// The picture the stand-in returns.
    pub(crate) fn picture() -> Vec<u8> {
        let mut png = PNG_SIGNATURE.to_vec();
        png.extend_from_slice(b"an invented sheet, not a real one");
        png
    }

    fn view(kind: ViewKind, (x, y): (f64, f64), scale: f64) -> ViewDone {
        ViewDone { kind, x, y, scale, has_geometry: true }
    }

    /// The draft every drawing answers: ANSI B at 1:1, the isometric view at 1:2.
    fn drawn(spec: &DrawingSpec) -> DrawingDone {
        let placement = Placement {
            scale: 1.0,
            fits: true,
            best: Some(1.0),
            iso_scale: 0.5,
            iso_fits: true,
            front: (0.12, 0.12),
            top: (0.12, 0.2),
            right: (0.24, 0.12),
            iso: (0.3, 0.21),
        };
        DrawingDone {
            name: Some("Draft1".to_owned()),
            sheet_size: Some(spec.sheet.nominal()),
            background: Background::Set(spec.sheet.background()),
            placement,
            views: vec![
                view(ViewKind::Front, placement.front, 1.0),
                view(ViewKind::Top, placement.top, 1.0),
                view(ViewKind::Right, placement.right, 1.0),
                view(ViewKind::Iso, placement.iso, 0.5),
            ],
            dimensions: spec
                .dimensions
                .then_some(DimensionsDone { added: Some(9), refused: Vec::new() }),
            pdf: spec.pdf.clone(),
            image: ViewImage { png: picture(), width: 2560, height: 944 },
        }
    }

    impl Backend for StandIn {
        fn drives(
            &self,
            _: &DocumentRef,
            _: &solidedge_mcp::backend::drives::DrivesOptions,
        ) -> Result<solidedge_mcp::backend::drives::DrivesRead, BackendError> {
            Err(BackendError::Unsupported { what: "se_drives in this stand-in".into() })
        }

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

        fn view(&self, _: &ViewSpec) -> Result<ViewImage, BackendError> {
            unsupported("pictures")
        }

        fn drawing(&self, spec: &DrawingSpec) -> Result<DrawingDone, BackendError> {
            let mut s = self.0.lock().unwrap();
            s.drawings.push(spec.clone());
            if s.fails {
                return Err(BackendError::Failed {
                    cause: format!("DrawingView.SetOrigin failed: refused ({DRAFT_LEFT_OPEN})"),
                });
            }
            Ok(drawn(spec))
        }
    }

    /// A stand-in whose registry holds doc-1 and doc-2.
    pub(crate) fn seeded() -> Arc<StandIn> {
        let registry = Registered { documents: vec![DocId(1), DocId(2)], ..Registered::default() };
        Arc::new(StandIn(Mutex::new(Script { registry, ..Script::default() })))
    }

    /// The drawings the stand-in saw.
    pub(crate) fn drawings(backend: &StandIn) -> Vec<DrawingSpec> {
        backend.0.lock().unwrap().drawings.clone()
    }

    /// A fresh scratch folder (created) and its path; the guard removes it when dropped.
    pub(crate) fn scratch(name: &str) -> (Scratch, PathBuf) {
        let scratch = Scratch::new(&format!("drawing-{name}"));
        let dir = scratch.path().to_path_buf();
        (scratch, dir)
    }

    pub(crate) async fn connect(
        mode: Mode,
        backend: Arc<StandIn>,
    ) -> RunningService<RoleClient, ()> {
        let (client_io, server_io) = tokio::io::duplex(1 << 20);
        // No index is needed: the drawing tool never opens it.
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("mcp-drawing");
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
            .call_tool(CallToolRequestParams::new("se_drawing".to_owned()).with_arguments(args))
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

    /// The text of the result, checked to be an error result or not.
    pub(crate) async fn answer(
        client: &RunningService<RoleClient, ()>,
        args: Value,
        is_error: bool,
    ) -> String {
        let result = call(client, args.clone()).await;
        assert_eq!(result.is_error == Some(true), is_error, "{args}: {}", text(&result));
        text(&result)
    }
}

use support::*;

#[tokio::test]
async fn the_drawing_tool_is_listed_only_in_full_mode_and_not_idempotent() {
    for mode in [Mode::ReadOnly, Mode::Engineer, Mode::Full] {
        let client = connect(mode, seeded()).await;
        let tools = client.list_all_tools().await.unwrap();
        let tool = tools.iter().find(|t| t.name == "se_drawing");
        assert_eq!(tool.is_some(), mode == Mode::Full, "{mode:?}");
        if let Some(tool) = tool {
            let a = tool.annotations.as_ref().unwrap();
            assert_eq!(
                (a.read_only_hint, a.destructive_hint, a.idempotent_hint),
                (Some(false), Some(false), Some(false))
            );
            let description = tool.description.as_deref().unwrap_or_default();
            assert!(description.contains("never overwritten"), "{description}");
        }
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn a_dry_run_sends_nothing() {
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let args = json!({"document": "doc-2", "sheet": "A3", "scale": 0.2, "dry_run": true});
    let text = answer(&client, args, false).await;
    assert!(
        text.starts_with(
            "Dry run: a new draft of doc-2 would be added on an ISO A3 sheet at scale 1:5"
        ),
        "{text}"
    );
    assert!(text.contains("Nothing was sent to Solid Edge"), "{text}");
    assert!(drawings(&backend).is_empty());
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn bad_arguments_and_an_existing_pdf_are_refused_with_nothing_sent() {
    let (_scratch, dir) = scratch("refused");
    let old = dir.join("old.pdf");
    fs::write(&old, b"kept").unwrap();
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    for (args, expected) in [
        (json!({"document": "doc-9"}), "No document doc-9 was created in this session"),
        (json!({"document": "doc-1", "sheet": "A0"}), "unknown variant `A0`"),
        (json!({"document": "doc-1", "scale": -2}), "give paper over model"),
        (json!({"document": "doc-1", "pdf": "part.pdf"}), "absolute path on a drive"),
        (json!({"document": "doc-1", "pdf": old.to_str().unwrap()}), "exists already"),
        (
            json!({"document": "doc-1", "pdf": dir.join("part.txt").to_str().unwrap()}),
            "ending in .pdf",
        ),
    ] {
        let text = answer(&client, args, true).await;
        assert!(text.contains(expected), "{expected}: {text}");
    }
    assert!(drawings(&backend).is_empty());
    assert_eq!(fs::read(&old).unwrap(), b"kept");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_drawing_returns_a_text_block_and_a_decodable_png() {
    let (_scratch, dir) = scratch("drawn");
    let backend = seeded();
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let pdf = dir.join("block.pdf");
    let args = json!({"document": "doc-1", "sheet": "b", "dimensions": false,
                      "pdf": pdf.to_str().unwrap()});
    let result = call(&client, args).await;
    assert_ne!(result.is_error, Some(true), "{}", text(&result));
    assert_eq!(result.content.len(), 2);
    let words = result.content[0].as_text().unwrap().text.clone();
    for expected in [
        "Added a new draft document \"Draft1\" with the views of doc-1.",
        "Sheet: ANSI B, 0.4318 x 0.2794 m (17.00 x 11.00 in).",
        "Border and title block: background sheet \"B-Sheet\".",
        "Scale: 1:1, the largest standard scale at which the views fit.",
        "- right view at (0.2400, 0.1200), scale 1:1, has geometry",
        "- isometric view at (0.3000, 0.2100), scale 1:2, has geometry",
        "Dimensions: not asked for.",
        "PDF: written to",
        "The draft is open in Solid Edge and unsaved; this server never saves or closes it.",
    ] {
        assert!(words.contains(expected), "{expected}: {words}");
    }
    let image = result.content[1].as_image().unwrap();
    assert_eq!(image.mime_type, "image/png");
    assert_eq!(STANDARD.decode(&image.data).unwrap(), picture());
    let seen = drawings(&backend);
    assert_eq!(seen.len(), 1);
    let spec = &seen[0];
    assert_eq!((spec.document, spec.sheet, spec.scale), (DocId(1), SheetSize::AnsiB, None));
    assert_eq!((spec.dimensions, spec.pdf.as_ref()), (false, Some(&pdf)));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn an_error_after_the_draft_was_added_says_it_is_still_open() {
    let backend = seeded();
    backend.0.lock().unwrap().fails = true;
    let client = connect(Mode::Full, Arc::clone(&backend)).await;
    let text = answer(&client, json!({"document": "doc-1"}), true).await;
    assert!(text.contains("DrawingView.SetOrigin failed"), "{text}");
    assert!(text.contains("a new draft document was added before this and is still open"));
    assert_eq!(drawings(&backend).len(), 1);
    client.cancel().await.unwrap();
}
