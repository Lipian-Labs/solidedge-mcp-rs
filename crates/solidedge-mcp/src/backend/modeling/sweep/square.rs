// SPDX-License-Identifier: MIT OR Apache-2.0
//! Whether a section's plane is square to the path where the path starts or ends.
//!
//! Measured on Solid Edge 2026: a section that is not square to the path at one of its free
//! ends gives a feature with a failed status and no body, with no error. So the direction of
//! the path at each free end is compared with the axes of its plane, and [`square_plane`]
//! holds the plane that worked for each case.

use super::{Direction, SectionSketch};

/// A free end of the path runs along an axis of its plane when the other component of its
/// unit direction is at most this.
pub const END_AXIS_TOLERANCE: f64 = 1e-6;

/// An axis of the path's plane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    /// The plane's x axis.
    X,
    /// The plane's y axis.
    Y,
}

impl Axis {
    /// `x` or `y`.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::X => "x",
            Self::Y => "y",
        }
    }
}

/// The base plane a section must lie on to be square to a path on `path_plane` that leaves
/// along `axis` of its own plane. Measured on Solid Edge 2026 for all six cases; `None` for a
/// plane that is not 1 to 3.
#[must_use]
pub fn square_plane(path_plane: u8, axis: Axis) -> Option<u8> {
    match (path_plane, axis) {
        (1 | 3, Axis::X) => Some(2),
        (1, Axis::Y) | (2, Axis::X) => Some(3),
        (2 | 3, Axis::Y) => Some(1),
        _ => None,
    }
}

/// A free end of the path: its element (0-based) and the direction the path runs there.
pub(super) type FreeEnd = (usize, Direction);

/// The axis of the plane `direction` runs along, within [`END_AXIS_TOLERANCE`].
fn axis_of(direction: Direction) -> Option<Axis> {
    if direction.1.abs() <= END_AXIS_TOLERANCE {
        Some(Axis::X)
    } else if direction.0.abs() <= END_AXIS_TOLERANCE {
        Some(Axis::Y)
    } else {
        None
    }
}

/// The section's plane must be square to the path at one of its free ends.
pub(super) fn check_square(
    section: SectionSketch,
    plane: u8,
    free: &[FreeEnd],
) -> Result<(), String> {
    let SectionSketch { id, plane: on, .. } = section;
    if on == plane {
        return Err(format!(
            "Sketch {id} lies on plane {on}, the path's own plane; a section must be square \
             to the path where the path starts or ends. {}",
            both_axes(plane)
        ));
    }
    // Each free end that runs along an axis, with the plane a section must be on for it.
    let wanted: Vec<(usize, Axis, u8)> = free
        .iter()
        .filter_map(|&(at, direction)| {
            let axis = axis_of(direction)?;
            Some((at, axis, square_plane(plane, axis)?))
        })
        .collect();
    if wanted.iter().any(|&(_, _, needs)| needs == on) {
        return Ok(());
    }
    if wanted.is_empty() {
        return Err(format!(
            "The path must leave along an axis of its plane at one of its two free ends, so \
             that a section on a base plane is square to it; neither end does. Start or end \
             the path with a line along x or y (or an arc that is tangent to one there). {}",
            both_axes(plane)
        ));
    }
    Err(format!(
        "Sketch {id} lies on plane {on}, which is not square to the path where it starts or \
         ends: {}. Draw the section on such a plane, or turn the path.",
        wanted_words(&wanted)
    ))
}

/// The free ends that run along an axis, each with the plane a section must be on for it.
fn wanted_words(wanted: &[(usize, Axis, u8)]) -> String {
    let mut ends: Vec<String> = wanted
        .iter()
        .map(|&(at, axis, needs)| {
            format!(
                "the free end of element {} runs along the {} axis, which takes a section on \
                 plane {needs}",
                at.saturating_add(1),
                axis.label()
            )
        })
        .collect();
    // Both ends of a one-element path read the same; say it once.
    ends.dedup();
    ends.join("; ")
}

/// The measured table for a path on `plane`, as a sentence.
fn both_axes(plane: u8) -> String {
    let needs = |axis| square_plane(plane, axis).map_or_else(|| "?".to_owned(), |p| p.to_string());
    format!(
        "A path on plane {plane} that leaves along its x axis takes a section on plane {}, \
         one that leaves along its y axis a section on plane {}.",
        needs(Axis::X),
        needs(Axis::Y)
    )
}
