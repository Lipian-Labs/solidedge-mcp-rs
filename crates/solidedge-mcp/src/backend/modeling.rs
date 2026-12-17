// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of the modeling tools (`se_part_new`, `se_sketch`, `se_extrude`,
//! `se_revolve`), offered only in `full` mode, and the checks that need no Solid Edge.
//!
//! # Which documents
//!
//! The modeling tools change only documents this server created: `se_part_new` adds a part
//! document and the backend keeps its handle in a small session registry under an id
//! (`doc-1`, `doc-2`, ...); every other modeling tool names a document by that id, so there is
//! no way to name a document the server did not create. Sketches are kept the same way
//! (`sketch-1`, ...). This is the one exception to "release every handle before each call
//! returns": a document never saved has no path, so its identity could not be proven by name
//! on a later call. The registry is capped ([`MAX_DOCUMENTS`], [`MAX_SKETCHES`]), cleared when
//! the connection to Solid Edge is lost (the handles are stale then) and gone with the server.
//!
//! # Units and geometry
//!
//! Lengths come in inches or millimetres and are converted to metres, the unit of the API.
//! Sketch geometry is checked before anything is sent: finite numbers within
//! [`MAX_COORDINATE_M`], lines longer than [`TOLERANCE_M`], arcs whose start and end lie on one
//! radius, positive radii, a non-degenerate axis, and every end point of a line or arc meeting
//! exactly one other end point (a closed chain); circles are closed by themselves. The joints
//! found are passed on so the backend can tie them with key-point relations.

use std::fmt;

use super::DocumentKind;
use super::features::FeatureInfo;

/// The most elements one sketch takes.
pub const MAX_ELEMENTS: usize = 64;
/// The most documents the registry keeps.
pub const MAX_DOCUMENTS: usize = 6;
/// The most sketches the registry keeps.
pub const MAX_SKETCHES: usize = 64;
/// Two points closer than this (in metres) are one point; shorter lines are refused.
pub const TOLERANCE_M: f64 = 1e-6;
/// The largest coordinate, length or radius taken, in metres.
pub const MAX_COORDINATE_M: f64 = 100.0;
/// The ProgID `Documents.Add` gets for a part document.
pub const PART_PROG_ID: &str = "SolidEdge.PartDocument";

/// `ProfileValidationType.igProfileClosed`.
pub const PROFILE_CLOSED: i64 = 1;
/// `ProfileValidationType.igProfileAllowNested`, added when a sketch has more than one loop.
pub const PROFILE_ALLOW_NESTED: i64 = 8192;
/// `KeypointIndexConstants`: a line's start and end, an arc's start and end.
pub const KEY_LINE_START: i64 = 0;
/// See [`KEY_LINE_START`].
pub const KEY_LINE_END: i64 = 1;
/// See [`KEY_LINE_START`].
pub const KEY_ARC_START: i64 = 1;
/// See [`KEY_LINE_START`].
pub const KEY_ARC_END: i64 = 2;

/// The unit of a tool's lengths.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Units {
    /// Inches.
    Inch,
    /// Millimetres.
    Millimetre,
}

impl Units {
    /// Metres per unit.
    #[must_use]
    pub fn metres(self) -> f64 {
        match self {
            Self::Inch => 0.0254,
            Self::Millimetre => 0.001,
        }
    }

    /// `in` or `mm`.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Inch => "in",
            Self::Millimetre => "mm",
        }
    }
}

/// A point of a sketch plane, in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    /// Along the plane's x axis.
    pub x: f64,
    /// Along the plane's y axis.
    pub y: f64,
}

impl Point {
    /// The distance to `other`.
    #[must_use]
    pub fn distance_to(self, other: Self) -> f64 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}

/// One element of a sketch, in metres.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Element {
    /// A line from `start` to `end` (`Lines2d.AddBy2Points`).
    Line {
        /// Start point.
        start: Point,
        /// End point.
        end: Point,
    },
    /// An arc around `centre` from `start` to `end` (`Arcs2d.AddByCenterStartEnd`).
    Arc {
        /// Centre.
        centre: Point,
        /// Start point.
        start: Point,
        /// End point.
        end: Point,
    },
    /// A circle (`Circles2d.AddByCenterRadius`).
    Circle {
        /// Centre.
        centre: Point,
        /// Radius, positive.
        radius: f64,
    },
}

impl Element {
    /// The element's open ends with their key-point numbers; none for a circle.
    fn ends(&self) -> Option<[(Point, i64); 2]> {
        match *self {
            Self::Line { start, end } => Some([(start, KEY_LINE_START), (end, KEY_LINE_END)]),
            Self::Arc { start, end, .. } => Some([(start, KEY_ARC_START), (end, KEY_ARC_END)]),
            Self::Circle { .. } => None,
        }
    }

    /// The word for the element.
    #[must_use]
    pub fn word(&self) -> &'static str {
        match self {
            Self::Line { .. } => "line",
            Self::Arc { .. } => "arc",
            Self::Circle { .. } => "circle",
        }
    }
}

/// Two element ends that meet: element `first`'s key point `first_key` and element
/// `second`'s key point `second_key` (positions in the sketch's element list).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Joint {
    /// The first element.
    pub first: usize,
    /// Its key point.
    pub first_key: i64,
    /// The second element.
    pub second: usize,
    /// Its key point.
    pub second_key: i64,
}

/// What side of the profile plane a feature goes to (`FeaturePropertyConstants`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Side {
    /// `igRight` (2), the default.
    #[default]
    Right,
    /// `igLeft` (1).
    Left,
    /// `igSymmetric` (3): half to each side.
    Symmetric,
}

impl Side {
    /// The `FeaturePropertyConstants` number.
    #[must_use]
    pub fn constant(self) -> i64 {
        match self {
            Self::Left => 1,
            Self::Right => 2,
            Self::Symmetric => 3,
        }
    }

    /// `right`, `left` or `symmetric`.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Symmetric => "symmetric",
        }
    }
}

/// A document the server created, `doc-N`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DocId(pub u32);

/// A sketch the server created, `sketch-N`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SketchId(pub u32);

impl fmt::Display for DocId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "doc-{}", self.0)
    }
}

impl fmt::Display for SketchId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "sketch-{}", self.0)
    }
}

fn parse_id(text: &str, prefix: &str) -> Option<u32> {
    let digits = text.trim().strip_prefix(prefix)?;
    if digits.is_empty() || digits.len() > 9 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

impl DocId {
    /// `doc-N` as an id.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        parse_id(text, "doc-").map(Self)
    }
}

impl SketchId {
    /// `sketch-N` as an id.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        parse_id(text, "sketch-").map(Self)
    }
}

/// A sketch to create: checked by [`SketchSpec::new`].
#[derive(Debug, Clone, PartialEq)]
pub struct SketchSpec {
    /// The document.
    pub document: DocId,
    /// The base reference plane, 1 to 3 (`RefPlanes.Item`).
    pub plane: u8,
    /// The elements, in metres.
    pub elements: Vec<Element>,
    /// The axis of revolution (two points), when given.
    pub axis: Option<(Point, Point)>,
    /// The joints of the closed chains.
    pub joints: Vec<Joint>,
    /// How many closed loops the elements form.
    pub loops: usize,
    /// For each element, the number of its loop (0-based, in order of first element).
    pub loop_of: Vec<usize>,
    /// Pairs of elements (0-based) the caller wants equal.
    pub equal: Vec<(usize, usize)>,
}

impl SketchSpec {
    /// A checked sketch.
    ///
    /// # Errors
    ///
    /// A sentence naming what is wrong.
    pub fn new(
        document: DocId,
        plane: u8,
        elements: Vec<Element>,
        axis: Option<(Point, Point)>,
    ) -> Result<Self, String> {
        if !(1..=3).contains(&plane) {
            return Err(format!("`plane` is {plane}; give 1, 2 or 3 (a base reference plane)."));
        }
        let (joints, loop_of) = check_elements(&elements)?;
        let loops = loop_of.iter().max().map_or(0, |m| m.saturating_add(1));
        if let Some((a, b)) = axis {
            check_point(a, "the axis")?;
            check_point(b, "the axis")?;
            if a.distance_to(b) <= TOLERANCE_M {
                return Err("The axis is degenerate: its two points are the same.".to_owned());
            }
        }
        Ok(Self { document, plane, elements, axis, joints, loops, loop_of, equal: Vec::new() })
    }

    /// The sketch with `pairs` of elements (1-based, as the caller numbers them) made equal:
    /// two lines (equal length) or two circles or arcs (equal radius).
    ///
    /// # Errors
    ///
    /// A sentence naming a pair that does not name two different elements of one kind.
    pub fn with_equal(mut self, pairs: &[[usize; 2]]) -> Result<Self, String> {
        for &[a, b] in pairs {
            let kinds = (
                a.checked_sub(1).and_then(|i| self.elements.get(i)),
                b.checked_sub(1).and_then(|i| self.elements.get(i)),
            );
            let same_kind = match kinds {
                (Some(Element::Line { .. }), Some(Element::Line { .. })) => true,
                (Some(Element::Line { .. }), _) | (_, Some(Element::Line { .. })) => false,
                (Some(_), Some(_)) => true,
                _ => false,
            };
            if a == b || !same_kind {
                return Err(format!(
                    "`equal` pair [{a}, {b}] must name two different elements (1 to {}): two \
                     lines, or two circles or arcs.",
                    self.elements.len()
                ));
            }
            self.equal.push((a.saturating_sub(1), b.saturating_sub(1)));
        }
        Ok(self)
    }

    /// The `ProfileValidationType` flags `Profile.End` gets: closed, and nested loops allowed
    /// when there is more than one loop.
    #[must_use]
    pub fn validation(&self) -> i64 {
        if self.loops > 1 { PROFILE_CLOSED | PROFILE_ALLOW_NESTED } else { PROFILE_CLOSED }
    }
}

fn check_number(value: f64, what: &str) -> Result<(), String> {
    if !value.is_finite() || value.abs() > MAX_COORDINATE_M {
        return Err(format!(
            "{what} is {value}, which is not a finite number within {MAX_COORDINATE_M} m."
        ));
    }
    Ok(())
}

fn check_point(p: Point, what: &str) -> Result<(), String> {
    check_number(p.x, what)?;
    check_number(p.y, what)
}

/// Check the elements; the joints of their chains and each element's loop number.
fn check_elements(elements: &[Element]) -> Result<(Vec<Joint>, Vec<usize>), String> {
    if elements.is_empty() {
        return Err("`elements` is empty: give lines, arcs or circles.".to_owned());
    }
    if elements.len() > MAX_ELEMENTS {
        return Err(format!(
            "{} elements given; a sketch takes at most {MAX_ELEMENTS}.",
            elements.len()
        ));
    }
    for (at, element) in elements.iter().enumerate() {
        let what = format!("element {} ({})", at.saturating_add(1), element.word());
        match *element {
            Element::Line { start, end } => {
                check_point(start, &what)?;
                check_point(end, &what)?;
                if start.distance_to(end) <= TOLERANCE_M {
                    return Err(format!("{what} has no length."));
                }
            }
            Element::Arc { centre, start, end } => {
                for p in [centre, start, end] {
                    check_point(p, &what)?;
                }
                let (r1, r2) = (centre.distance_to(start), centre.distance_to(end));
                if r1 <= TOLERANCE_M || r2 <= TOLERANCE_M {
                    return Err(format!("{what} has a zero radius."));
                }
                if (r1 - r2).abs() > TOLERANCE_M {
                    return Err(format!(
                        "{what}: start and end are not on one radius ({r1} m and {r2} m from \
                         the centre)."
                    ));
                }
                if start.distance_to(end) <= TOLERANCE_M {
                    return Err(format!("{what} starts where it ends; use a circle."));
                }
            }
            Element::Circle { centre, radius } => {
                check_point(centre, &what)?;
                check_number(radius, &what)?;
                if radius <= TOLERANCE_M {
                    return Err(format!("{what} needs a radius above zero."));
                }
            }
        }
    }
    // Every open end must meet exactly one other open end.
    let ends: Vec<(usize, Point, i64)> = elements
        .iter()
        .enumerate()
        .filter_map(|(at, e)| e.ends().map(|ends| ends.map(|(p, k)| (at, p, k))))
        .flatten()
        .collect();
    let mut joints = Vec::new();
    let mut parent: Vec<usize> = (0..elements.len()).collect();
    for (i, &(at, p, key)) in ends.iter().enumerate() {
        let meeting: Vec<&(usize, Point, i64)> = ends
            .iter()
            .enumerate()
            .filter(|(j, other)| *j != i && other.1.distance_to(p) <= TOLERANCE_M)
            .map(|(_, other)| other)
            .collect();
        let element = elements.get(at).map_or("element", Element::word);
        match meeting.as_slice() {
            [] => {
                return Err(format!(
                    "The sketch is not closed: the {} of element {} ({element}) at ({}, {}) m \
                     meets no other end.",
                    if key == KEY_LINE_START || key == KEY_ARC_START { "start" } else { "end" },
                    at.saturating_add(1),
                    p.x,
                    p.y
                ));
            }
            [(other, _, other_key)] => {
                let (other, other_key) = (*other, *other_key);
                if other == at {
                    return Err(format!("Element {} closes on itself.", at.saturating_add(1)));
                }
                if i < ends.iter().position(|e| e.0 == other && e.2 == other_key).unwrap_or(0) {
                    joints.push(Joint {
                        first: at,
                        first_key: key,
                        second: other,
                        second_key: other_key,
                    });
                    union(&mut parent, at, other);
                }
            }
            _ => {
                return Err(format!(
                    "More than two element ends meet at ({}, {}) m; a profile is a simple closed \
                     chain.",
                    p.x, p.y
                ));
            }
        }
    }
    let roots: Vec<usize> = (0..elements.len()).map(|e| find(&mut parent, e)).collect();
    let mut seen: Vec<usize> = Vec::new();
    let loop_of = roots
        .iter()
        .map(|r| match seen.iter().position(|s| s == r) {
            Some(at) => at,
            None => {
                seen.push(*r);
                seen.len().saturating_sub(1)
            }
        })
        .collect();
    Ok((joints, loop_of))
}

fn find(parent: &mut [usize], mut e: usize) -> usize {
    while let Some(&p) = parent.get(e) {
        if p == e {
            break;
        }
        e = p;
    }
    e
}

fn union(parent: &mut [usize], a: usize, b: usize) {
    let (ra, rb) = (find(parent, a), find(parent, b));
    if let Some(slot) = parent.get_mut(ra) {
        *slot = rb;
    }
}

/// A finite extruded protrusion to create.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtrudeSpec {
    /// The document.
    pub document: DocId,
    /// The sketch.
    pub sketch: SketchId,
    /// The distance, in metres, positive.
    pub distance: f64,
    /// The side of the profile plane.
    pub side: Side,
}

/// A finite revolved protrusion to create.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RevolveSpec {
    /// The document.
    pub document: DocId,
    /// The sketch, which must have an axis.
    pub sketch: SketchId,
    /// The angle, in radians, above 0 and at most a full turn.
    pub angle: f64,
    /// The side of the profile plane.
    pub side: Side,
}

/// A length in `units` as metres, checked to be positive and within range.
///
/// # Errors
///
/// A sentence naming `what`.
pub fn length(value: f64, units: Units, what: &str) -> Result<f64, String> {
    let metres = value * units.metres();
    if !value.is_finite() || value <= 0.0 || metres > MAX_COORDINATE_M {
        return Err(format!(
            "`{what}` is {value} {}; give a length above zero and at most {MAX_COORDINATE_M} m.",
            units.label()
        ));
    }
    Ok(metres)
}

/// An angle in degrees as radians, checked: above 0 and at most 360.
///
/// # Errors
///
/// A sentence.
pub fn angle(degrees: f64) -> Result<f64, String> {
    if !degrees.is_finite() || degrees <= 0.0 || degrees > 360.0 {
        return Err(format!("`angle_deg` is {degrees}; give an angle above 0 and at most 360."));
    }
    Ok(degrees.to_radians())
}

/// A part document `se_part_new` created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewPart {
    /// Its id in the registry.
    pub id: DocId,
    /// Its name (a title; it is never saved by this server).
    pub name: Option<String>,
    /// Its kind as Solid Edge reports it.
    pub kind: Option<DocumentKind>,
    /// Its modeling mode before this server changed anything (1 synchronous, 2 ordered).
    pub mode_before: Option<i64>,
    /// Whether this server switched it to ordered.
    pub switched_to_ordered: bool,
}

/// A sketch `se_sketch` created.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SketchDone {
    /// Its id, `None` when `Profile.End` refused the profile (it was not registered).
    pub id: Option<SketchId>,
    /// The reference plane's name.
    pub plane_name: Option<String>,
    /// How many elements were added.
    pub elements: usize,
    /// The relations and dimensions added or refused.
    pub constraints: super::constraints::ConstraintReport,
    /// Whether an axis of revolution was set.
    pub axis: bool,
    /// The validation flags passed to `Profile.End`.
    pub validation: i64,
    /// What `Profile.End` returned (0: valid).
    pub status: i64,
}

/// A feature `se_extrude` or `se_revolve` created, re-read afterwards.
#[derive(Debug, Clone, PartialEq)]
pub struct FeatureDone {
    /// The member that created it, e.g. `Models.AddFiniteRevolvedProtrusion`.
    pub method: &'static str,
    /// The number of entries of the ordered feature list before.
    pub before: Option<usize>,
    /// And after.
    pub after: Option<usize>,
    /// The last entry of the list after the change.
    pub feature: Option<FeatureInfo>,
    /// The model body's volume afterwards, in cubic metres.
    pub volume: Option<f64>,
    /// The number of shells of the body afterwards: 1 for one connected solid.
    pub shells: Option<usize>,
}

/// What the registry holds, for checks without Solid Edge.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Registered {
    /// The documents.
    pub documents: Vec<DocId>,
    /// The sketches: id, document, whether it has an axis.
    pub sketches: Vec<(SketchId, DocId, bool)>,
}

impl Registered {
    /// Whether `doc` is known.
    #[must_use]
    pub fn has_document(&self, doc: DocId) -> bool {
        self.documents.contains(&doc)
    }

    /// The sketch's document and whether it has an axis.
    #[must_use]
    pub fn sketch(&self, id: SketchId) -> Option<(DocId, bool)> {
        self.sketches.iter().find(|(s, _, _)| *s == id).map(|(_, d, a)| (*d, *a))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    fn line(a: (f64, f64), b: (f64, f64)) -> Element {
        Element::Line { start: p(a.0, a.1), end: p(b.0, b.1) }
    }

    #[test]
    fn ids_parse_and_print() {
        assert_eq!(DocId::parse("doc-3"), Some(DocId(3)));
        assert_eq!(DocId(3).to_string(), "doc-3");
        assert_eq!(SketchId::parse(" sketch-12 "), Some(SketchId(12)));
        for bad in ["doc-", "doc-x", "doc--1", "sketch-1", "doc-1234567890", "Doc-1"] {
            assert_eq!(DocId::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn units_lengths_and_angles() {
        assert!((length(2.0, Units::Inch, "d").unwrap() - 0.0508).abs() < 1e-12);
        assert!((length(25.0, Units::Millimetre, "d").unwrap() - 0.025).abs() < 1e-12);
        assert!(length(0.0, Units::Inch, "d").is_err());
        assert!(length(-1.0, Units::Inch, "d").is_err());
        assert!(length(f64::NAN, Units::Inch, "d").is_err());
        assert!(length(1e6, Units::Millimetre, "d").is_err());
        assert!((angle(90.0).unwrap() - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert!(angle(360.0).is_ok());
        assert!(angle(0.0).is_err());
        assert!(angle(360.5).is_err());
        assert_eq!(Side::default().constant(), 2);
        assert_eq!(Side::Left.constant(), 1);
        assert_eq!(Side::Symmetric.constant(), 3);
    }

    #[test]
    fn a_closed_rectangle_has_four_joints_and_one_loop() {
        let rect = vec![
            line((0.0, 0.0), (1.0, 0.0)),
            line((1.0, 0.0), (1.0, 1.0)),
            line((1.0, 1.0), (0.0, 1.0)),
            line((0.0, 1.0), (0.0, 0.0)),
        ];
        let spec = SketchSpec::new(DocId(1), 3, rect, None).unwrap();
        assert_eq!(spec.joints.len(), 4);
        assert_eq!(spec.loops, 1);
        assert_eq!(spec.validation(), PROFILE_CLOSED);
        assert!(spec.joints.contains(&Joint {
            first: 0,
            first_key: KEY_LINE_END,
            second: 1,
            second_key: KEY_LINE_START
        }));
    }

    #[test]
    fn two_circles_are_two_loops_and_allow_nesting() {
        let annulus = vec![
            Element::Circle { centre: p(0.04, 0.0), radius: 0.01 },
            Element::Circle { centre: p(0.04, 0.0), radius: 0.009 },
        ];
        let axis = Some((p(0.0, -0.01), p(0.0, 0.01)));
        let spec = SketchSpec::new(DocId(1), 3, annulus, axis).unwrap();
        assert!(spec.joints.is_empty());
        assert_eq!(spec.loops, 2);
        assert_eq!(spec.validation(), PROFILE_CLOSED | PROFILE_ALLOW_NESTED);
    }

    #[test]
    fn a_line_and_an_arc_close_a_half_disc() {
        let half = vec![
            line((-1.0, 0.0), (1.0, 0.0)),
            Element::Arc { centre: p(0.0, 0.0), start: p(1.0, 0.0), end: p(-1.0, 0.0) },
        ];
        let spec = SketchSpec::new(DocId(1), 1, half, None).unwrap();
        assert_eq!(spec.joints.len(), 2);
        assert!(spec.joints.iter().any(|j| j.first_key == KEY_LINE_END
            && j.second == 1
            && j.second_key == KEY_ARC_START));
    }

    #[test]
    fn bad_geometry_is_refused_before_anything_is_sent() {
        let cases: Vec<(Vec<Element>, Option<(Point, Point)>, &str)> = vec![
            (vec![], None, "is empty"),
            (vec![line((0.0, 0.0), (0.0, 0.0))], None, "has no length"),
            (vec![line((0.0, 0.0), (1.0, 0.0)), line((1.0, 0.0), (0.0, 0.5))], None, "not closed"),
            (vec![Element::Circle { centre: p(0.0, 0.0), radius: 0.0 }], None, "radius above zero"),
            (
                vec![Element::Arc { centre: p(0.0, 0.0), start: p(1.0, 0.0), end: p(0.0, 2.0) }],
                None,
                "not on one radius",
            ),
            (vec![line((0.0, 0.0), (f64::NAN, 0.0))], None, "not a finite number"),
            (
                vec![Element::Circle { centre: p(0.0, 0.0), radius: 1.0 }],
                Some((p(1.0, 1.0), p(1.0, 1.0))),
                "degenerate",
            ),
            (
                vec![
                    line((0.0, 0.0), (1.0, 0.0)),
                    line((1.0, 0.0), (0.0, 1.0)),
                    line((0.0, 1.0), (0.0, 0.0)),
                    line((1.0, 0.0), (2.0, 0.0)),
                ],
                None,
                "More than two",
            ),
            (
                (0..=MAX_ELEMENTS)
                    .map(|_| Element::Circle { centre: p(0.0, 0.0), radius: 1.0 })
                    .collect(),
                None,
                "at most 64",
            ),
        ];
        for (elements, axis, expected) in cases {
            let err = SketchSpec::new(DocId(1), 1, elements, axis).unwrap_err();
            assert!(err.contains(expected), "{err} / {expected}");
        }
        let circle = vec![Element::Circle { centre: p(0.0, 0.0), radius: 1.0 }];
        assert!(
            SketchSpec::new(DocId(1), 0, circle.clone(), None).unwrap_err().contains("1, 2 or 3")
        );
        assert!(SketchSpec::new(DocId(1), 4, circle, None).is_err());
    }

    #[test]
    fn registered_lookups() {
        let reg =
            Registered { documents: vec![DocId(1)], sketches: vec![(SketchId(1), DocId(1), true)] };
        assert!(reg.has_document(DocId(1)));
        assert!(!reg.has_document(DocId(2)));
        assert_eq!(reg.sketch(SketchId(1)), Some((DocId(1), true)));
        assert_eq!(reg.sketch(SketchId(2)), None);
    }
}
