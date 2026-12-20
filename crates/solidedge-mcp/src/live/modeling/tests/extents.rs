// SPDX-License-Identifier: MIT OR Apache-2.0
//! The extents of `se_extrude`: the choice between `distance`, `through_all`, `through_next`
//! and `from_plane` with `to_plane`, the one-sided rule, the side refused from and to, the
//! dry-run text and the extent named in the answer.

use super::reg;
use crate::backend::features::FeatureInfo;
use crate::backend::modeling::{
    DocId, EXTENT_FROM_TO, EXTENT_THROUGH_ALL, EXTENT_THROUGH_NEXT, Extent, FeatureDone, Side,
    VolumeAccuracy,
};
use crate::backend::{FeatureStatus, MadePlane, ModelingMode, PlaneId, PlaneParent, Text};
use crate::live::modeling::{
    ExtrudeArgs, SideArg, UnitsArg, extrude_dry_run, feature_text, prepare_extrude,
    prepare_extrude_on,
};
use crate::live::planes::PlaneArg;

/// What a dry run of a through-all or through-next protrusion says it cannot check.
const AHEAD: &str = "The part must already have a body, with material ahead of the profile on \
    that side; a dry run cannot check either.";

/// `se_extrude`'s arguments on sketch-2 of doc-1 with nothing but `distance`, in millimetres.
fn extrude(distance: Option<f64>) -> ExtrudeArgs {
    ExtrudeArgs {
        document: "doc-1".into(),
        sketch: "sketch-2".into(),
        distance,
        units: Some(UnitsArg::Mm),
        through_all: None,
        through_next: None,
        from_plane: None,
        to_plane: None,
        side: None,
        dry_run: None,
    }
}

/// [`extrude`] with the two through flags.
fn through(distance: Option<f64>, all: Option<bool>, next: Option<bool>) -> ExtrudeArgs {
    ExtrudeArgs { through_all: all, through_next: next, ..extrude(distance) }
}

/// An extrusion from `plane-2` to base plane 3, with no distance, unit or side.
fn between() -> ExtrudeArgs {
    ExtrudeArgs {
        units: None,
        from_plane: Some(PlaneArg::Made("plane-2".into())),
        to_plane: Some(PlaneArg::Base(3)),
        ..extrude(None)
    }
}

/// `plane-2`, made in doc-1 parallel to base plane 3.
fn made() -> [MadePlane; 1] {
    [MadePlane { id: PlaneId(2), document: DocId(1), base: Some(3) }]
}

#[test]
fn a_from_to_extent_arrives_with_its_two_planes_and_takes_no_side() {
    let spec = prepare_extrude_on(&between(), &reg(), &made()).unwrap();
    let (from, to) = (PlaneParent::Made(PlaneId(2)), PlaneParent::Base(3));
    assert_eq!(spec.extent, Extent::FromTo { from, to });
    for side in [SideArg::Right, SideArg::Left, SideArg::Symmetric] {
        let sided = ExtrudeArgs { side: Some(side), ..between() };
        let err = prepare_extrude_on(&sided, &reg(), &made()).unwrap_err();
        let said = "`side` does not apply between `from_plane` and `to_plane`: the extrusion \
                    runs from one plane to the other. Leave `side` out.";
        assert_eq!(err, said, "{side:?}");
    }
    let alone = ExtrudeArgs { from_plane: None, ..between() };
    let err = prepare_extrude_on(&alone, &reg(), &made()).unwrap_err();
    assert!(err.starts_with("`from_plane` and `to_plane` go together"), "{err}");
}

#[test]
fn a_from_to_dry_run_names_the_two_planes_and_no_side() {
    let spec = prepare_extrude_on(&between(), &reg(), &made()).unwrap();
    let said = "Dry run: sketch-2 would be extruded from plane-2 to reference plane 3 in doc-1. \
                The part must already have a body; a dry run cannot check that.\n";
    assert!(extrude_dry_run(&spec).starts_with(said), "{}", extrude_dry_run(&spec));
}

#[test]
fn a_through_extent_needs_no_distance_or_units() {
    for (all, next, extent) in [
        (Some(true), None, Extent::ThroughAll),
        (None, Some(true), Extent::ThroughNext),
        (Some(false), Some(true), Extent::ThroughNext),
    ] {
        let mut args = through(None, all, next);
        args.units = None;
        args.side = Some(SideArg::Left);
        let spec = prepare_extrude(&args, &reg()).unwrap();
        assert_eq!((spec.extent, spec.side), (extent, Side::Left));
    }
}

#[test]
fn exactly_one_extent_is_taken() {
    let several = "Give only one of `distance`, `through_all: true`, `through_next: true` and \
                   `from_plane` with `to_plane`.";
    for more in [
        through(Some(5.0), Some(true), None),
        through(Some(5.0), None, Some(true)),
        through(None, Some(true), Some(true)),
        through(Some(5.0), Some(true), Some(true)),
        ExtrudeArgs { distance: Some(5.0), ..between() },
        ExtrudeArgs { through_next: Some(true), ..between() },
    ] {
        let err = prepare_extrude_on(&more, &reg(), &made()).unwrap_err();
        assert_eq!(err, several, "{more:?}");
    }
    for neither in [extrude(None), through(None, Some(false), Some(false))] {
        let err = prepare_extrude(&neither, &reg()).unwrap_err();
        let said = "Give the extrusion distance as `distance` with `units`, or \
                    `through_all: true`, or `through_next: true`, or `from_plane` with \
                    `to_plane`.";
        assert_eq!(err, said);
    }
    let mut no_units = extrude(Some(5.0));
    no_units.units = None;
    assert!(prepare_extrude(&no_units, &reg()).unwrap_err().contains("`units` is needed"));
}

#[test]
fn only_a_distance_goes_to_both_sides() {
    let mut finite = extrude(Some(5.0));
    finite.side = Some(SideArg::Symmetric);
    assert_eq!(prepare_extrude(&finite, &reg()).unwrap().side, Side::Symmetric);
    for (all, next, named) in [
        (Some(true), None, "A through-all extrusion goes to one side only"),
        (None, Some(true), "A through-next extrusion goes to one side only"),
    ] {
        let mut args = through(None, all, next);
        args.side = Some(SideArg::Symmetric);
        let err = prepare_extrude(&args, &reg()).unwrap_err();
        assert!(err.starts_with(named), "{err}");
        assert!(err.contains("finite symmetric extrusion"), "{err}");
    }
}

#[test]
fn dry_runs_name_the_extent() {
    for (asked, extent, noted) in [
        (extrude(Some(5.0)), "0.005 m", false),
        (through(None, Some(true), None), "through all", true),
        (through(None, None, Some(true)), "through next", true),
    ] {
        let spec = prepare_extrude(&asked, &reg()).unwrap();
        let text = extrude_dry_run(&spec);
        let expected =
            format!("Dry run: sketch-2 would be extruded {extent} to the right side in doc-1.");
        assert!(text.starts_with(&expected), "{text}");
        assert_eq!(text.contains(AHEAD), noted, "{text}");
        assert!(text.ends_with("Nothing was sent to Solid Edge and nothing changed.\n"), "{text}");
    }
}

#[test]
fn a_through_protrusion_names_the_extent_read_back() {
    let done = |method, extent_type| FeatureDone {
        method,
        before: Some(1),
        after: Some(2),
        feature: Some(FeatureInfo {
            position: 1,
            read: true,
            name: Some(Text::new("Protrusion 2")),
            type_number: None,
            status: Some(FeatureStatus::Ok),
            suppressed: Some(false),
            mode: Some(ModelingMode::Ordered),
        }),
        extent_type,
        volume: Some(1.0e-5),
        volume_accuracy: VolumeAccuracy::Accurate,
        shells: Some(1),
    };
    for (method, raw, said) in [
        ("ExtrudedProtrusions.AddThroughNext", EXTENT_THROUGH_NEXT, "through next"),
        ("ExtrudedProtrusions.AddThroughAll", EXTENT_THROUGH_ALL, "through all"),
        ("ExtrudedProtrusions.AddFromTo", EXTENT_FROM_TO, "from and to"),
    ] {
        let text = feature_text("Extruded protrusion", DocId(1), &done(method, Some(raw)));
        let text = text.unwrap();
        let opening = format!(
            "Extruded protrusion in doc-1 through {method}.\nFeature list: 1 entries before, 2 \
             after.\nExtent: {said} (ExtentType {raw} read back).\n"
        );
        assert!(text.starts_with(&opening), "{text}");
        assert!(text.contains("Body volume: 1.000000e-5 m^3"), "{text}");
    }
    let finite = feature_text("Extruded protrusion", DocId(1), &done("x", None)).unwrap();
    assert!(!finite.contains("Extent:"), "{finite}");
}
