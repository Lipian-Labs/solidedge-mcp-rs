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

use std::time::{Duration, Instant};

use solidedge_mcp::backend::constraints::DIM_DRIVING;
use solidedge_mcp::backend::modeling::{angle, length};
use solidedge_mcp::backend::{
    Backend, BackendError, ComBackend, Element, ErrorKind, FeatureDone, FeatureStatus, Point,
    RevolveSpec, Side, SketchDone, SketchId, SketchSpec, Units,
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
