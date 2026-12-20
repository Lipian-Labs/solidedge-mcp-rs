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
//! (`sketch-1`, ...), and so are the reference planes `se_plane` made (`plane-1`, ...). This
//! is the one exception to "release every handle before each call returns": a document never
//! saved has no path, so its identity could not be proven by name on a later call. The
//! registry is capped ([`MAX_DOCUMENTS`], [`MAX_SKETCHES`], [`plane::MAX_PLANES`]), cleared
//! when the connection to Solid Edge is lost (the handles are stale then) and gone with the
//! server. A document the user closed in Solid Edge is dropped, with its sketches and planes,
//! when a cap would refuse or when a tool finds it gone (issue 60).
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

use self::geometry::{check_elements, check_point};
use super::DocumentKind;
use super::features::FeatureInfo;

pub use self::cutout::{
    CUT_VOLUME_TOLERANCE, CutCheck, CutDone, CutExtent, CutExtrudeSpec, CutRevolveSpec,
};
pub use self::extent::{
    EXTENT_FINITE, EXTENT_FROM_TO, EXTENT_THROUGH_ALL, EXTENT_THROUGH_NEXT, Extent, ExtrudeSpec,
    extent_type_words,
};
pub use self::leftover::Leftover;
pub use self::volume::VolumeAccuracy;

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

    /// `start` or `end` for the key point `key` of this element. The numbers overlap (a
    /// line's end and an arc's start are both 1), so the element decides.
    #[must_use]
    pub fn end_word(&self, key: i64) -> &'static str {
        let start_key =
            if matches!(self, Self::Arc { .. }) { KEY_ARC_START } else { KEY_LINE_START };
        if key == start_key { "start" } else { "end" }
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
    /// The base reference plane, 1 to 3 (`RefPlanes.Item`): the plane the sketch is on, or the
    /// one its made plane is parallel to; `None` on an angled plane, for which the tool records
    /// no base plane ([`SketchSpec::on_angled`]).
    pub plane: Option<u8>,
    /// The plane `se_plane` made that the sketch is on, when it is not on a base plane
    /// ([`SketchSpec::on_made`]).
    pub on: Option<plane::PlaneId>,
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
    /// Names and formulas for some dimensions ([`SketchSpec::with_names`]).
    pub names: Vec<super::variable_set::DimensionName>,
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
        Self::drawn(document, Some(plane), (elements, axis))
    }

    /// A checked sketch on base plane `plane`, or on no base plane (`None`, see
    /// [`SketchSpec::on_angled`]).
    fn drawn(
        document: DocId,
        plane: Option<u8>,
        (elements, axis): (Vec<Element>, Option<(Point, Point)>),
    ) -> Result<Self, String> {
        let (joints, loop_of) = check_elements(&elements)?;
        let loops = loop_of.iter().max().map_or(0, |m| m.saturating_add(1));
        if let Some((a, b)) = axis {
            check_point(a, "the axis")?;
            check_point(b, "the axis")?;
            if a.distance_to(b) <= TOLERANCE_M {
                return Err("The axis is degenerate: its two points are the same.".to_owned());
            }
        }
        let (equal, names, on) = (Vec::new(), Vec::new(), None);
        Ok(Self { document, plane, on, elements, axis, joints, loops, loop_of, equal, names })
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
#[derive(Debug, Clone, PartialEq)]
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
    /// What became of the profile set when `Profile.End` refused the profile; `None` for a
    /// valid one.
    pub leftover: Option<Leftover>,
    /// Where a registered sketch on a plane `se_plane` made lies in the part; `None` on a base
    /// plane (not read), for a refused profile, or when Solid Edge did not answer.
    pub frame: Option<plane::SketchFrame>,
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
    /// The made feature's `ExtentType`, read back for a through-all, through-next or from/to
    /// extrusion ([`extent_type_words`]); `None` for every other feature.
    pub extent_type: Option<i64>,
    /// The model body's volume afterwards, in cubic metres.
    pub volume: Option<f64>,
    /// How `volume` was read.
    pub volume_accuracy: VolumeAccuracy,
    /// The number of shells of the body afterwards: 1 for one connected solid.
    pub shells: Option<usize>,
}

/// The note every error of a step after a feature was added carries (issue 64): the framing
/// and the re-reads of the feature list and the body.
pub const FEATURE_ADDED: &str = "the feature was added to the model before this; look at \
                                 se_features before calling again, or a second one is added";

/// The note a timeout of the call that adds a feature carries (issue 64): Solid Edge may still
/// finish the call.
pub const FEATURE_MAY_BE_ADDED: &str = "the call that adds the feature was sent and Solid Edge \
                                        may still finish it, so the feature may be in the \
                                        model; look at se_features before calling again, or a \
                                        second one may be added";

/// What the registry holds, for checks without Solid Edge.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Registered {
    /// The documents, those `se_part_new` created and those `se_open` opened.
    pub documents: Vec<DocId>,
    /// The documents `se_open` opened, with their kind (also in `documents`); every other
    /// document is a part `se_part_new` created.
    pub opened: Vec<(DocId, DocumentKind)>,
    /// The sketches: id, document, whether it has an axis.
    pub sketches: Vec<(SketchId, DocId, bool)>,
}

impl Registered {
    /// Whether `doc` is known.
    #[must_use]
    pub fn has_document(&self, doc: DocId) -> bool {
        self.documents.contains(&doc)
    }

    /// The kind of `doc`, `None` when it is not registered.
    #[must_use]
    pub fn kind(&self, doc: DocId) -> Option<DocumentKind> {
        if !self.has_document(doc) {
            return None;
        }
        let opened = self.opened.iter().find(|(d, _)| *d == doc).map(|(_, kind)| *kind);
        Some(opened.unwrap_or(DocumentKind::Part))
    }

    /// Whether the registered `doc` is of a kind `needs` takes, or the sentence why not.
    /// A document not registered passes: the caller checks that first.
    ///
    /// # Errors
    ///
    /// The sentence of an error result.
    pub fn check_kind(&self, doc: DocId, needs: Needs) -> Result<(), String> {
        match self.kind(doc) {
            Some(kind) if !needs.accepts(kind) => Err(kind_refusal(doc, kind, needs)),
            _ => Ok(()),
        }
    }

    /// The sketch's document and whether it has an axis.
    #[must_use]
    pub fn sketch(&self, id: SketchId) -> Option<(DocId, bool)> {
        self.sketches.iter().find(|(s, _, _)| *s == id).map(|(_, d, a)| (*d, *a))
    }
}

/// What kind of registered document a tool works on. Documents `se_part_new` created are
/// parts; `se_open` can register any kind, so every tool that names a document says which it
/// takes, and another kind is refused before anything is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Needs {
    /// A part: the modeling tools, `se_feature_suppress` and `se_drawing`.
    Part,
    /// A model with a variable table and a 3-D window (part, sheet metal, assembly,
    /// weldment): `se_variable_set` and `se_view`.
    Model,
}

impl Needs {
    /// Whether a document of `kind` will do.
    #[must_use]
    pub fn accepts(self, kind: DocumentKind) -> bool {
        match self {
            Self::Part => kind == DocumentKind::Part,
            Self::Model => super::variables::reads_variables(Some(kind)),
        }
    }

    /// What it takes, in words.
    #[must_use]
    pub fn words(self) -> &'static str {
        match self {
            Self::Part => "a part",
            Self::Model => "a part, sheet metal or assembly document",
        }
    }
}

/// The sentence for a registered document of a kind a tool does not take.
#[must_use]
pub fn kind_refusal(doc: DocId, kind: DocumentKind, needs: Needs) -> String {
    format!(
        "{doc} is an opened {} document; this tool works only on {}. Nothing was sent.",
        kind.label(),
        needs.words()
    )
}

mod cutout;
mod extent;
mod geometry;
pub mod hole;
mod leftover;
pub mod plane;
pub mod suppress;
pub mod sweep;
mod volume;

#[cfg(test)]
mod tests;
