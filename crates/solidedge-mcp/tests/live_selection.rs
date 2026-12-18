// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_selection` and `se_features` end to end through rmcp's client, against a stand-in
//! [`Backend`] that holds invented documents with a selection and a feature list and answers
//! like the COM backend (a window by position, one row per position, unreadable entries
//! keeping their place, part and sheet metal only for features), so no Solid Edge is needed.
//! Every name is invented; the type numbers are the type libraries'; expected text is written
//! by hand.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::backend::{
    ActiveDocument, AppStatus, Backend, BackendError, Bom, BomOptions, DialogInfo, DocumentHeader,
    DocumentInfo, DocumentKind, DocumentList, DocumentRead, DocumentRef, FeatureInfo, FeatureList,
    FeatureStatus, ListOptions, ModelingMode, OccurrenceOptions, OccurrenceTree, Page,
    PropertySetList, SelectedItem, Selection, SetLookup, Text, VariableQuery, VariableTable,
    reads_features, reads_selection,
};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

const EXTRUDED_PROTRUSION: i64 = 462_094_706;
const EXTRUDED_CUTOUT: i64 = 462_094_714;
const HOLE: i64 = 462_094_722;
const REFERENCE_PLANE: i64 = 732_824_896;
const SKETCH: i64 = 1_689_979_564;
const PART_OCCURRENCE: i64 = -1_879_909_117;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// An open document: what se_documents shows, its selection (type number, name) and its
    /// feature list.
    #[derive(Debug, Clone)]
    pub(crate) struct Doc {
        pub(crate) info: DocumentInfo,
        pub(crate) selected: Vec<(Option<i64>, Option<String>)>,
        pub(crate) features: Vec<FeatureInfo>,
    }

    pub(crate) fn doc(name: &str, kind: DocumentKind, path: &str) -> Doc {
        Doc {
            info: DocumentInfo {
                name: Some(name.to_owned()),
                kind: Some(kind),
                modified: Some(false),
                read_only: Some(false),
                active: Some(false),
                full_path: Some(path.to_owned()),
            },
            selected: Vec::new(),
            features: Vec::new(),
        }
    }

    pub(crate) fn feature(name: &str, type_number: i64) -> FeatureInfo {
        FeatureInfo {
            position: 0,
            read: true,
            name: Some(Text::new(name)),
            type_number: Some(type_number),
            status: Some(FeatureStatus::Ok),
            suppressed: Some(false),
            mode: Some(ModelingMode::Ordered),
        }
    }

    /// A sketch or plane: no status, suppression or mode answered.
    pub(crate) fn plain(name: &str, type_number: i64) -> FeatureInfo {
        FeatureInfo { status: None, suppressed: None, mode: None, ..feature(name, type_number) }
    }

    /// What the stand-in answers.
    #[derive(Debug, Default)]
    pub(crate) struct Script {
        pub(crate) docs: Vec<Doc>,
        pub(crate) active: Option<usize>,
        /// Returned by every call while set.
        pub(crate) fail: Option<BackendError>,
        /// Returned once each, before anything else.
        pub(crate) fail_once: VecDeque<BackendError>,
        pub(crate) dialog: Option<DialogInfo>,
        /// The document and page of each selection and features call.
        pub(crate) asked_selection: Vec<(DocumentRef, Page)>,
        pub(crate) asked_features: Vec<(DocumentRef, Page)>,
        /// 0-based positions Solid Edge does not return (as `Item` refused), in either list.
        pub(crate) unreadable: Vec<usize>,
    }

    /// A [`Backend`] over invented documents.
    #[derive(Debug, Default)]
    pub(crate) struct StandIn(pub(crate) Mutex<Script>);

    /// The window `page` of a list of `total`, as the COM readers take it.
    fn window(page: Page, total: usize) -> std::ops::Range<usize> {
        let start = page.offset.min(total);
        start..start.checked_add(page.limit).unwrap().min(total)
    }

    impl StandIn {
        fn enter(&self) -> Option<BackendError> {
            let mut s = self.0.lock().unwrap();
            s.fail_once.pop_front().or_else(|| s.fail.clone())
        }

        /// The document `document` names, or what to answer instead.
        fn pick<T>(
            &self,
            document: &DocumentRef,
            reads: fn(Option<DocumentKind>) -> bool,
        ) -> Result<Result<(DocumentHeader, Doc), DocumentRead<T>>, BackendError> {
            let s = self.0.lock().unwrap();
            let doc = match document {
                DocumentRef::Active => match s.active {
                    Some(i) => s.docs[i].clone(),
                    None => return Ok(Err(DocumentRead::NoActiveDocument)),
                },
                DocumentRef::At { index, full_path, .. } => {
                    let doc = s.docs.get(*index).cloned().ok_or(BackendError::NotFound {
                        what: "the document listed at position 9".into(),
                    })?;
                    assert_eq!(&doc.info.full_path, full_path, "the listed document is asked for");
                    doc
                }
            };
            let header = DocumentHeader { name: doc.info.name.clone(), kind: doc.info.kind };
            if reads(header.kind) {
                Ok(Ok((header, doc)))
            } else {
                Ok(Err(DocumentRead::WrongKind { document: header }))
            }
        }
    }

    impl Backend for StandIn {
        fn status(&self) -> Result<AppStatus, BackendError> {
            Ok(AppStatus {
                name: Some("Solid Edge".to_owned()),
                version: Some("1.2.3".to_owned()),
                visible: Some(true),
                document_count: Some(self.0.lock().unwrap().docs.len()),
                active: ActiveDocument::Unknown,
                dialog: DialogInfo::None,
            })
        }

        fn documents(&self, options: ListOptions) -> Result<DocumentList, BackendError> {
            if let Some(e) = self.enter() {
                return Err(e);
            }
            let s = self.0.lock().unwrap();
            let items = s
                .docs
                .iter()
                .skip(options.offset)
                .take(options.limit)
                .map(|d| {
                    let mut i = d.info.clone();
                    if !options.with_paths {
                        i.full_path = None;
                    }
                    i
                })
                .collect();
            Ok(DocumentList { total: s.docs.len(), offset: options.offset, items, unreadable: 0 })
        }

        fn active_document(&self) -> Result<Option<DocumentInfo>, BackendError> {
            let s = self.0.lock().unwrap();
            Ok(s.active.map(|i| s.docs[i].info.clone()))
        }

        fn dialog(&self) -> DialogInfo {
            self.0.lock().unwrap().dialog.clone().unwrap_or(DialogInfo::None)
        }

        fn call_timeout(&self) -> Duration {
            Duration::from_secs(10)
        }

        fn property_sets(
            &self,
            _: &DocumentRef,
            _: Page,
        ) -> Result<DocumentRead<PropertySetList>, BackendError> {
            Err(BackendError::Unsupported { what: "property sets in this stand-in".into() })
        }

        fn properties(
            &self,
            _: &DocumentRef,
            _: &str,
            _: Page,
        ) -> Result<DocumentRead<SetLookup>, BackendError> {
            Err(BackendError::Unsupported { what: "properties in this stand-in".into() })
        }

        fn variables(
            &self,
            _: &DocumentRef,
            _: &VariableQuery,
        ) -> Result<DocumentRead<VariableTable>, BackendError> {
            Err(BackendError::Unsupported { what: "variables in this stand-in".into() })
        }

        fn occurrences(
            &self,
            _: &DocumentRef,
            _: &OccurrenceOptions,
        ) -> Result<DocumentRead<OccurrenceTree>, BackendError> {
            Err(BackendError::Unsupported { what: "occurrences in this stand-in".into() })
        }

        fn bom(&self, _: &DocumentRef, _: &BomOptions) -> Result<DocumentRead<Bom>, BackendError> {
            Err(BackendError::Unsupported { what: "a bill of materials in this stand-in".into() })
        }

        fn selection(
            &self,
            document: &DocumentRef,
            page: Page,
        ) -> Result<DocumentRead<Selection>, BackendError> {
            if let Some(e) = self.enter() {
                return Err(e);
            }
            self.0.lock().unwrap().asked_selection.push((document.clone(), page));
            let (header, doc) = match self.pick(document, reads_selection)? {
                Ok(picked) => picked,
                Err(answer) => return Ok(answer),
            };
            let unreadable = self.0.lock().unwrap().unreadable.clone();
            let total = doc.selected.len();
            let mut data = Selection { total, offset: page.offset, ..Selection::default() };
            for position in window(page, total) {
                if unreadable.contains(&position) {
                    data.unreadable = data.unreadable.checked_add(1).unwrap();
                    data.items.push(SelectedItem { position, ..SelectedItem::default() });
                    continue;
                }
                let (type_number, name) = doc.selected[position].clone();
                let name = name.as_deref().map(Text::new);
                data.items.push(SelectedItem { position, read: true, type_number, name });
            }
            Ok(DocumentRead::Read { document: header, data })
        }

        fn features(
            &self,
            document: &DocumentRef,
            page: Page,
        ) -> Result<DocumentRead<FeatureList>, BackendError> {
            if let Some(e) = self.enter() {
                return Err(e);
            }
            self.0.lock().unwrap().asked_features.push((document.clone(), page));
            let (header, doc) = match self.pick(document, reads_features)? {
                Ok(picked) => picked,
                Err(answer) => return Ok(answer),
            };
            let unreadable = self.0.lock().unwrap().unreadable.clone();
            let total = doc.features.len();
            let mut data = FeatureList { total, offset: page.offset, ..FeatureList::default() };
            for position in window(page, total) {
                if unreadable.contains(&position) {
                    data.unreadable = data.unreadable.checked_add(1).unwrap();
                    data.items.push(FeatureInfo { position, ..FeatureInfo::default() });
                    continue;
                }
                data.items.push(FeatureInfo { position, ..doc.features[position].clone() });
            }
            Ok(DocumentRead::Read { document: header, data })
        }

        // The modeling tools are tested end to end in `live_modeling.rs`.
        fn modeling_registry(&self) -> solidedge_mcp::backend::Registered {
            solidedge_mcp::backend::Registered::default()
        }

        fn variable_set(
            &self,
            _: &solidedge_mcp::backend::VariableSetSpec,
        ) -> Result<solidedge_mcp::backend::VariableSetDone, BackendError> {
            Err(BackendError::Unsupported { what: "modeling in this stand-in".into() })
        }

        fn part_new(&self) -> Result<solidedge_mcp::backend::NewPart, BackendError> {
            Err(BackendError::Unsupported { what: "modeling in this stand-in".into() })
        }

        fn sketch(
            &self,
            _: &solidedge_mcp::backend::SketchSpec,
        ) -> Result<solidedge_mcp::backend::SketchDone, BackendError> {
            Err(BackendError::Unsupported { what: "modeling in this stand-in".into() })
        }

        fn extrude(
            &self,
            _: &solidedge_mcp::backend::ExtrudeSpec,
        ) -> Result<solidedge_mcp::backend::FeatureDone, BackendError> {
            Err(BackendError::Unsupported { what: "modeling in this stand-in".into() })
        }

        fn revolve(
            &self,
            _: &solidedge_mcp::backend::RevolveSpec,
        ) -> Result<solidedge_mcp::backend::FeatureDone, BackendError> {
            Err(BackendError::Unsupported { what: "modeling in this stand-in".into() })
        }

        fn cut_extrude(
            &self,
            _: &solidedge_mcp::backend::CutExtrudeSpec,
        ) -> Result<solidedge_mcp::backend::CutDone, BackendError> {
            Err(BackendError::Unsupported { what: "modeling in this stand-in".into() })
        }

        fn cut_revolve(
            &self,
            _: &solidedge_mcp::backend::CutRevolveSpec,
        ) -> Result<solidedge_mcp::backend::CutDone, BackendError> {
            Err(BackendError::Unsupported { what: "modeling in this stand-in".into() })
        }

        fn view(
            &self,
            _: &solidedge_mcp::backend::ViewSpec,
        ) -> Result<solidedge_mcp::backend::ViewImage, BackendError> {
            Err(BackendError::Unsupported { what: "modeling in this stand-in".into() })
        }

        fn drawing(
            &self,
            _: &solidedge_mcp::backend::DrawingSpec,
        ) -> Result<solidedge_mcp::backend::DrawingDone, BackendError> {
            Err(BackendError::Unsupported { what: "modeling in this stand-in".into() })
        }

        fn drives(
            &self,
            _: &DocumentRef,
            _: &solidedge_mcp::backend::drives::DrivesOptions,
        ) -> Result<solidedge_mcp::backend::drives::DrivesRead, BackendError> {
            Err(BackendError::Unsupported { what: "se_drives in this stand-in".into() })
        }
    }

    /// Widget.par (active): three objects selected and six features. Frame.asm: one
    /// occurrence selected. Plate.psm: two features. Plan.dft. Sync.par (synchronous).
    pub(crate) fn solid_edge() -> Arc<StandIn> {
        let mut widget = doc("Widget.par", DocumentKind::Part, "C:\\Work\\Widget.par");
        widget.info.active = Some(true);
        widget.selected = vec![
            (Some(7), None),
            (Some(REFERENCE_PLANE), Some("Front".to_owned())),
            (Some(EXTRUDED_PROTRUSION), Some("Extrude 1".to_owned())),
        ];
        widget.features = vec![
            plain("Base", REFERENCE_PLANE),
            plain("Sketch 1", SKETCH),
            feature("Extrude 1", EXTRUDED_PROTRUSION),
            FeatureInfo { suppressed: Some(true), ..feature("Cut 1", EXTRUDED_CUTOUT) },
            FeatureInfo { status: Some(FeatureStatus::Failed), ..feature("Hole 1", HOLE) },
            FeatureInfo { mode: Some(ModelingMode::Synchronous), ..feature("Hole 2", HOLE) },
        ];
        let mut frame = doc("Frame.asm", DocumentKind::Assembly, "C:\\Work\\Frame.asm");
        frame.selected = vec![(Some(PART_OCCURRENCE), Some("Bolt.par:1".to_owned()))];
        let mut plate = doc("Plate.psm", DocumentKind::SheetMetal, "C:\\Work\\Plate.psm");
        plate.features =
            vec![feature("Tab 1", -1_470_838_992), feature("Flange 1", -1_752_010_637)];
        let docs = vec![
            widget,
            frame,
            plate,
            doc("Plan.dft", DocumentKind::Draft, "C:\\Work\\Plan.dft"),
            doc("Sync.par", DocumentKind::SynchronousPart, "C:\\Work\\Sync.par"),
        ];
        Arc::new(StandIn(Mutex::new(Script { docs, active: Some(0), ..Script::default() })))
    }

    pub(crate) fn scratch(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("mcp-sel-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    pub(crate) async fn connect(
        name: &str,
        mode: Mode,
        backend: Arc<dyn Backend>,
    ) -> RunningService<RoleClient, ()> {
        let (client_io, server_io) = tokio::io::duplex(1 << 20);
        let options = ServerOptions {
            index: scratch(name).join("none.db"),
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
}

use support::*;

#[tokio::test]
async fn both_tools_are_listed_in_every_mode_read_only_with_their_limits() {
    for (mode, count) in [(Mode::ReadOnly, 21), (Mode::Engineer, 26), (Mode::Full, 39)] {
        let client = connect("list", mode, solid_edge()).await;
        let tools = client.list_all_tools().await.unwrap();
        assert_eq!(tools.len(), count, "{mode:?}");
        for (name, max) in [("se_selection", 500), ("se_features", 1000)] {
            let tool = tools.iter().find(|t| t.name == name).unwrap();
            let a = tool.annotations.as_ref().unwrap();
            assert_eq!(
                (a.read_only_hint, a.destructive_hint, a.idempotent_hint, a.open_world_hint),
                (Some(true), Some(false), Some(true), Some(false)),
                "{name}"
            );
            assert!(a.title.is_some());
            let schema = Value::Object((*tool.input_schema).clone());
            assert_eq!(schema["properties"]["limit"]["maximum"], json!(max), "{name}");
            assert_eq!(schema["properties"]["document"]["maxLength"], json!(2048), "{name}");
        }
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn the_selection_of_the_active_document_and_of_one_by_name() {
    let backend = solid_edge();
    let client = connect("sel", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    assert_eq!(
        ok(&client, "se_selection", json!({})).await,
        "Selection in \"Widget.par\" (part): 3 objects selected\n\
         - 1 (unnamed): object type 7\n\
         - 2 \"Front\": reference plane\n\
         - 3 \"Extrude 1\": extruded protrusion\n\
         \"object type N\" is a type number this server has no word for; se_api_enum with \
         `value` set to it names the constant.\n"
    );
    assert_eq!(
        ok(&client, "se_selection", json!({"document": "c:/work/FRAME.ASM"})).await,
        "Selection in \"Frame.asm\" (assembly): 1 object selected\n\
         - 1 \"Bolt.par:1\": part occurrence\n"
    );
    assert_eq!(
        ok(&client, "se_selection", json!({"document": "Plan.dft"})).await,
        "Nothing is selected in \"Plan.dft\" (draft).\n"
    );
    let asked = backend.0.lock().unwrap().asked_selection.clone();
    assert_eq!(asked[0], (DocumentRef::Active, Page { offset: 0, limit: 100 }));
    assert_eq!(
        asked[1].0,
        DocumentRef::At {
            index: 1,
            name: Some("Frame.asm".to_owned()),
            full_path: Some("C:\\Work\\Frame.asm".to_owned()),
        }
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_feature_list_of_a_part_and_of_sheet_metal() {
    let backend = solid_edge();
    let client = connect("feat", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    assert_eq!(
        ok(&client, "se_features", json!({})).await,
        "Features of \"Widget.par\" (part): 6 in tree order\n\
         - 1 \"Base\": reference plane\n\
         - 2 \"Sketch 1\": sketch\n\
         - 3 \"Extrude 1\": extruded protrusion\n\
         - 4 \"Cut 1\": extruded cutout, suppressed\n\
         - 5 \"Hole 1\": hole, failed\n\
         - 6 \"Hole 2\": hole, synchronous\n\
         2 entries shown did not answer a status (failed, warning, rolled back and suppressed are \
         shown only when answered).\n"
    );
    assert_eq!(
        ok(&client, "se_features", json!({"document": "plate.PSM"})).await,
        "Features of \"Plate.psm\" (sheet metal): 2 in tree order\n\
         - 1 \"Tab 1\": tab\n\
         - 2 \"Flange 1\": flange\n"
    );
    let text = ok(&client, "se_features", json!({"limit": 2, "offset": 3})).await;
    assert_eq!(
        text,
        "Features of \"Widget.par\" (part): 6 in tree order; features 4 to 5 (offset 3)\n\
         - 4 \"Cut 1\": extruded cutout, suppressed\n\
         - 5 \"Hole 1\": hole, failed\n\
         More: features 6 to 6 are not shown; call again with offset=5.\n"
    );
    let asked = backend.0.lock().unwrap().asked_features.clone();
    assert_eq!(
        asked.iter().map(|a| a.1).collect::<Vec<_>>(),
        [
            Page { offset: 0, limit: 200 },
            Page { offset: 0, limit: 200 },
            Page { offset: 3, limit: 2 }
        ]
    );
    // The maximum limit is 1000.
    let _ = ok(&client, "se_features", json!({"limit": 5000})).await;
    assert_eq!(backend.0.lock().unwrap().asked_features.last().unwrap().1.limit, 1000);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_long_feature_list_pages_through_every_position_exactly_once() {
    let backend = solid_edge();
    {
        let mut s = backend.0.lock().unwrap();
        s.docs[0].features =
            (1..=700).map(|i| feature(&format!("Extrude {i}"), EXTRUDED_PROTRUSION)).collect();
        // Positions 250 to 252 (rows 251 to 253) are not returned; with pages of 250 the
        // second page starts on them.
        s.unreadable = vec![250, 251, 252];
    }
    let client = connect("pages", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let mut seen = Vec::new();
    let mut offset = 0usize;
    let mut pages = 0;
    loop {
        let text = ok(&client, "se_features", json!({"limit": 250, "offset": offset})).await;
        pages += 1;
        seen.extend(
            text.lines()
                .filter(|l| l.starts_with("- "))
                .map(|l| l.split(' ').nth(1).unwrap().parse::<usize>().unwrap()),
        );
        if pages == 2 {
            assert!(
                text.contains("3 features shown could not be read; each keeps its place.\n"),
                "{text}"
            );
            assert!(text.contains("- 251 (Solid Edge did not return this feature)\n"), "{text}");
        }
        let Some(at) = text.find("call again with offset=") else { break };
        let rest = &text[at + 23..];
        offset = rest[..rest.find('.').unwrap()].parse().unwrap();
    }
    assert_eq!(pages, 3);
    assert_eq!(seen, (1..=700).collect::<Vec<_>>(), "none repeated, none skipped");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn an_all_unreadable_selection_window_still_goes_on() {
    let backend = solid_edge();
    backend.0.lock().unwrap().unreadable = vec![0, 1];
    let client = connect("unread", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    assert_eq!(
        ok(&client, "se_selection", json!({"limit": 2})).await,
        "Selection in \"Widget.par\" (part): 3 objects selected; objects 1 to 2 (offset 0)\n\
         - 1 (Solid Edge did not return this object)\n\
         - 2 (Solid Edge did not return this object)\n\
         More: objects 3 to 3 are not shown; call again with offset=2.\n\
         2 objects shown could not be read; each keeps its place.\n"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_page_cut_by_the_size_cap_goes_on_after_the_last_row_shown() {
    let backend = solid_edge();
    backend.0.lock().unwrap().docs[0].selected = (1..=500)
        .map(|i| (Some(REFERENCE_PLANE), Some(format!("{i:03}{}", "N".repeat(200)))))
        .collect();
    let client = connect("cap", Mode::ReadOnly, backend).await;
    let text = ok(&client, "se_selection", json!({"limit": 500})).await;
    assert!(text.chars().count() <= 24_000);
    assert!(!text.contains("[Result cut"), "the generic cap must not cut it");
    let rows = text.lines().filter(|l| l.starts_with("- ")).count();
    assert!(rows > 50 && rows < 500, "{rows}");
    assert!(
        text.ends_with(&format!(
            "More: objects {} to 500 are not shown (this answer reached its size limit); call \
             again with offset={rows}.\n",
            rows + 1
        )),
        "{text}"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn odd_names_are_escaped() {
    let backend = solid_edge();
    {
        let mut s = backend.0.lock().unwrap();
        s.docs[0].selected = vec![(Some(SKETCH), Some("Bell\u{7}\"x\"".to_owned()))];
        s.docs[0].features = vec![feature("Mirror\u{202e}rap", HOLE)];
    }
    let client = connect("odd", Mode::ReadOnly, backend).await;
    let text = ok(&client, "se_selection", json!({})).await;
    assert!(text.contains("- 1 \"Bell\\u{7}\\\"x\\\"\": sketch\n"), "{text}");
    let text = ok(&client, "se_features", json!({})).await;
    assert!(text.contains("- 1 \"Mirror\\u{202e}rap\": hole\n"), "{text}");
    assert!(text.chars().all(|c| !c.is_control() || c == '\n'), "{text:?}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn assemblies_drafts_and_synchronous_parts_are_the_wrong_kind_for_features() {
    let backend = solid_edge();
    let client = connect("wrong", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let works_on = "it reads part and sheet metal documents (their ordered feature list; \
                    synchronous part and sheet metal documents are not read).";
    for (document, label) in [
        ("Frame.asm", "\"Frame.asm\" (assembly)"),
        ("Plan.dft", "\"Plan.dft\" (draft)"),
        ("Sync.par", "\"Sync.par\" (synchronous part)"),
    ] {
        assert_eq!(
            err(&client, "se_features", json!({"document": document})).await,
            format!("{label} cannot be read by se_features: {works_on}")
        );
    }
    backend.0.lock().unwrap().active = None;
    let none = "No document is active in Solid Edge. Give `document` (se_documents lists the \
                open documents), or open one in Solid Edge.";
    assert_eq!(err(&client, "se_features", json!({})).await, none);
    assert_eq!(err(&client, "se_selection", json!({})).await, none);
    assert_eq!(
        err(&client, "se_selection", json!({"document": "Nope.par"})).await,
        "No open document is named \"Nope.par\". Open documents: \"Widget.par\", \"Frame.asm\", \
         \"Plate.psm\", \"Plan.dft\", \"Sync.par\". Names are compared whole, ignoring case; \
         se_documents lists them."
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn not_running_busy_and_timeout_are_errors_with_dialog_advice() {
    let backend = solid_edge();
    backend.0.lock().unwrap().fail =
        Some(BackendError::NotRunning { detail: "no running Solid Edge to attach to".into() });
    let client = connect("states", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let not_running = "Solid Edge is not running (no running Solid Edge to attach to). Start \
                       Solid Edge, then try again; this server never starts it.";
    assert_eq!(err(&client, "se_selection", json!({})).await, not_running);
    assert_eq!(err(&client, "se_features", json!({"document": "Widget.par"})).await, not_running);
    {
        let mut s = backend.0.lock().unwrap();
        s.fail =
            Some(BackendError::Busy { detail: "it refused SelectSet.Count for 9000 ms".into() });
        s.dialog = Some(DialogInfo::Modal {
            title: "Options\u{7}".into(),
            title_cut: false,
            class: "#32770".into(),
        });
    }
    assert_eq!(
        err(&client, "se_selection", json!({})).await,
        "Solid Edge is busy (it refused SelectSet.Count for 9000 ms). Solid Edge is showing a \
         dialog titled \"Options\\u{7}\" (window class #32770); close it, then try again."
    );
    {
        let mut s = backend.0.lock().unwrap();
        s.fail = None;
        s.fail_once.push_back(BackendError::Timeout {
            what: "Feature.Status".into(),
            waited: Duration::from_millis(10_000),
        });
        s.dialog = Some(DialogInfo::Hung);
    }
    assert_eq!(
        err(&client, "se_features", json!({})).await,
        "Solid Edge did not answer Feature.Status within 10000 ms (SE_MCP_TIMEOUT_MS). Its main \
         window is not responding; wait until it responds, then try again."
    );
    // A document the documents changed under: not found, no advice.
    backend.0.lock().unwrap().fail_once.push_back(BackendError::NotFound {
        what: "the document listed at position 1 (the documents changed while reading; call \
               again)"
            .into(),
    });
    assert_eq!(
        err(&client, "se_features", json!({})).await,
        "Not found: the document listed at position 1 (the documents changed while reading; \
         call again)."
    );
    // The next call works again.
    assert!(ok(&client, "se_features", json!({})).await.starts_with("Features of \"Widget.par\""));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn bad_arguments_are_error_results() {
    let client = connect("bad", Mode::ReadOnly, solid_edge()).await;
    for tool in ["se_selection", "se_features"] {
        assert_eq!(
            err(&client, tool, json!({"document": "x".repeat(3000)})).await,
            "`document` is 3000 bytes long, over the 2048-byte limit; shorten it."
        );
        assert_eq!(call(&client, tool, json!({"limit": "all"})).await.is_error, Some(true));
        assert_eq!(call(&client, tool, json!({"offset": -1})).await.is_error, Some(true));
    }
    client.cancel().await.unwrap();
}
