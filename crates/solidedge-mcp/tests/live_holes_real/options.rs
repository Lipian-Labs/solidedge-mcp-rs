// SPDX-License-Identifier: MIT OR Apache-2.0
//! The options part of `live_holes_real.rs`: chamfers, a counterdrill, a depth measured to
//! the tip of a V bottom, the diameter a tapped hole is cut at and a modelled thread's
//! clearance against the running Solid Edge.
//!
//! `cargo test -p solidedge-mcp --test live_holes_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, changes, saves or closes a document it
//! did not create: each of its two tests creates one new part document with the test block,
//! places one hole per case in it, compares the volume each hole removed with the volume
//! measured on Solid Edge 2026 for that case, and closes the part without saving. The tapped
//! cases take M6 from the hole database "ANSI Metric" (minor diameter 4.917 mm, tap drill
//! 5.00001 mm; the modelled thread needs a pitch on that row). Each COM call times out after
//! 30 s; on any error the test stops at once without retrying (the part may then stay open;
//! close it without saving). When Solid Edge is not running it says so and passes.

use solidedge_mcp::backend::{
    Chamfer, CloseSpec, CutDiameter, DepthTo, HoleOptions, Thread, ThreadDepth,
};

use super::*;

/// Cubic metres per cubic millimetre.
pub(super) const M3_PER_MM3: f64 = 1e-9;
/// The hole database and the size of the tapped cases.
const STANDARD: &str = "ANSI Metric";
const SIZE: &str = "M6";

/// One hole to place: what the case shows, the centre on plane 1 (millimetres), the hole's
/// shape and options, and the volume it removes as measured (cubic millimetres).
type Case = (&'static str, (f64, f64), HoleShape, HoleOptions, f64);

/// A 6 mm simple hole of `extent`.
pub(super) fn simple(extent: HoleExtent) -> HoleShape {
    HoleShape { diameter: metres(6.0), kind: HoleKind::Simple, extent }
}

/// A hole 10 mm deep with a V bottom of 118 degrees.
fn pointed() -> HoleExtent {
    HoleExtent::Finite { depth: metres(10.0), bottom_angle_deg: Some(118.0) }
}

/// A 6 mm hole of `kind` 15 mm deep.
pub(super) fn headed(kind: HoleKind) -> HoleShape {
    let extent = HoleExtent::Finite { depth: metres(15.0), bottom_angle_deg: None };
    HoleShape { diameter: metres(6.0), kind, extent }
}

/// A recess 11 mm wide and 5 mm deep.
pub(super) fn counterbore() -> HoleKind {
    HoleKind::Counterbore { diameter: metres(11.0), depth: metres(5.0) }
}

/// A recess 11 mm wide and 3 mm deep that narrows through a cone of 118 degrees.
fn counterdrill() -> HoleKind {
    HoleKind::Counterdrill { diameter: metres(11.0), depth: metres(3.0), angle_deg: 118.0 }
}

/// A right-hand M6 hole through all, threaded its full depth, the thread modelled when
/// `physical`.
fn tapped(physical: bool) -> HoleShape {
    let (standard, size) = (STANDARD.to_owned(), SIZE.to_owned());
    let depth = ThreadDepth::Full;
    let thread = Thread { standard, size, depth, left_handed: false, physical };
    HoleShape::tapped(thread, HoleExtent::ThroughAll)
}

/// A chamfer of 1 mm at `angle_deg`.
fn chamfer(angle_deg: f64) -> Option<Chamfer> {
    Some(Chamfer { setback: metres(1.0), angle_deg })
}

pub(super) fn none() -> HoleOptions {
    HoleOptions::default()
}

/// Chamfers on a 6 mm hole through the block's 20 mm (565.487 mm^3 plain), and a V bottom
/// measured to the flat and to the tip.
fn chamfers_and_bottoms() -> Vec<Case> {
    let through = || simple(HoleExtent::ThroughAll);
    let start = |angle_deg: f64| HoleOptions { start_chamfer: chamfer(angle_deg), ..none() };
    let end = HoleOptions { end_chamfer: chamfer(45.0), ..none() };
    let both = HoleOptions { start_chamfer: chamfer(45.0), ..end };
    let to = |depth_to: DepthTo| HoleOptions { depth_to: Some(depth_to), ..none() };
    vec![
        ("start chamfer, 45 degrees", (-13.5, -7.5), through(), start(45.0), 575.959),
        ("start chamfer, 30 degrees", (-4.5, -7.5), through(), start(30.0), 583.625),
        ("start chamfer, 60 degrees", (4.5, -7.5), through(), start(60.0), 571.533),
        ("end chamfer", (13.5, -7.5), through(), end, 575.959),
        ("start and end chamfer", (-13.5, 7.5), through(), both, 586.431),
        ("depth to the flat", (-4.5, 7.5), simple(pointed()), to(DepthTo::Flat), 299.732),
        ("depth to the tip", (4.5, 7.5), simple(pointed()), to(DepthTo::Tip), 248.765),
    ]
}

/// A counterbore's chamfers (757.909 mm^3 plain), a counterdrill, and M6 holes through the
/// block cut at each diameter and modelled with a clearance (459.06 mm^3 without).
fn heads_and_threads() -> Vec<Case> {
    let neck = HoleOptions { neck_chamfer: chamfer(45.0), ..none() };
    let start = HoleOptions { start_chamfer: chamfer(45.0), ..none() };
    let cut = |cut: CutDiameter| HoleOptions { cut_diameter: Some(cut), ..none() };
    let clearance = HoleOptions { thread_clearance: Some(metres(0.1)), ..none() };
    vec![
        ("neck chamfer", (-13.0, -7.0), headed(counterbore()), neck, 768.381),
        ("counterbore start chamfer", (0.0, -7.0), headed(counterbore()), start, 776.235),
        ("counterdrill", (13.0, -7.0), headed(counterdrill()), none(), 669.617),
        ("cut at the tap drill", (-13.5, 8.0), tapped(false), cut(CutDiameter::TapDrill), 392.701),
        ("cut at the minor", (-4.5, 8.0), tapped(false), cut(CutDiameter::Minor), 379.770),
        ("cut at the nominal", (4.5, 8.0), tapped(false), cut(CutDiameter::Nominal), 565.487),
        ("thread clearance", (13.5, 8.0), tapped(true), clearance, 474.712),
    ]
}

/// The difference allowed for a modelled thread: its helical faces differ a little with the
/// hole's place (cubic metres; 1.5 cubic millimetres was measured between two places).
const MODELLED_TOLERANCE_M3: f64 = 3e-9;

/// Check a hole whose thread is modelled: its status, and the volume removed against
/// `expected` (cubic metres) within the wider tolerance of a modelled thread.
pub(super) fn check_modelled(label: &str, done: &HoleDone, expected: f64) {
    assert_eq!(done.holes[0].status, Some(FeatureStatus::Ok), "{label}");
    let removed = done.removed_by(0).unwrap();
    println!("  {label}: removed {removed} m^3, measured {expected} m^3");
    assert!((removed - expected).abs() <= MODELLED_TOLERANCE_M3, "{label}: removed {removed}");
}

/// A new part with the test block in it; `None`, with a line that says so, when Solid Edge
/// is not running.
pub(super) fn new_block(backend: &ComBackend) -> Option<DocId> {
    let part = match backend.part_new() {
        Ok(part) => part,
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("part_new: Solid Edge not running; nothing is created");
            return None;
        }
        Err(e) => panic!("part_new failed ({:?}: {e}), stopping without retrying", e.kind()),
    };
    block(backend, part.id);
    Some(part.id)
}

/// Close `doc` without saving, and check that no handle is left.
pub(super) fn close_discarding(backend: &ComBackend, doc: DocId) {
    let discard = CloseSpec { document: doc, discard: true };
    let closed = timed("close (discard)", || backend.document_close(&discard));
    let closed = closed.unwrap_or_else(|refusal| panic!("close (discard) was refused: {refusal}"));
    assert!(closed.count_dropped(), "{closed:?}");
    assert_eq!(backend.live_handles().unwrap(), Some(0));
}

/// Place every case in a new part with the test block, check what each removed, and close
/// the part without saving.
fn place_all(cases: &[Case]) {
    let _turn = crate::one_at_a_time();
    let backend = ComBackend::solid_edge(TIMEOUT);
    let Some(doc) = new_block(&backend) else {
        return;
    };
    for (label, at, shape, options, removes) in cases {
        let mut spec = one_hole(doc, *at, shape);
        spec.options = *options;
        let spec = spec.checked().unwrap();
        let done = timed(label, || backend.hole(&spec));
        let modelled = done.holes[0].thread.as_ref().is_some_and(|thread| thread.physical);
        assert_eq!(modelled, shape.models_thread(), "{label}");
        if modelled {
            check_modelled(label, &done, removes * M3_PER_MM3);
        } else {
            check_hole(label, &done, removes * M3_PER_MM3);
        }
    }
    close_discarding(&backend, doc);
}

#[test]
#[ignore = "needs a running Solid Edge; creates a new part with chamfered and V-bottomed holes \
            and closes it without saving"]
fn chamfers_and_a_depth_to_the_tip_remove_what_was_measured() {
    place_all(&chamfers_and_bottoms());
}

#[test]
#[ignore = "needs a running Solid Edge with a pitch for M6 in the hole database ANSI Metric; \
            creates a new part with counterbored, counterdrilled and tapped holes and closes \
            it without saving"]
fn a_counterdrill_neck_chamfers_cut_diameters_and_a_clearance_remove_what_was_measured() {
    place_all(&heads_and_threads());
}
