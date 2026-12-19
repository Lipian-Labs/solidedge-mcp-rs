// SPDX-License-Identifier: MIT OR Apache-2.0
//! The material libraries through Solid Edge's material table. The library files are binary, so
//! they are never read from disk.
//!
//! # Members used
//!
//! Measured on Solid Edge 2026; all are reads.
//!
//! - `Application.GetMaterialTable()`: a method that answers the material table object.
//! - `MaterialTable.GetMaterialLibraryList(out names, out count)`: the names as a `VARIANT`
//!   holding an array of strings, the count as a `long`.
//! - `MaterialTable.GetMaterialListFromLibrary(library, out count, out names)`: an empty library
//!   answers count 0 and no array, which is read as no materials, not as a failure.
//! - `MaterialTable.GetMaterialPropValueFromLibrary(material, library, 23, out value)`: the
//!   density (property 23) as a `VARIANT`; a material with no density answers 0.0.
//!
//! The table object is released before this returns.

use se_com::automation::{Argument, ByRefElement, Handle, Target, Value};

use super::super::{Automation, Reader, degrades, fatal};
use super::{call_outputs, output};
use crate::backend::BackendError;
use crate::backend::data_files::materials::{
    DENSITY_PROPERTY, LibraryRead, MaterialLibrary, MaterialsRead, has_density,
};

/// The method that answers the material table.
const GET_MATERIAL_TABLE: &str = "GetMaterialTable";
/// It, for errors.
const GET_MATERIAL_TABLE_WHAT: &str = "Application.GetMaterialTable";
/// The library list: the method and its name for errors.
const LIBRARY_LIST: (&str, &str) =
    ("GetMaterialLibraryList", "MaterialTable.GetMaterialLibraryList");
/// One library's materials.
const MATERIAL_LIST: (&str, &str) =
    ("GetMaterialListFromLibrary", "MaterialTable.GetMaterialListFromLibrary");
/// One property of one material.
const PROPERTY_VALUE: (&str, &str) =
    ("GetMaterialPropValueFromLibrary", "MaterialTable.GetMaterialPropValueFromLibrary");

/// One material's density, as read.
enum Density {
    /// A positive number.
    Set,
    /// Zero, empty or not positive.
    Unset,
    /// Refused, or not a number.
    Unread,
}

/// The material table, recorded by the reader; `Ok(Err(reason))` when Solid Edge refused it.
fn material_table<A: Automation>(
    reader: &mut Reader<'_, A>,
) -> Result<Result<Handle, String>, BackendError> {
    reader.reads = reader.reads.saturating_add(1);
    match reader.auto.call(Target::Root, GET_MATERIAL_TABLE, &[]) {
        Ok(value) => {
            reader.track(&value);
            Ok(match value {
                Value::Object(handle) => Ok(handle),
                _ => Err("Solid Edge answered no material table".to_owned()),
            })
        }
        Err(error) if degrades(&error) => {
            Ok(Err(format!("Solid Edge refused {GET_MATERIAL_TABLE}: {error}")))
        }
        Err(error) => Err(fatal(error, GET_MATERIAL_TABLE_WHAT)),
    }
}

/// The texts of an output that holds an array of strings (or one string); none for an empty
/// output.
fn texts(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                Value::Str(text) => Some(text.clone()),
                _ => None,
            })
            .collect(),
        Some(Value::Str(text)) if !text.is_empty() => vec![text.clone()],
        _ => Vec::new(),
    }
}

/// The names of the libraries.
fn library_names<A: Automation>(
    reader: &mut Reader<'_, A>,
    table: Handle,
) -> Result<Result<Vec<String>, String>, BackendError> {
    let args = [output(ByRefElement::Variant), output(ByRefElement::I32)];
    let answer = call_outputs(reader, table.into(), LIBRARY_LIST, &args)?;
    Ok(answer.map(|outputs| texts(outputs.first())))
}

/// The names of the materials of `library`.
fn material_names<A: Automation>(
    reader: &mut Reader<'_, A>,
    table: Handle,
    library: &str,
) -> Result<Result<Vec<String>, String>, BackendError> {
    let args = [
        Argument::Value(Value::Str(library.to_owned())),
        output(ByRefElement::I32),
        output(ByRefElement::Variant),
    ];
    let answer = call_outputs(reader, table.into(), MATERIAL_LIST, &args)?;
    Ok(answer.map(|outputs| texts(outputs.get(1))))
}

/// What a density output means.
fn density_of(value: Option<&Value>) -> Density {
    let number = match value {
        Some(Value::Float(number)) => *number,
        #[allow(clippy::cast_precision_loss)]
        Some(Value::Int(number)) => *number as f64,
        Some(Value::Empty | Value::Null) | None => return Density::Unset,
        _ => return Density::Unread,
    };
    if has_density(number) { Density::Set } else { Density::Unset }
}

/// The density of `material` in `library`.
fn density<A: Automation>(
    reader: &mut Reader<'_, A>,
    table: Handle,
    (material, library): (&str, &str),
) -> Result<Density, BackendError> {
    let args = [
        Argument::Value(Value::Str(material.to_owned())),
        Argument::Value(Value::Str(library.to_owned())),
        Argument::Value(Value::Int(DENSITY_PROPERTY)),
        output(ByRefElement::Variant),
    ];
    Ok(match call_outputs(reader, table.into(), PROPERTY_VALUE, &args)? {
        Ok(outputs) => density_of(outputs.first()),
        Err(_) => Density::Unread,
    })
}

/// One library: its materials and which have no density.
fn read_library<A: Automation>(
    reader: &mut Reader<'_, A>,
    table: Handle,
    library: &str,
) -> Result<LibraryRead, BackendError> {
    let names = match material_names(reader, table, library)? {
        Ok(names) => names,
        Err(reason) => return Ok(LibraryRead::Unreadable { reason }),
    };
    let mut without_density = Vec::new();
    let mut unreadable = Vec::new();
    for material in &names {
        match density(reader, table, (material.as_str(), library))? {
            Density::Set => {}
            Density::Unset => without_density.push(material.clone()),
            Density::Unread => unreadable.push(material.clone()),
        }
    }
    Ok(LibraryRead::Read { materials: names.len(), without_density, unreadable })
}

/// Every library of `table`.
fn read_libraries<A: Automation>(
    reader: &mut Reader<'_, A>,
    table: Handle,
) -> Result<MaterialsRead, BackendError> {
    let names = match library_names(reader, table)? {
        Ok(names) => names,
        Err(reason) => return Ok(MaterialsRead::Unreadable { reason }),
    };
    let mut libraries = Vec::with_capacity(names.len());
    for name in names {
        let read = read_library(reader, table, &name)?;
        libraries.push(MaterialLibrary { name, read });
    }
    Ok(MaterialsRead::Read { libraries })
}

/// The material libraries, each with its materials and which have no density.
///
/// # Errors
///
/// Only those that fail every read (not running, busy, timeout, lost connection).
pub(super) fn read_materials<A: Automation>(
    reader: &mut Reader<'_, A>,
) -> Result<MaterialsRead, BackendError> {
    let table = match material_table(reader)? {
        Ok(table) => table,
        Err(reason) => return Ok(MaterialsRead::Unreadable { reason }),
    };
    let read = read_libraries(reader, table);
    reader.release(table);
    read
}
