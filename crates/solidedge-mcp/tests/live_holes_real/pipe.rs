// SPDX-License-Identifier: MIT OR Apache-2.0
//! The pipe thread part of `live_holes_real.rs`: tapped holes of a straight and a tapered pipe
//! size against the running Solid Edge.
//!
//! `cargo test -p solidedge-mcp --test live_holes_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, changes, saves or closes a document it
//! did not create: it creates one new part document with the test block and places, from the
//! hole database "ANSI Inch", each at its own centre: 1/8-27 NPSM through all, 1/8-27 NPT
//! through all, 12 mm deep, 12 mm deep with a thread only 6 mm deep, and through all cut at the
//! tap drill diameter. Each must read back
//! its family and remove the volume measured on Solid Edge 2026 (a cylinder at the diameter it
//! is cut at, also for the tapered pipe size), and 1/8-27 NPT must read back its table data.
//! Then it asks for 1/8-27 NPT with a modelled thread and checks that this is refused and
//! leaves no hole (the next hole starts from the same body volume), and last places 1/8-27
//! NPSM with a modelled thread, which removes more than the cosmetic one (this needs a pitch
//! on that row of the hole database). It closes the part without saving. Each COM call times
//! out after 30 s; on any error the test stops at once without retrying (the part may then
//! stay open; close it without saving). When Solid Edge is not running it says so and passes.

use solidedge_mcp::backend::{
    CutDiameter, HoleOptions, PipeRead, Thread, ThreadDepth, ThreadFamily,
};

use super::options::{M3_PER_MM3, check_modelled, close_discarding, new_block, none};
use super::*;

/// The hole database, and its straight and its tapered pipe size.
const STANDARD: &str = "ANSI Inch";
const NPSM: &str = "1/8-27 NPSM";
const NPT: &str = "1/8-27 NPT";
/// The difference allowed between a length read back and the one measured (metres).
const LENGTH_TOLERANCE_M: f64 = 1e-8;
/// The difference allowed between the taper angle read back and the one measured (radians).
const ANGLE_TOLERANCE_RAD: f64 = 1e-9;
/// `ThreadLocation` of an internal thread.
const INSIDE: i64 = 4;
/// `ThreadTaperAngle` as measured (radians): 2.5 degrees.
const TAPER_RAD: f64 = 0.043_633_231_3;
/// The centre of the hole that is refused (millimetres). The holes are up to 10.3 mm wide, so
/// the centres are 13 mm apart or more and 7 mm or more from the block's sides. That takes all
/// six places of the block, so the refused hole, which leaves nothing behind, is asked at the
/// centre of the hole with the short thread.
const REFUSED_AT: (f64, f64) = (13.0, 7.5);
/// The depth of the thread that is shorter than its hole (millimetres).
const SHORT_THREAD_MM: f64 = 6.0;

/// One hole to place: what the case shows, the centre on plane 1 (millimetres), the hole's
/// shape and options, the family its size must read back, and the volume it removes as
/// measured (cubic millimetres).
type Case = (&'static str, (f64, f64), HoleShape, HoleOptions, ThreadFamily, f64);

/// A right-hand tapped hole of `size` from [`STANDARD`] of `extent`, threaded its full depth,
/// the thread modelled when `physical`.
fn tapped(size: &str, extent: HoleExtent, physical: bool) -> HoleShape {
    let (standard, size) = (STANDARD.to_owned(), size.to_owned());
    let depth = ThreadDepth::Full;
    HoleShape::tapped(Thread { standard, size, depth, left_handed: false, physical }, extent)
}

/// 1/8-27 NPT of `extent` whose thread is only [`SHORT_THREAD_MM`] deep.
fn short_threaded(extent: HoleExtent) -> HoleShape {
    let mut shape = tapped(NPT, extent, false);
    if let HoleKind::Tapped(thread) = &mut shape.kind {
        thread.depth = ThreadDepth::Finite(metres(SHORT_THREAD_MM));
    }
    shape
}

/// The five cosmetic cases, each at its own centre. A thread shorter than the hole removes the
/// same cylinder as one of the full depth.
fn cosmetic() -> [Case; 5] {
    let through = HoleExtent::ThroughAll;
    let deep = HoleExtent::Finite { depth: metres(12.0), bottom_angle_deg: None };
    let at_tap_drill = HoleOptions { cut_diameter: Some(CutDiameter::TapDrill), ..none() };
    let (straight, tapered) = (ThreadFamily::StraightPipe, ThreadFamily::TaperedPipe);
    [
        ("NPSM through", (-13.0, -7.5), tapped(NPSM, through, false), none(), straight, 1298.833),
        ("NPT through", (0.0, -7.5), tapped(NPT, through, false), none(), tapered, 1288.695),
        ("NPT 12 mm deep", (13.0, -7.5), tapped(NPT, deep, false), none(), tapered, 773.217),
        ("NPT 12 mm deep, thread 6 mm", REFUSED_AT, short_threaded(deep), none(), tapered, 773.217),
        (
            "NPT through, cut at the tap drill",
            (-13.0, 7.5),
            tapped(NPT, through, false),
            at_tap_drill,
            tapered,
            1164.627,
        ),
    ]
}

/// 1/8-27 NPSM through all with its thread modelled (measured: 1486.821 mm^3).
fn modelled() -> Case {
    let shape = tapped(NPSM, HoleExtent::ThroughAll, true);
    ("NPSM through, modelled", (0.0, 7.5), shape, none(), ThreadFamily::StraightPipe, 1486.821)
}

/// Check the table data 1/8-27 NPT read back against what was measured.
fn check_npt_data(pipe: &PipeRead) {
    println!("  {pipe:?}");
    assert_eq!(pipe.description.as_deref(), Some(NPT));
    assert_eq!(pipe.location, Some(INSIDE));
    for (what, read, measured, tolerance) in [
        ("ThreadExternalDiameter", pipe.external_diameter, 0.010_287, LENGTH_TOLERANCE_M),
        ("OutsideEffectiveThreadLength", pipe.outside_length, 0.009_966_96, LENGTH_TOLERANCE_M),
        ("InsideEffectiveThreadLength", pipe.inside_length, 0.006_924_04, LENGTH_TOLERANCE_M),
        ("ThreadHeight", pipe.height, 0.000_751_84, LENGTH_TOLERANCE_M),
        ("ThreadOffset", pipe.offset, 0.0, LENGTH_TOLERANCE_M),
        ("ThreadTaperAngle", pipe.taper_angle_rad, TAPER_RAD, ANGLE_TOLERANCE_RAD),
    ] {
        let read = read.unwrap_or_else(|| panic!("{what} was not answered"));
        assert!((read - measured).abs() <= tolerance, "{what}: {read}, measured {measured}");
    }
}

/// Place `case` in `doc` and check its family, its table data and the volume it removed.
/// `before` is the body's volume after the hole before it, which this hole must start from.
/// Answers the body's volume after this hole (cubic metres).
fn place(backend: &ComBackend, doc: DocId, (case, before): (&Case, Option<f64>)) -> f64 {
    let (label, at, shape, options, family, removes) = case;
    let mut spec = one_hole(doc, *at, shape);
    spec.options = *options;
    let spec = spec.checked().unwrap();
    let done = timed(label, || backend.hole(&spec));
    let thread = done.holes[0].thread.clone().expect("the thread read back");
    println!("  {label}: family {:?}, modelled {}", thread.family, thread.physical);
    assert_eq!(thread.family, Some(*family), "{label}");
    assert_eq!(thread.physical, shape.models_thread(), "{label}");
    let pipe = thread.pipe.as_ref().unwrap_or_else(|| panic!("{label}: no table data"));
    if *family == ThreadFamily::TaperedPipe {
        check_npt_data(pipe);
    }
    if thread.physical {
        check_modelled(label, &done, removes * M3_PER_MM3);
    } else {
        check_hole(label, &done, removes * M3_PER_MM3);
    }
    let started_from = done.volume_before.expect("the volume before the hole");
    if let Some(before) = before {
        assert!((started_from - before).abs() <= HOLE_TOLERANCE_M3, "{label}: {started_from}");
    }
    done.volume().expect("the volume after the hole")
}

/// Ask for 1/8-27 NPT with a modelled thread at [`REFUSED_AT`]: refused, with no hole added.
fn refuse_modelled_npt(backend: &ComBackend, doc: DocId) {
    let spec = one_hole(doc, REFUSED_AT, &tapped(NPT, HoleExtent::ThroughAll, true));
    let err = backend.hole(&spec).expect_err("a modelled tapered pipe thread");
    println!("hole (NPT, modelled): {err}");
    assert_eq!(err.kind(), ErrorKind::Failed, "{err}");
    for said in [
        "Solid Edge does not model a tapered pipe thread",
        "the unused hole data was deleted again",
        "No hole of this call was added",
    ] {
        assert!(err.to_string().contains(said), "{said}: {err}");
    }
}

#[test]
#[ignore = "needs a running Solid Edge with the hole database ANSI Inch and a pitch for 1/8-27 \
            NPSM in it; creates a new part with pipe-threaded holes and closes it without saving"]
fn pipe_sizes_read_back_their_family_and_a_modelled_tapered_pipe_thread_is_refused() {
    let _turn = crate::one_at_a_time();
    let backend = ComBackend::solid_edge(TIMEOUT);
    let Some(doc) = new_block(&backend) else {
        return;
    };
    let mut volume = None;
    for case in cosmetic() {
        volume = Some(place(&backend, doc, (&case, volume)));
    }
    // The refused hole leaves the body as it was: the next hole starts from the same volume.
    refuse_modelled_npt(&backend, doc);
    place(&backend, doc, (&modelled(), volume));
    close_discarding(&backend, doc);
}
