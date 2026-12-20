// SPDX-License-Identifier: MIT OR Apache-2.0
//! The from/to form of the hole tool, without Solid Edge (issue 108): `from_plane` and
//! `to_plane` arrive as one extent in either order, with the refusals `se_extrude` gives for
//! them, no `side`, `bottom_angle` or modelled thread with them, and texts that name the planes
//! and calculate no volume.

use super::{args, done, reg};
use crate::backend::modeling::hole::HoleExtent;
use crate::backend::modeling::plane::{MadePlane, PlaneId, PlaneParent};
use crate::backend::modeling::{DocId, Side};
use crate::live::holes::{HoleArgs, hole_dry_run, hole_text, prepare_hole_on};
use crate::live::modeling::SideArg;
use crate::live::planes::PlaneArg;

/// What the texts of a from/to hole say in place of a calculated volume.
const NO_CALCULATED: &str = "A hole between two planes is as long as the distance between them \
    where it meets material, which is not read here, so no volume is calculated to compare with.";

/// `plane-1`, made in doc-1 parallel to base plane 1.
fn made() -> [MadePlane; 1] {
    [MadePlane { id: PlaneId(1), document: DocId(1), base: Some(1) }]
}

/// The simple hole of [`args`] from base plane 1 to `plane-1` in place of through all.
fn between() -> HoleArgs {
    HoleArgs {
        through_all: None,
        from_plane: Some(PlaneArg::Base(1)),
        to_plane: Some(PlaneArg::Made("plane-1".into())),
        ..args()
    }
}

/// The refusal of `asked`, with `plane-1` known.
fn refusal(asked: &HoleArgs) -> String {
    prepare_hole_on(asked, &reg(), &made()).unwrap_err()
}

#[test]
fn the_two_planes_arrive_as_one_extent_in_either_order_with_no_side() {
    let (base, plane) = (PlaneParent::Base(1), PlaneParent::Made(PlaneId(1)));
    let reversed = HoleArgs {
        from_plane: Some(PlaneArg::Made("plane-1".into())),
        to_plane: Some(PlaneArg::Base(1)),
        ..between()
    };
    for (asked, from, to) in [(between(), base, plane), (reversed, plane, base)] {
        let spec = prepare_hole_on(&asked, &reg(), &made()).unwrap();
        assert_eq!(spec.shape.extent, HoleExtent::FromTo { from, to });
        assert_eq!((spec.plane, spec.side), (1, Side::Right));
    }
}

#[test]
fn the_planes_are_refused_as_for_an_extrusion() {
    let alone = HoleArgs { to_plane: None, ..between() };
    let twice = HoleArgs { to_plane: Some(PlaneArg::Base(1)), ..between() };
    let unknown = HoleArgs { to_plane: Some(PlaneArg::Made("plane-7".into())), ..between() };
    for (asked, said) in [
        (alone, "`from_plane` and `to_plane` go together: give both"),
        (twice, "`from_plane` and `to_plane` both name reference plane 1; give two different"),
        (unknown, "plane-7"),
    ] {
        let err = refusal(&asked);
        assert!(err.contains(said), "{said}: {err}");
    }
}

#[test]
fn another_extent_a_side_a_v_bottom_and_a_modelled_thread_are_refused_with_the_planes() {
    let modelled = HoleArgs {
        kind: Some("tapped".into()),
        diameter: None,
        standard: Some("Test Metric".into()),
        size: Some("M6".into()),
        physical_thread: Some(true),
        ..between()
    };
    for (asked, said) in [
        (HoleArgs { depth: Some(10.0), ..between() }, "Give only one of `depth`"),
        (HoleArgs { through_next: Some(true), ..between() }, "Give only one of `depth`"),
        (
            HoleArgs { side: Some(SideArg::Left), ..between() },
            "`side` does not apply between `from_plane` and `to_plane`: the hole runs from one \
             plane to the other. Leave `side` out.",
        ),
        (HoleArgs { bottom_angle: Some(118.0), ..between() }, "`bottom_angle` is for a hole"),
        (modelled, "A modelled thread is not offered between two planes yet;"),
    ] {
        let err = refusal(&asked);
        assert!(err.contains(said), "{said}: {err}");
    }
}

#[test]
fn a_cosmetic_thread_and_a_counterbore_are_taken_between_the_planes() {
    let tapped = HoleArgs {
        kind: Some("tapped".into()),
        diameter: None,
        standard: Some("Test Metric".into()),
        size: Some("M6".into()),
        ..between()
    };
    let counterbored = HoleArgs {
        kind: Some("counterbore".into()),
        counterbore_diameter: Some(10.0),
        counterbore_depth: Some(3.0),
        ..between()
    };
    for asked in [tapped, counterbored] {
        let spec = prepare_hole_on(&asked, &reg(), &made()).unwrap();
        assert!(matches!(spec.shape.extent, HoleExtent::FromTo { .. }), "{asked:?}");
    }
}

#[test]
fn the_dry_run_and_the_answer_name_the_planes_and_no_side_and_calculate_no_volume() {
    let spec = prepare_hole_on(&between(), &reg(), &made()).unwrap();
    let dry = hole_dry_run(&spec);
    let opening = "Dry run: doc-1 would get 1 simple hole(s) of diameter 6 mm, from reference \
                   plane 1 to plane-1 on reference plane 1, at (10 mm, 5 mm).";
    assert!(dry.starts_with(opening), "{dry}");
    let text = hole_text(&spec, &done(1.9e-5)).unwrap();
    let placed = "Placed 1 simple hole(s) of diameter 6 mm, from reference plane 1 to plane-1 in \
                  doc-1 on reference plane 1 (\"Top\").\n";
    assert!(text.starts_with(placed), "{text}");
    for said in [dry, text] {
        assert!(said.contains(NO_CALCULATED), "{said}");
        assert!(!said.contains("into its"), "{said}");
        assert!(!said.contains("only partly met material"), "{said}");
    }
}
