// SPDX-License-Identifier: MIT OR Apache-2.0
//! The data-file reads against a scripted [`Automation`] double: settings by constant, a material
//! table with invented libraries and materials, every call logged and every object counted, so
//! the tests see which constants were sent and that the table is released. Every name and path
//! is invented.

use se_com::automation::{Access, AutomationError, CallOutputs, Handle};
use std::collections::HashMap;
use std::sync::Mutex;

use super::*;
use crate::backend::DialogInfo;
use crate::backend::data_files::{LOCATIONS, LibraryRead, LocationSet, MaterialsRead};

const DISP_E_MEMBERNOTFOUND: i32 = 0x8002_0003_u32 as i32;

fn refused() -> AutomationError {
    AutomationError::MemberNotFound {
        member: "x".to_owned(),
        access: Access::Call,
        hresult: DISP_E_MEMBERNOTFOUND,
    }
}

/// One invented library: its name and its materials with their densities (`None`: refused).
type Library = (&'static str, Vec<(&'static str, Option<f64>)>);

/// The scripted Solid Edge.
#[derive(Default)]
struct Fake {
    running: bool,
    /// Answers of `GetGlobalParameter` by constant; a constant not here is refused.
    settings: HashMap<i64, Value>,
    /// The libraries; `None` refuses the material table.
    libraries: Option<Vec<Library>>,
    /// A library whose listing is refused.
    refused_library: Option<&'static str>,
    log: Mutex<Vec<String>>,
    live: Mutex<Vec<Handle>>,
}

impl Fake {
    fn log(&self) -> Vec<String> {
        self.log.lock().unwrap().clone()
    }

    fn not_running(&self) -> Result<(), AutomationError> {
        if self.running {
            return Ok(());
        }
        Err(AutomationError::NotRunning { prog_id: "SolidEdge.Application".to_owned() })
    }

    fn library(&self, name: &str) -> Option<&Library> {
        self.libraries.as_ref()?.iter().find(|(library, _)| *library == name)
    }

    fn text(args: &[Argument], at: usize) -> String {
        match args.get(at) {
            Some(Argument::Value(Value::Str(text))) => text.clone(),
            other => panic!("expected text at {at}, got {other:?}"),
        }
    }

    fn table_call(&self, name: &str, args: &[Argument]) -> Result<Vec<Value>, AutomationError> {
        match name {
            "GetMaterialLibraryList" => {
                let names: Vec<Value> = self
                    .libraries
                    .iter()
                    .flatten()
                    .map(|(library, _)| Value::Str((*library).to_owned()))
                    .collect();
                let count = i64::try_from(names.len()).unwrap();
                Ok(vec![Value::Array(names), Value::Int(count)])
            }
            "GetMaterialListFromLibrary" => {
                let library = Self::text(args, 0);
                if self.refused_library == Some(library.as_str()) {
                    return Err(refused());
                }
                let materials = &self.library(&library).unwrap().1;
                if materials.is_empty() {
                    return Ok(vec![Value::Int(0), Value::Empty]);
                }
                let names =
                    materials.iter().map(|(name, _)| Value::Str((*name).to_owned())).collect();
                Ok(vec![Value::Int(i64::try_from(materials.len()).unwrap()), Value::Array(names)])
            }
            "GetMaterialPropValueFromLibrary" => {
                assert_eq!(args.get(2), Some(&Argument::Value(Value::Int(23))));
                let (material, library) = (Self::text(args, 0), Self::text(args, 1));
                let materials = &self.library(&library).unwrap().1;
                match materials.iter().find(|(name, _)| *name == material).unwrap().1 {
                    Some(density) => Ok(vec![Value::Float(density)]),
                    None => Err(refused()),
                }
            }
            other => panic!("unexpected table call {other}"),
        }
    }
}

impl Automation for Fake {
    fn get(&self, _: Target, name: &str, _: &[Value]) -> Result<Value, AutomationError> {
        panic!("unexpected get {name}")
    }

    fn call(&self, target: Target, name: &str, _: &[Value]) -> Result<Value, AutomationError> {
        self.not_running()?;
        assert_eq!((target, name), (Target::Root, "GetMaterialTable"));
        self.log.lock().unwrap().push(name.to_owned());
        if self.libraries.is_none() {
            return Err(refused());
        }
        let handle: Handle = "obj-1-1-1-1".parse().unwrap();
        self.live.lock().unwrap().push(handle);
        Ok(Value::Object(handle))
    }

    fn call_by_ref(
        &self,
        target: Target,
        name: &str,
        args: &[Argument],
    ) -> Result<CallOutputs, AutomationError> {
        self.not_running()?;
        let outputs = if name == "GetGlobalParameter" {
            assert_eq!(target, Target::Root);
            let Some(Argument::Value(Value::Int(constant))) = args.first() else {
                panic!("no constant in {args:?}")
            };
            assert_eq!(args.get(1), Some(&output(ByRefElement::Variant)));
            self.log.lock().unwrap().push(format!("{name}({constant})"));
            vec![self.settings.get(constant).cloned().ok_or_else(refused)?]
        } else {
            assert!(matches!(target, Target::Object(_)), "{name} on {target:?}");
            self.log.lock().unwrap().push(name.to_owned());
            self.table_call(name, args)?
        };
        Ok(CallOutputs { value: Value::Empty, outputs })
    }

    fn release(&self, handle: Handle) -> Result<(), AutomationError> {
        self.live.lock().unwrap().retain(|h| *h != handle);
        Ok(())
    }

    fn dialog(&self) -> DialogInfo {
        DialogInfo::None
    }
}

/// Run one read on `fake`; every object must be released afterwards.
fn read(fake: &Fake, request: DataFilesRequest) -> Result<DataFilesRead, BackendError> {
    let (mut leftover, mut item) = (Vec::new(), None);
    let result = {
        let mut reader = Reader::new(fake, &mut leftover, &mut item);
        read_data_files(&mut reader, &request)
    };
    assert!(fake.live.lock().unwrap().is_empty(), "an object was not released");
    result
}

fn running() -> Fake {
    Fake { running: true, ..Fake::default() }
}

const ALL: DataFilesRequest = DataFilesRequest { locations: LocationSet::All, materials: true };

#[test]
fn only_the_listed_constants_are_sent_and_never_the_system_information() {
    let mut fake = running();
    fake.settings.insert(265, Value::Str("  C:\\Data\\Materials.mtl ".to_owned()));
    fake.settings.insert(498, Value::Str(String::new()));
    fake.settings.insert(53, Value::Empty);
    fake.settings.insert(23, Value::Int(4));
    let only_locations = DataFilesRequest { locations: LocationSet::All, materials: false };
    let read = read(&fake, only_locations).unwrap();
    let sent: Vec<String> = fake.log();
    let expected: Vec<String> =
        LOCATIONS.iter().map(|l| format!("GetGlobalParameter({})", l.constant)).collect();
    assert_eq!(sent, expected);
    assert!(!sent.iter().any(|line| line == "GetGlobalParameter(46)"));
    assert!(read.materials.is_none());
    let value = |constant: i64| {
        read.locations.iter().find(|l| l.location.constant == constant).unwrap().value.clone()
    };
    assert_eq!(value(265), LocationValue::Path("C:\\Data\\Materials.mtl".to_owned()));
    assert_eq!(value(498), LocationValue::NotSet);
    assert_eq!(value(53), LocationValue::NotSet);
    assert!(matches!(value(23), LocationValue::Refused(r) if r.contains("not text")));
    assert!(matches!(value(24), LocationValue::Refused(r) if r.contains("GetGlobalParameter")));
}

#[test]
fn the_hole_set_reads_one_constant_and_none_reads_no_setting() {
    let fake = running();
    let holes = DataFilesRequest { locations: LocationSet::HoleFolder, materials: false };
    assert_eq!(read(&fake, holes).unwrap().locations.len(), 1);
    assert_eq!(fake.log(), ["GetGlobalParameter(498)"]);
    let fake = Fake { libraries: Some(Vec::new()), ..running() };
    let materials = DataFilesRequest { locations: LocationSet::None, materials: true };
    let read = read(&fake, materials).unwrap();
    assert!(read.locations.is_empty());
    assert_eq!(read.materials, Some(MaterialsRead::Read { libraries: Vec::new() }));
    assert!(fake.log().iter().all(|line| !line.starts_with("GetGlobalParameter")));
}

#[test]
fn not_running_fails_the_call_on_the_first_read() {
    let fake = Fake::default();
    let error = read(&fake, ALL).unwrap_err();
    assert!(matches!(error, BackendError::NotRunning { .. }), "{error:?}");
    let materials = DataFilesRequest { locations: LocationSet::None, materials: true };
    assert!(matches!(read(&fake, materials), Err(BackendError::NotRunning { .. })));
}

#[test]
fn libraries_count_materials_without_density_and_an_empty_library_is_empty() {
    let fake = Fake {
        libraries: Some(vec![
            ("Metals", vec![("Alloy A", Some(7.8)), ("Alloy B", Some(0.0)), ("Alloy C", None)]),
            ("Empty", Vec::new()),
            ("Locked", vec![("Resin", Some(1.2))]),
        ]),
        refused_library: Some("Locked"),
        ..running()
    };
    let materials = DataFilesRequest { locations: LocationSet::None, materials: true };
    let Some(MaterialsRead::Read { libraries }) = read(&fake, materials).unwrap().materials else {
        panic!("the libraries were not read")
    };
    let reads: Vec<(&str, &LibraryRead)> =
        libraries.iter().map(|l| (l.name.as_str(), &l.read)).collect();
    assert_eq!(
        reads[0],
        (
            "Metals",
            &LibraryRead::Read {
                materials: 3,
                without_density: vec!["Alloy B".to_owned()],
                unreadable: vec!["Alloy C".to_owned()],
            }
        )
    );
    assert_eq!(
        reads[1],
        (
            "Empty",
            &LibraryRead::Read {
                materials: 0,
                without_density: Vec::new(),
                unreadable: Vec::new()
            }
        )
    );
    assert!(matches!(
        reads[2],
        ("Locked", LibraryRead::Unreadable { reason }) if reason.contains("GetMaterialListFromLibrary")
    ));
}

#[test]
fn a_refused_material_table_is_a_finding_not_an_error() {
    let fake = running();
    let materials = DataFilesRequest { locations: LocationSet::None, materials: true };
    let read = read(&fake, materials).unwrap();
    assert!(matches!(
        read.materials,
        Some(MaterialsRead::Unreadable { reason }) if reason.contains("GetMaterialTable")
    ));
}
