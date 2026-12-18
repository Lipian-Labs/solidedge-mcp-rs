// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_occurrences` and `se_bom` end to end through rmcp's client, against a stand-in
//! [`Backend`] that holds invented assemblies as trees and answers like the COM backend
//! (depth-first order, a cap on occurrences read, `from` paths, quantities multiplied down,
//! reference-only and not-in-reports occurrences left out, suppressed top-level occurrences
//! apart), so no Solid Edge is needed. Every name is invented; expected text is written by
//! hand.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::backend::{
    ActiveDocument, AppStatus, Backend, BackendError, Bom, BomLevels, BomOptions, BomTally,
    DialogInfo, DocumentHeader, DocumentInfo, DocumentKind, DocumentList, DocumentRead,
    DocumentRef, FeatureList, ListOptions, MAX_BOM_LEVELS, OccurrenceInfo, OccurrenceOptions,
    OccurrenceTree, Page, PropertySetList, ReadStats, Selection, SetLookup, Suppressed,
    VariableQuery, VariableTable, reads_occurrences,
};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// One occurrence of an invented assembly.
    #[derive(Debug, Clone)]
    pub(crate) struct Node {
        pub(crate) name: String,
        pub(crate) file: String,
        pub(crate) quantity: i64,
        pub(crate) visible: bool,
        pub(crate) reference_only: bool,
        pub(crate) in_reports: bool,
        pub(crate) children: Vec<Node>,
    }

    pub(crate) fn part(name: &str, file: &str) -> Node {
        Node {
            name: name.to_owned(),
            file: file.to_owned(),
            quantity: 1,
            visible: true,
            reference_only: false,
            in_reports: true,
            children: Vec::new(),
        }
    }

    pub(crate) fn asm(name: &str, file: &str, children: Vec<Node>) -> Node {
        Node { children, ..part(name, file) }
    }

    pub(crate) fn many(stem: &str, file: &str, count: usize) -> Vec<Node> {
        (1..=count).map(|i| part(&format!("{stem}:{i}"), file)).collect()
    }

    /// A small assembly: a part, a hinge of two pins (one hidden), four bolts.
    pub(crate) fn hinge_frame() -> Vec<Node> {
        let mut pins = many("Pin.par", "C:\\Lib\\Pin.par", 2);
        pins[1].visible = false;
        vec![
            part("Base.par:1", "C:\\Work\\Base.par"),
            asm("Hinge.asm:1", "C:\\Work\\Hinge.asm", pins),
            Node { quantity: 4, ..part("Bolt.par:1", "C:\\Lib\\Bolt.par") },
        ]
    }

    /// A large assembly of 4 levels and 263 occurrences (as in the backend's unit tests).
    pub(crate) fn big_frame() -> Vec<Node> {
        let axle =
            || asm("Axle.asm:1", "C:\\Lib\\Axle.asm", many("Pin.par", "C:\\Lib\\Pin.par", 3));
        let hub = || {
            let mut c = many("Bearing.par", "C:\\Lib\\Bearing.par", 2);
            c.push(axle());
            asm("Hub.asm:1", "C:\\Lib\\Hub.asm", c)
        };
        let wheel = |i: usize| {
            let mut c = vec![part("Rim.par:1", "C:\\Lib\\Rim.par"), hub()];
            c.extend(many("Spoke.par", "C:\\Lib\\Spoke.par", 24));
            asm(&format!("Wheel.asm:{i}"), "C:\\Work\\Wheel.asm", c)
        };
        let gearbox = |i: usize| {
            let mut c = many("Gear.par", "C:\\Lib\\Gear.par", 10);
            c.push(asm(
                "Shaft.asm:1",
                "C:\\Lib\\Shaft.asm",
                many("Key.par", "C:\\Lib\\Key.par", 2),
            ));
            c.extend(many("Key.par", "C:\\Lib\\Key.par", 2));
            asm(&format!("Gearbox.asm:{i}"), "C:\\Work\\Gearbox.asm", c)
        };
        let rack = |i: usize| {
            asm(
                &format!("Rack.asm:{i}"),
                "C:\\Work\\Rack.asm",
                many("Slot.par", "C:\\Lib\\Slot.par", 30),
            )
        };
        let mut top = vec![part("Base.par:1", "C:\\Work\\Base.par")];
        top.push(Node { quantity: 8, ..part("Bolt.par:1", "C:\\Lib\\Bolt.par") });
        top.extend((1..=4).map(wheel));
        top.extend((1..=2).map(gearbox));
        top.extend((1..=3).map(rack));
        top.push(Node {
            reference_only: true,
            ..asm("Cover.asm:1", "C:\\Work\\Cover.asm", many("Lid.par", "C:\\Lib\\Lid.par", 2))
        });
        top.push(Node { in_reports: false, ..part("Label.par:1", "C:\\Work\\Label.par") });
        top
    }

    /// An open document: what se_documents shows, its occurrences, and its suppressed
    /// top-level occurrences (not among them).
    #[derive(Debug, Clone)]
    pub(crate) struct Doc {
        pub(crate) info: DocumentInfo,
        pub(crate) top: Vec<Node>,
        pub(crate) suppressed: Suppressed,
    }

    pub(crate) fn doc(name: &str, kind: DocumentKind, path: &str, top: Vec<Node>) -> Doc {
        Doc {
            info: DocumentInfo {
                name: Some(name.to_owned()),
                kind: Some(kind),
                modified: Some(false),
                read_only: Some(false),
                active: Some(false),
                full_path: Some(path.to_owned()),
            },
            top,
            suppressed: Suppressed::default(),
        }
    }

    /// `suppressed` as the COM backend reads it for a listing capped at `max`, or (`max` of
    /// `None`) for a bill of materials, which reads only the count.
    fn suppressed_read(suppressed: &Suppressed, max: Option<usize>) -> Suppressed {
        match (suppressed, max) {
            (Suppressed::Read { count, components, .. }, Some(max)) => Suppressed::Read {
                count: *count,
                components: components.iter().take(max).cloned().collect(),
                capped: components.len() > max,
            },
            (Suppressed::Read { count, .. }, None) => {
                Suppressed::Read { count: *count, components: Vec::new(), capped: false }
            }
            (unknown, _) => unknown.clone(),
        }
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
        /// The document and options of each occurrences and bom call.
        pub(crate) asked_tree: Vec<(DocumentRef, OccurrenceOptions)>,
        pub(crate) asked_bom: Vec<(DocumentRef, BomOptions)>,
        /// Occurrence paths Solid Edge does not return (as `Item` refused).
        pub(crate) unreadable: Vec<Vec<usize>>,
    }

    /// A [`Backend`] over invented assemblies.
    #[derive(Debug, Default)]
    pub(crate) struct StandIn(pub(crate) Mutex<Script>);

    /// What every read costs in this stand-in: 9 calls per occurrence plus 5, 12 ms.
    fn stats(read: usize) -> ReadStats {
        ReadStats {
            occurrences: read,
            calls: read.checked_mul(9).and_then(|c| c.checked_add(5)).unwrap(),
            elapsed: Duration::from_millis(12),
        }
    }

    fn info(node: &Node, path: Vec<usize>) -> OccurrenceInfo {
        let top = path.len() == 1;
        OccurrenceInfo {
            path,
            read: true,
            name: Some(node.name.clone()),
            file: Some(node.file.clone()),
            quantity: top.then_some(node.quantity),
            visible: Some(node.visible),
            assembly: Some(!node.children.is_empty()),
            reference_only: top.then_some(node.reference_only),
            in_reports: Some(node.in_reports),
            children: (!node.children.is_empty()).then_some(node.children.len()),
        }
    }

    /// The occurrences in tree order; an unreadable one keeps its place, without its subtree.
    fn flatten(
        nodes: &[Node],
        parent: &[usize],
        depth: usize,
        unreadable: &[Vec<usize>],
        out: &mut Vec<OccurrenceInfo>,
    ) {
        for (i, node) in nodes.iter().enumerate() {
            let mut path = parent.to_vec();
            path.push(i.checked_add(1).unwrap());
            if unreadable.contains(&path) {
                out.push(OccurrenceInfo { path, ..OccurrenceInfo::default() });
                continue;
            }
            out.push(info(node, path.clone()));
            if path.len() < depth {
                flatten(&node.children, &path, depth, unreadable, out);
            }
        }
    }

    /// A bill of materials being added up, as the COM backend does it.
    struct Tally {
        bom: Bom,
        rows: BomTally,
        read: usize,
        max: usize,
        depth: usize,
    }

    impl Tally {
        fn add(&mut self, nodes: &[Node], level: usize, factor: u64) {
            for node in nodes {
                if self.read >= self.max {
                    self.bom.complete = false;
                    return;
                }
                self.read = self.read.checked_add(1).unwrap();
                if node.reference_only || !node.in_reports {
                    self.bom.skipped = self.bom.skipped.checked_add(1).unwrap();
                    continue;
                }
                let own = if level == 1 { u64::try_from(node.quantity).unwrap() } else { 1 };
                let total = factor.checked_mul(own).unwrap();
                self.rows.add(&node.file, total, Some(!node.children.is_empty()));
                if level < self.depth {
                    self.add(&node.children, level.checked_add(1).unwrap(), total);
                }
            }
        }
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
        ) -> Result<Result<(DocumentHeader, Doc), DocumentRead<T>>, BackendError> {
            let s = self.0.lock().unwrap();
            let doc = match document {
                DocumentRef::Active => match s.active {
                    Some(i) => s.docs[i].clone(),
                    None => return Ok(Err(DocumentRead::NoActiveDocument)),
                },
                DocumentRef::At { index, full_path, .. } => {
                    let doc = s
                        .docs
                        .get(*index)
                        .cloned()
                        .ok_or(BackendError::NotFound { what: "gone".into() })?;
                    assert_eq!(&doc.info.full_path, full_path, "the listed document is asked for");
                    doc
                }
            };
            let header = DocumentHeader { name: doc.info.name.clone(), kind: doc.info.kind };
            if reads_occurrences(header.kind) {
                Ok(Ok((header, doc)))
            } else {
                Ok(Err(DocumentRead::WrongKind { document: header }))
            }
        }
    }

    impl Backend for StandIn {
        fn status(&self) -> Result<AppStatus, BackendError> {
            if let Some(e) = self.enter() {
                return Err(e);
            }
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
            document: &DocumentRef,
            options: &OccurrenceOptions,
        ) -> Result<DocumentRead<OccurrenceTree>, BackendError> {
            if let Some(e) = self.enter() {
                return Err(e);
            }
            self.0.lock().unwrap().asked_tree.push((document.clone(), options.clone()));
            let (header, doc) = match self.pick(document)? {
                Ok(picked) => picked,
                Err(answer) => return Ok(answer),
            };
            let unreadable = self.0.lock().unwrap().unreadable.clone();
            let mut all = Vec::new();
            flatten(&doc.top, &[], options.depth, &unreadable, &mut all);
            let start = if options.from.is_empty() {
                0
            } else {
                all.iter().position(|i| i.path == options.from).ok_or_else(|| {
                    BackendError::NotFound {
                        what: format!(
                            "occurrence {}",
                            options
                                .from
                                .iter()
                                .map(|n| n.to_string())
                                .collect::<Vec<_>>()
                                .join("/")
                        ),
                    }
                })?
            };
            let items: Vec<OccurrenceInfo> =
                all.iter().skip(start).take(options.max_occurrences).cloned().collect();
            let next = all.get(start.checked_add(items.len()).unwrap()).map(|i| i.path.clone());
            let data = OccurrenceTree {
                top_level: doc.top.len(),
                stats: stats(items.len()),
                items,
                next,
                suppressed: suppressed_read(&doc.suppressed, Some(options.max_occurrences)),
            };
            Ok(DocumentRead::Read { document: header, data })
        }

        fn bom(
            &self,
            document: &DocumentRef,
            options: &BomOptions,
        ) -> Result<DocumentRead<Bom>, BackendError> {
            if let Some(e) = self.enter() {
                return Err(e);
            }
            self.0.lock().unwrap().asked_bom.push((document.clone(), options.clone()));
            let (header, doc) = match self.pick(document)? {
                Ok(picked) => picked,
                Err(answer) => return Ok(answer),
            };
            let depth = match options.levels {
                BomLevels::Top => 1,
                BomLevels::All => MAX_BOM_LEVELS,
            };
            let mut t = Tally {
                bom: Bom { complete: true, ..Bom::default() },
                rows: BomTally::default(),
                read: 0,
                max: options.max_occurrences,
                depth,
            };
            t.add(&doc.top, 1, 1);
            let mut bom = t.bom;
            bom.suppressed = suppressed_read(&doc.suppressed, None);
            bom.rows = t.rows.into_rows();
            bom.stats = stats(t.read);
            Ok(DocumentRead::Read { document: header, data: bom })
        }

        fn selection(
            &self,
            _: &DocumentRef,
            _: Page,
        ) -> Result<DocumentRead<Selection>, BackendError> {
            Err(BackendError::Unsupported { what: "the selection in this stand-in".into() })
        }

        fn features(
            &self,
            _: &DocumentRef,
            _: Page,
        ) -> Result<DocumentRead<FeatureList>, BackendError> {
            Err(BackendError::Unsupported { what: "features in this stand-in".into() })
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

    /// Frame.asm (active, small), Big.asm (large), Widget.par, Plan.dft.
    pub(crate) fn solid_edge() -> Arc<StandIn> {
        let mut docs = vec![
            doc("Frame.asm", DocumentKind::Assembly, "C:\\Work\\Frame.asm", hinge_frame()),
            doc("Big.asm", DocumentKind::Assembly, "C:\\Work\\Big.asm", big_frame()),
            doc("Widget.par", DocumentKind::Part, "C:\\Work\\Widget.par", Vec::new()),
            doc("Plan.dft", DocumentKind::Draft, "C:\\Work\\Plan.dft", Vec::new()),
        ];
        docs[0].info.active = Some(true);
        Arc::new(StandIn(Mutex::new(Script { docs, active: Some(0), ..Script::default() })))
    }

    pub(crate) fn scratch(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("mcp-occ-{name}"));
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

#[cfg(test)]
#[path = "live_occurrences/suppressed.rs"]
mod suppressed;

#[tokio::test]
async fn both_tools_are_listed_in_every_mode_read_only_with_their_limits() {
    for (mode, count) in [(Mode::ReadOnly, 21), (Mode::Engineer, 26), (Mode::Full, 40)] {
        let client = connect("list", mode, solid_edge()).await;
        let tools = client.list_all_tools().await.unwrap();
        assert_eq!(tools.len(), count, "{mode:?}");
        for name in ["se_occurrences", "se_bom"] {
            let tool = tools.iter().find(|t| t.name == name).unwrap();
            let a = tool.annotations.as_ref().unwrap();
            assert_eq!(
                (a.read_only_hint, a.destructive_hint, a.idempotent_hint, a.open_world_hint),
                (Some(true), Some(false), Some(true), Some(false)),
                "{name}"
            );
            assert!(a.title.is_some());
        }
        let occ = tools.iter().find(|t| t.name == "se_occurrences").unwrap();
        let schema = Value::Object((*occ.input_schema).clone());
        assert_eq!(schema["properties"]["depth"]["maximum"], json!(8));
        assert_eq!(schema["properties"]["limit"]["maximum"], json!(1000));
        assert_eq!(schema["properties"]["document"]["maxLength"], json!(2048));
        let bom = tools.iter().find(|t| t.name == "se_bom").unwrap();
        let schema = Value::Object((*bom.input_schema).clone()).to_string();
        assert!(schema.contains("\"top\"") && schema.contains("\"all\""), "{schema}");
        assert!(schema.contains("\"maximum\":10000"), "{schema}");
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn the_tree_of_the_active_assembly() {
    let client = connect("tree", Mode::ReadOnly, solid_edge()).await;
    assert_eq!(
        ok(&client, "se_occurrences", json!({})).await,
        "Occurrences of \"Frame.asm\" (assembly), top level only: 3 at the top level.\n\
         - 1 \"Base.par:1\", file \"Base.par\"\n\
         - 2 \"Hinge.asm:1\", file \"Hinge.asm\", assembly of 2 sub-occurrences\n\
         - 3 \"Bolt.par:1\", file \"Bolt.par\", quantity 4\n\
         Read 3 occurrences in 12.0 ms (32 calls to Solid Edge).\n"
    );
    assert_eq!(
        ok(&client, "se_occurrences", json!({"depth": 2, "paths": true})).await,
        "Occurrences of \"Frame.asm\" (assembly), 2 levels: 3 at the top level.\n\
         - 1 \"Base.par:1\", file \"C:\\Work\\Base.par\"\n\
         - 2 \"Hinge.asm:1\", file \"C:\\Work\\Hinge.asm\", assembly of 2 sub-occurrences\n\
         \x20 - 2/1 \"Pin.par:1\", file \"C:\\Lib\\Pin.par\"\n\
         \x20 - 2/2 \"Pin.par:2\", file \"C:\\Lib\\Pin.par\", hidden\n\
         - 3 \"Bolt.par:1\", file \"C:\\Lib\\Bolt.par\", quantity 4\n\
         Read 5 occurrences in 12.0 ms (50 calls to Solid Edge).\n"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_document_by_name_or_full_path() {
    let backend = solid_edge();
    let client = connect("by-name", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let text = ok(&client, "se_occurrences", json!({"document": "big.ASM", "limit": 2})).await;
    assert!(
        text.starts_with(
            "Occurrences of \"Big.asm\" (assembly), top level only: 13 at the top level.\n"
        ),
        "{text}"
    );
    let text = ok(&client, "se_bom", json!({"document": "c:/work/big.asm", "levels": "top"})).await;
    assert!(
        text.starts_with(
            "Bill of materials of \"Big.asm\" (assembly), top level only: 5 distinct files:\n"
        ),
        "{text}"
    );
    let (tree, bom) = {
        let s = backend.0.lock().unwrap();
        (s.asked_tree[0].0.clone(), s.asked_bom[0].0.clone())
    };
    let big = DocumentRef::At {
        index: 1,
        name: Some("Big.asm".to_owned()),
        full_path: Some("C:\\Work\\Big.asm".to_owned()),
    };
    assert_eq!(tree, big);
    assert_eq!(bom, big);
    assert_eq!(
        err(&client, "se_bom", json!({"document": "Nope.asm"})).await,
        "No open document is named \"Nope.asm\". Open documents: \"Frame.asm\", \"Big.asm\", \
         \"Widget.par\", \"Plan.dft\". Names are compared whole, ignoring case; se_documents lists them."
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_cap_and_from_page_through_a_large_tree_exactly_once() {
    let backend = solid_edge();
    backend.0.lock().unwrap().active = Some(1);
    let client = connect("pages", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let mut seen = Vec::new();
    let mut from: Option<String> = None;
    let mut pages = 0;
    loop {
        let mut args = json!({"depth": 4, "limit": 60});
        if let Some(f) = &from {
            args["from"] = json!(f);
        }
        let text = ok(&client, "se_occurrences", args).await;
        pages += 1;
        let rows: Vec<String> =
            text.lines().filter(|l| l.trim_start().starts_with("- ")).map(str::to_owned).collect();
        assert!(rows.len() <= 60);
        seen.extend(rows);
        assert!(
            text.ends_with(&format!(
                "Read {} occurrences in 12.0 ms ({} calls to Solid Edge).\n",
                seen.len() - (pages - 1) * 60,
                (seen.len() - (pages - 1) * 60) * 9 + 5
            )),
            "{text}"
        );
        let Some(at) = text.find("call again with from=\"") else { break };
        let rest = &text[at + 22..];
        from = Some(rest[..rest.find('"').unwrap()].to_owned());
        assert!(text.contains("More: the read stopped after 60 occurrences (`limit`, at most 1000); call again with from="));
    }
    assert_eq!(pages, 5);
    assert_eq!(seen.len(), 263);
    let unique: std::collections::BTreeSet<String> =
        seen.iter().map(|r| r.trim_start().split(' ').nth(1).unwrap().to_owned()).collect();
    assert_eq!(unique.len(), 263, "every occurrence exactly once");
    assert_eq!(seen[3], "  - 3/1 \"Rim.par:1\", file \"Rim.par\"");
    assert_eq!(seen[8], "      - 3/2/3/1 \"Pin.par:1\", file \"Pin.par\"");
    // offset starts at a top-level occurrence; the maximum limit is 1000.
    let text = ok(&client, "se_occurrences", json!({"offset": 11, "limit": 5000})).await;
    assert!(text.contains("\nFrom occurrence 12:\n- 12 \"Cover.asm:1\""), "{text}");
    let (_, asked) = backend.0.lock().unwrap().asked_tree.last().cloned().unwrap();
    assert_eq!((asked.from, asked.max_occurrences, asked.depth), (vec![12], 1000, 1));
    assert_eq!(
        err(&client, "se_occurrences", json!({"from": "2/x"})).await,
        "`from` must be an occurrence path such as \"2/5\": 1-based positions from the top \
         level, separated by \"/\", at most 8 levels, as the rows show them."
    );
    assert_eq!(
        err(&client, "se_occurrences", json!({"from": "99"})).await,
        "Not found: occurrence 99."
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn long_names_are_cut_on_a_row_with_the_footer_kept() {
    let backend = solid_edge();
    {
        let mut s = backend.0.lock().unwrap();
        s.docs[0].top = (1..=1000)
            .map(|i| part(&format!("{i:04}{}", "N".repeat(200)), "C:\\Lib\\P.par"))
            .collect();
    }
    let client = connect("long", Mode::ReadOnly, backend).await;
    let text = ok(&client, "se_occurrences", json!({"limit": 1000})).await;
    assert!(text.chars().count() <= 24_000);
    assert!(!text.contains("[Result cut"), "the generic cap must not cut it");
    let rows = text.lines().filter(|l| l.starts_with("- ")).count();
    assert!(rows > 50 && rows < 1000, "{rows}");
    assert!(
        text.ends_with(&format!(
            "More: this answer reached its size limit; call again with from=\"{}\" to go on.\nRead 1000 occurrences in 12.0 ms (9005 calls to Solid Edge).\n",
            rows + 1
        )),
        "{text}"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_bom_of_a_large_assembly() {
    let backend = solid_edge();
    let client = connect("bom", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    assert_eq!(
        ok(&client, "se_bom", json!({"document": "Big.asm"})).await,
        "Bill of materials of \"Big.asm\" (assembly), all levels: 15 distinct files:\n\
         - \"Axle.asm\": 4, assembly\n\
         - \"Base.par\": 1\n\
         - \"Bearing.par\": 8\n\
         - \"Bolt.par\": 8\n\
         - \"Gear.par\": 20\n\
         - \"Gearbox.asm\": 2, assembly\n\
         - \"Hub.asm\": 4, assembly\n\
         - \"Key.par\": 8\n\
         - \"Pin.par\": 12\n\
         - \"Rack.asm\": 3, assembly\n\
         - \"Rim.par\": 4\n\
         - \"Shaft.asm\": 2, assembly\n\
         - \"Slot.par\": 90\n\
         - \"Spoke.par\": 96\n\
         - \"Wheel.asm\": 4, assembly\n\
         Left out: 2 occurrences marked reference only or not in reports, with what they contain.\n\
         Totals: each top-level occurrence's Quantity multiplies everything in its subtree; each \
         sub-occurrence counts once.\n\
         Read 261 occurrences in 12.0 ms (2354 calls to Solid Edge).\n"
    );
    let text = ok(&client, "se_bom", json!({"document": "Big.asm", "limit": 4, "offset": 4})).await;
    assert!(
        text.starts_with(
            "Bill of materials of \"Big.asm\" (assembly), all levels: 15 distinct files; files 5 to 8 \
             (offset 4):\n- \"Gear.par\": 20\n"
        ),
        "{text}"
    );
    assert!(
        text.contains("More: files 9 to 15 are not shown; call again with offset=8.\n"),
        "{text}"
    );
    let text = ok(&client, "se_bom", json!({"document": "Big.asm", "max_occurrences": 30})).await;
    assert!(
        text.contains(
            "Incomplete: the read stopped after 30 occurrences (`max_occurrences`, at most 10000), \
             so these totals are partial.\n"
        ),
        "{text}"
    );
    let asked = backend.0.lock().unwrap().asked_bom.clone();
    assert_eq!(asked.iter().map(|o| o.1.max_occurrences).collect::<Vec<_>>(), [2000, 2000, 30]);
    assert!(asked.iter().all(|o| o.1.levels == BomLevels::All));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn odd_names_are_escaped() {
    let backend = solid_edge();
    backend.0.lock().unwrap().docs[0].top = vec![
        part("Bell\u{7}\"x\".par:1", "C:\\Odd\\Bell\u{7}\"x\".par"),
        part(&format!("{}:1", "L".repeat(300)), &format!("C:\\Odd\\{}.par", "L".repeat(300))),
        part("Mirror\u{202e}rap.par:1", "C:\\Odd\\Mirror\u{202e}rap.par"),
    ];
    let client = connect("odd", Mode::ReadOnly, backend).await;
    let text = ok(&client, "se_occurrences", json!({})).await;
    assert!(
        text.contains("- 1 \"Bell\\u{7}\\\"x\\\".par:1\", file \"Bell\\u{7}\\\"x\\\".par\"\n"),
        "{text}"
    );
    assert!(
        text.contains(&format!("- 2 \"{}... (302 characters in all)\"", "L".repeat(260))),
        "{text}"
    );
    assert!(text.contains("- 3 \"Mirror\\u{202e}rap.par:1\""), "{text}");
    assert!(text.chars().all(|c| !c.is_control() || c == '\n'), "{text:?}");
    let bom = ok(&client, "se_bom", json!({})).await;
    assert!(bom.contains("- \"Mirror\\u{202e}rap.par\": 1\n"), "{bom}");
    assert!(bom.chars().all(|c| !c.is_control() || c == '\n'), "{bom:?}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_part_or_draft_is_the_wrong_kind_and_no_active_document_is_an_error() {
    let backend = solid_edge();
    backend.0.lock().unwrap().active = Some(2);
    let client = connect("wrong", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    assert_eq!(
        err(&client, "se_occurrences", json!({})).await,
        "\"Widget.par\" (part) cannot be read by se_occurrences: it reads assembly documents \
         (assembly, weldment assembly and synchronous assembly)."
    );
    assert_eq!(
        err(&client, "se_bom", json!({"document": "plan.dft"})).await,
        "\"Plan.dft\" (draft) cannot be read by se_bom: it reads assembly documents (assembly, \
         weldment assembly and synchronous assembly)."
    );
    backend.0.lock().unwrap().active = None;
    assert_eq!(
        err(&client, "se_bom", json!({})).await,
        "No document is active in Solid Edge. Give `document` (se_documents lists the open \
         documents), or open one in Solid Edge."
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn not_running_busy_and_timeout_are_errors_with_dialog_advice() {
    let backend = solid_edge();
    backend.0.lock().unwrap().fail =
        Some(BackendError::NotRunning { detail: "no running Solid Edge to attach to".into() });
    let client = connect("states", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let not_running = "Solid Edge is not running (no running Solid Edge to attach to). Start Solid Edge, \
                       then try again; this server never starts it.";
    assert_eq!(err(&client, "se_occurrences", json!({})).await, not_running);
    assert_eq!(err(&client, "se_bom", json!({"document": "Big.asm"})).await, not_running);
    {
        let mut s = backend.0.lock().unwrap();
        s.fail =
            Some(BackendError::Busy { detail: "it refused Occurrences.Count for 9000 ms".into() });
        s.dialog = Some(DialogInfo::Modal {
            title: "Replace\u{7}".into(),
            title_cut: false,
            class: "#32770".into(),
        });
    }
    assert_eq!(
        err(&client, "se_bom", json!({})).await,
        "Solid Edge is busy (it refused Occurrences.Count for 9000 ms). Solid Edge is showing a \
         dialog titled \"Replace\\u{7}\" (window class #32770); close it, then try again."
    );
    {
        let mut s = backend.0.lock().unwrap();
        s.fail = None;
        s.fail_once.push_back(BackendError::Timeout {
            what: "SubOccurrence.Visible".into(),
            waited: Duration::from_millis(10_000),
        });
        s.dialog = Some(DialogInfo::Hung);
    }
    assert_eq!(
        err(&client, "se_occurrences", json!({"depth": 3})).await,
        "Solid Edge did not answer SubOccurrence.Visible within 10000 ms (SE_MCP_TIMEOUT_MS). Its \
         main window is not responding; wait until it responds, then try again."
    );
    // The next call works again.
    assert!(
        ok(&client, "se_occurrences", json!({})).await.starts_with("Occurrences of \"Frame.asm\"")
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn bad_arguments_are_error_results() {
    let client = connect("bad", Mode::ReadOnly, solid_edge()).await;
    assert_eq!(
        err(&client, "se_occurrences", json!({"document": "x".repeat(3000)})).await,
        "`document` is 3000 bytes long, over the 2048-byte limit; shorten it."
    );
    assert_eq!(
        err(&client, "se_occurrences", json!({"from": "1/2"})).await,
        "`from` \"1/2\" is 2 levels deep, below `depth` 1; give a `depth` of at least 2."
    );
    assert_eq!(call(&client, "se_bom", json!({"levels": "some"})).await.is_error, Some(true));
    assert_eq!(
        call(&client, "se_occurrences", json!({"depth": "deep"})).await.is_error,
        Some(true)
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn unreadable_occurrences_keep_their_place_across_pages() {
    let backend = solid_edge();
    {
        let mut s = backend.0.lock().unwrap();
        s.active = Some(1);
        s.unreadable = vec![vec![4], vec![5], vec![6]];
    }
    let client =
        connect("unreadable", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    // Pages of 3: the second ends on an all-unreadable window and still says where to go on.
    let first = ok(&client, "se_occurrences", json!({"limit": 3})).await;
    assert!(first.contains("call again with from=\"4\" to go on.\n"), "{first}");
    let second = ok(&client, "se_occurrences", json!({"limit": 3, "from": "4"})).await;
    assert!(
        second.contains(
            "- 4 (Solid Edge did not return this occurrence)\n\
             - 5 (Solid Edge did not return this occurrence)\n\
             - 6 (Solid Edge did not return this occurrence)\n\
             More: the read stopped after 3 occurrences (`limit`, at most 1000); call again with \
             from=\"7\" to go on.\n\
             3 occurrences shown could not be read; each keeps its place.\n"
        ),
        "{second}"
    );
    let third = ok(&client, "se_occurrences", json!({"limit": 3, "from": "7"})).await;
    assert!(third.contains("\n- 7 \"Gearbox.asm:1\""), "{third}");
    let rows: Vec<String> = [first, second, third]
        .iter()
        .flat_map(|t| {
            t.lines()
                .filter(|l| l.starts_with("- "))
                .map(|l| l.split(' ').nth(1).unwrap().to_owned())
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(rows, ["1", "2", "3", "4", "5", "6", "7", "8", "9"], "none repeated, none skipped");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn every_bill_of_materials_says_how_its_totals_are_made() {
    let client = connect("totals", Mode::ReadOnly, solid_edge()).await;
    for args in [json!({}), json!({"levels": "top"}), json!({"limit": 1, "offset": 2})] {
        let text = ok(&client, "se_bom", args.clone()).await;
        assert_eq!(
            text.matches(
                "Totals: each top-level occurrence's Quantity multiplies everything in its \
                 subtree; each sub-occurrence counts once.\n"
            )
            .count(),
            1,
            "{args}: {text}"
        );
    }
    client.cancel().await.unwrap();
}
