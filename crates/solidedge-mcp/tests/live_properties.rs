// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_properties` and `se_variables` end to end through rmcp's client, against a stand-in
//! [`Backend`] with scripted documents, property sets and variable tables, so no Solid Edge is
//! needed: the happy path, paging and the result cap, odd names and values, wrong document
//! types, the document chosen by name or full path, and the failures (not running, busy,
//! timeout with the dialog probe). Every name and value is invented; expected text is written
//! by hand.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::backend::properties::{reads_properties, same_name};
use solidedge_mcp::backend::variables::{
    MAX_FILTER_SCAN, OBJECT_TYPE_DIMENSION, VariableSource, reads_variables,
};
use solidedge_mcp::backend::{
    AppStatus, Backend, BackendError, DialogInfo, DocumentHeader, DocumentInfo, DocumentKind,
    DocumentList, DocumentRead, DocumentRef, FieldValue, FilterScan, ListOptions, Page,
    PropertyInfo, PropertyList, PropertySetInfo, PropertySetList, SetLookup, Text, VariableInfo,
    VariableKind, VariableQuery, VariableTable,
};
use solidedge_mcp::backend::{
    Bom, BomOptions, FeatureList, OccurrenceOptions, OccurrenceTree, Selection,
};
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// What the stand-in answers. Every document has the same property sets and variables.
    #[derive(Debug, Default)]
    pub(crate) struct Script {
        pub(crate) docs: Vec<DocumentInfo>,
        pub(crate) sets: Vec<(String, Vec<PropertyInfo>)>,
        pub(crate) vars: Vec<VariableInfo>,
        /// Returned by every call while set.
        pub(crate) fail: Option<BackendError>,
        /// What the dialog probe answers (no dialog when unset).
        pub(crate) dialog: Option<DialogInfo>,
        /// The document each property or variable call was asked for.
        pub(crate) asked: Vec<DocumentRef>,
        /// The windows asked for.
        pub(crate) pages: Vec<(usize, usize)>,
        /// Variable-table positions that cannot be read.
        pub(crate) unreadable_vars: Vec<usize>,
        /// Swapped in at this position right after the documents are listed, as if the user
        /// replaced the document between the tool's list and its read.
        pub(crate) replace_after_list: Option<(usize, DocumentInfo)>,
    }

    /// A [`Backend`] with scripted answers.
    #[derive(Debug, Default)]
    pub(crate) struct StandIn(pub(crate) Mutex<Script>);

    impl StandIn {
        fn find(&self, target: &DocumentRef) -> Result<Option<DocumentHeader>, BackendError> {
            let mut s = self.0.lock().unwrap();
            if let Some(e) = s.fail.clone() {
                return Err(e);
            }
            s.asked.push(target.clone());
            // As the COM backend: the document at the position, checked by full path or, never
            // saved, by name.
            let found = match target {
                DocumentRef::Active => s.docs.iter().find(|d| d.active == Some(true)),
                DocumentRef::At { index, name, full_path } => {
                    s.docs.get(*index).filter(|d| match (full_path.as_deref(), &d.full_path) {
                        (Some(""), Some(f)) if f.is_empty() => {
                            matches!((name, &d.name), (Some(a), Some(b)) if same_name(a, b))
                        }
                        (Some(p), Some(f)) => !p.is_empty() && same_name(p, f),
                        _ => false,
                    })
                }
            };
            match (found, target) {
                (Some(d), _) => Ok(Some(DocumentHeader { name: d.name.clone(), kind: d.kind })),
                (None, DocumentRef::Active) => Ok(None),
                (None, _) => Err(BackendError::NotFound {
                    what: "the document listed there (the documents changed while reading; \
                           call again)"
                        .into(),
                }),
            }
        }
    }

    fn window(page: Page, total: usize) -> std::ops::Range<usize> {
        let start = page.offset.min(total);
        start..start.saturating_add(page.limit).min(total)
    }

    impl Backend for StandIn {
        fn status(&self) -> Result<AppStatus, BackendError> {
            Err(BackendError::Unsupported { what: "status in this stand-in".into() })
        }

        fn documents(&self, options: ListOptions) -> Result<DocumentList, BackendError> {
            let mut s = self.0.lock().unwrap();
            if let Some(e) = s.fail.clone() {
                return Err(e);
            }
            let listed = s.docs.clone();
            if let Some((at, doc)) = s.replace_after_list.take()
                && let Some(slot) = s.docs.get_mut(at)
            {
                *slot = doc;
            }
            let s = Script { docs: listed, ..Script::default() };
            let items = s
                .docs
                .iter()
                .skip(options.offset)
                .take(options.limit)
                .cloned()
                .map(|mut d| {
                    if !options.with_paths {
                        d.full_path = None;
                    }
                    d
                })
                .collect();
            Ok(DocumentList { total: s.docs.len(), offset: options.offset, items, unreadable: 0 })
        }

        fn active_document(&self) -> Result<Option<DocumentInfo>, BackendError> {
            Err(BackendError::Unsupported { what: "the active document here".into() })
        }

        fn dialog(&self) -> DialogInfo {
            self.0.lock().unwrap().dialog.clone().unwrap_or(DialogInfo::None)
        }

        fn call_timeout(&self) -> Duration {
            Duration::from_secs(10)
        }

        fn property_sets(
            &self,
            document: &DocumentRef,
            page: Page,
        ) -> Result<DocumentRead<PropertySetList>, BackendError> {
            let Some(document) = self.find(document)? else {
                return Ok(DocumentRead::NoActiveDocument);
            };
            if !reads_properties(document.kind) {
                return Ok(DocumentRead::WrongKind { document });
            }
            let mut s = self.0.lock().unwrap();
            s.pages.push((page.offset, page.limit));
            let total = s.sets.len();
            let sets = s.sets[window(page, total)]
                .iter()
                .map(|(n, items)| PropertySetInfo {
                    name: Some(Text::new(n)),
                    count: Some(items.len()),
                })
                .collect();
            let data = PropertySetList { total, offset: page.offset, sets, unreadable: 0 };
            Ok(DocumentRead::Read { document, data })
        }

        fn properties(
            &self,
            document: &DocumentRef,
            set: &str,
            page: Page,
        ) -> Result<DocumentRead<SetLookup>, BackendError> {
            let Some(document) = self.find(document)? else {
                return Ok(DocumentRead::NoActiveDocument);
            };
            if !reads_properties(document.kind) {
                return Ok(DocumentRead::WrongKind { document });
            }
            let mut s = self.0.lock().unwrap();
            s.pages.push((page.offset, page.limit));
            let data = match s.sets.iter().find(|(n, _)| same_name(n, set)) {
                Some((name, items)) => SetLookup::Found(PropertyList {
                    set: Some(Text::new(name)),
                    total: items.len(),
                    offset: page.offset,
                    items: items[window(page, items.len())].to_vec(),
                    unreadable: 0,
                }),
                None => SetLookup::Missing {
                    names: s.sets.iter().map(|(n, _)| Some(Text::new(n))).collect(),
                    total: s.sets.len(),
                },
            };
            Ok(DocumentRead::Read { document, data })
        }

        fn variables(
            &self,
            document: &DocumentRef,
            query: &VariableQuery,
        ) -> Result<DocumentRead<VariableTable>, BackendError> {
            let Some(document) = self.find(document)? else {
                return Ok(DocumentRead::NoActiveDocument);
            };
            if !reads_variables(document.kind) {
                return Ok(DocumentRead::WrongKind { document });
            }
            let mut s = self.0.lock().unwrap();
            s.pages.push((query.offset, query.limit));
            let total = s.vars.len();
            let page = Page { offset: query.offset, limit: query.limit };
            // As the COM backend: an unreadable entry is left out (unfiltered) or cannot be
            // matched (filtered), and counted; `end` is where the next window starts.
            let readable = |v: &&VariableInfo| !s.unreadable_vars.contains(&v.position);
            let (entries, filter, unreadable, end) = match &query.filter {
                None => {
                    let range = window(page, total);
                    let end = range.end.max(query.offset);
                    let all = &s.vars[range];
                    let entries: Vec<VariableInfo> = all.iter().filter(readable).cloned().collect();
                    let unreadable = all.len().saturating_sub(entries.len());
                    (entries, None, unreadable, end)
                }
                Some(f) => {
                    let scanned = total.min(MAX_FILTER_SCAN);
                    let readable_ones: Vec<&VariableInfo> =
                        s.vars[..scanned].iter().filter(readable).collect();
                    let unreadable = scanned.saturating_sub(readable_ones.len());
                    let matches: Vec<VariableInfo> = readable_ones
                        .into_iter()
                        .filter(|v| {
                            v.name
                                .as_ref()
                                .is_some_and(|n| n.text.to_lowercase().contains(&f.to_lowercase()))
                        })
                        .cloned()
                        .collect();
                    let matched = matches.len();
                    let end =
                        matched.min(query.offset.saturating_add(query.limit)).max(query.offset);
                    let entries = matches[window(page, matched)].to_vec();
                    (entries, Some(FilterScan { scanned, matched }), unreadable, end)
                }
            };
            let data = VariableTable {
                source: VariableSource::Query,
                total,
                offset: query.offset,
                entries,
                end,
                unreadable,
                filter,
            };
            Ok(DocumentRead::Read { document, data })
        }

        // se_occurrences and se_bom are tested end to end in `live_occurrences.rs`.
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

    pub(crate) fn doc(name: &str, kind: DocumentKind, active: bool, path: &str) -> DocumentInfo {
        DocumentInfo {
            name: Some(name.to_owned()),
            kind: Some(kind),
            modified: Some(false),
            read_only: Some(false),
            active: Some(active),
            full_path: Some(path.to_owned()),
        }
    }

    pub(crate) fn prop(name: &str, value: FieldValue) -> PropertyInfo {
        PropertyInfo { name: Some(Text::new(name)), value }
    }

    pub(crate) fn var(position: usize, name: &str, value: f64) -> VariableInfo {
        VariableInfo {
            position,
            kind: Some(VariableKind::Variable),
            name: Some(Text::new(name)),
            value: FieldValue::Number(value),
            units: Some(1),
            formula: Some(Text::new("")),
            exposed: Some(false),
            expose_name: None,
        }
    }

    /// An active part, an assembly never saved, a draft and a part viewer; two property sets
    /// and three variables.
    pub(crate) fn workshop() -> Arc<StandIn> {
        let mut dim = var(1, "V7", 0.2);
        dim.kind = Some(VariableKind::from_raw(OBJECT_TYPE_DIMENSION));
        dim.formula = Some(Text::new("Width*4"));
        let mut exposed = var(2, "Angle1", 0.5);
        exposed.units = Some(2);
        exposed.exposed = Some(true);
        exposed.expose_name = Some(Text::new("Tilt"));
        Arc::new(StandIn(Mutex::new(Script {
            docs: vec![
                doc("Widget.par", DocumentKind::Part, true, "C:\\Work\\Widget.par"),
                doc("Asm1", DocumentKind::Assembly, false, ""),
                doc("Sheet.dft", DocumentKind::Draft, false, "C:\\Work\\Sheet.dft"),
                doc("Look.par", DocumentKind::PartViewer, false, "C:\\Work\\Look.par"),
            ],
            sets: vec![
                (
                    "Summary".to_owned(),
                    vec![
                        prop("Title", FieldValue::Text(Text::new("Bracket"))),
                        prop("Created", FieldValue::Date(46_024.25)),
                    ],
                ),
                (
                    "Custom".to_owned(),
                    vec![
                        prop("Supplier", FieldValue::Text(Text::new("Acme"))),
                        prop("Mass", FieldValue::Number(1.5)),
                        prop("Checked", FieldValue::Boolean(false)),
                        prop("Blob", FieldValue::Unsupported(0x2011)),
                    ],
                ),
            ],
            vars: vec![var(0, "Width", 0.05), dim, exposed],
            ..Script::default()
        })))
    }

    pub(crate) fn scratch(name: &str) -> PathBuf {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("mcp-props-{name}"));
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
async fn both_tools_are_listed_read_only_in_every_mode() {
    for (mode, count) in [(Mode::ReadOnly, 20), (Mode::Engineer, 25), (Mode::Full, 38)] {
        let client = connect("list", mode, workshop()).await;
        let tools = client.list_all_tools().await.unwrap();
        assert_eq!(tools.len(), count, "{mode:?}");
        for name in ["se_properties", "se_variables"] {
            let tool = tools.iter().find(|t| t.name == name).unwrap();
            let a = tool.annotations.as_ref().unwrap();
            assert_eq!(
                (a.read_only_hint, a.destructive_hint, a.idempotent_hint, a.open_world_hint),
                (Some(true), Some(false), Some(true), Some(false)),
                "{name}"
            );
            let schema = serde_json::to_string(&tool.input_schema).unwrap();
            assert!(schema.contains("\"document\""), "{schema}");
            assert!(schema.contains("\"offset\"") && schema.contains("\"limit\""), "{schema}");
        }
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn properties_of_the_active_document_and_of_one_set() {
    let backend = workshop();
    let client = connect("props", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    assert_eq!(
        ok(&client, "se_properties", json!({})).await,
        "Property sets of \"Widget.par\" (part): 2\n\
         - \"Summary\": 2 properties\n\
         - \"Custom\": 4 properties\n\
         Next: se_properties with `set` lists the properties of one set.\n"
    );
    assert_eq!(
        ok(&client, "se_properties", json!({"set": "CUSTOM"})).await,
        "Property set \"Custom\" of \"Widget.par\" (part): 4 properties\n\
         - \"Supplier\" = \"Acme\" (text)\n\
         - \"Mass\" = 1.5 (number)\n\
         - \"Checked\" = false (boolean)\n\
         - \"Blob\" = (unsupported type 0x2011)\n"
    );
    assert_eq!(
        ok(&client, "se_properties", json!({"set": "summary"})).await,
        "Property set \"Summary\" of \"Widget.par\" (part): 2 properties\n\
         - \"Title\" = \"Bracket\" (text)\n\
         - \"Created\" = 2026-01-02T06:00:00 (date)\n\
         Dates are the stored local time, with no time zone.\n"
    );
    // A never-saved document by name; a saved one by full path; blank arguments are absent.
    let asm = ok(&client, "se_properties", json!({"document": "ASM1", "set": " "})).await;
    assert!(asm.starts_with("Property sets of \"Asm1\" (assembly): 2\n"), "{asm}");
    let by_path = ok(&client, "se_properties", json!({"document": "c:/work/widget.par"})).await;
    assert!(by_path.starts_with("Property sets of \"Widget.par\" (part)"), "{by_path}");
    let asked = backend.0.lock().unwrap().asked.clone();
    assert_eq!(
        asked[3..],
        [
            DocumentRef::At {
                index: 1,
                name: Some("Asm1".to_owned()),
                full_path: Some(String::new())
            },
            DocumentRef::At {
                index: 0,
                name: Some("Widget.par".to_owned()),
                full_path: Some("C:\\Work\\Widget.par".to_owned())
            }
        ]
    );
    assert_eq!(
        err(&client, "se_properties", json!({"set": "Nope"})).await,
        "No property set of \"Widget.par\" (part) is named \"Nope\". Its property sets: \
         \"Summary\", \"Custom\". Set names are compared whole, ignoring case; se_properties \
         without `set` lists them."
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn the_variable_table_and_its_filter() {
    let client = connect("vars", Mode::ReadOnly, workshop()).await;
    assert_eq!(
        ok(&client, "se_variables", json!({})).await,
        "Variable table of \"Widget.par\" (part): 3 entries\n\
         Values are Solid Edge's internal values, not converted to the document's display \
         units.\n\
         - \"Width\": variable = 0.05 (units: distance)\n\
         - \"V7\": dimension = 0.2 (units: distance); formula \"Width*4\"\n\
         - \"Angle1\": variable = 0.5 (units: angle); exposed as \"Tilt\"\n"
    );
    assert_eq!(
        ok(&client, "se_variables", json!({"filter": "W", "document": "Asm1"})).await,
        "Variable table of \"Asm1\" (assembly): 1 of 3 entries match \"W\"\n\
         Values are Solid Edge's internal values, not converted to the document's display \
         units.\n\
         - \"Width\": variable = 0.05 (units: distance)\n"
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn wrong_document_types_are_errors_naming_what_works() {
    let client = connect("kinds", Mode::ReadOnly, workshop()).await;
    assert_eq!(
        err(&client, "se_variables", json!({"document": "sheet.dft"})).await,
        "\"Sheet.dft\" (draft) cannot be read by se_variables: it reads part, sheet metal and \
         assembly documents (also their weldment and synchronous types)."
    );
    let draft = ok(&client, "se_properties", json!({"document": "Sheet.dft"})).await;
    assert!(draft.starts_with("Property sets of \"Sheet.dft\" (draft): 2\n"), "{draft}");
    assert_eq!(
        err(&client, "se_properties", json!({"document": "Look.par", "set": "Custom"})).await,
        "\"Look.par\" (part viewer) cannot be read by se_properties: it reads documents of every \
         type except the viewer types and the unspecified type."
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn documents_that_cannot_be_chosen() {
    let backend = workshop();
    backend.0.lock().unwrap().docs.push(doc(
        "widget.PAR",
        DocumentKind::Part,
        false,
        "D:\\Old\\widget.PAR",
    ));
    let client = connect("choose", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    assert_eq!(
        err(&client, "se_variables", json!({"document": "Widget.par"})).await,
        "\"Widget.par\" names 2 open documents. Call again with `document` set to one of their \
         full paths:\n- C:\\Work\\Widget.par\n- D:\\Old\\widget.PAR\n"
    );
    let none = err(&client, "se_properties", json!({"document": "Bracket.par"})).await;
    assert!(
        none.starts_with("No open document is named \"Bracket.par\". Open documents: "),
        "{none}"
    );
    assert_eq!(
        err(&client, "se_properties", json!({"document": "x".repeat(3000)})).await,
        "`document` is 3000 bytes long, over the 2048-byte limit; shorten it."
    );
    assert_eq!(
        err(&client, "se_properties", json!({"set": "s".repeat(300)})).await,
        "`set` is 300 bytes long, over the 256-byte limit; shorten it."
    );
    assert_eq!(
        err(&client, "se_variables", json!({"filter": "f".repeat(300)})).await,
        "`filter` is 300 bytes long, over the 256-byte limit; shorten it."
    );
    let bad = call(&client, "se_variables", json!({"offset": "two"})).await;
    assert_eq!(bad.is_error, Some(true));
    // No active document.
    backend.0.lock().unwrap().docs.iter_mut().for_each(|d| d.active = Some(false));
    assert_eq!(
        err(&client, "se_variables", json!({})).await,
        "No document is active in Solid Edge. Give `document` (se_documents lists the open \
         documents), or open one in Solid Edge."
    );
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn pages_walk_every_row_once_under_the_cap() {
    let backend = workshop();
    let long: Vec<PropertyInfo> = (0..1200)
        .map(|i| prop(&format!("P{i:04}"), FieldValue::Text(Text::new(&"v".repeat(150)))))
        .collect();
    backend.0.lock().unwrap().sets[1].1 = long;
    let client = connect("pages", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let mut seen = Vec::new();
    let mut offset = 0usize;
    loop {
        let text = ok(&client, "se_properties", json!({"set": "Custom", "offset": offset})).await;
        assert!(text.chars().count() <= 24_000, "{}", text.chars().count());
        assert!(!text.contains("[Result cut"), "the generic cap must not cut it");
        let rows: Vec<&str> = text.lines().filter(|l| l.starts_with("- ")).collect();
        assert!(rows.iter().all(|r| r.ends_with("(text)")), "a row was cut");
        seen.extend(rows.iter().map(|r| r[3..8].to_owned()));
        offset += rows.len();
        if offset == 1200 {
            assert!(!text.contains("More:"), "{text}");
            break;
        }
        assert!(text.contains(&format!("call again with offset={offset}.\n")), "{text}");
    }
    let expected: Vec<String> = (0..1200).map(|i| format!("P{i:04}")).collect();
    assert_eq!(seen, expected, "every property exactly once, in order");
    // The limit is clamped to 500 and at least 1; the default is 100.
    let _ = ok(&client, "se_variables", json!({"limit": 5000})).await;
    let _ = ok(&client, "se_variables", json!({"limit": 0})).await;
    let _ = ok(&client, "se_variables", json!({})).await;
    let pages = backend.0.lock().unwrap().pages.clone();
    assert_eq!(pages[pages.len() - 3..], [(0, 500), (0, 1), (0, 100)]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn odd_names_and_values_are_escaped_and_cut() {
    let backend = workshop();
    {
        let mut s = backend.0.lock().unwrap();
        s.sets = vec![(
            "Odd\u{7}\"set\"".to_owned(),
            vec![
                prop("Mirror\u{202e}", FieldValue::Text(Text::new("line\nbreak"))),
                prop(&"N".repeat(300), FieldValue::Text(Text::new(&"x".repeat(5000)))),
                prop("Nothing", FieldValue::Empty),
            ],
        )];
        s.vars = vec![var(0, "Tab\there", 1.0)];
    }
    let client = connect("odd", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let text = ok(&client, "se_properties", json!({"set": "odd\u{7}\"SET\""})).await;
    assert!(text.starts_with("Property set \"Odd\\u{7}\\\"set\\\"\" of "), "{text}");
    assert!(text.contains("- \"Mirror\\u{202e}\" = \"line\\u{a}break\" (text)\n"), "{text}");
    assert!(
        text.contains(&format!(
            "- \"{}... (300 characters in all)\" = \"{}... (5000 characters in all)\" (text)\n",
            "N".repeat(260),
            "x".repeat(1000)
        )),
        "{text}"
    );
    assert!(text.contains("- \"Nothing\" = empty\n"), "{text}");
    assert!(text.chars().all(|c| !c.is_control() || c == '\n'), "{text:?}");
    let vars = ok(&client, "se_variables", json!({})).await;
    assert!(vars.contains("- \"Tab\\u{9}here\": variable = 1"), "{vars}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn not_running_busy_and_timeout() {
    let backend = workshop();
    backend.0.lock().unwrap().fail =
        Some(BackendError::NotRunning { detail: "no running Solid Edge to attach to".into() });
    let client = connect("fail", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let expected = "Solid Edge is not running (no running Solid Edge to attach to). Start Solid \
                    Edge, then try again; this server never starts it.";
    assert_eq!(err(&client, "se_properties", json!({})).await, expected);
    assert_eq!(err(&client, "se_variables", json!({"document": "Widget.par"})).await, expected);
    {
        let mut s = backend.0.lock().unwrap();
        s.fail =
            Some(BackendError::Busy { detail: "it refused Property.Value for 9000 ms".into() });
        s.dialog = Some(DialogInfo::Modal {
            title: "Options".into(),
            title_cut: false,
            class: "#32770".into(),
        });
    }
    assert_eq!(
        err(&client, "se_properties", json!({"set": "Custom"})).await,
        "Solid Edge is busy (it refused Property.Value for 9000 ms). Solid Edge is showing a \
         dialog titled \"Options\" (window class #32770); close it, then try again."
    );
    {
        let mut s = backend.0.lock().unwrap();
        s.fail = Some(BackendError::Timeout {
            what: "Variable.Formula".into(),
            waited: Duration::from_millis(10_000),
        });
        s.dialog = Some(DialogInfo::None);
    }
    assert_eq!(
        err(&client, "se_variables", json!({})).await,
        "Solid Edge did not answer Variable.Formula within 10000 ms (SE_MCP_TIMEOUT_MS). No \
         dialog was detected; it may be busy with a long operation. Try again when it is idle."
    );
    // The next call recovers.
    backend.0.lock().unwrap().fail = None;
    assert!(ok(&client, "se_variables", json!({})).await.starts_with("Variable table of "));
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn a_document_replaced_between_the_list_and_the_read_is_refused() {
    let backend = workshop();
    let other = doc("Other.par", DocumentKind::Part, true, "C:\\Work\\Other.par");
    backend.0.lock().unwrap().replace_after_list = Some((0, other));
    let client =
        connect("replaced", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    assert_eq!(
        err(&client, "se_variables", json!({"document": "Widget.par"})).await,
        "Not found: the document listed there (the documents changed while reading; call again)."
    );
    // The active document is read as it is now, without a position to check.
    let active = ok(&client, "se_variables", json!({})).await;
    assert!(active.starts_with("Variable table of \"Other.par\" (part)"), "{active}");
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn variable_pages_walk_every_readable_entry_once_across_unreadable_ones() {
    let backend = workshop();
    {
        let mut s = backend.0.lock().unwrap();
        s.vars = (0..9).map(|i| var(i, &format!("E{i}"), 1.0)).collect();
        // The first entry, and a whole window (positions 4 and 5 with limit 2), unreadable.
        s.unreadable_vars = vec![0, 4, 5];
    }
    let client =
        connect("var-pages", Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let mut seen = Vec::new();
    let mut offsets = Vec::new();
    let mut offset = 0usize;
    loop {
        offsets.push(offset);
        let text = ok(&client, "se_variables", json!({"limit": 2, "offset": offset})).await;
        seen.extend(text.lines().filter(|l| l.starts_with("- ")).map(|l| l[3..5].to_owned()));
        let Some(at) = text.find("call again with offset=") else { break };
        let rest = &text[at + "call again with offset=".len()..];
        offset = rest[..rest.find('.').unwrap()].parse().unwrap();
        assert!(offsets.len() < 10, "{text}");
    }
    assert_eq!(offsets, [0, 2, 4, 6, 8]);
    assert_eq!(seen, ["E1", "E2", "E3", "E6", "E7", "E8"], "no repeat and no gap");
    client.cancel().await.unwrap();
}
