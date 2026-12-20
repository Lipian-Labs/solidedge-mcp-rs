// SPDX-License-Identifier: MIT OR Apache-2.0
//! The cutout tools' checks and text, without Solid Edge.

use super::*;
use crate::backend::features::FeatureInfo;
use crate::backend::modeling::{FeatureDone, SketchId, VolumeAccuracy};
use crate::backend::{ModelingMode, PlaneId, PlaneParent, Text};

fn reg() -> Registered {
    Registered {
        documents: vec![DocId(1), DocId(2)],
        opened: Vec::new(),
        sketches: vec![(SketchId(1), DocId(1), true), (SketchId(2), DocId(1), false)],
    }
}

fn args(distance: Option<f64>, through_all: Option<bool>, side: Option<SideArg>) -> CutExtrudeArgs {
    CutExtrudeArgs {
        document: "doc-1".into(),
        sketch: "sketch-2".into(),
        distance,
        units: Some(UnitsArg::Mm),
        through_all,
        through_next: None,
        from_plane: None,
        to_plane: None,
        side,
        dry_run: None,
    }
}

/// [`args`] of a cut to the next face.
fn next(distance: Option<f64>, through_all: Option<bool>, side: Option<SideArg>) -> CutExtrudeArgs {
    CutExtrudeArgs { through_next: Some(true), ..args(distance, through_all, side) }
}

/// A cut from base plane 1 to `plane-1`, with no depth, unit or side.
fn between() -> CutExtrudeArgs {
    CutExtrudeArgs {
        units: None,
        from_plane: Some(PlaneArg::Base(1)),
        to_plane: Some(PlaneArg::Made("plane-1".into())),
        ..args(None, None, None)
    }
}

/// `plane-1`, made in doc-1 parallel to base plane 1.
fn made() -> [MadePlane; 1] {
    [MadePlane { id: PlaneId(1), document: DocId(1), base: Some(1) }]
}

fn done(status: FeatureStatus, before: f64, after: f64) -> CutDone {
    let feature = FeatureInfo {
        position: 2,
        read: true,
        name: Some(Text::new("Cutout 1")),
        type_number: Some(462_094_714),
        status: Some(status),
        suppressed: Some(false),
        mode: Some(ModelingMode::Ordered),
    };
    CutDone {
        volume_before: Some(before),
        before_accuracy: VolumeAccuracy::Accurate,
        feature: FeatureDone {
            method: "ExtrudedCutouts.AddFinite",
            before: Some(2),
            after: Some(3),
            feature: Some(feature),
            extent_type: None,
            volume: Some(after),
            volume_accuracy: VolumeAccuracy::Accurate,
            shells: Some(1),
        },
    }
}

/// [`done`] with both volumes read approximately.
fn approximate(status: FeatureStatus, before: f64, after: f64) -> CutDone {
    let mut cut = done(status, before, after);
    cut.before_accuracy = VolumeAccuracy::Approximate;
    cut.feature.volume_accuracy = VolumeAccuracy::Approximate;
    cut
}

#[test]
fn a_finite_cut_converts_its_depth_and_keeps_its_side() {
    let spec = prepare_cut_extrude(&args(Some(5.0), None, None), &reg()).unwrap();
    assert_eq!(spec.extent, CutExtent::Finite(0.005));
    assert_eq!(spec.side, Side::Right);
    let symmetric = args(Some(5.0), Some(false), Some(SideArg::Symmetric));
    assert_eq!(prepare_cut_extrude(&symmetric, &reg()).unwrap().side, Side::Symmetric);
    assert!(prepare_cut_extrude(&args(Some(0.0), None, None), &reg()).is_err());
    let mut no_units = args(Some(5.0), None, None);
    no_units.units = None;
    assert!(prepare_cut_extrude(&no_units, &reg()).unwrap_err().contains("`units` is needed"));
}

#[test]
fn through_all_needs_no_depth_and_goes_to_one_side() {
    let mut through = args(None, Some(true), Some(SideArg::Left));
    through.units = None;
    let spec = prepare_cut_extrude(&through, &reg()).unwrap();
    assert_eq!((spec.extent, spec.side), (CutExtent::ThroughAll, Side::Left));
    let symmetric = args(None, Some(true), Some(SideArg::Symmetric));
    let err = prepare_cut_extrude(&symmetric, &reg()).unwrap_err();
    assert!(err.contains("finite symmetric cut"), "{err}");
}

#[test]
fn through_next_needs_no_depth_and_goes_to_one_side() {
    let mut through = next(None, None, Some(SideArg::Left));
    through.units = None;
    let spec = prepare_cut_extrude(&through, &reg()).unwrap();
    assert_eq!((spec.extent, spec.side), (CutExtent::ThroughNext, Side::Left));
    let symmetric = next(None, Some(false), Some(SideArg::Symmetric));
    let err = prepare_cut_extrude(&symmetric, &reg()).unwrap_err();
    assert!(err.starts_with("A through-next cut goes to one side only"), "{err}");
    assert!(err.contains("finite symmetric cut"), "{err}");
}

#[test]
fn exactly_one_extent_is_taken() {
    let several = "Give only one of `distance`, `through_all: true`, `through_next: true` and \
                   `from_plane` with `to_plane`.";
    for more in [
        args(Some(5.0), Some(true), None),
        next(Some(5.0), None, None),
        next(None, Some(true), None),
        next(Some(5.0), Some(true), None),
        CutExtrudeArgs { distance: Some(5.0), ..between() },
        CutExtrudeArgs { through_all: Some(true), ..between() },
        CutExtrudeArgs { through_next: Some(true), ..between() },
        CutExtrudeArgs { from_plane: Some(PlaneArg::Base(2)), ..next(None, None, None) },
    ] {
        let err = prepare_cut_extrude_on(&more, &reg(), &made()).unwrap_err();
        assert_eq!(err, several, "{more:?}");
    }
    let mut unasked = args(None, Some(false), None);
    unasked.through_next = Some(false);
    for neither in [args(None, None, None), args(None, Some(false), None), unasked] {
        let err = prepare_cut_extrude(&neither, &reg()).unwrap_err();
        let said = "Give the cut depth as `distance` with `units`, or `through_all: true`, or \
                    `through_next: true`, or `from_plane` with `to_plane`.";
        assert_eq!(err, said);
    }
}

#[test]
fn a_from_to_cut_takes_two_planes_and_no_side() {
    let spec = prepare_cut_extrude_on(&between(), &reg(), &made()).unwrap();
    let (from, to) = (PlaneParent::Base(1), PlaneParent::Made(PlaneId(1)));
    assert_eq!(spec.extent, CutExtent::FromTo { from, to });
    for side in [SideArg::Right, SideArg::Left, SideArg::Symmetric] {
        let sided = CutExtrudeArgs { side: Some(side), ..between() };
        let err = prepare_cut_extrude_on(&sided, &reg(), &made()).unwrap_err();
        let said = "`side` does not apply between `from_plane` and `to_plane`: the cut runs \
                    from one plane to the other. Leave `side` out.";
        assert_eq!(err, said, "{side:?}");
    }
}

#[test]
fn a_from_to_cut_refuses_one_plane_alone_the_same_plane_twice_and_an_unknown_plane() {
    let both = "`from_plane` and `to_plane` go together: give both, the two planes the feature \
                runs between.";
    let twice = "`from_plane` and `to_plane` both name reference plane 1;";
    let to = |plane: Option<PlaneArg>| CutExtrudeArgs { to_plane: plane, ..between() };
    for (asked, expected) in [
        (to(None), both),
        (CutExtrudeArgs { from_plane: None, ..between() }, both),
        (to(Some(PlaneArg::Base(1))), twice),
        (to(Some(PlaneArg::Base(4))), "`to_plane` is 4;"),
        (to(Some(PlaneArg::Made("plane-7".into()))), "No plane plane-7 was made"),
        (to(Some(PlaneArg::Made("top".into()))), "`to_plane` is \"top\";"),
    ] {
        let err = prepare_cut_extrude_on(&asked, &reg(), &made()).unwrap_err();
        assert!(err.starts_with(expected), "{expected}: {err}");
    }
    let unknown = prepare_cut_extrude(&between(), &reg()).unwrap_err();
    assert!(unknown.starts_with("No plane plane-1 was made in this session"), "{unknown}");
}

#[test]
fn ids_are_checked_as_for_the_protrusions() {
    let mut other = args(Some(5.0), None, None);
    other.document = "doc-2".into();
    assert!(prepare_cut_extrude(&other, &reg()).unwrap_err().contains("belongs to doc-1"));
    let revolve = |sketch: &str| CutRevolveArgs {
        document: "doc-1".into(),
        sketch: sketch.into(),
        angle_deg: 360.0,
        side: None,
        dry_run: None,
    };
    let spec = prepare_cut_revolve(&revolve("sketch-1"), &reg()).unwrap();
    assert!((spec.angle - std::f64::consts::TAU).abs() < 1e-12);
    let err = prepare_cut_revolve(&revolve("sketch-2"), &reg()).unwrap_err();
    assert!(err.contains("for se_cut_revolve"), "{err}");
}

#[test]
fn dry_runs_name_the_extent() {
    let ahead = "Material must lie ahead of the profile on that side; a dry run cannot check that.";
    for (asked, extent, noted) in [
        (args(Some(5.0), None, None), "0.005 m deep", false),
        (args(None, Some(true), None), "through all", true),
        (next(None, None, None), "through next", true),
    ] {
        let spec = prepare_cut_extrude(&asked, &reg()).unwrap();
        let text = cut_extrude_dry_run(&spec);
        let expected = format!("Dry run: sketch-2 would cut {extent} to the right side in doc-1.");
        assert!(text.starts_with(&expected), "{text}");
        assert_eq!(text.contains(ahead), noted, "{text}");
        assert!(text.ends_with("Nothing was sent to Solid Edge and nothing changed.\n"), "{text}");
    }
}

#[test]
fn a_from_to_dry_run_names_the_two_planes_and_no_side() {
    let spec = prepare_cut_extrude_on(&between(), &reg(), &made()).unwrap();
    let said = "Dry run: sketch-2 would cut from reference plane 1 to plane-1 in doc-1. Material \
                must lie between the two planes where the profile reaches; a dry run cannot \
                check that.\n";
    assert!(cut_extrude_dry_run(&spec).starts_with(said), "{}", cut_extrude_dry_run(&spec));
}

#[test]
fn a_through_cut_names_the_extent_read_back() {
    for (raw, said) in [(16, "through all"), (14, "through next"), (15, "from and to")] {
        let mut cut = done(FeatureStatus::Ok, 2.0e-5, 1.5e-5);
        cut.feature.extent_type = Some(raw);
        let text = cut_text("Extruded cutout", DocId(1), &cut).unwrap();
        let line = format!("Extent: {said} (ExtentType {raw} read back).\n");
        assert!(text.contains(&line), "{text}");
        assert!(text.contains("Volume removed: 5.000000e-6 m^3"), "{text}");
    }
    let finite = cut_text("Extruded cutout", DocId(1), &done(FeatureStatus::Ok, 2.0e-5, 1.5e-5));
    assert!(!finite.unwrap().contains("Extent:"));
}

#[test]
fn a_cut_reports_the_volume_removed() {
    let text = cut_text("Extruded cutout", DocId(1), &done(FeatureStatus::Ok, 2.0e-5, 1.5e-5));
    let text = text.unwrap();
    assert!(text.contains("status OK"), "{text}");
    assert!(text.contains("Body volume before the cut: 2.000000e-5 m^3"), "{text}");
    assert!(text.contains("Volume removed: 5.000000e-6 m^3 (0.305119 in^3)."), "{text}");
    assert!(!text.contains("missed"), "{text}");
    assert!(!text.contains("approximate"), "{text}");
}

#[test]
fn an_approximate_volume_says_so_after_each_volume() {
    let cut = approximate(FeatureStatus::Ok, 2.0e-5, 1.5e-5);
    let text = cut_text("Extruded cutout", DocId(1), &cut).unwrap();
    for said in [
        "Body volume: 1.500000e-5 m^3 (0.915356 in^3) (approximate).",
        "Body volume before the cut: 2.000000e-5 m^3 (1.220475 in^3) (approximate).",
        "Volume removed: 5.000000e-6 m^3 (0.305119 in^3) (approximate).",
    ] {
        assert!(text.contains(said), "{said}: {text}");
    }
}

#[test]
fn an_ok_cut_is_no_miss_on_an_approximate_volume_alone() {
    let cut = approximate(FeatureStatus::Ok, 2.0e-5, 2.0e-5);
    let text = cut_text("Extruded cutout", DocId(1), &cut).unwrap();
    assert!(text.contains("Volume removed: too small to see in the approximate volume"), "{text}");
    assert!(!text.contains("missed"), "{text}");
    let failed = approximate(FeatureStatus::Failed, 2.0e-5, 2.0e-5);
    let err = cut_text("Extruded cutout", DocId(1), &failed).unwrap_err();
    assert!(err.contains("did not go down") && err.contains("try the other `side`"), "{err}");
}

#[test]
fn a_missed_or_failed_cut_is_an_error_that_says_to_try_the_other_side() {
    for cut in [
        done(FeatureStatus::Failed, 2.0e-5, 2.0e-5),
        done(FeatureStatus::Ok, 2.0e-5, 2.0e-5),
        done(FeatureStatus::Failed, 2.0e-5, 1.5e-5),
    ] {
        let err = cut_text("Extruded cutout", DocId(1), &cut).unwrap_err();
        assert!(err.contains("try the other `side`"), "{err}");
        assert!(err.contains("still in the feature list (nothing was deleted)"), "{err}");
    }
    let unchanged = cut_text("Revolved cutout", DocId(1), &done(FeatureStatus::Ok, 1.0, 1.0));
    assert!(unchanged.unwrap_err().contains("did not go down"));
}

#[test]
fn an_unknown_volume_is_an_error_that_says_the_cut_was_added() {
    let mut cut = done(FeatureStatus::Ok, 2.0e-5, 1.5e-5);
    cut.volume_before = None;
    let err = cut_text("Extruded cutout", DocId(1), &cut).unwrap_err();
    assert!(err.contains("Volume removed: unknown"), "{err}");
    assert!(err.contains("The cutout was added; check it with se_features"), "{err}");
    assert!(!err.contains("try the other `side`"), "{err}");
}
