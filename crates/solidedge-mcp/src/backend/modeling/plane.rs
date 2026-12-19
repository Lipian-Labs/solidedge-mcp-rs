// SPDX-License-Identifier: MIT OR Apache-2.0
//! Offset reference planes (`se_plane`, issue 108): the plain data and the checks that need no
//! Solid Edge.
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
//! A made plane is kept in the session registry under an id (`plane-1`, ...), as sketches
//! are, with the base plane it is parallel to: a sketch on it has the same two base axes as a
//! sketch on that base plane.

use std::fmt;
use std::ops::RangeInclusive;

use super::{DocId, MAX_COORDINATE_M, SketchSpec, TOLERANCE_M, Units, parse_id};
use crate::backend::features::FeatureStatus;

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
    /// The base reference plane it is parallel to, 1 to 3.
    pub base: u8,
}

/// The plane a new plane is parallel to.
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
    /// The base reference plane it is or is parallel to, 1 to 3.
    pub base: u8,
}

impl PlaneSite {
    /// Base reference plane `number`, `None` when it is not 1 to 3.
    #[must_use]
    pub fn of_base(number: u8) -> Option<Self> {
        let parent = PlaneParent::Base(number);
        BASE_PLANES.contains(&number).then_some(Self { parent, base: number })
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

/// A reference plane to add: checked by [`PlaneSpec::new`].
#[derive(Debug, Clone, PartialEq)]
pub struct PlaneSpec {
    /// The document.
    pub document: DocId,
    /// The plane the new one is parallel to.
    pub from: PlaneParent,
    /// The base reference plane the new one is parallel to, 1 to 3.
    pub base: u8,
    /// The offset in metres, not zero: positive to the parent's right side, negative to its
    /// left.
    pub offset: f64,
    /// The unit the caller gave, for texts.
    pub units: Units,
    /// The name to put, trimmed, when one was asked.
    pub name: Option<String>,
}

impl PlaneSpec {
    /// A checked plane in `document`, `offset` (in `units`) from `site`.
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
        Ok(Self { document, from, base, offset: metres, units, name: None })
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

    /// The distance `AddParallelByDistance` gets: the offset without its sign, in metres.
    #[must_use]
    pub fn distance(&self) -> f64 {
        self.offset.abs()
    }

    /// The side `AddParallelByDistance` gets: [`NORMAL_SIDE`] for a positive offset,
    /// [`REVERSE_NORMAL_SIDE`] for a negative one.
    #[must_use]
    pub fn side(&self) -> i64 {
        if self.offset > 0.0 { NORMAL_SIDE } else { REVERSE_NORMAL_SIDE }
    }

    /// `right` or `left`: the side of the parent the plane lies on.
    #[must_use]
    pub fn side_word(&self) -> &'static str {
        if self.offset > 0.0 { "right" } else { "left" }
    }
}

/// A reference plane `se_plane` added, read back.
#[derive(Debug, Clone, PartialEq, Eq)]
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

impl SketchSpec {
    /// The same sketch on the made plane `id`; [`SketchSpec::plane`] stays the base plane
    /// that plane is parallel to.
    #[must_use]
    pub fn on_made(mut self, id: PlaneId) -> Self {
        self.on = Some(id);
        self
    }

    /// The sketch's plane in words: `reference plane 3`, or `plane-1 (parallel to reference
    /// plane 3)`.
    #[must_use]
    pub fn plane_words(&self) -> String {
        match self.on {
            Some(id) => format!("{id} (parallel to reference plane {})", self.plane),
            None => format!("reference plane {}", self.plane),
        }
    }
}

#[cfg(test)]
mod tests;
