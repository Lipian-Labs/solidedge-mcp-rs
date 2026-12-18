// SPDX-License-Identifier: MIT OR Apache-2.0
//! The options of `se_hole` against the scripted double: chamfers, a counterdrill's recess
//! depth, what a V-bottomed hole's depth is measured to, the diameter a tapped hole is cut at
//! and a modelled thread's clearance are put or called on the hole data after the add (a
//! tapped hole's after its thread size) and before any profile or feature; nothing is sent
//! for a hole without options; a refused option adds no hole. Sizes are invented.

use se_com::automation::Value;

use super::fake::{Fake, refused};
use super::hole::{OFF_AXES, cause, count, drilled, parted, place, spec};
use super::tapped::{SIZE, threaded, unc};
use super::{DIAMETER, IN, OFFSET};
use crate::backend::BackendError;
use crate::backend::modeling::hole::{
    Chamfer, CutDiameter, DepthTo, HoleDone, HoleExtent, HoleKind, HoleOptions, HoleShape, Thread,
    ThreadDepth,
};

/// A chamfer's setback and a thread's clearance (metres).
const SETBACK: f64 = 0.001;
const CLEARANCE: f64 = 0.0001;
/// The depth of a counterbore's and a counterdrill's recess (metres).
const RECESS: f64 = 0.125 * IN;
/// The hole data methods the options call.
const METHODS: [&str; 4] =
    ["SetStartChamfer", "SetEndChamfer", "SetNeckChamfer", "SetPhysicalThreadClearance"];
/// What a hole without options never sends.
const OPTION_LINES: [&str; 5] = [
    "call data.Set",
    "put data.HeadClearance",
    "put data.VBottomDimType",
    "put data.ThreadDiameterOption",
    "get data.HeadClearance",
];

pub(super) fn through() -> HoleExtent {
    HoleExtent::ThroughAll
}

/// A hole one inch deep, with a V bottom of `bottom_angle_deg` when given.
pub(super) fn finite(bottom_angle_deg: Option<f64>) -> HoleExtent {
    HoleExtent::Finite { depth: IN, bottom_angle_deg }
}

pub(super) fn shape(kind: HoleKind, extent: HoleExtent) -> HoleShape {
    HoleShape { diameter: DIAMETER, kind, extent }
}

pub(super) fn counterbore() -> HoleKind {
    HoleKind::Counterbore { diameter: OFFSET, depth: RECESS }
}

pub(super) fn counterdrill() -> HoleKind {
    HoleKind::Counterdrill { diameter: OFFSET, depth: RECESS, angle_deg: 118.0 }
}

/// A chamfer of [`SETBACK`] at `angle_deg`.
fn chamfer(angle_deg: f64) -> Option<Chamfer> {
    Some(Chamfer { setback: SETBACK, angle_deg })
}

/// A tapped hole through all, its thread modelled when `physical`.
pub(super) fn tapped(physical: bool) -> HoleShape {
    HoleShape::tapped(Thread { physical, ..unc(ThreadDepth::Full) }, through())
}

/// `fake` whose hole data also answers the option methods.
fn optioned(mut fake: Fake) -> Fake {
    for method in METHODS {
        fake.val("data", method, Value::Empty);
    }
    fake
}

/// A part for a hole of `shape`; a tapped hole's data reads back its thread, modelled.
pub(super) fn part_for(shape: &HoleShape) -> Fake {
    if !matches!(shape.kind, HoleKind::Tapped(_)) {
        return optioned(drilled(shape));
    }
    let mut fake = optioned(threaded(SIZE));
    fake.val("hole", "CreatePhysicalThread", Value::Bool(true));
    fake
}

/// One hole of `shape` with `options` at [`OFF_AXES`] in a fresh part.
pub(super) fn one_with(
    fake: &Fake,
    shape: HoleShape,
    options: HoleOptions,
) -> Result<HoleDone, BackendError> {
    let mut wanted = spec(&[OFF_AXES], shape);
    wanted.options = options;
    place(fake, &mut parted(fake), &wanted.checked().unwrap())
}

/// The position of the first log line that starts with `prefix`.
pub(super) fn first(fake: &Fake, prefix: &str) -> usize {
    let log = fake.log();
    log.iter().position(|l| l.starts_with(prefix)).unwrap_or_else(|| panic!("{prefix}: {log:?}"))
}

/// The position of the log line `line`, and that it was sent once.
pub(super) fn once(fake: &Fake, line: &str) -> usize {
    let log = fake.log();
    assert_eq!(log.iter().filter(|l| *l == line).count(), 1, "{line}: {log:?}");
    first(fake, line)
}

#[test]
fn each_option_is_sent_in_order_after_the_add_and_before_the_profile_and_the_hole() {
    let v = Some(118.0);
    let chamfered = HoleOptions { start_chamfer: chamfer(45.0), ..HoleOptions::default() };
    let to = |depth_to: DepthTo| HoleOptions { depth_to: Some(depth_to), ..HoleOptions::default() };
    let cut = |cut: CutDiameter| HoleOptions { cut_diameter: Some(cut), ..HoleOptions::default() };
    let size = "put data.ThreadDataByDescription=1/4-20 UNC";
    for (shape, options, sent) in [
        (
            shape(HoleKind::Simple, through()),
            HoleOptions { end_chamfer: chamfer(30.0), ..chamfered },
            vec!["call data.SetStartChamfer(1,0.001,45)", "call data.SetEndChamfer(1,0.001,30)"],
        ),
        (
            shape(counterbore(), finite(None)),
            HoleOptions { neck_chamfer: chamfer(60.0), ..chamfered },
            vec!["call data.SetStartChamfer(1,0.001,45)", "call data.SetNeckChamfer(1,0.001,60)"],
        ),
        (
            // The zero stands for the countersink diameter; the recess's depth is put again
            // as the head clearance and read back there.
            shape(counterdrill(), finite(None)),
            HoleOptions::default(),
            vec![
                "call datas.Add(36,0.00635,0.0127,0.003175,0,118)",
                "put data.HeadClearance=0.003175",
                "get data.HeadClearance",
            ],
        ),
        (
            shape(HoleKind::Simple, finite(v)),
            to(DepthTo::Tip),
            vec!["put data.BottomAngle=118", "put data.VBottomDimType=146"],
        ),
        (
            shape(HoleKind::Simple, finite(v)),
            to(DepthTo::Flat),
            vec!["put data.BottomAngle=118", "put data.VBottomDimType=145"],
        ),
        // The cut diameter is put after the thread size and before the thread is read back.
        (tapped(false), cut(CutDiameter::Minor), vec![size, "put data.ThreadDiameterOption=1"]),
        (tapped(false), cut(CutDiameter::TapDrill), vec![size, "put data.ThreadDiameterOption=0"]),
        (
            tapped(false),
            HoleOptions { start_chamfer: chamfer(45.0), ..cut(CutDiameter::Nominal) },
            vec![
                size,
                "put data.ThreadDiameterOption=2",
                "call data.SetStartChamfer(1,0.001,45)",
                "get data.ThreadDescription",
            ],
        ),
        (
            tapped(true),
            HoleOptions { thread_clearance: Some(CLEARANCE), ..HoleOptions::default() },
            vec![
                size,
                "call data.SetPhysicalThreadClearance(1,0.0001)",
                "call holes.AddThroughAllEx(profile,2,data,true)",
            ],
        ),
    ] {
        let fake = part_for(&shape);
        let done = one_with(&fake, shape.clone(), options).unwrap();
        assert_eq!(done.holes.len(), 1, "{shape:?}");
        let places: Vec<usize> = sent.iter().map(|line| once(&fake, line)).collect();
        assert!(places.is_sorted(), "{sent:?}: {:?}", fake.log());
        let (added, hole) = (first(&fake, "call datas.Add("), first(&fake, "call holes.Add"));
        for line in sent.iter().filter(|line| line.contains(" data.")) {
            let place = once(&fake, line);
            assert!(added < place && place < hole, "{line}: {:?}", fake.log());
        }
        assert_eq!(fake.live_names(), ["doc"]);
    }
}

#[test]
fn a_hole_without_options_sends_none_of_them() {
    for plain in [
        shape(HoleKind::Simple, through()),
        shape(counterbore(), finite(Some(118.0))),
        tapped(false),
        tapped(true),
    ] {
        let fake = part_for(&plain);
        one_with(&fake, plain.clone(), HoleOptions::default()).unwrap();
        for line in OPTION_LINES {
            assert_eq!(count(&fake, line), 0, "{plain:?} {line}: {:?}", fake.log());
        }
    }
}

#[test]
fn a_refused_option_adds_no_hole_and_says_what_became_of_the_hole_data() {
    let chamfered = HoleOptions { start_chamfer: chamfer(45.0), ..HoleOptions::default() };
    let cut = HoleOptions { cut_diameter: Some(CutDiameter::TapDrill), ..HoleOptions::default() };
    let to_tip = HoleOptions { depth_to: Some(DepthTo::Tip), ..HoleOptions::default() };
    let stays = "so no hole was added at this centre; the unused hole data stays in the document";
    let deleted = "so no hole was added at this centre; the unused hole data was deleted again";
    for (plain, options, member, (starts, says)) in [
        (
            shape(HoleKind::Simple, through()),
            chamfered,
            "SetStartChamfer",
            ("HoleData.SetStartChamfer failed", stays),
        ),
        (
            shape(HoleKind::Simple, finite(Some(118.0))),
            to_tip,
            "VBottomDimType",
            ("HoleData.VBottomDimType (put) failed", stays),
        ),
        (
            tapped(false),
            cut,
            "ThreadDiameterOption",
            ("HoleData.ThreadDiameterOption (put) failed", deleted),
        ),
        (tapped(false), chamfered, "SetStartChamfer", ("HoleData.SetStartChamfer failed", deleted)),
    ] {
        let mut fake = part_for(&plain);
        fake.fail("data", member, refused);
        fake.refuse_put("data", member);
        let cause = cause(one_with(&fake, plain.clone(), options));
        assert!(cause.starts_with(starts), "{member}: {cause}");
        assert!(cause.contains(says), "{member}: {cause}");
        assert!(cause.ends_with("No hole of this call was added"), "{member}: {cause}");
        let tapped = matches!(plain.kind, HoleKind::Tapped(_));
        assert_eq!(count(&fake, "call data.Delete"), usize::from(tapped), "{:?}", fake.log());
        assert_eq!(count(&fake, "call sets.Add"), 0, "{:?}", fake.log());
        assert_eq!(count(&fake, "call holes."), 0, "{:?}", fake.log());
        assert_eq!(fake.live_names(), ["doc"]);
    }
}
