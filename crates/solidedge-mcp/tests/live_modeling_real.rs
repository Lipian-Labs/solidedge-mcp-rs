// SPDX-License-Identifier: MIT OR Apache-2.0
//! Real-data test: the modeling tools' backend calls (`se_part_new`, `se_sketch`,
//! `se_revolve`) against the Solid Edge running on this machine, if any.
//!
//! `cargo test -p solidedge-mcp --test live_modeling_real -- --ignored --nocapture`
//!
//! It never starts Solid Edge and never lists, opens, activates, changes, saves or closes a
//! document it did not create: it creates one new part document and builds the acceptance part
//! in it, a 90 degree tube bend with a stepped sleeve revolved around the end of each leg
//! (three sketches, three revolved protrusions). It leaves that one new, unsaved part open in
//! Solid Edge; close it without saving. For each sketch it checks the relations and driving
//! dimensions added (none refused, every one driving) and that Solid Edge finds it fully
//! defined; for each feature that it built with one shell; at the end the part's volume. It
//! prints counts, statuses, volumes and timings. Each COM call times out after 30 s; on any
//! error the test stops at once without retrying. When Solid Edge is not running it says so
//! and passes.
//!
//! A second test (issue 60) creates one new part, draws an open profile in it (three sides of
//! a square, where the sketch asks for a closed one), and checks that `Profile.End` refuses it,
//! that the unfinished sketch is removed and that the part's `ProfileSets.Count` (read through
//! the generic tools, on the active document after its name is checked) is the same before
//! and after. It then closes that part without saving.
//!
//! A third test (issue 63) creates one new part, revolves a triangle a full turn about an axis
//! beside it (a ring with a conical outer face), and checks that the body's volume is read
//! accurately and matches the calculated one to 1e-6 relative; then it revolves a small
//! rectangle out of the bore and checks the volume removed to 1e-4 relative. It closes that
//! part without saving.

use std::f64::consts::PI;
use std::time::{Duration, Instant};

use solidedge_mcp::backend::constraints::DIM_DRIVING;
use solidedge_mcp::backend::generic::{
    CallKind, CallPlan, GenericTarget, GenericValue, ObjectType,
};
use solidedge_mcp::backend::modeling::{VolumeAccuracy, angle, length};
use solidedge_mcp::backend::{
    Backend, BackendError, CloseSpec, ComBackend, CutRevolveSpec, DocId, Element, ErrorKind,
    FeatureDone, FeatureStatus, GenericOutcome, GenericRefusal, GenericRequest, Leftover, Point,
    ReleaseRequest, RevolveSpec, Side, SketchDone, SketchId, SketchSpec, Units,
};

const TIMEOUT: Duration = Duration::from_secs(30);
/// The tube's outer radius and its inner radius (a 0.032 in wall), in inches.
const OUTER: f64 = 0.625;
const INNER: f64 = 0.593;
/// The bend's centreline radius, in inches.
const BEND: f64 = 1.70;
/// A leg's sleeve outline as (along the leg, radius) in inches, closed by lines in order.
const LEG: [(f64, f64); 10] = [
    (0.0, 0.593),
    (0.10, 0.593),
    (0.16, 0.6555),
    (0.90, 0.6555),
    (0.90, 0.84),
    (0.47, 0.84),
    (0.47, 0.6875),
    (0.16, 0.6875),
    (0.10, 0.625),
    (0.0, 0.625),
];
/// The finished part's volume, measured live on Solid Edge, and the tolerance (cubic inches).
const VOLUME_IN3: f64 = 1.196_093;
const VOLUME_TOLERANCE_IN3: f64 = 0.001;
/// The ring of the third test: inner and outer radius at its base and height (millimetres).
const RING_IN: f64 = 5.0;
const RING_OUT: f64 = 20.0;
const RING_HEIGHT: f64 = 30.0;
/// The groove cut out of its bore: from inside the bore to its outer radius, and its lowest
/// and highest point (millimetres).
const GROOVE_FROM: f64 = 4.0;
const GROOVE_OUT: f64 = 7.0;
const GROOVE_LOW: f64 = 2.0;
const GROOVE_HIGH: f64 = 6.0;
/// The relative differences allowed between the measured and the calculated volumes.
const BODY_TOLERANCE: f64 = 1e-6;
const REMOVED_TOLERANCE: f64 = 1e-4;

/// Helpers, in a `cfg(test)` module so the workspace's test-only lint allowances apply.
#[cfg(test)]
mod support {
    use super::*;

    /// A point given in inches.
    pub(crate) fn inch(x: f64, y: f64) -> Point {
        let m = Units::Inch.metres();
        Point { x: x * m, y: y * m }
    }

    /// Lines through `points` in order, the last one back to the first.
    pub(crate) fn outline(points: &[Point]) -> Vec<Element> {
        let next = points.iter().cycle().skip(1);
        points.iter().zip(next).map(|(&start, &end)| Element::Line { start, end }).collect()
    }

    /// The answer of one backend call; any error stops the test at once.
    pub(crate) fn timed<T>(label: &str, call: impl FnOnce() -> Result<T, BackendError>) -> T {
        let started = Instant::now();
        let result = call();
        let took = started.elapsed();
        match result {
            Ok(value) => {
                println!("{label}: {:.1} ms", took.as_secs_f64() * 1000.0);
                value
            }
            Err(e) => panic!(
                "{label} failed after {} ms ({:?}: {e}), stopping without retrying",
                took.as_millis(),
                e.kind()
            ),
        }
    }

    /// Check a sketch against the (relations, dimensions) it must get; its id.
    pub(crate) fn checked_sketch(
        label: &str,
        done: &SketchDone,
        expected: (usize, usize),
    ) -> SketchId {
        let c = &done.constraints;
        println!(
            "  {} relations, {} dimensions, under-defined {:?}, Profile.End {}",
            c.relations.len(),
            c.dimensions.len(),
            c.under_defined,
            done.status
        );
        assert!(c.relations_refused.is_empty(), "{label}: refused {:?}", c.relations_refused);
        assert!(c.dimensions_refused.is_empty(), "{label}: refused {:?}", c.dimensions_refused);
        assert_eq!((c.relations.len(), c.dimensions.len()), expected, "{label}: {c:?}");
        let statuses: Vec<Option<i64>> = c.dimensions.iter().map(|d| d.status).collect();
        assert!(statuses.iter().all(|s| *s == Some(DIM_DRIVING)), "{label}: {statuses:?}");
        assert_eq!(c.under_defined, Some(false), "{label}: not fully defined");
        done.id.unwrap_or_else(|| panic!("{label}: Profile.End answered {}", done.status))
    }

    /// Check a feature: built, and the body one connected solid.
    pub(crate) fn check_feature(label: &str, done: &FeatureDone) {
        let status = done.feature.as_ref().and_then(|f| f.status);
        println!(
            "  {}, features {:?} -> {:?}, status {status:?}, shells {:?}, volume {:?} in^3",
            done.method,
            done.before,
            done.after,
            done.shells,
            done.volume.map(cubic_inches)
        );
        assert_eq!(status, Some(FeatureStatus::Ok), "{label}");
        assert_eq!(done.shells, Some(1), "{label}");
    }

    pub(crate) fn cubic_inches(cubic_metres: f64) -> f64 {
        cubic_metres / Units::Inch.metres().powi(3)
    }

    /// Inches as metres, as the tools convert them.
    pub(crate) fn metres(inches: f64) -> f64 {
        length(inches, Units::Inch, "radius").unwrap()
    }

    /// A point given in millimetres.
    pub(crate) fn mm(x: f64, y: f64) -> Point {
        let m = Units::Millimetre.metres();
        Point { x: x * m, y: y * m }
    }

    /// Cubic millimetres as cubic metres.
    pub(crate) fn cubic_metres(cubic_mm: f64) -> f64 {
        cubic_mm * Units::Millimetre.metres().powi(3)
    }

    /// The closed outline through `at` on plane 3 of `doc`, about the plane's y axis.
    pub(crate) fn about_y(doc: DocId, at: &[Point]) -> SketchSpec {
        let axis = Some((mm(0.0, 0.0), mm(0.0, 1.0)));
        SketchSpec::new(doc, 3, outline(at), axis).unwrap()
    }

    /// The id of the sketch `spec` once Solid Edge took it; refusals are only printed.
    pub(crate) fn turned(backend: &ComBackend, label: &str, spec: &SketchSpec) -> SketchId {
        let done = timed(label, || backend.sketch(spec));
        let c = &done.constraints;
        println!("  refused: {:?} {:?}", c.relations_refused, c.dimensions_refused);
        done.id.unwrap_or_else(|| panic!("{label}: Profile.End answered {}", done.status))
    }

    /// Whether `measured` is within `tolerance` of `expected`, relative to it.
    pub(crate) fn near(measured: f64, expected: f64, tolerance: f64) -> bool {
        (measured - expected).abs() <= expected.abs() * tolerance
    }

    /// The ring: a triangle beside the axis, a full turn; its volume against Pappus (2 pi
    /// times the centroid's distance from the axis times the area).
    pub(crate) fn check_ring(backend: &ComBackend, doc: DocId) {
        let triangle = [mm(RING_IN, 0.0), mm(RING_OUT, 0.0), mm(RING_IN, RING_HEIGHT)];
        let ring = turned(backend, "sketch 1 (ring)", &about_y(doc, &triangle));
        let turn = angle(360.0).unwrap();
        let spec = RevolveSpec { document: doc, sketch: ring, angle: turn, side: Side::Right };
        let done = timed("revolve (ring)", || backend.revolve(&spec));
        let area = (RING_OUT - RING_IN) * RING_HEIGHT / 2.0;
        let centroid = (2.0 * RING_IN + RING_OUT) / 3.0;
        let expected = cubic_metres(2.0 * PI * centroid * area);
        let volume = done.volume.expect("the ring's volume");
        println!("  volume {volume:e} m^3 ({:?}), expected {expected:e} m^3", done.volume_accuracy);
        assert_eq!(done.volume_accuracy, VolumeAccuracy::Accurate);
        assert!(near(volume, expected, BODY_TOLERANCE), "volume {volume} m^3");
    }

    /// The groove: a rectangle from inside the bore into the ring, a full turn; the volume
    /// removed against the calculated ring of it.
    pub(crate) fn check_groove(backend: &ComBackend, doc: DocId) {
        let xs = [GROOVE_FROM, GROOVE_OUT, GROOVE_OUT, GROOVE_FROM];
        let ys = [GROOVE_LOW, GROOVE_LOW, GROOVE_HIGH, GROOVE_HIGH];
        let corners: Vec<Point> = xs.into_iter().zip(ys).map(|(x, y)| mm(x, y)).collect();
        let groove = turned(backend, "sketch 2 (groove)", &about_y(doc, &corners));
        let turn = angle(360.0).unwrap();
        let spec = CutRevolveSpec { document: doc, sketch: groove, angle: turn, side: Side::Right };
        let cut = timed("cut revolve (groove)", || backend.cut_revolve(&spec));
        let ring_area = GROOVE_OUT * GROOVE_OUT - RING_IN * RING_IN;
        let expected = cubic_metres(PI * ring_area * (GROOVE_HIGH - GROOVE_LOW));
        let removed = cut.removed().expect("the volume removed");
        println!("  removed {removed:e} m^3 ({:?}), expected {expected:e} m^3", cut.accuracy());
        assert_eq!(cut.accuracy(), VolumeAccuracy::Accurate);
        assert!(near(removed, expected, REMOVED_TOLERANCE), "removed {removed} m^3");
    }

    /// What one generic get answered; a refusal or an error stops the test.
    pub(crate) fn generic_get(
        backend: &ComBackend,
        target: GenericTarget,
        member: &str,
    ) -> GenericValue {
        let asked = GenericRequest {
            kind: CallKind::Get,
            target,
            member: member.to_owned(),
            args: Vec::new(),
        };
        let check = |_: &ObjectType| Ok::<CallPlan, GenericRefusal>(CallPlan::default());
        match timed(&format!("get {member}"), || backend.generic(&asked, &check)) {
            GenericOutcome::Answered(answer) => answer.value,
            other => panic!("get {member} was refused: {other:?}"),
        }
    }

    /// The active document's `ProfileSets.Count`, after a check that the active document is
    /// the part named `name`; every handle taken is given back.
    pub(crate) fn profile_sets(backend: &ComBackend, name: Option<&str>) -> i64 {
        let active = generic_get(backend, GenericTarget::ActiveDocument, "Name");
        let GenericValue::Text(active) = active else { panic!("no name: {active:?}") };
        assert_eq!(Some(active.as_str()), name, "the active document is not the new part");
        let sets = generic_get(backend, GenericTarget::ActiveDocument, "ProfileSets");
        let GenericValue::Object(sets) = sets else { panic!("not an object: {sets:?}") };
        let count = generic_get(backend, GenericTarget::Handle(sets.handle), "Count");
        backend.generic_release(&ReleaseRequest::All).unwrap();
        match count {
            GenericValue::Int(n) => n,
            other => panic!("ProfileSets.Count answered {other:?}"),
        }
    }

    /// Three sides of a 1 in square on plane 1 of `doc`: an open profile. The spec is built
    /// closed, then its fourth side and the joints that name it are taken out, so the tool's
    /// own check (which takes closed chains only) is passed by hand.
    pub(crate) fn open_profile(doc: DocId) -> SketchSpec {
        let square = [inch(0.0, 0.0), inch(1.0, 0.0), inch(1.0, 1.0), inch(0.0, 1.0)];
        let mut spec = SketchSpec::new(doc, 1, outline(&square), None).unwrap();
        let open = spec.elements.len().checked_sub(1).unwrap();
        spec.elements.truncate(open);
        spec.loop_of.truncate(open);
        spec.joints.retain(|j| j.first < open && j.second < open);
        spec
    }
}

use support::*;

#[test]
#[ignore = "needs a running Solid Edge; creates one new part and leaves it open, unsaved"]
fn the_acceptance_part_is_built_in_a_new_part() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    let started = Instant::now();
    let part = match backend.part_new() {
        Ok(part) => part,
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("part_new: Solid Edge not running; nothing is created");
            return;
        }
        Err(e) => panic!("part_new failed ({:?}: {e}), stopping without retrying", e.kind()),
    };
    println!(
        "part_new: {} in {:.1} ms, kind {:?}, mode before {:?}, switched {}",
        part.id,
        started.elapsed().as_secs_f64() * 1000.0,
        part.kind.map(|k| k.label()),
        part.mode_before,
        part.switched_to_ordered
    );
    let doc = part.id;
    let revolve = |sketch: SketchId, degrees: f64| RevolveSpec {
        document: doc,
        sketch,
        angle: angle(degrees).unwrap(),
        side: Side::Right,
    };

    // The bend: a tube section on plane 3 revolved a quarter turn around the plane's y axis.
    let tube = vec![
        Element::Circle { centre: inch(BEND, 0.0), radius: metres(OUTER) },
        Element::Circle { centre: inch(BEND, 0.0), radius: metres(INNER) },
    ];
    let axis = Some((inch(0.0, 0.0), inch(0.0, 1.0)));
    let spec = SketchSpec::new(doc, 3, tube, axis).unwrap();
    let done = timed("sketch 1 (tube)", || backend.sketch(&spec));
    let sketch = checked_sketch("sketch 1", &done, (4, 4));
    let done = timed("revolve 1 (bend)", || backend.revolve(&revolve(sketch, 90.0)));
    check_feature("revolve 1", &done);

    // The sleeves: the leg outline on plane 1 around each end of the bend, a full turn each.
    // On plane 1 the bend's ends lie along x = R and along y = -R.
    let first: Vec<Point> = LEG.iter().map(|&(s, n)| inch(BEND + n, s)).collect();
    let second: Vec<Point> = LEG.iter().map(|&(s, n)| inch(-s, n - BEND)).collect();
    let legs = [
        (first, (inch(BEND, 0.0), inch(BEND, 1.0))),
        (second, (inch(0.0, -BEND), inch(-1.0, -BEND))),
    ];
    let mut last = done;
    for (number, (points, axis)) in [2, 3].into_iter().zip(legs) {
        let spec = SketchSpec::new(doc, 1, outline(&points), Some(axis)).unwrap();
        let done = timed(&format!("sketch {number} (sleeve)"), || backend.sketch(&spec));
        let sketch = checked_sketch(&format!("sketch {number}"), &done, (22, 12));
        let label = format!("revolve {number} (sleeve)");
        last = timed(&label, || backend.revolve(&revolve(sketch, 360.0)));
        check_feature(&label, &last);
    }

    let volume = last.volume.map(cubic_inches).expect("the body's volume");
    println!("volume: {volume:.6} in^3 (expected {VOLUME_IN3} in^3)");
    assert!((volume - VOLUME_IN3).abs() <= VOLUME_TOLERANCE_IN3, "volume {volume} in^3");
    // Kept by the registry: the document, and each sketch's profile and axis.
    assert_eq!(backend.live_handles().unwrap(), Some(7));
}

#[test]
#[ignore = "needs a running Solid Edge; creates one new part, draws an open profile in it and \
            closes it without saving"]
fn a_profile_solid_edge_refuses_leaves_no_profile_set_behind() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    let part = match backend.part_new() {
        Ok(part) => part,
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("part_new: Solid Edge not running; nothing is created");
            return;
        }
        Err(e) => panic!("part_new failed ({:?}: {e}), stopping without retrying", e.kind()),
    };
    let name = part.name.as_deref();
    let before = profile_sets(&backend, name);
    let done = timed("sketch (open profile)", || backend.sketch(&open_profile(part.id)));
    println!("  Profile.End {}, leftover {:?}", done.status, done.leftover);
    let after = profile_sets(&backend, name);
    println!("  ProfileSets.Count {before} before, {after} after");
    assert_eq!(done.id, None, "{done:?}");
    assert_ne!(done.status, 0, "{done:?}");
    assert_eq!(done.leftover, Some(Leftover::Removed), "{done:?}");
    assert_eq!(after, before, "the unfinished profile set stayed in the document");
    let discard = CloseSpec { document: part.id, discard: true };
    let closed = timed("close (discard)", || backend.document_close(&discard));
    assert!(closed.is_ok(), "close was refused: {closed:?}");
    assert_eq!(backend.live_handles().unwrap(), Some(0));
}

#[test]
#[ignore = "needs a running Solid Edge; creates one new part, revolves a ring and a groove in \
            it and closes it without saving"]
fn the_volume_of_curved_faces_is_read_accurately() {
    let backend = ComBackend::solid_edge(TIMEOUT);
    let part = match backend.part_new() {
        Ok(part) => part,
        Err(e) if e.kind() == ErrorKind::NotRunning => {
            println!("part_new: Solid Edge not running; nothing is created");
            return;
        }
        Err(e) => panic!("part_new failed ({:?}: {e}), stopping without retrying", e.kind()),
    };
    let doc = part.id;
    check_ring(&backend, doc);
    check_groove(&backend, doc);
    let discard = CloseSpec { document: doc, discard: true };
    let closed = timed("close (discard)", || backend.document_close(&discard));
    assert!(closed.is_ok(), "close was refused: {closed:?}");
    assert_eq!(backend.live_handles().unwrap(), Some(0));
}
