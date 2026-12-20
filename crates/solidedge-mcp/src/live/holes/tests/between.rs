// SPDX-License-Identifier: MIT OR Apache-2.0
//! The from/to form of the hole tool, without Solid Edge (issue 108): `from_plane` and
//! `to_plane` arrive as one extent in either order, with the refusals `se_extrude` gives for
//! them, no `side` or `bottom_angle` with them, a modelled thread taken, a hole with a head
//! taken only from its own `plane`, and texts that name the planes, say where a head sits and
//! calculate no volume.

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

/// The M6 tapped hole of [`between`], its thread modelled when `physical`.
fn tapped(physical: bool) -> HoleArgs {
    HoleArgs {
        kind: Some("tapped".into()),
        diameter: None,
        standard: Some("Test Metric".into()),
        size: Some("M6".into()),
        physical_thread: physical.then_some(true),
        ..between()
    }
}

/// A 6 mm hole of [`between`] with a counterbore 10 mm wide and 3 mm deep.
fn counterbored() -> HoleArgs {
    HoleArgs {
        kind: Some("counterbore".into()),
        counterbore_diameter: Some(10.0),
        counterbore_depth: Some(3.0),
        ..between()
    }
}

/// A 6 mm hole of [`between`] with a countersink 10 mm wide.
fn countersunk() -> HoleArgs {
    HoleArgs { kind: Some("countersink".into()), countersink_diameter: Some(10.0), ..between() }
}

/// `asked` from `plane-1` to base plane 1, the other way round.
fn reversed(asked: HoleArgs) -> HoleArgs {
    HoleArgs {
        from_plane: Some(PlaneArg::Made("plane-1".into())),
        to_plane: Some(PlaneArg::Base(1)),
        ..asked
    }
}

#[test]
fn the_two_planes_arrive_as_one_extent_in_either_order_with_no_side() {
    let (base, plane) = (PlaneParent::Base(1), PlaneParent::Made(PlaneId(1)));
    for (asked, from, to) in [(between(), base, plane), (reversed(between()), plane, base)] {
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
fn another_extent_a_side_and_a_v_bottom_are_refused_with_the_planes() {
    for (asked, said) in [
        (HoleArgs { depth: Some(10.0), ..between() }, "Give only one of `depth`"),
        (HoleArgs { through_next: Some(true), ..between() }, "Give only one of `depth`"),
        (
            HoleArgs { side: Some(SideArg::Left), ..between() },
            "`side` does not apply between `from_plane` and `to_plane`: the hole runs from one \
             plane to the other. Leave `side` out.",
        ),
        (HoleArgs { bottom_angle: Some(118.0), ..between() }, "`bottom_angle` is for a hole"),
    ] {
        let err = refusal(&asked);
        assert!(err.contains(said), "{said}: {err}");
    }
}

#[test]
fn a_cosmetic_and_a_modelled_thread_and_a_head_from_its_plane_are_taken_between_the_planes() {
    for asked in [tapped(false), tapped(true), counterbored(), countersunk()] {
        let spec = prepare_hole_on(&asked, &reg(), &made()).unwrap();
        assert!(matches!(spec.shape.extent, HoleExtent::FromTo { .. }), "{asked:?}");
    }
    let spec = prepare_hole_on(&tapped(true), &reg(), &made()).unwrap();
    assert!(spec.shape.models_thread(), "{:?}", spec.shape);
}

#[test]
fn a_hole_with_a_head_that_does_not_start_on_its_plane_is_refused() {
    let from_two = HoleArgs { from_plane: Some(PlaneArg::Base(2)), ..counterbored() };
    for (asked, kind, from) in [
        (reversed(counterbored()), "counterbore", "plane-1"),
        (reversed(countersunk()), "countersink", "plane-1"),
        (from_two, "counterbore", "reference plane 2"),
    ] {
        let said = format!(
            "A {kind} hole between two planes starts on `plane`, where its head sits, whatever \
             `from_plane` says ({from} here); give `from_plane` the same plane as `plane` \
             (reference plane 1 here), or use a simple hole."
        );
        assert_eq!(refusal(&asked), said);
    }
}

#[test]
fn a_simple_or_tapped_hole_may_start_on_another_plane_than_its_own() {
    for asked in [reversed(between()), reversed(tapped(false)), reversed(tapped(true))] {
        assert!(prepare_hole_on(&asked, &reg(), &made()).is_ok(), "{asked:?}");
    }
}

#[test]
fn the_texts_of_a_hole_with_a_head_say_it_sits_on_the_plane_and_ends_on_to_plane() {
    let spec = prepare_hole_on(&counterbored(), &reg(), &made()).unwrap();
    let head = "The counterbore sits on reference plane 1 (`plane`), where the hole starts, and \
                the hole ends on plane-1.";
    let text = hole_text(&spec, &done(1.9e-5)).unwrap();
    for said in [hole_dry_run(&spec), text] {
        assert!(said.contains(head), "{said}");
        assert!(said.contains(NO_CALCULATED), "{said}");
    }
    let simple = prepare_hole_on(&between(), &reg(), &made()).unwrap();
    assert!(!hole_dry_run(&simple).contains("sits on"), "{}", hole_dry_run(&simple));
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
