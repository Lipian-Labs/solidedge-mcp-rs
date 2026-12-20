// SPDX-License-Identifier: MIT OR Apache-2.0
//! Reference planes (`se_plane`, issue 108): parallel planes at an offset and planes at an
//! angle; the plain data and the checks that need no Solid Edge.
//!
//! Measured on Solid Edge 2026, in an ordered part. `RefPlanes.AddParallelByDistance(parent,
//! distance, side, [pivot], [pivot origin], [local], [flip normal])` answers a `RefPlane`. The
//! distance is in metres and is never negative; the side says which way it goes:
//! [`NORMAL_SIDE`] is the side an extrusion to the plane's "right" goes to,
//! [`REVERSE_NORMAL_SIDE`] the other. `local` must be sent as `false`: left out or true, the
//! plane is a hidden local one with no name that is not in the feature tree and that `Delete`
//! refuses. With `false` it is a real plane: `Global` reads true, `Name` reads `RefPlane_4`
//! (the next number), `Status` reads the number of an OK feature, `RefPlanes.Count` goes up by
//! one, `Name` can be put and `Delete` works. The parent can be a base plane or a made plane.
//! A distance of zero or below is taken with no error, so the offset is checked here.
//!
//! The angled plane (see [`angle`]) turns about the line where its parent meets a second
//! plane, the pivot.
//!
//! A made plane is kept in the session registry under an id (`plane-1`, ...), as sketches
//! are, with the base plane it is parallel to: a sketch on it has the same two base axes as a
//! sketch on that base plane. The tool records no base plane for an angled plane, or for a
//! plane parallel to one: its `base` is `None`, and a sketch on it is located against two fixed
//! construction lines through the sketch's origin along its x and y axes (see
//! `backend/constraints.rs`).
//!
//! A sketch on a made plane reads back its frame ([`SketchFrame`]): where its origin and its x
//! and y axes lie in the part.

use std::fmt;
use std::ops::RangeInclusive;

use super::{DocId, Element, MAX_COORDINATE_M, Point, SketchSpec, TOLERANCE_M, Units, parse_id};
use crate::backend::features::FeatureStatus;

pub mod angle;

/// The most planes the registry keeps.
pub const MAX_PLANES: usize = 64;
/// The most characters a plane's name takes.
pub const MAX_PLANE_NAME_CHARS: usize = 64;
/// `ReferenceElementConstants.igNormalSide`: the side an extrusion to the "right" goes to.
pub const NORMAL_SIDE: i64 = 2;
/// `ReferenceElementConstants.igReverseNormalSide`: the other side.
pub const REVERSE_NORMAL_SIDE: i64 = 1;
/// The first and the last base reference plane (`RefPlanes.Item`).
pub const BASE_PLANES: RangeInclusive<u8> = 1..=3;

/// The note an error of a step after the add carries: the plane is in the document.
pub const PLANE_ADDED: &str = "a reference plane was added to the document before this and is \
                               not registered; look at the document before calling again, or a \
                               second one is added";

/// The note a timeout of the add call carries: Solid Edge may still finish the call.
pub const PLANE_MAY_BE_ADDED: &str = "the call that adds the plane was sent and Solid Edge may \
                                      still finish it, so the plane may be in the document; \
                                      look at the document before calling again, or a second \
                                      one may be added";

/// A reference plane `se_plane` made, `plane-N`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PlaneId(pub u32);

impl fmt::Display for PlaneId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "plane-{}", self.0)
    }
}

impl PlaneId {
    /// `plane-N` as an id.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        parse_id(text, "plane-").map(Self)
    }
}

/// What is known of a plane `se_plane` made, for checks without Solid Edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MadePlane {
    /// The plane.
    pub id: PlaneId,
    /// The document it is in.
    pub document: DocId,
    /// The base reference plane it is parallel to, 1 to 3; `None` for a plane parallel to
    /// none (an angled plane, or a plane parallel to one).
    pub base: Option<u8>,
}

/// A plane a new plane is placed against: its parent, or the pivot of an angled plane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaneParent {
    /// A base reference plane, 1 to 3 (`RefPlanes.Item`).
    Base(u8),
    /// A plane `se_plane` made.
    Made(PlaneId),
}

impl fmt::Display for PlaneParent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Base(number) => write!(f, "reference plane {number}"),
            Self::Made(id) => write!(f, "{id}"),
        }
    }
}

/// A plane a tool argument names, checked: the plane itself and the base plane it is, or is
/// parallel to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaneSite {
    /// The plane named.
    pub parent: PlaneParent,
    /// The base reference plane it is or is parallel to, 1 to 3; `None` for a made plane
    /// that is parallel to none.
    pub base: Option<u8>,
}

impl PlaneSite {
    /// Base reference plane `number`, `None` when it is not 1 to 3.
    #[must_use]
    pub fn of_base(number: u8) -> Option<Self> {
        let parent = PlaneParent::Base(number);
        BASE_PLANES.contains(&number).then_some(Self { parent, base: Some(number) })
    }

    /// The made plane `id`, which must be one of `planes` and belong to `document`.
    ///
    /// # Errors
    ///
    /// A sentence naming the planes known, or the document the plane belongs to.
    pub fn made(id: PlaneId, document: DocId, planes: &[MadePlane]) -> Result<Self, String> {
        match planes.iter().find(|p| p.id == id) {
            None => {
                let known: Vec<String> = planes.iter().map(|p| p.id.to_string()).collect();
                let known = if known.is_empty() { "none".to_owned() } else { known.join(", ") };
                Err(format!("No plane {id} was made in this session (known: {known})."))
            }
            Some(plane) if plane.document != document => {
                Err(format!("Plane {id} belongs to {}, not {document}.", plane.document))
            }
            Some(plane) => Ok(Self { parent: PlaneParent::Made(id), base: plane.base }),
        }
    }
}

/// How a new plane is placed against its parent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlanePlacement {
    /// Parallel to the parent, `metres` away, not zero: positive to the parent's right side,
    /// negative to its left. `units` is the unit the caller gave, for texts.
    Offset {
        /// The signed offset in metres.
        metres: f64,
        /// The unit the caller gave.
        units: Units,
    },
    /// At `degrees` to the parent, turning about the line where the parent meets `pivot`:
    /// positive turns the normal from the parent's towards the pivot's (measured on base
    /// planes), negative the other way. Checked by [`angle::check_angle`].
    Angle {
        /// The signed angle in degrees.
        degrees: f64,
        /// The plane whose line with the parent the new plane turns about.
        pivot: PlaneParent,
    },
}

impl PlanePlacement {
    /// The offset in metres or the angle in degrees, with its sign.
    fn signed(&self) -> f64 {
        match *self {
            Self::Offset { metres, .. } => metres,
            Self::Angle { degrees, .. } => degrees,
        }
    }
}

/// A reference plane to add: checked by [`PlaneSpec::new`] or [`PlaneSpec::angled`].
#[derive(Debug, Clone, PartialEq)]
pub struct PlaneSpec {
    /// The document.
    pub document: DocId,
    /// The plane the new one is placed against.
    pub from: PlaneParent,
    /// The base reference plane the new one is parallel to, 1 to 3; `None` when it is
    /// parallel to none (an angled plane, or a plane parallel to one).
    pub base: Option<u8>,
    /// How it is placed.
    pub place: PlanePlacement,
    /// The name to put, trimmed, when one was asked.
    pub name: Option<String>,
}

impl PlaneSpec {
    /// A checked plane in `document`, parallel to `site`, `offset` (in `units`) from it.
    ///
    /// # Errors
    ///
    /// A sentence for an offset that is zero, not a number or out of range.
    pub fn new(
        document: DocId,
        site: PlaneSite,
        (offset, units): (f64, Units),
    ) -> Result<Self, String> {
        let metres = offset * units.metres();
        let size = metres.abs();
        if !offset.is_finite() || size <= TOLERANCE_M || size > MAX_COORDINATE_M {
            return Err(format!(
                "`offset` is {offset} {}; give a distance that is not zero, at most \
                 {MAX_COORDINATE_M} m: positive to the plane's right side, negative to its left.",
                units.label()
            ));
        }
        let PlaneSite { parent: from, base } = site;
        let place = PlanePlacement::Offset { metres, units };
        Ok(Self { document, from, base, place, name: None })
    }

    /// A checked plane in `document` at `degrees` to `site`, turning about the line where
    /// `site` meets `pivot`. No base plane is recorded for it.
    ///
    /// # Errors
    ///
    /// A sentence for an angle out of range or one that would put the plane on `site`, and
    /// for a pivot that is `site` itself or parallel to it.
    pub fn angled(
        document: DocId,
        site: PlaneSite,
        (degrees, pivot): (f64, PlaneSite),
    ) -> Result<Self, String> {
        angle::check_angle(degrees)?;
        angle::check_pivot(site, pivot)?;
        let place = PlanePlacement::Angle { degrees, pivot: pivot.parent };
        Ok(Self { document, from: site.parent, base: None, place, name: None })
    }

    /// The same plane, named `name` when given.
    ///
    /// # Errors
    ///
    /// A sentence for a name that is blank, too long or holds control characters.
    pub fn named(mut self, name: Option<&str>) -> Result<Self, String> {
        let Some(name) = name.map(str::trim) else { return Ok(self) };
        let count = name.chars().count();
        if count == 0 || count > MAX_PLANE_NAME_CHARS || name.chars().any(char::is_control) {
            return Err(format!(
                "`name` must be 1 to {MAX_PLANE_NAME_CHARS} characters with no control \
                 characters, like Top of post."
            ));
        }
        self.name = Some(name.to_owned());
        Ok(self)
    }

    /// What the add gets as its size: the offset in metres, or the angle in radians, without
    /// its sign.
    #[must_use]
    pub fn amount(&self) -> f64 {
        match self.place {
            PlanePlacement::Offset { metres, .. } => metres.abs(),
            PlanePlacement::Angle { degrees, .. } => degrees.abs().to_radians(),
        }
    }

    /// The side the add gets: [`NORMAL_SIDE`] for a positive offset or angle,
    /// [`REVERSE_NORMAL_SIDE`] for a negative one.
    #[must_use]
    pub fn side(&self) -> i64 {
        if self.place.signed() > 0.0 { NORMAL_SIDE } else { REVERSE_NORMAL_SIDE }
    }

    /// `right` or `left`: the side of the parent a parallel plane lies on.
    #[must_use]
    pub fn side_word(&self) -> &'static str {
        if self.place.signed() > 0.0 { "right" } else { "left" }
    }

    /// Whether the plane is placed at an angle (and so is read back with its normal).
    #[must_use]
    pub fn is_angled(&self) -> bool {
        matches!(self.place, PlanePlacement::Angle { .. })
    }
}

/// A reference plane `se_plane` added, read back.
#[derive(Debug, Clone, PartialEq)]
pub struct PlaneDone {
    /// Its id, `None` when it read back wrong (it was not registered).
    pub id: Option<PlaneId>,
    /// `RefPlane.Name` right after the add, e.g. `RefPlane_4`.
    pub made_name: Option<String>,
    /// `RefPlane.Name` at the end: read again after a name was put.
    pub name: Option<String>,
    /// Why Solid Edge refused the name asked for; the plane keeps the name it had.
    pub name_refused: Option<String>,
    /// `RefPlane.Status`, the number of a feature status.
    pub status: Option<i64>,
    /// `RefPlane.Global`: true for a real plane, false for a hidden local one.
    pub global: Option<bool>,
    /// `RefPlanes.Count` before the add.
    pub count_before: Option<i64>,
    /// And after it.
    pub count_after: Option<i64>,
    /// What became of a plane that read back wrong: `Ok` when `RefPlane.Delete` removed it,
    /// else why it could not be removed. `None` for a good plane.
    pub removal: Option<Result<(), String>>,
    /// `RefPlane.GetNormal` of a good angled plane: its unit normal in part coordinates.
    /// `None` for a parallel plane (not read) or when it was not answered.
    pub normal: Option<[f64; 3]>,
}

impl PlaneDone {
    /// Whether what was read back is a real plane: global, with the status of an OK feature.
    /// A fact that was not read counts as wrong.
    #[must_use]
    pub fn reads_good(&self) -> bool {
        let status_ok = self.status.map(FeatureStatus::from_raw) == Some(FeatureStatus::Ok);
        self.global == Some(true) && status_ok
    }
}

/// Where a sketch on a made plane lies in the part, read back after it was ended
/// (`Profile.Convert2DCoordinate` of the sketch points (0, 0), (1, 0) and (0, 1) metres).
/// Measured on Solid Edge 2026: on base plane 1 the origin is (0, 0, 0), x is +X and y is +Y;
/// 30 degrees off base plane 1 about base plane 2 (side 2) the origin is (0, 0, 0), x is
/// (0, -1, 0) and y is (0.866, 0, -0.5).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SketchFrame {
    /// The sketch's origin in part coordinates, in metres.
    pub origin: [f64; 3],
    /// The direction of its x axis: the point one metre along it minus the origin.
    pub x: [f64; 3],
    /// The direction of its y axis, likewise.
    pub y: [f64; 3],
}

impl SketchSpec {
    /// The same sketch on the made plane `id`; [`SketchSpec::plane`] stays the base plane
    /// that plane is parallel to.
    #[must_use]
    pub fn on_made(mut self, id: PlaneId) -> Self {
        self.on = Some(id);
        self
    }

    /// A checked sketch of `document` on the made plane `id`, for which the tool records no
    /// base plane: [`SketchSpec::plane`] is `None`, and the sketch is located against two fixed
    /// construction lines through its origin along its x and y axes.
    ///
    /// # Errors
    ///
    /// As [`SketchSpec::new`], for the geometry.
    pub fn on_angled(
        document: DocId,
        id: PlaneId,
        drawing: (Vec<Element>, Option<(Point, Point)>),
    ) -> Result<Self, String> {
        Self::drawn(document, None, drawing).map(|spec| spec.on_made(id))
    }

    /// The sketch's plane in words: `reference plane 3`, `plane-1 (parallel to reference
    /// plane 3)`, or `plane-2 (an angled plane)`.
    #[must_use]
    pub fn plane_words(&self) -> String {
        match (self.on, self.plane) {
            (Some(id), Some(base)) => format!("{id} (parallel to reference plane {base})"),
            (Some(id), None) => format!("{id} (an angled plane)"),
            (None, Some(base)) => format!("reference plane {base}"),
            (None, None) => "no known plane".to_owned(),
        }
    }
}

#[cfg(test)]
mod tests;
