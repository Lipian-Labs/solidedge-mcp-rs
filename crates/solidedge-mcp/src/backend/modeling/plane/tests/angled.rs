// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tests of the angled plane's data and checks: the angle sent in radians without its sign,
//! the side its sign picks, the angles and pivots refused. Every name and number is invented,
//! except the constants the code under test sends or compares.

use super::*;

/// Base plane `number` as a site.
fn base(number: u8) -> PlaneSite {
    PlaneSite::of_base(number).unwrap()
}

/// A plane `degrees` from base plane 1 about its line with `pivot`.
fn angled(degrees: f64, pivot: PlaneSite) -> Result<PlaneSpec, String> {
    PlaneSpec::angled(DOC, base(1), (degrees, pivot))
}

#[test]
fn the_sign_of_the_angle_picks_the_side_and_the_angle_is_sent_in_radians_without_it() {
    let cases = [
        (30.0, NORMAL_SIDE, std::f64::consts::FRAC_PI_6),
        (-30.0, REVERSE_NORMAL_SIDE, std::f64::consts::FRAC_PI_6),
        (90.0, NORMAL_SIDE, std::f64::consts::FRAC_PI_2),
        (200.0, NORMAL_SIDE, 200.0_f64.to_radians()),
        (-359.0, REVERSE_NORMAL_SIDE, 359.0_f64.to_radians()),
    ];
    for (degrees, side, radians) in cases {
        let spec = angled(degrees, base(2)).unwrap();
        assert_eq!(spec.side(), side, "{degrees}");
        assert!((spec.amount() - radians).abs() < 1e-12, "{degrees}: {}", spec.amount());
        let place = PlanePlacement::Angle { degrees, pivot: PlaneParent::Base(2) };
        assert_eq!((spec.from, spec.base, spec.place), (PlaneParent::Base(1), None, place));
        assert!(spec.is_angled(), "{degrees}");
    }
}

#[test]
fn an_angle_that_is_not_a_number_or_a_turn_or_more_is_refused() {
    for degrees in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 360.0, -360.0, 400.0, -1000.0] {
        let err = angled(degrees, base(2)).unwrap_err();
        assert!(err.starts_with("`angle` is "), "{degrees}: {err}");
        assert!(err.contains("more than -360 and less than 360, that is not 0 or 180"), "{err}");
    }
}

#[test]
fn an_angle_that_puts_the_plane_on_its_parent_is_refused_with_the_parallel_way() {
    for degrees in [0.0, -0.0, 180.0, -180.0, 1e-9, 180.000_000_1, 359.999_999_9] {
        let err = angled(degrees, base(2)).unwrap_err();
        assert!(err.contains("at 0 or 180 degrees the plane would lie on `from`"), "{err}");
        assert!(err.contains("`offset` with `units` instead of `angle` and `pivot`"), "{err}");
    }
    // Just past the tolerance either side is taken.
    for degrees in [0.001, -0.001, 179.999, 180.001, 359.999] {
        assert!(angled(degrees, base(2)).is_ok(), "{degrees}");
    }
}

#[test]
fn the_parent_is_not_its_own_pivot() {
    let err = angled(30.0, base(1)).unwrap_err();
    assert_eq!(
        err,
        "`pivot` is reference plane 1, the same plane as `from`; give a plane that crosses \
         `from`: the new plane turns about the line where the two meet."
    );
    let made = PlaneSite::made(PlaneId(4), DOC, &planes()).unwrap();
    let err = PlaneSpec::angled(DOC, made, (30.0, made)).unwrap_err();
    assert!(err.starts_with("`pivot` is plane-4, the same plane as `from`"), "{err}");
}

#[test]
fn a_pivot_parallel_to_the_same_base_plane_as_the_parent_is_refused() {
    // plane-1 is parallel to base plane 1.
    let parallel = PlaneSite::made(PlaneId(1), DOC, &planes()).unwrap();
    let err = angled(30.0, parallel).unwrap_err();
    assert_eq!(
        err,
        "`pivot` is plane-1, which is parallel to `from` (both are parallel to reference plane \
         1), so the two meet in no line to turn about; give a plane that crosses `from`."
    );
    let err = PlaneSpec::angled(DOC, parallel, (30.0, base(1))).unwrap_err();
    assert!(err.contains("both are parallel to reference plane 1"), "{err}");
}

#[test]
fn a_pivot_that_crosses_the_parent_or_is_not_known_to_be_parallel_is_taken() {
    // plane-2 is parallel to base plane 3; plane-4 is angled, parallel to no base plane.
    for pivot in [PlaneId(2), PlaneId(4)] {
        let site = PlaneSite::made(pivot, DOC, &planes()).unwrap();
        let spec = angled(-45.0, site).unwrap();
        let place = PlanePlacement::Angle { degrees: -45.0, pivot: PlaneParent::Made(pivot) };
        assert_eq!(spec.place, place);
    }
    let from_angled = PlaneSite::made(PlaneId(4), DOC, &planes()).unwrap();
    assert!(PlaneSpec::angled(DOC, from_angled, (30.0, base(2))).is_ok());
}
