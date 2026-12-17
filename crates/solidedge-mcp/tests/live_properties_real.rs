// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: `se_properties` and `se_variables` through the COM backend against the Solid
//! Edge running on this machine, if any.
//!
//! `cargo test -p solidedge-mcp --test live_properties_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge, never opens, closes, saves or activates a document and puts
//! nothing. It reads the members listed in the backend's `properties` and `variables` modules:
//! gets, plus the method calls `Item(index)` of the property-set, property-set and variable
//! collections and `Query("*", 2, 3, true)` of the variables collection, all read-only in the
//! installed type libraries. It prints counts, types, flags and timings only; every name,
//! value, path and formula appears as its LENGTH. Each COM call times out after 5 s; on a
//! timeout or a busy Solid Edge the test stops at once without retrying. When Solid Edge is not
//! running, or no document is open, it says so and passes. After every backend call the
//! session must hold no object handle.

use std::time::{Duration, Instant};

use solidedge_mcp::backend::{
    Backend, BackendError, ComBackend, DocumentRead, DocumentRef, ErrorKind, FieldValue,
    ListOptions, Page, SetLookup, VariableQuery,
};

const TIMEOUT: Duration = Duration::from_secs(5);

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// Stop on anything that is not an answer, saying why.
    pub(crate) fn stop_on<T>(
        label: &str,
        took: Duration,
        result: Result<T, BackendError>,
    ) -> Option<T> {
        match result {
            Ok(value) => {
                println!("{label}: {:.1} ms", took.as_secs_f64() * 1000.0);
                Some(value)
            }
            Err(e) if e.kind() == ErrorKind::NotRunning => {
                println!("{label}: Solid Edge not running; nothing else is read");
                None
            }
            Err(e) => panic!(
                "{label} failed after {} ms (kind {:?}), stopping without retrying",
                took.as_millis(),
                e.kind()
            ),
        }
    }

    /// A value's type and, for text, its length; never the value.
    pub(crate) fn shape(value: &FieldValue) -> String {
        match value {
            FieldValue::Text(t) => format!("text of {} chars", t.chars),
            FieldValue::Integer(_) => "integer".to_owned(),
            FieldValue::Number(_) => "number".to_owned(),
            FieldValue::Boolean(_) => "boolean".to_owned(),
            FieldValue::Date(_) => "date".to_owned(),
            FieldValue::Exact(_) => "exact decimal".to_owned(),
            FieldValue::Error(_) => "error code".to_owned(),
            FieldValue::Array(n) => format!("array of {n}"),
            FieldValue::Object => "object".to_owned(),
            FieldValue::Unsupported(vt) => format!("unsupported type {vt:#06X}"),
            FieldValue::Empty => "empty".to_owned(),
            FieldValue::Unknown => "unknown".to_owned(),
        }
    }

    pub(crate) fn per_row(took: Duration, rows: usize) -> String {
        if rows == 0 {
            return "no rows".to_owned();
        }
        format!("{:.2} ms per row", took.as_secs_f64() * 1000.0 / rows as f64)
    }
}

use support::*;

#[test]
#[ignore = "needs a running Solid Edge; reads only"]
fn properties_and_variables_of_the_running_solid_edge() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    let started = Instant::now();
    let list = backend.documents(ListOptions { offset: 0, limit: 50, with_paths: true });
    let Some(list) = stop_on("documents", started.elapsed(), list) else { return };
    println!("  open documents: {}", list.total);
    if list.total == 0 {
        println!("  no document is open; nothing else is read (none is opened)");
        return;
    }

    // Property sets of the active document.
    let page = Page { offset: 0, limit: 100 };
    let started = Instant::now();
    let read = backend.property_sets(&DocumentRef::Active, page);
    let took = started.elapsed();
    let Some(read) = stop_on("property sets", took, read) else { return };
    assert_eq!(backend.live_handles().unwrap(), Some(0), "property_sets left handles behind");
    let DocumentRead::Read { document, data: sets } = read else {
        let why = match read {
            DocumentRead::NoActiveDocument => "no active document".to_owned(),
            DocumentRead::WrongKind { document } => {
                format!("wrong kind {:?}", document.kind.map(|k| k.label()))
            }
            DocumentRead::Read { .. } => String::new(),
        };
        println!("  not read: {why}");
        return;
    };
    println!(
        "  document: type {:?}, name length {:?}",
        document.kind.map(|k| k.label()),
        document.name.as_ref().map(|n| n.chars().count())
    );
    println!(
        "  sets: {} ({}), unreadable {}",
        sets.total,
        per_row(took, sets.sets.len()),
        sets.unreadable
    );
    for (i, set) in sets.sets.iter().enumerate() {
        println!(
            "  set {}: name length {:?}, properties {:?}",
            i + 1,
            set.name.as_ref().map(|n| n.chars),
            set.count
        );
    }

    // The properties of every set, found by name.
    let mut rows = 0usize;
    let mut spent = Duration::ZERO;
    for set in &sets.sets {
        let Some(name) = set.name.as_ref() else { continue };
        let started = Instant::now();
        let read = backend.properties(&DocumentRef::Active, &name.text, page);
        let took = started.elapsed();
        let Some(read) = stop_on("  properties of one set", took, read) else { return };
        assert_eq!(backend.live_handles().unwrap(), Some(0), "properties left handles behind");
        let DocumentRead::Read { data: SetLookup::Found(found), .. } = read else {
            panic!("a set listed by name was not found again by it");
        };
        rows += found.items.len();
        spent += took;
        let shapes: Vec<String> = found
            .items
            .iter()
            .map(|p| format!("[{:?} chars, {}]", p.name.as_ref().map(|n| n.chars), shape(&p.value)))
            .collect();
        println!(
            "    {} properties, unreadable {}: {}",
            found.total,
            found.unreadable,
            shapes.join(" ")
        );
    }
    println!("  all properties: {rows} rows, {}", per_row(spent, rows));

    // The variable table.
    let query = VariableQuery { offset: 0, limit: 100, filter: None };
    let started = Instant::now();
    let read = backend.variables(&DocumentRef::Active, &query);
    let took = started.elapsed();
    let Some(read) = stop_on("variables", took, read) else { return };
    assert_eq!(backend.live_handles().unwrap(), Some(0), "variables left handles behind");
    match read {
        DocumentRead::Read { data, .. } => {
            println!(
                "  source {:?}, total {}, read {} ({}), unreadable {}",
                data.source,
                data.total,
                data.entries.len(),
                per_row(took, data.entries.len()),
                data.unreadable
            );
            for v in &data.entries {
                println!(
                    "  entry {}: kind {:?}, units {:?}, value {}, name length {:?}, formula \
                     length {:?}, exposed {:?}, exposed-name length {:?}",
                    v.position,
                    v.kind.map(|k| k.label()),
                    v.units,
                    shape(&v.value),
                    v.name.as_ref().map(|n| n.chars),
                    v.formula.as_ref().map(|f| f.chars),
                    v.exposed,
                    v.expose_name.as_ref().map(|n| n.chars)
                );
            }
        }
        DocumentRead::NoActiveDocument => println!("  not read: no active document"),
        DocumentRead::WrongKind { document } => {
            println!("  not read: wrong kind {:?}", document.kind.map(|k| k.label()));
        }
    }

    // A filtered read, and the same document found by name or full path, as the tools do.
    let filtered = VariableQuery { offset: 0, limit: 100, filter: Some("e".to_owned()) };
    let started = Instant::now();
    let read = backend.variables(&DocumentRef::Active, &filtered);
    let Some(read) = stop_on("variables filtered", started.elapsed(), read) else { return };
    if let DocumentRead::Read { data, .. } = read {
        println!("  filter scan: {:?}", data.filter);
    }
    assert_eq!(backend.live_handles().unwrap(), Some(0), "the filter left handles behind");
    if let Some((index, doc)) = list.items.iter().enumerate().find(|(_, d)| d.active == Some(true))
    {
        let target =
            DocumentRef::At { index, name: doc.name.clone(), full_path: doc.full_path.clone() };
        let by = if doc.full_path.as_deref().is_some_and(|p| !p.is_empty()) {
            "listed position, checked by full path"
        } else {
            "listed position, checked by name"
        };
        let started = Instant::now();
        let read = backend.property_sets(&target, page);
        let Some(read) = stop_on(&format!("property sets by {by}"), started.elapsed(), read) else {
            return;
        };
        let DocumentRead::Read { data, .. } = read else { panic!("not read by {by}") };
        assert_eq!(data.total, sets.total, "the same document");
        assert_eq!(backend.live_handles().unwrap(), Some(0), "the search left handles behind");
    }
}
