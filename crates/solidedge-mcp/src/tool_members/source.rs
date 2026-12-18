// SPDX-License-Identifier: MIT OR Apache-2.0
//! Checks a manifest against the source of its tool (test code only): every `"Type.Member`
//! label for a driven type in the source must be in the manifest as used or offered, and every
//! used or offered entry must be in the source.
//!
//! The labels are the `what` strings the COM code passes with each call, such as
//! `"HoleData.BottomAngle (put)"` or `"Holes.AddFinite"`. Some are built with `format!` from a
//! member name (`"HoleData.{member}"`): a file holding such a template for a type counts every
//! bare identifier string literal in it (such as `"CounterboreDiameter"`) as a possible member
//! of that type. That direction is looser (any identifier literal of the file is accepted), so
//! those literals only confirm manifest entries; they never require one.

use std::collections::BTreeSet;

use super::manifest::{Mark, ToolManifest};

/// A `(type, member)` pair, both in lower case.
type Pair = (String, String);

/// What the source names, per driven type.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Found {
    /// The `"Type.Member` labels.
    pub(crate) labels: BTreeSet<Pair>,
    /// The bare identifier literals of files with a `"Type.{` template, per templated type.
    pub(crate) templated: BTreeSet<Pair>,
}

/// Whether `text` is an identifier: a letter or `_`, then letters, digits or `_`.
fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// The identifier at the start of `text`.
fn leading_identifier(text: &str) -> &str {
    let end = text.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(text.len());
    text.get(..end).unwrap_or_default()
}

/// Adds what `file` names for each of `types` to `found`.
fn scan_file(file: &str, types: &[&str], found: &mut Found) {
    let literals: Vec<&str> = file.split('"').filter(|piece| is_identifier(piece)).collect();
    for type_name in types {
        let key = type_name.to_ascii_lowercase();
        let mut templated = false;
        for after in file.split(&format!("\"{type_name}.")).skip(1) {
            templated |= after.starts_with('{');
            let member = leading_identifier(after);
            if !member.is_empty() {
                found.labels.insert((key.clone(), member.to_ascii_lowercase()));
            }
        }
        if templated {
            let pairs = literals.iter().map(|l| (key.clone(), l.to_ascii_lowercase()));
            found.templated.extend(pairs);
        }
    }
}

/// What `files` name for each of `types`.
pub(crate) fn found(files: &[&str], types: &[&str]) -> Found {
    let mut found = Found::default();
    for file in files {
        scan_file(file, types, &mut found);
    }
    found
}

/// The disagreements between `manifest` and the source `files` of its tool, in words; empty
/// when they agree.
pub(crate) fn mismatches(manifest: &ToolManifest, files: &[&str]) -> Vec<String> {
    let types: Vec<&str> = manifest.types.iter().map(|t| t.type_name).collect();
    let found = found(files, &types);
    let mut driven: BTreeSet<Pair> = BTreeSet::new();
    for t in manifest.types {
        for (member, mark) in t.members {
            if matches!(mark, Mark::Used | Mark::Offered(_)) {
                driven.insert((t.type_name.to_ascii_lowercase(), member.to_ascii_lowercase()));
            }
        }
    }
    let mut out = Vec::new();
    for (type_name, member) in found.labels.difference(&driven) {
        out.push(format!("the source drives {type_name}.{member}; mark it used or offered"));
    }
    for pair in &driven {
        if !found.labels.contains(pair) && !found.templated.contains(pair) {
            let (type_name, member) = pair;
            out.push(format!("the manifest drives {type_name}.{member}; the source does not"));
        }
    }
    out
}

#[cfg(test)]
mod tests;
