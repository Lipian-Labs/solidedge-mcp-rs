// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: `se_features`, `se_variables` and `se_properties` on the first open part of
//! the running Solid Edge, if any (issue 50, the part box).
//!
//! `cargo test -p solidedge-mcp --test live_part_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never opens, activates, saves, closes or changes a document:
//! it lists the open documents and reads the first open part by its place in that list. Only
//! property gets plus the collections' `Item` and the variable table's `Query` (see
//! `backend/com/features.rs`, `variables.rs`, `properties.rs`). It prints:
//!
//! - the feature list in the order returned: position, type (word and number), status,
//!   suppression, modeling mode and name length, to compare by eye with the feature tree;
//! - the variable table: how many entries are dimensions, variables or other, how many have a
//!   non-empty formula, and per entry its kind, units type, value type and name and formula
//!   lengths;
//! - every date value of every property set as stored (the OLE number) and as `se_properties`
//!   renders it.
//!
//! Names and formulas are printed only as lengths, unless `SE_MCP_REAL_SHOW_NAMES=1` is set
//! (for the user's own scratch documents). Each COM call times out after 5 s; on a timeout or
//! a busy Solid Edge the test stops at once without retrying. When Solid Edge is not running,
//! or no part is open, it says so and passes. After every backend call the session must hold
//! no object handle.

#[path = "common/live_reads.rs"]
mod reads;

use std::time::Duration;

use solidedge_mcp::backend::variables::VariableKind;
use solidedge_mcp::backend::{
    Backend, ComBackend, DocumentKind, DocumentRead, DocumentRef, FieldValue, Page,
    PropertySetList, SetLookup, Text, VariableInfo, VariableQuery, VariableTable,
};
use solidedge_mcp::live::properties::value_text;

use reads::*;

const TIMEOUT: Duration = Duration::from_secs(5);
/// The most features, property sets and properties per set read.
const PAGE: Page = Page { offset: 0, limit: 1000 };
/// The most variable-table entries read.
const MAX_VARIABLES: usize = 2000;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// A name or formula: its length, and with [`show_names`] the text itself.
    pub(crate) fn shown(text: Option<&Text>) -> String {
        match text {
            None => "unknown".to_owned(),
            Some(t) if show_names() => format!("{} chars {:?}", t.chars, t.text),
            Some(t) => format!("{} chars", t.chars),
        }
    }

    /// A value's type, never the value.
    pub(crate) fn value_type(value: &FieldValue) -> &'static str {
        match value {
            FieldValue::Text(_) => "text",
            FieldValue::Integer(_) => "integer",
            FieldValue::Number(_) => "number",
            FieldValue::Boolean(_) => "boolean",
            FieldValue::Date(_) => "date",
            FieldValue::Exact(_) => "exact decimal",
            FieldValue::Error(_) => "error code",
            FieldValue::Array(_) => "array",
            FieldValue::Object => "object",
            FieldValue::Unsupported(_) => "unsupported",
            FieldValue::Empty => "empty",
            FieldValue::Unknown => "unknown",
        }
    }

    /// The feature list in the order returned.
    pub(crate) fn features(backend: &ComBackend, part: &DocumentRef) -> Option<()> {
        let read = timed("features", || backend.features(part, PAGE))?;
        assert_released(backend, "features");
        let list = match read {
            DocumentRead::Read { data, .. } => data,
            other => panic!("the listed part was not read: {}", read_kind(&other)),
        };
        println!(
            "  {} features, {} read, {} unreadable",
            list.total,
            list.items.len(),
            list.unreadable
        );
        for f in &list.items {
            println!(
                "  - {}: {}, status {:?}, suppressed {:?}, mode {:?}, name {}",
                f.position,
                shown_type(f.type_number),
                f.status,
                f.suppressed,
                f.mode,
                shown(f.name.as_ref())
            );
        }
        Some(())
    }

    /// How many entries of `table` are dimensions, variables or other, and have a formula.
    fn summary(table: &VariableTable) {
        let count =
            |f: &dyn Fn(&VariableInfo) -> bool| table.entries.iter().filter(|v| f(v)).count();
        let formula = |v: &VariableInfo| v.formula.as_ref().is_some_and(|f| f.chars > 0);
        let dimension = |v: &VariableInfo| v.kind == Some(VariableKind::Dimension);
        println!(
            "  source {:?}, total {}, read {}, unreadable {}; dimensions {}, variables {}, other \
             or unknown kind {}, non-empty formula {} (of them dimensions {})",
            table.source,
            table.total,
            table.entries.len(),
            table.unreadable,
            count(&dimension),
            count(&|v| v.kind == Some(VariableKind::Variable)),
            count(&|v| !matches!(v.kind, Some(VariableKind::Dimension | VariableKind::Variable))),
            count(&formula),
            count(&|v| dimension(v) && formula(v)),
        );
    }

    /// The variable table: kinds, formulas, per entry its shape.
    pub(crate) fn variables(backend: &ComBackend, part: &DocumentRef) -> Option<()> {
        let query = VariableQuery { offset: 0, limit: MAX_VARIABLES, filter: None };
        let read = timed("variables", || backend.variables(part, &query))?;
        assert_released(backend, "variables");
        let table = match read {
            DocumentRead::Read { data, .. } => data,
            other => panic!("the listed part was not read: {}", read_kind(&other)),
        };
        summary(&table);
        for v in &table.entries {
            println!(
                "  - {}: {}, units {:?}, value {}, name {}, formula {}",
                v.position,
                v.kind.map_or_else(|| "unknown".to_owned(), |k| k.label()),
                v.units,
                value_type(&v.value),
                shown(v.name.as_ref()),
                shown(v.formula.as_ref())
            );
        }
        Some(())
    }

    /// The property sets of `part`.
    fn property_sets_of(backend: &ComBackend, part: &DocumentRef) -> Option<PropertySetList> {
        let read = timed("property sets", || backend.property_sets(part, PAGE))?;
        assert_released(backend, "property sets");
        match read {
            DocumentRead::Read { data, .. } => Some(data),
            other => panic!("the listed part was not read: {}", read_kind(&other)),
        }
    }

    /// Every date value of every property set, as stored and as rendered.
    pub(crate) fn dates(backend: &ComBackend, part: &DocumentRef) -> Option<()> {
        let sets = property_sets_of(backend, part)?;
        let mut found = 0usize;
        for (s, set) in sets.sets.iter().enumerate() {
            let Some(name) = set.name.as_ref() else { continue };
            let label = "  properties of one set";
            let read = timed(label, || backend.properties(part, &name.text, PAGE))?;
            assert_released(backend, "properties");
            let DocumentRead::Read { data: SetLookup::Found(list), .. } = read else {
                panic!("a set listed by name was not found again by it");
            };
            for (p, property) in list.items.iter().enumerate() {
                let FieldValue::Date(ole) = property.value else { continue };
                found = found.saturating_add(1);
                println!(
                    "  set {s} property {p} (name {}): stored {ole}, rendered {}",
                    shown(property.name.as_ref()),
                    value_text(&property.value, true)
                );
            }
        }
        println!("  date values: {found}");
        Some(())
    }
}

use support::*;

#[test]
#[ignore = "needs a running Solid Edge with a part open; reads properties only"]
fn part_features_variables_and_dates_of_the_running_solid_edge() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    let Some(list) = list_documents(&backend) else { return };
    let Some(at) = position_of(&list, &[DocumentKind::Part]) else {
        skipped("part");
        return;
    };
    println!("part at position {at}, name length {:?}", chars(list.items[at].name.as_deref()));
    let part = listed_ref(&list, at);
    if features(&backend, &part).is_none() || variables(&backend, &part).is_none() {
        return;
    }
    let _ = dates(&backend, &part);
}
