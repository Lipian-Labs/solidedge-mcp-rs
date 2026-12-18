// SPDX-License-Identifier: MIT OR Apache-2.0
//! The source check on invented source text and manifests.

use super::*;
use crate::tool_members::manifest::TypeManifest;

/// Invented COM code: labels for `Widget` and `Gear`, a templated `Widget` label, and labels of
/// types that only start with a driven type's name.
const SOURCE: &str = r#"
    let size = reader.float(t, "Size", "Widget.Size")?;
    reader.act(Act::Put, t, "Spin", &[turns], "Widget.Spin (put)")?;
    for member in ["Colour", "Shade"] {
        reader.string(t, member, &format!("Widget.{member}"))?;
    }
    let teeth = reader.integer(g, "Teeth", "Gear.Teeth")?;
    let what = "Document.Widget";
    let all = get_object(reader, doc, "Widgets", "Widgets.Count")?;
"#;

/// A pair in lower case.
fn pair(type_name: &str, member: &str) -> Pair {
    (type_name.to_ascii_lowercase(), member.to_ascii_lowercase())
}

/// A tool driving `Widget` with `widget` and `Gear` with `gear`.
fn tool(
    widget: &'static [(&'static str, Mark)],
    gear: &'static [(&'static str, Mark)],
) -> ToolManifest {
    let types: &'static [TypeManifest] = Box::leak(Box::new([
        TypeManifest { library: "DemoLib", type_name: "Widget", members: widget },
        TypeManifest { library: "DemoLib", type_name: "Gear", members: gear },
    ]));
    ToolManifest { tool: "se_widget", types }
}

#[test]
fn labels_of_driven_types_are_found_and_others_are_not() {
    let found = found(&[SOURCE], &["Widget", "Gear"]);
    let labels: Vec<Pair> = found.labels.into_iter().collect();
    assert_eq!(labels, [pair("Gear", "Teeth"), pair("Widget", "Size"), pair("Widget", "Spin")]);
    // The template makes every identifier literal of the file a possible `Widget` member.
    for member in ["Colour", "Shade", "Size", "Teeth", "Widgets"] {
        assert!(found.templated.contains(&pair("Widget", member)), "{member}");
    }
    assert!(!found.templated.iter().any(|(t, _)| t == "gear"));
}

#[test]
fn a_manifest_that_matches_the_source_has_no_mismatch() {
    let manifest = tool(
        &[
            ("Size", Mark::Used),
            ("Spin", Mark::Offered("turns")),
            ("Colour", Mark::Used),
            ("Application", Mark::NotApplicable("generic")),
        ],
        &[("Teeth", Mark::Used)],
    );
    assert_eq!(mismatches(&manifest, &[SOURCE]), Vec::<String>::new());
}

#[test]
fn a_label_the_manifest_does_not_drive_is_named() {
    let manifest = tool(&[("Size", Mark::Used), ("Spin", Mark::NotApplicable("x"))], &[]);
    assert_eq!(
        mismatches(&manifest, &[SOURCE]),
        [
            "the source drives gear.teeth; mark it used or offered",
            "the source drives widget.spin; mark it used or offered",
        ]
    );
}

#[test]
fn a_driven_entry_the_source_does_not_name_is_named() {
    let manifest = tool(
        &[("Size", Mark::Used), ("Spin", Mark::Used), ("Wobble", Mark::Offered("wobble"))],
        &[("Teeth", Mark::Used), ("Ratio", Mark::Used)],
    );
    assert_eq!(
        mismatches(&manifest, &[SOURCE]),
        [
            "the manifest drives gear.ratio; the source does not",
            "the manifest drives widget.wobble; the source does not",
        ]
    );
}

#[test]
fn a_template_counts_only_for_its_own_file() {
    let plain = r#"let n = reader.integer(t, "Count", "Widget.Size")?;"#;
    let found = found(&[plain], &["Widget"]);
    assert!(found.templated.is_empty());
    assert_eq!(found.labels.into_iter().collect::<Vec<_>>(), [pair("Widget", "Size")]);
}
