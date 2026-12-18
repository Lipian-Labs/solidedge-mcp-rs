// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain data of `se_sweep` and the checks that need no Solid Edge.
//!
//! A sweep moves one closed section along an open path of lines and arcs that lies in one
//! base reference plane, for wire and bar shapes. The section is a sketch `se_sketch` ended;
//! the path is drawn by the tool itself, because `se_sketch` takes closed sketches only.
//!
//! # What is checked here
//!
//! - The path: lines and arcs only, each with a size, forming one open chain. Every end meets
//!   exactly one other end, except exactly two free ends. A closed path, a branch, a gap and
//!   a second piece are refused with the element numbers.
//! - The joints: Solid Edge must be told that the ends meet (measured on Solid Edge 2026:
//!   without key-point relations it sweeps along the first element only and reports no
//!   error), so every joint is passed on. A joint is tangent or a corner; a corner is
//!   accepted and mitred, and the volume there is not area times length.
//! - The section's plane: it must be square to the path where the path starts or ends
//!   (measured: otherwise the feature is added with a failed status and no body). See
//!   [`square_plane`] for the measured table; the check itself is in `square`.

use std::f64::consts::TAU;

use self::square::{FreeEnd, check_square};
use super::geometry::{End, check_sizes, find, meeting_ends, open_ends, union};
use super::hole::in_units;
use super::{
    DocId, Element, FeatureDone, Joint, KEY_ARC_START, KEY_LINE_START, MAX_ELEMENTS, Point,
    SketchId, Units, VolumeAccuracy,
};
use crate::backend::constraints::ANGLE_TOLERANCE;

pub use self::square::{Axis, END_AXIS_TOLERANCE, square_plane};

/// The validation flags `Profile.End` gets for an open path (measured: it answers 0 then).
pub const PROFILE_OPEN: i64 = 0;
/// The kind number of a path or section that is a profile (profile based).
pub const SWEEP_PROFILE_KIND: i64 = 48;
/// The extent number for no start or end extent.
pub const SWEEP_EXTENT_NONE: i64 = 44;
/// The material side sent, `igLeft`; measured: left and right give the same body.
pub const SWEEP_MATERIAL_SIDE: i64 = 1;
/// The origin sent for each section and the entry of the segment map: the integer zero
/// (measured: a point as origin makes the call fail).
pub const SWEEP_ZERO: i64 = 0;
/// The share of the volume before a sweep that the body must gain for the sweep to count as
/// adding material: far above the rounding of a recomputed volume.
pub const SWEEP_VOLUME_TOLERANCE: f64 = 1e-9;

/// A unit direction in the path's plane.
type Direction = (f64, f64);

/// What is known of a sketch that may serve as a section: its plane and its loops.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionSketch {
    /// The sketch.
    pub id: SketchId,
    /// The base reference plane it lies on, 1 to 3.
    pub plane: u8,
    /// How many closed loops it has.
    pub loops: usize,
}

/// The path as the caller gave it, in metres.
#[derive(Debug, Clone, PartialEq)]
pub struct PathInput {
    /// The base reference plane, 1 to 3.
    pub plane: u8,
    /// The lines and arcs.
    pub elements: Vec<Element>,
    /// The unit the caller gave, for texts.
    pub units: Units,
}

/// Two path elements that meet, and whether they are tangent there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PathJoint {
    /// The two ends.
    pub joint: Joint,
    /// Whether the path goes on smoothly; `false` is a corner.
    pub tangent: bool,
}

/// A sweep to create: checked by [`SweepSpec::new`].
#[derive(Debug, Clone, PartialEq)]
pub struct SweepSpec {
    /// The document.
    pub document: DocId,
    /// The section's sketch.
    pub section: SketchId,
    /// The base reference plane the section lies on.
    pub section_plane: u8,
    /// The base reference plane of the path, 1 to 3 (`RefPlanes.Item`).
    pub plane: u8,
    /// The path's lines and arcs, in metres.
    pub elements: Vec<Element>,
    /// The joints of the path, each tangent or a corner.
    pub joints: Vec<PathJoint>,
    /// The path's length, in metres: its lines plus its arcs.
    pub length: f64,
    /// The unit the caller gave, for texts.
    pub units: Units,
}

impl SweepSpec {
    /// A checked sweep of `section` along `path` in `document`.
    ///
    /// # Errors
    ///
    /// A sentence that says what is wrong and what to give.
    pub fn new(document: DocId, section: SectionSketch, path: PathInput) -> Result<Self, String> {
        let PathInput { plane, elements, units } = path;
        if !(1..=3).contains(&plane) {
            return Err(format!(
                "`path.plane` is {plane}; give 1, 2 or 3 (a base reference plane)."
            ));
        }
        check_section(section)?;
        check_path_elements(&elements)?;
        let chain = open_chain(&elements, units)?;
        let joints = path_joints(&elements, &chain.joints)?;
        check_square(section, plane, &free_directions(&elements, &chain.free))?;
        let length: f64 = elements.iter().map(element_length).sum();
        Ok(Self {
            document,
            section: section.id,
            section_plane: section.plane,
            plane,
            elements,
            joints,
            length,
            units,
        })
    }

    /// The joints that are corners, where the sweep is mitred.
    #[must_use]
    pub fn corners(&self) -> Vec<Joint> {
        self.joints.iter().filter(|j| !j.tangent).map(|j| j.joint).collect()
    }
}

/// A section has exactly one closed loop.
fn check_section(section: SectionSketch) -> Result<(), String> {
    if section.loops == 1 {
        return Ok(());
    }
    Err(format!(
        "Sketch {} has {} closed loops; se_sweep takes a section with exactly one (nested \
         loops are not measured yet). Draw the section as one closed loop.",
        section.id, section.loops
    ))
}

/// A path has 1 to [`MAX_ELEMENTS`] lines and arcs, each with a size.
fn check_path_elements(elements: &[Element]) -> Result<(), String> {
    if elements.is_empty() {
        return Err("`path.elements` is empty: give lines and arcs.".to_owned());
    }
    if elements.len() > MAX_ELEMENTS {
        return Err(format!(
            "{} path elements given; a path takes at most {MAX_ELEMENTS}.",
            elements.len()
        ));
    }
    if let Some(at) = elements.iter().position(|e| matches!(e, Element::Circle { .. })) {
        return Err(format!(
            "Element {} of the path is a circle; a path takes lines and arcs only.",
            at.saturating_add(1)
        ));
    }
    check_sizes(elements)
}

/// The joints and the two free ends of an open chain.
struct Chain {
    /// The ends that meet, in the order found.
    joints: Vec<Joint>,
    /// The two ends that meet no other end.
    free: [End; 2],
}

/// An end in words, e.g. `the start of element 2 (arc) at (10 mm, 0 mm)`.
fn end_words(elements: &[Element], end: &End, units: Units) -> String {
    let &(at, p, key) = end;
    let word = elements.get(at).map_or("element", Element::word);
    format!(
        "the {} of element {} ({word}) at ({}, {})",
        elements.get(at).map_or("end", |e| e.end_word(key)),
        at.saturating_add(1),
        in_units(p.x, units),
        in_units(p.y, units)
    )
}

/// Find the joints and the free ends: every end meets at most one other end.
fn meetings(elements: &[Element], units: Units) -> Result<(Vec<Joint>, Vec<End>), String> {
    let ends = open_ends(elements);
    let (mut joints, mut free) = (Vec::new(), Vec::new());
    for (i, end) in ends.iter().enumerate() {
        match meeting_ends(&ends, i).as_slice() {
            [] => free.push(*end),
            [other] => {
                let there = ends.iter().position(|e| e.0 == other.0 && e.2 == other.2);
                if there.is_some_and(|j| i < j) {
                    let (first, first_key) = (end.0, end.2);
                    let (second, second_key) = (other.0, other.2);
                    joints.push(Joint { first, first_key, second, second_key });
                }
            }
            _ => {
                return Err(format!(
                    "The path branches: more than two element ends meet at {}. A path is one \
                     chain; give elements that meet end to end, two at each joint.",
                    end_words(elements, end, units)
                ));
            }
        }
    }
    Ok((joints, free))
}

/// Check that the elements form one open chain; its joints and its two free ends.
fn open_chain(elements: &[Element], units: Units) -> Result<Chain, String> {
    let (joints, free) = meetings(elements, units)?;
    let free: [End; 2] = match <[End; 2]>::try_from(free) {
        Ok(two) => two,
        Err(free) if free.is_empty() => {
            return Err("The path is closed: every end meets another. A sweep along a closed \
                        path is not offered yet; give an open path with two free ends."
                .to_owned());
        }
        Err(free) => {
            let words: Vec<String> = free.iter().map(|e| end_words(elements, e, units)).collect();
            return Err(format!(
                "The path has a gap: {} ends meet no other end ({}), and an open path has \
                 exactly two. Make the elements meet end to end.",
                free.len(),
                words.join(", ")
            ));
        }
    };
    let [(from, ..), _] = free;
    check_one_piece(elements.len(), &joints, from)?;
    Ok(Chain { joints, free })
}

/// Every element must be joined to element `from`; the others form a separate closed loop.
fn check_one_piece(count: usize, joints: &[Joint], from: usize) -> Result<(), String> {
    let mut parent: Vec<usize> = (0..count).collect();
    for joint in joints {
        union(&mut parent, joint.first, joint.second);
    }
    let root = find(&mut parent, from);
    let apart: Vec<String> = (0..count)
        .filter(|e| find(&mut parent, *e) != root)
        .map(|e| e.saturating_add(1).to_string())
        .collect();
    if apart.is_empty() {
        return Ok(());
    }
    Err(format!(
        "The path is in more than one piece: element(s) {} form a closed loop apart from the \
         open chain. Give one open chain only.",
        apart.join(", ")
    ))
}

/// The unit direction from `from` to `to`; the points are apart (checked sizes).
fn unit(from: Point, to: Point) -> Direction {
    let apart = from.distance_to(to);
    ((to.x - from.x) / apart, (to.y - from.y) / apart)
}

/// The direction in which `element` leaves its end with key point `key`, into itself. An arc
/// runs counter-clockwise from its start to its end. `None` for a circle.
fn into_element(element: &Element, key: i64) -> Option<Direction> {
    match *element {
        Element::Line { start, end } => {
            Some(if key == KEY_LINE_START { unit(start, end) } else { unit(end, start) })
        }
        Element::Arc { centre, start, end } => Some(if key == KEY_ARC_START {
            let radial = unit(centre, start);
            (-radial.1, radial.0)
        } else {
            let radial = unit(centre, end);
            (radial.1, -radial.0)
        }),
        Element::Circle { .. } => None,
    }
}

/// Each joint as tangent or a corner. Two elements that leave a joint in the same direction
/// fold back on each other and are refused.
fn path_joints(elements: &[Element], joints: &[Joint]) -> Result<Vec<PathJoint>, String> {
    let leaving = |at: usize, key: i64| elements.get(at).and_then(|e| into_element(e, key));
    let mut out = Vec::with_capacity(joints.len());
    for joint in joints {
        let directions =
            (leaving(joint.first, joint.first_key), leaving(joint.second, joint.second_key));
        let (Some(a), Some(b)) = directions else {
            continue;
        };
        let (cross, dot) = (a.0 * b.1 - a.1 * b.0, a.0 * b.0 + a.1 * b.1);
        let tangent = cross.abs() <= ANGLE_TOLERANCE;
        if tangent && dot > 0.0 {
            return Err(format!(
                "Elements {} and {} of the path fold back on each other where they meet; a \
                 path must go on from each joint, not return along itself.",
                joint.first.saturating_add(1),
                joint.second.saturating_add(1)
            ));
        }
        out.push(PathJoint { joint: *joint, tangent });
    }
    Ok(out)
}

/// The two free ends with the path's direction at each (for an arc, its tangent there).
fn free_directions(elements: &[Element], free: &[End; 2]) -> Vec<FreeEnd> {
    free.iter()
        .filter_map(|&(at, _, key)| {
            elements.get(at).and_then(|e| into_element(e, key)).map(|d| (at, d))
        })
        .collect()
}

/// The angle an arc turns through, counter-clockwise from its start to its end: above 0 and
/// at most a full turn.
fn arc_angle(centre: Point, start: Point, end: Point) -> f64 {
    let from = (start.y - centre.y).atan2(start.x - centre.x);
    let to = (end.y - centre.y).atan2(end.x - centre.x);
    let turned = to - from;
    if turned <= 0.0 { turned + TAU } else { turned }
}

/// The length of a line or arc, in metres; zero for a circle, which a path never has.
fn element_length(element: &Element) -> f64 {
    match *element {
        Element::Line { start, end } => start.distance_to(end),
        Element::Arc { centre, start, end } => {
            centre.distance_to(start) * arc_angle(centre, start, end)
        }
        Element::Circle { .. } => 0.0,
    }
}

/// What `se_sweep` did.
#[derive(Debug, Clone, PartialEq)]
pub struct SweepDone {
    /// The name of the path's reference plane.
    pub plane_name: Option<String>,
    /// The body's volume before the sweep, in cubic metres; `None` when the part had no body
    /// or the volume was not answered.
    pub volume_before: Option<f64>,
    /// How `volume_before` was read.
    pub before_accuracy: VolumeAccuracy,
    /// Whether the part had a body before; the sweep is united with it.
    pub had_body: bool,
    /// The tangent relations Solid Edge refused, each with its reason. The ends are tied all
    /// the same.
    pub tangents_refused: Vec<String>,
    /// The feature and the body after the sweep.
    pub feature: FeatureDone,
}

impl SweepDone {
    /// The volume the sweep added, in cubic metres, when the volumes were read. A part
    /// without a body starts at zero.
    #[must_use]
    pub fn gain(&self) -> Option<f64> {
        let before = if self.had_body { self.volume_before? } else { 0.0 };
        Some(self.feature.volume? - before)
    }

    /// Whether the sweep added material: more than [`SWEEP_VOLUME_TOLERANCE`] of the volume
    /// before it. `None` when a volume was not read.
    #[must_use]
    pub fn added_material(&self) -> Option<bool> {
        let before = if self.had_body { self.volume_before? } else { 0.0 };
        Some(self.gain()? > before.abs() * SWEEP_VOLUME_TOLERANCE)
    }

    /// How the volumes behind [`SweepDone::gain`] were read: approximate when either was.
    #[must_use]
    pub fn accuracy(&self) -> VolumeAccuracy {
        let after = self.feature.volume_accuracy;
        if self.had_body { self.before_accuracy.with(after) } else { after }
    }
}

mod square;

#[cfg(test)]
mod tests;
