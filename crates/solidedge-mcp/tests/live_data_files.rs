// SPDX-License-Identifier: MIT OR Apache-2.0
//! `se_data_files` end to end through rmcp's client, against a stand-in [`Backend`] that answers
//! the data file settings from a script and a fake disk, so no Solid Edge is needed. Also the
//! workbook reader on small `.xlsx` files the test writes by hand (stored zip entries, inline
//! strings). Every name and path is invented.

mod common;

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rmcp::model::{CallToolRequestParams, CallToolResult};
use rmcp::service::RunningService;
use rmcp::{RoleClient, ServiceExt};
use serde_json::{Value, json};
use solidedge_mcp::backend::data_files::files::{DataFs, DiskFs, Found};
use solidedge_mcp::backend::data_files::holes::{HoleFinding, check_workbook};
use solidedge_mcp::backend::data_files::layout::PITCH;
use solidedge_mcp::backend::data_files::place::DriveTypes;
use solidedge_mcp::backend::data_files::workbook::Workbook;
use solidedge_mcp::backend::data_files::{
    DataFilesRead, DataFilesRequest, LOCATIONS, LocationRead, LocationSet, LocationValue,
    MaterialsRead,
};
use solidedge_mcp::backend::{Backend, BackendError};
use solidedge_mcp::live::data_files::Disk;
use solidedge_mcp::mode::Mode;
use solidedge_mcp::server::{SdkSettings, ServerOptions, SolidEdgeServer};

#[cfg(test)]
#[path = "live_data_files/stand_in.rs"]
mod stand_in;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    pub(crate) use super::stand_in::{Script, StandIn};
    use super::*;

    /// A disk where the listed paths are readable and every other one is missing.
    #[derive(Default)]
    pub(crate) struct FakeFs {
        pub(crate) readable: Vec<String>,
        pub(crate) books: HashMap<String, Vec<String>>,
    }

    impl DataFs for FakeFs {
        fn probe(&self, path: &Path) -> Found {
            let key = path.to_string_lossy().into_owned();
            if self.readable.contains(&key) { Found::Readable } else { Found::Missing }
        }

        fn file_names(&self, folder: &Path) -> io::Result<Vec<String>> {
            let key = folder.to_string_lossy().into_owned();
            self.books.get(&key).cloned().ok_or_else(|| io::Error::other("not scripted"))
        }

        fn workbook(&self, _: &Path) -> Result<Workbook, String> {
            Ok(Workbook::default())
        }
    }

    /// Drive types: Z: is a network drive.
    pub(crate) struct NetworkZ;

    impl DriveTypes for NetworkZ {
        fn is_remote(&self, letter: char) -> bool {
            letter.eq_ignore_ascii_case(&'Z')
        }
    }

    /// Every location set: the material table file on Z:, the hole folder on C:, the rest
    /// not set.
    pub(crate) fn settings() -> DataFilesRead {
        let locations = LOCATIONS
            .iter()
            .map(|&location| {
                let value = match location.constant {
                    265 => LocationValue::Path("Z:\\Shared\\materials.mtl".to_owned()),
                    498 => LocationValue::Path("C:\\Holes".to_owned()),
                    _ => LocationValue::NotSet,
                };
                LocationRead { location, value }
            })
            .collect();
        DataFilesRead { locations, materials: Some(MaterialsRead::Read { libraries: Vec::new() }) }
    }

    pub(crate) fn stand_in(read: DataFilesRead) -> Arc<StandIn> {
        Arc::new(StandIn(Mutex::new(Script { read, ..Script::default() })))
    }

    pub(crate) fn fake_disk() -> Disk {
        let fs = FakeFs {
            readable: vec!["C:\\Holes".to_owned(), "Z:\\Shared\\materials.mtl".to_owned()],
            books: HashMap::from([("C:\\Holes".to_owned(), vec!["Metric.xlsx".to_owned()])]),
        };
        Disk { files: Arc::new(fs), drives: Arc::new(NetworkZ), timeout: Duration::from_secs(5) }
    }

    pub(crate) async fn connect(
        mode: Mode,
        backend: Arc<dyn Backend>,
    ) -> RunningService<RoleClient, ()> {
        let (client_io, server_io) = tokio::io::duplex(1 << 20);
        let options = ServerOptions {
            index: std::env::temp_dir().join("solidedge-mcp-data-files-none.db"),
            build_command: "solidedge-mcp index build".to_owned(),
            mode,
            sdk: SdkSettings::default(),
            audit: solidedge_mcp::audit::AuditSetting::Off,
        };
        let server = SolidEdgeServer::with_backend(options, backend).with_data_disk(fake_disk());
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
        let request = CallToolRequestParams::new("se_data_files".to_owned()).with_arguments(args);
        client.call_tool(request).await.unwrap()
    }

    pub(crate) fn text(result: &CallToolResult) -> String {
        result
            .content
            .iter()
            .filter_map(|c| c.as_text().map(|t| t.text.clone()))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// A stored-zip `.xlsx` with `sheets`, each a name and its cells as (reference, text).
    /// Texts that parse as numbers are written as numbers, the rest as inline strings.
    pub(crate) fn xlsx(sheets: &[(&str, &[(&str, &str)])]) -> Vec<u8> {
        let main = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
        let rel = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        let pkg = "http://schemas.openxmlformats.org/package/2006/relationships";
        let mut listed = String::new();
        let mut rels = String::new();
        let mut parts: Vec<(String, Vec<u8>)> = Vec::new();
        for (at, (name, cells)) in sheets.iter().enumerate() {
            let n = at.saturating_add(1);
            listed.push_str(&format!("<sheet name=\"{name}\" sheetId=\"{n}\" r:id=\"rId{n}\"/>"));
            rels.push_str(&format!(
                "<Relationship Id=\"rId{n}\" Type=\"{rel}/worksheet\" \
                 Target=\"worksheets/sheet{n}.xml\"/>"
            ));
            parts
                .push((format!("xl/worksheets/sheet{n}.xml"), sheet_xml(main, cells).into_bytes()));
        }
        let content_types = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml\"/></Types>";
        let root_rels = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships xmlns=\"{pkg}\"><Relationship \
             Id=\"rId1\" Type=\"{rel}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"
        );
        let workbook = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><workbook xmlns=\"{main}\" \
             xmlns:r=\"{rel}\"><sheets>{listed}</sheets></workbook>"
        );
        let workbook_rels = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><Relationships \
             xmlns=\"{pkg}\">{rels}</Relationships>"
        );
        let mut entries: Vec<(String, Vec<u8>)> = vec![
            ("[Content_Types].xml".to_owned(), content_types.as_bytes().to_vec()),
            ("_rels/.rels".to_owned(), root_rels.into_bytes()),
            ("xl/workbook.xml".to_owned(), workbook.into_bytes()),
            ("xl/_rels/workbook.xml.rels".to_owned(), workbook_rels.into_bytes()),
        ];
        entries.extend(parts);
        let borrowed: Vec<(&str, &[u8])> =
            entries.iter().map(|(n, d)| (n.as_str(), d.as_slice())).collect();
        common::zip_bytes(&borrowed)
    }

    /// One worksheet's XML: one `<row>` per row number met, cells in the order given.
    fn sheet_xml(main: &str, cells: &[(&str, &str)]) -> String {
        let mut rows: Vec<(u32, String)> = Vec::new();
        for (reference, text) in cells {
            let row: u32 = reference.trim_start_matches(char::is_alphabetic).parse().unwrap();
            let cell = if text.parse::<f64>().is_ok() {
                format!("<c r=\"{reference}\"><v>{text}</v></c>")
            } else {
                format!("<c r=\"{reference}\" t=\"inlineStr\"><is><t>{text}</t></is></c>")
            };
            match rows.iter_mut().find(|(r, _)| *r == row) {
                Some((_, xml)) => xml.push_str(&cell),
                None => rows.push((row, cell)),
            }
        }
        rows.sort_by_key(|(r, _)| *r);
        let body: String =
            rows.iter().map(|(r, xml)| format!("<row r=\"{r}\">{xml}</row>")).collect();
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><worksheet \
             xmlns=\"{main}\"><sheetData>{body}</sheetData></worksheet>"
        )
    }
}

use support::*;

#[tokio::test]
async fn se_data_files_is_a_read_tool_in_every_mode() {
    for (mode, count) in [(Mode::ReadOnly, 23), (Mode::Engineer, 28), (Mode::Full, 42)] {
        let client = connect(mode, stand_in(settings())).await;
        let tools = client.list_all_tools().await.unwrap();
        assert_eq!(tools.len(), count, "{mode:?}");
        let tool = tools.iter().find(|t| t.name == "se_data_files").unwrap();
        let a = tool.annotations.as_ref().unwrap();
        assert_eq!(
            (a.read_only_hint, a.destructive_hint, a.idempotent_hint, a.open_world_hint),
            (Some(true), Some(false), Some(true), Some(false))
        );
        let schema = Value::Object((*tool.input_schema).clone());
        assert_eq!(schema["properties"]["limit"]["maximum"], json!(200));
        let check = schema.to_string();
        for word in ["\"locations\"", "\"holes\"", "\"materials\"", "\"all\""] {
            assert!(check.contains(word), "{word} missing from {check}");
        }
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn every_section_answers_with_the_network_finding() {
    let backend = stand_in(settings());
    let client = connect(Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
    let result = call(&client, json!({})).await;
    let answer = text(&result);
    assert_ne!(result.is_error, Some(true), "{answer}");
    for line in [
        "Locations:\n- Admin options file: not set\n",
        "- Material table file: \"Z:\\Shared\\materials.mtl\" (network, ok)\n",
        "- Hole database folder: \"C:\\Holes\" (local, ok)\n",
        "Hole database:\n- Folder: \"C:\\Holes\" (local, ok)\n- \"Metric.xlsx\": 6 findings\n",
        "Materials:\n- No material libraries.\n",
        "Material table file \"Z:\\Shared\\materials.mtl\" is on a network drive",
        "Summary: 1 network location, 6 missing sheets.\n",
    ] {
        assert!(answer.contains(line), "{line}\n{answer}");
    }
    let asked = backend.0.lock().unwrap().asked.clone();
    assert_eq!(asked, [DataFilesRequest { locations: LocationSet::All, materials: true }]);
    client.cancel().await.unwrap();
}

#[tokio::test]
async fn each_check_asks_only_what_it_needs() {
    for (check, locations, materials, shown, hidden) in [
        ("holes", LocationSet::HoleFolder, false, "Hole database:", "Locations:"),
        ("materials", LocationSet::None, true, "Materials:", "Hole database:"),
        ("locations", LocationSet::All, false, "Locations:", "Materials:"),
    ] {
        let backend = stand_in(settings());
        let client = connect(Mode::ReadOnly, Arc::clone(&backend) as Arc<dyn Backend>).await;
        let answer = text(&call(&client, json!({"check": check})).await);
        assert!(answer.contains(shown) && !answer.contains(hidden), "{check}: {answer}");
        let asked = backend.0.lock().unwrap().asked.clone();
        assert_eq!(asked, [DataFilesRequest { locations, materials }], "{check}");
        client.cancel().await.unwrap();
    }
}

#[tokio::test]
async fn not_running_is_refused_like_the_other_live_reads_and_bad_arguments_too() {
    let backend = stand_in(settings());
    backend.0.lock().unwrap().fail =
        Some(BackendError::NotRunning { detail: "no running Solid Edge to attach to".into() });
    let client = connect(Mode::ReadOnly, backend).await;
    let result = call(&client, json!({"check": "all"})).await;
    assert_eq!(result.is_error, Some(true));
    assert_eq!(
        text(&result),
        "Solid Edge is not running (no running Solid Edge to attach to). Start Solid Edge, then \
         try again; this server never starts it."
    );
    let Value::Object(args) = json!({"check": "everything"}) else { panic!() };
    let refused = client
        .call_tool(CallToolRequestParams::new("se_data_files".to_owned()).with_arguments(args))
        .await;
    assert!(refused.is_err() || refused.unwrap().is_error == Some(true));
    client.cancel().await.unwrap();
}

#[test]
fn the_workbook_reader_lays_sheets_out_from_a1_and_feeds_the_checks() {
    let dir = common::scratch("data-files-xlsx");
    let path = dir.join("Invented.xlsx");
    let threaded: [(&str, &str); 5] = [
        ("A1", "Thread Type - Standard(1), Straight(2) or Tapered(3)"),
        ("B1", "Sub Type"),
        ("C1", "ThreadFamily"),
        ("D1", "Size"),
        ("E1", "Nominal Diameter"),
    ];
    let instructions: &[(&str, &str)] = &[("B3", "Invented notes")];
    let units: &[(&str, &str)] = &[("A1", "mm")];
    let bytes = xlsx(&[
        ("Instructions", instructions),
        ("Units", units),
        ("Threaded", threaded.as_slice()),
    ]);
    std::fs::write(&path, bytes).unwrap();
    let book = DiskFs.workbook(&path).unwrap();
    let names: Vec<&str> = book.sheets.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Instructions", "Units", "Threaded"]);
    assert_eq!(book.sheets[0].cell(2, 1), "Invented notes");
    assert_eq!(book.sheets[0].cell(0, 0), "");
    assert_eq!(book.sheets[1].cell(0, 0), "mm");
    assert_eq!(book.sheets[2].cell(0, 3), "Size");
    let findings = check_workbook(&book);
    assert!(findings.contains(&HoleFinding::MissingSheet { sheet: "Simple" }), "{findings:?}");
    let missing = findings.iter().find_map(|f| match f {
        HoleFinding::MissingColumns { sheet: "Threaded", columns } => Some(columns.clone()),
        _ => None,
    });
    assert!(missing.unwrap().contains(&PITCH));
    assert!(!findings.iter().any(|f| matches!(f, HoleFinding::BadUnits { .. })));
    assert_eq!(DiskFs.probe(&path), Found::Readable);
    assert_eq!(DiskFs.probe(&dir.join("absent.xlsx")), Found::Missing);
    assert!(DiskFs.workbook(&dir.join("absent.xlsx")).is_err());
    std::fs::write(dir.join("not-a-workbook.xlsx"), b"plain text").unwrap();
    assert!(DiskFs.workbook(&dir.join("not-a-workbook.xlsx")).is_err());
    let mut listed = DiskFs.file_names(&dir).unwrap();
    listed.sort();
    assert_eq!(listed, ["Invented.xlsx", "not-a-workbook.xlsx"]);
}
