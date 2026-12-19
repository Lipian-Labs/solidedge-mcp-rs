// SPDX-License-Identifier: MIT OR Apache-2.0
//! Checks the manifests of the feature tools share (test code only).
//!
//! These tools name the members they call in `"Type.Member"` labels, as `se_hole` does, with
//! one difference: the made feature is read back through the ordered feature list, whose reader
//! (`backend/com/features.rs`) labels its reads `"Feature.Member"` whatever the feature is. So
//! [`compare`] counts those labels as members of the tool's made feature type.
//!
//! Two tools can share a source file (`se_extrude` and `se_revolve` share `feature.rs`, the two
//! cuts `cutout.rs`). When they also list the same type (`Models`), the file names members of
//! that type for both, so each tool's test allows what [`of_other`] gives for its partner: the
//! partner's manifest says what else the file may name, and nothing is written twice.

use std::collections::{BTreeSet, HashSet};

use super::{Mark, ToolManifest};
use crate::tool_members::source::found;

/// `(type, member)` pairs, both in lower case.
pub(super) type Pairs = BTreeSet<(String, String)>;

/// The type name the feature list's reader gives the feature it reads.
const LISTED_FEATURE: &str = "Feature";

/// Where a manifest and the source of its tool disagree.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Sides {
    /// What the source names for a manifest type that the manifest does not mark used or
    /// offered.
    pub(super) undriven: Pairs,
    /// What the manifest marks used or offered that the source does not name.
    pub(super) unnamed: Pairs,
}

/// The members `manifest` marks used or offered.
fn driven(manifest: &ToolManifest) -> Pairs {
    let mut out = Pairs::new();
    for t in manifest.types {
        for (member, mark) in t.members {
            if matches!(mark, Mark::Used | Mark::Offered(_)) {
                out.insert((t.type_name.to_ascii_lowercase(), member.to_ascii_lowercase()));
            }
        }
    }
    out
}

/// What `other` marks used or offered, and `manifest` does not, on the types both list: the
/// members a source file the two tools share names for the other tool. Empty when they share
/// no type.
pub(super) fn of_other(manifest: &ToolManifest, other: &ToolManifest) -> Pairs {
    let mine = driven(manifest);
    let shared: BTreeSet<String> =
        manifest.types.iter().map(|t| t.type_name.to_ascii_lowercase()).collect();
    driven(other)
        .into_iter()
        .filter(|(type_name, _)| shared.contains(type_name))
        .filter(|pair| !mine.contains(pair))
        .collect()
}

/// `manifest` against the source `files` of its tool; `made` is the manifest type of the
/// feature the tool makes, which the feature list's reader reads.
pub(super) fn compare(manifest: &ToolManifest, files: &[&str], made: &str) -> Sides {
    let types: Vec<&str> = manifest.types.iter().map(|t| t.type_name).collect();
    let mut named = found(files, &types).labels;
    let made = made.to_ascii_lowercase();
    for (_, member) in found(files, &[LISTED_FEATURE]).labels {
        named.insert((made.clone(), member));
    }
    let driven = driven(manifest);
    Sides {
        undriven: named.difference(&driven).cloned().collect(),
        unnamed: driven.difference(&named).cloned().collect(),
    }
}

/// The types and members `manifest` lists more than once, and the types outside `library`.
pub(super) fn shape_flaws(manifest: &ToolManifest, library: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut types = HashSet::new();
    for t in manifest.types {
        if !types.insert(t.type_name.to_ascii_lowercase()) {
            out.push(format!("{} is listed twice", t.type_name));
        }
        if t.library != library {
            out.push(format!("{} is in {}", t.type_name, t.library));
        }
        let mut members = HashSet::new();
        for (member, _) in t.members {
            if !members.insert(member.to_ascii_lowercase()) {
                out.push(format!("{}.{member} is listed twice", t.type_name));
            }
        }
    }
    out
}

/// The fields of the struct `name` in `source`: the text between its braces; empty when the
/// struct is not there.
pub(super) fn struct_body<'a>(source: &'a str, name: &str) -> &'a str {
    let start = format!("pub struct {name} {{");
    source
        .split_once(&start)
        .and_then(|(_, rest)| rest.split_once("\n}"))
        .map_or("", |(body, _)| body)
}

/// The offered members of `manifest` whose argument is not a public field in `fields`.
pub(super) fn unknown_arguments(manifest: &ToolManifest, fields: &str) -> Vec<String> {
    let mut out = Vec::new();
    for t in manifest.types {
        for (member, mark) in t.members {
            if let Mark::Offered(argument) = mark
                && !fields.contains(&format!("pub {argument}:"))
            {
                out.push(format!("{}.{member}: {argument}", t.type_name));
            }
        }
    }
    out
}

/// `manifest` against the source `files` of its tool, for a tool whose labels name a type by
/// another word than the index does (an entry of the variable table is labelled `Variable`
/// whatever it is). Each `(label, type)` of `names` counts the members the source labels
/// `"label.Member"` as members of the manifest type `type`; one label may stand for several
/// types.
pub(super) fn compare_named(
    manifest: &ToolManifest,
    files: &[&str],
    names: &[(&str, &str)],
) -> Sides {
    let types: Vec<&str> = manifest.types.iter().map(|t| t.type_name).collect();
    let mut named = found(files, &types).labels;
    for (label, type_name) in names {
        let key = type_name.to_ascii_lowercase();
        for (_, member) in found(files, &[label]).labels {
            named.insert((key.clone(), member));
        }
    }
    let driven = driven(manifest);
    Sides {
        undriven: named.difference(&driven).cloned().collect(),
        unnamed: driven.difference(&named).cloned().collect(),
    }
}
