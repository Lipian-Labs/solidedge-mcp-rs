// SPDX-License-Identifier: MIT OR Apache-2.0
//! The relations and driving dimensions `se_sketch` adds to a profile, derived from the plain
//! geometry it was given ([`plan`]), and the report of what Solid Edge made of them.
//!
//! # Rules
//!
//! Relations (the profile's `Relations2d`):
//! - key point, where two element ends meet;
//! - horizontal or vertical, on a line (or the axis) parallel to a plane axis within
//!   [`ANGLE_TOLERANCE`];
//! - otherwise parallel or perpendicular to the sketch's reference line: the axis of
//!   revolution when it is not horizontal or vertical, else the first such line;
//! - concentric, for a circle or arc whose centre is an earlier circle's or arc's;
//! - tangent, where a line meets an arc tangentially;
//! - equal, for pairs the caller names;
//! - point-on and colinear, to tie a point or the axis to a base axis it lies on.
//!
//! Driving dimensions (the profile's `Dimensions`):
//! - the diameter of every circle and the radius of every arc;
//! - the length of every line, except, in a loop made only of lines, what the loop's closure
//!   already fixes. Closure is two equations, so with every direction fixed the last lines of
//!   two direction classes get no length; with one free direction that line gets none; with
//!   more, every line has its length and each free line after the second its angle;
//! - the angle between the base x axis and the reference line, when it is the axis or other
//!   lines follow it;
//! - the length of the axis of revolution;
//! - locating: for the first point of every loop that is not concentric with a located one
//!   (a circle's or arc's centre, a line's start) and for the axis's start, its distance to
//!   each base axis, or a point-on relation where that distance is zero.
//!
//! The base axes are the lines `Profile.ProjectRefPlane` gives for the two other base
//! reference planes; they pass through the plane's origin. Lines that run at no class's
//! angle keep a free angle; [`ConstraintPlan::free`] lists what the rules leave open. Whether
//! the result is fully defined is Solid Edge's to say: `ProfileSet.IsUnderDefined`, reported in
//! [`ConstraintReport::under_defined`].

use super::modeling::{
    Element, KEY_ARC_END, KEY_ARC_START, KEY_LINE_END, KEY_LINE_START, Point, SketchSpec,
    TOLERANCE_M,
};

/// Two directions closer than this (radians, as a sine) are one direction.
pub const ANGLE_TOLERANCE: f64 = 1e-6;
/// A dimension's value may differ from the drawn geometry by this much (metres or radians).
pub const VALUE_TOLERANCE: f64 = 1e-6;
/// The key point of a circle's or arc's centre.
pub const KEY_CENTRE: i64 = 0;

/// What a relation or dimension refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ref {
    /// An element, 0-based.
    Element(usize),
    /// The axis of revolution line.
    Axis,
    /// The base axis along the plane's x direction (a projected reference plane).
    BaseX,
    /// The base axis along the plane's y direction.
    BaseY,
}

impl Ref {
    /// The word for it, elements 1-based.
    #[must_use]
    pub fn label(self) -> String {
        match self {
            Self::Element(i) => format!("element {}", i.saturating_add(1)),
            Self::Axis => "the axis".to_owned(),
            Self::BaseX => "the base x axis".to_owned(),
            Self::BaseY => "the base y axis".to_owned(),
        }
    }
}

fn key_word(key: i64, element: Option<&Element>) -> &'static str {
    match (element, key) {
        (Some(Element::Circle { .. } | Element::Arc { .. }), KEY_CENTRE) => "centre",
        (Some(Element::Arc { .. }), KEY_ARC_START) => "start",
        (Some(Element::Arc { .. }), KEY_ARC_END) => "end",
        (_, KEY_LINE_START) => "start",
        (_, KEY_LINE_END) => "end",
        _ => "key point",
    }
}

/// A relation to add.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Relation {
    /// `AddKeypoint(a, ka, b, kb)`.
    Keypoint(Ref, i64, Ref, i64),
    /// `AddHorizontal(line)`.
    Horizontal(Ref),
    /// `AddVertical(line)`.
    Vertical(Ref),
    /// `AddParallel(reference, line)`.
    Parallel(Ref, Ref),
    /// `AddPerpendicular(reference, line)`.
    Perpendicular(Ref, Ref),
    /// `AddConcentric(a, b)`.
    Concentric(Ref, Ref),
    /// `AddTangent(line, arc)`.
    Tangent(Ref, Ref),
    /// `AddEqual(a, b)`.
    Equal(Ref, Ref),
    /// `AddPointOn(element, key, on)`.
    PointOn(Ref, i64, Ref),
    /// `AddColinear(a, b)`.
    Colinear(Ref, Ref),
}

impl Relation {
    /// What it ties, in words.
    #[must_use]
    pub fn label(&self, spec: &SketchSpec) -> String {
        let el = |r: Ref| match r {
            Ref::Element(i) => spec.elements.get(i),
            _ => None,
        };
        match *self {
            Self::Keypoint(a, ka, b, kb) => format!(
                "key point: {} {} = {} {}",
                a.label(),
                key_word(ka, el(a)),
                b.label(),
                key_word(kb, el(b))
            ),
            Self::Horizontal(a) => format!("horizontal: {}", a.label()),
            Self::Vertical(a) => format!("vertical: {}", a.label()),
            Self::Parallel(a, b) => format!("parallel: {} to {}", b.label(), a.label()),
            Self::Perpendicular(a, b) => format!("perpendicular: {} to {}", b.label(), a.label()),
            Self::Concentric(a, b) => format!("concentric: {} with {}", b.label(), a.label()),
            Self::Tangent(a, b) => format!("tangent: {} to {}", a.label(), b.label()),
            Self::Equal(a, b) => format!("equal: {} and {}", a.label(), b.label()),
            Self::PointOn(a, k, on) => {
                format!("point on: {} {} on {}", a.label(), key_word(k, el(a)), on.label())
            }
            Self::Colinear(a, b) => format!("colinear: {} with {}", a.label(), b.label()),
        }
    }

    /// Whether it needs the base axes.
    #[must_use]
    pub fn needs_base(&self) -> bool {
        let base = |r: Ref| matches!(r, Ref::BaseX | Ref::BaseY);
        match *self {
            Self::PointOn(_, _, on) => base(on),
            Self::Colinear(a, b) => base(a) || base(b),
            _ => false,
        }
    }
}

/// A driving dimension to add.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Dimension {
    /// `AddLength(line)`.
    Length(Ref),
    /// `AddCircularDiameter(circle)`.
    Diameter(Ref),
    /// `AddRadius(arc)`.
    Radius(Ref),
    /// `AddDistanceBetweenObjects(base axis at `along`, false, element at `at`, true)`: the
    /// distance of the element's key point nearest `at` from the base axis.
    Distance {
        /// The base axis.
        base: Ref,
        /// A point of the base axis near the measured point.
        along: Point,
        /// The element.
        to: Ref,
        /// The key point's location.
        at: Point,
    },
    /// `AddAngleBetweenObjects(base x axis at `along`, false, line at `at`, false)`.
    Angle {
        /// A point of the base x axis.
        along: Point,
        /// The line.
        to: Ref,
        /// A point of the line.
        at: Point,
    },
}

impl Dimension {
    /// What it measures, in words.
    #[must_use]
    pub fn label(&self) -> String {
        match *self {
            Self::Length(a) => format!("length of {}", a.label()),
            Self::Diameter(a) => format!("diameter of {}", a.label()),
            Self::Radius(a) => format!("radius of {}", a.label()),
            Self::Distance { base, to, .. } => {
                format!("distance of {} from {}", to.label(), base.label())
            }
            Self::Angle { to, .. } => format!("angle of {} to the base x axis", to.label()),
        }
    }

    /// Whether `measured` (metres or radians, as `Dimension.Value` answers) is what the drawn
    /// geometry of `spec` gives. A dimension that measures something else must not drive.
    #[must_use]
    pub fn measures(&self, spec: &SketchSpec, measured: f64) -> bool {
        let element = |r: Ref| match r {
            Ref::Element(i) => spec.elements.get(i).copied(),
            Ref::Axis => spec.axis.map(|(start, end)| Element::Line { start, end }),
            Ref::BaseX | Ref::BaseY => None,
        };
        let near = |expected: f64| (measured - expected).abs() <= VALUE_TOLERANCE;
        match *self {
            Self::Length(r) => {
                element(r).as_ref().and_then(line_ends).is_some_and(|(a, b)| near(a.distance_to(b)))
            }
            Self::Diameter(r) => {
                matches!(element(r), Some(Element::Circle { radius, .. }) if near(radius * 2.0))
            }
            Self::Radius(r) => {
                matches!(element(r), Some(Element::Arc { centre, start, .. })
                    if near(centre.distance_to(start)))
            }
            Self::Distance { base, at, .. } => {
                near(if base == Ref::BaseY { at.x.abs() } else { at.y.abs() })
            }
            // Any of the four angles the two lines make ties the direction.
            Self::Angle { to, .. } => {
                element(to).as_ref().and_then(line_ends).is_some_and(|(a, b)| {
                    let d = direction(a, b);
                    let (sin, cos) = measured.sin_cos();
                    (sin.abs() - d.1.abs()).abs() <= VALUE_TOLERANCE
                        && (cos.abs() - d.0.abs()).abs() <= VALUE_TOLERANCE
                })
            }
        }
    }

    /// Whether it needs the base axes.
    #[must_use]
    pub fn needs_base(&self) -> bool {
        matches!(self, Self::Distance { .. } | Self::Angle { .. })
    }
}

/// What [`plan`] derives for a sketch.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConstraintPlan {
    /// The relations, in the order they are added.
    pub relations: Vec<Relation>,
    /// The driving dimensions, in the order they are added.
    pub dimensions: Vec<Dimension>,
    /// What the rules leave open, in words.
    pub free: Vec<String>,
}

impl ConstraintPlan {
    /// Whether anything needs the base axes.
    #[must_use]
    pub fn needs_base(&self) -> bool {
        self.relations.iter().any(Relation::needs_base)
            || self.dimensions.iter().any(Dimension::needs_base)
    }
}

/// The direction class of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Horizontal,
    Vertical,
    Parallel,
    Perpendicular,
    Free,
}

fn direction(a: Point, b: Point) -> (f64, f64) {
    let len = a.distance_to(b);
    ((b.x - a.x) / len, (b.y - a.y) / len)
}

fn class_of(d: (f64, f64), reference: Option<(f64, f64)>) -> Class {
    if d.1.abs() <= ANGLE_TOLERANCE {
        return Class::Horizontal;
    }
    if d.0.abs() <= ANGLE_TOLERANCE {
        return Class::Vertical;
    }
    match reference {
        Some(r) if (d.0 * r.1 - d.1 * r.0).abs() <= ANGLE_TOLERANCE => Class::Parallel,
        Some(r) if (d.0 * r.0 + d.1 * r.1).abs() <= ANGLE_TOLERANCE => Class::Perpendicular,
        _ => Class::Free,
    }
}

fn line_ends(e: &Element) -> Option<(Point, Point)> {
    match *e {
        Element::Line { start, end } => Some((start, end)),
        _ => None,
    }
}

fn centre(e: &Element) -> Option<Point> {
    match *e {
        Element::Arc { centre, .. } | Element::Circle { centre, .. } => Some(centre),
        Element::Line { .. } => None,
    }
}

/// Locate `at` (a key point of `to`) against both base axes.
fn locate(plan: &mut ConstraintPlan, to: Ref, key: i64, at: Point) {
    for (base, coordinate, along) in [
        (Ref::BaseY, at.x, Point { x: 0.0, y: at.y }),
        (Ref::BaseX, at.y, Point { x: at.x, y: 0.0 }),
    ] {
        if coordinate.abs() <= TOLERANCE_M {
            plan.relations.push(Relation::PointOn(to, key, base));
        } else {
            plan.dimensions.push(Dimension::Distance { base, along, to, at });
        }
    }
}

/// The relations and dimensions for `spec`; see the module notes for the rules.
#[must_use]
pub fn plan(spec: &SketchSpec) -> ConstraintPlan {
    let mut plan = ConstraintPlan::default();
    let elements = &spec.elements;
    for j in &spec.joints {
        plan.relations.push(Relation::Keypoint(
            Ref::Element(j.first),
            j.first_key,
            Ref::Element(j.second),
            j.second_key,
        ));
    }
    // The reference direction: the axis when it is slanted, else the first slanted line.
    let axis_dir = spec.axis.map(|(a, b)| direction(a, b));
    let slanted = |d: (f64, f64)| d.0.abs() > ANGLE_TOLERANCE && d.1.abs() > ANGLE_TOLERANCE;
    let reference: Option<(Ref, (f64, f64))> = match axis_dir {
        Some(d) if slanted(d) => Some((Ref::Axis, d)),
        _ => elements.iter().enumerate().find_map(|(i, e)| {
            line_ends(e)
                .map(|(a, b)| direction(a, b))
                .filter(|d| slanted(*d))
                .map(|d| (Ref::Element(i), d))
        }),
    };
    let mut classes: Vec<Option<Class>> = vec![None; elements.len()];
    for (i, e) in elements.iter().enumerate() {
        let Some((a, b)) = line_ends(e) else { continue };
        let r = Ref::Element(i);
        let is_reference = reference.is_some_and(|(rr, _)| rr == r);
        let class = if is_reference {
            Class::Parallel
        } else {
            class_of(direction(a, b), reference.map(|(_, d)| d))
        };
        if let Some(slot) = classes.get_mut(i) {
            *slot = Some(class);
        }
        let reference_ref = reference.map_or(Ref::Axis, |(rr, _)| rr);
        match class {
            Class::Horizontal => plan.relations.push(Relation::Horizontal(r)),
            Class::Vertical => plan.relations.push(Relation::Vertical(r)),
            Class::Parallel if !is_reference => {
                plan.relations.push(Relation::Parallel(reference_ref, r));
            }
            Class::Perpendicular => plan.relations.push(Relation::Perpendicular(reference_ref, r)),
            Class::Parallel => {}
            Class::Free => plan.free.push(format!(
                "no direction relation on {} (its angle follows from its loop's lengths, if at all)",
                r.label()
            )),
        }
    }
    // Concentric circles and arcs.
    let mut concentric_with: Vec<Option<usize>> = vec![None; elements.len()];
    for (i, e) in elements.iter().enumerate() {
        let Some(c) = centre(e) else { continue };
        let earlier = elements
            .iter()
            .take(i)
            .position(|other| centre(other).is_some_and(|o| o.distance_to(c) <= TOLERANCE_M));
        if let (Some(j), Some(slot)) = (earlier, concentric_with.get_mut(i)) {
            *slot = Some(j);
            plan.relations.push(Relation::Concentric(Ref::Element(j), Ref::Element(i)));
        }
    }
    // Tangent line-arc joints.
    for j in &spec.joints {
        let pair = [(j.first, j.first_key, j.second), (j.second, j.second_key, j.first)];
        for (line, line_key, arc) in pair {
            let (Some(Element::Line { start, end }), Some(Element::Arc { centre, .. })) =
                (elements.get(line), elements.get(arc))
            else {
                continue;
            };
            let at = if line_key == KEY_LINE_START { *start } else { *end };
            let d = direction(*start, *end);
            let radial = direction(*centre, at);
            if (d.0 * radial.0 + d.1 * radial.1).abs() <= ANGLE_TOLERANCE {
                plan.relations.push(Relation::Tangent(Ref::Element(line), Ref::Element(arc)));
            }
        }
    }
    for &(a, b) in &spec.equal {
        plan.relations.push(Relation::Equal(Ref::Element(a), Ref::Element(b)));
    }
    // Sizes; the second of an equal pair follows the first.
    for (i, e) in elements.iter().enumerate() {
        if spec.equal.iter().any(|&(_, second)| second == i) {
            continue;
        }
        match e {
            Element::Circle { .. } => plan.dimensions.push(Dimension::Diameter(Ref::Element(i))),
            Element::Arc { .. } => plan.dimensions.push(Dimension::Radius(Ref::Element(i))),
            Element::Line { .. } => {}
        }
    }
    // Whether other lines take their direction from the reference line.
    let followed = plan
        .relations
        .iter()
        .any(|x| matches!(x, Relation::Parallel(..) | Relation::Perpendicular(..)));
    let loops = spec.loops;
    for l in 0..loops {
        let members: Vec<usize> =
            (0..elements.len()).filter(|&i| spec.loop_of.get(i) == Some(&l)).collect();
        let only_lines =
            members.iter().all(|&i| matches!(elements.get(i), Some(Element::Line { .. })));
        let is_free = |i: usize| {
            classes.get(i).copied().flatten() == Some(Class::Free)
                || (!followed && reference.is_some_and(|(r, _)| r == Ref::Element(i)))
        };
        let free: Vec<usize> = members.iter().copied().filter(|&i| is_free(i)).collect();
        let mut skipped: Vec<usize> = Vec::new();
        if only_lines {
            match free.as_slice() {
                [] => {
                    let classes_in_order =
                        [Class::Horizontal, Class::Vertical, Class::Parallel, Class::Perpendicular];
                    skipped.extend(
                        classes_in_order
                            .iter()
                            .filter_map(|class| {
                                members
                                    .iter()
                                    .copied()
                                    .rfind(|&i| classes.get(i).copied().flatten() == Some(*class))
                            })
                            .take(2),
                    );
                }
                [only] => skipped.push(*only),
                [_, _, more @ ..] => {
                    for &i in more {
                        if let Some((a, b)) = elements.get(i).and_then(line_ends) {
                            plan.dimensions.push(angle_to_base(Ref::Element(i), mid(a, b)));
                        }
                    }
                }
            }
        }
        for &i in &members {
            if matches!(elements.get(i), Some(Element::Line { .. })) {
                if skipped.contains(&i) {
                    plan.free.push(format!(
                        "no length on element {} (fixed by its loop's closure)",
                        i.saturating_add(1)
                    ));
                } else {
                    plan.dimensions.push(Dimension::Length(Ref::Element(i)));
                }
            }
        }
        if !only_lines
            && members.iter().any(|&i| matches!(elements.get(i), Some(Element::Line { .. })))
        {
            plan.free.push(format!(
                "loop {} mixes lines and arcs: every line length is dimensioned, and Solid Edge \
                 may report one as redundant",
                l.saturating_add(1)
            ));
        }
    }
    // Orientation of the reference line: needed when it is the axis or other lines follow it.
    if let Some((r, _)) = reference.filter(|(r, _)| *r == Ref::Axis || followed) {
        let at = match r {
            Ref::Axis => spec.axis.map(|(a, b)| mid(a, b)),
            Ref::Element(i) => elements.get(i).and_then(line_ends).map(|(a, b)| mid(a, b)),
            _ => None,
        };
        if let Some(at) = at {
            plan.dimensions.push(angle_to_base(r, at));
        }
    }
    // The axis: on a base axis, colinear; else located with its length.
    if let Some((a, b)) = spec.axis {
        let d = direction(a, b);
        let on_base = if d.0.abs() <= ANGLE_TOLERANCE && a.x.abs() <= TOLERANCE_M {
            Some((Ref::BaseY, Ref::BaseX, a.y, Point { x: 0.01, y: 0.0 }))
        } else if d.1.abs() <= ANGLE_TOLERANCE && a.y.abs() <= TOLERANCE_M {
            Some((Ref::BaseX, Ref::BaseY, a.x, Point { x: 0.0, y: 0.01 }))
        } else {
            None
        };
        plan.dimensions.push(Dimension::Length(Ref::Axis));
        if let Some((along_base, across, coordinate, along)) = on_base {
            plan.relations.push(Relation::Colinear(Ref::Axis, along_base));
            if coordinate.abs() <= TOLERANCE_M {
                plan.relations.push(Relation::PointOn(Ref::Axis, KEY_LINE_START, across));
            } else {
                plan.dimensions.push(Dimension::Distance {
                    base: across,
                    along,
                    to: Ref::Axis,
                    at: a,
                });
            }
        } else {
            match class_of(d, None) {
                Class::Horizontal => plan.relations.push(Relation::Horizontal(Ref::Axis)),
                Class::Vertical => plan.relations.push(Relation::Vertical(Ref::Axis)),
                _ => {}
            }
            locate(&mut plan, Ref::Axis, KEY_LINE_START, a);
        }
    }
    // Locate each loop.
    let mut located: Vec<usize> = Vec::new();
    for l in 0..loops {
        let Some(first) = (0..elements.len()).find(|&i| spec.loop_of.get(i) == Some(&l)) else {
            continue;
        };
        if let Some(Some(j)) = concentric_with.get(first)
            && located.contains(j)
        {
            located.push(first);
            continue;
        }
        let Some(e) = elements.get(first) else { continue };
        let (key, at) = match *e {
            Element::Line { start, .. } => (KEY_LINE_START, start),
            Element::Arc { centre, .. } | Element::Circle { centre, .. } => (KEY_CENTRE, centre),
        };
        locate(&mut plan, Ref::Element(first), key, at);
        located.push(first);
    }
    plan
}

fn angle_to_base(to: Ref, at: Point) -> Dimension {
    Dimension::Angle { along: Point { x: at.x, y: 0.0 }, to, at }
}

fn mid(a: Point, b: Point) -> Point {
    Point { x: (a.x + b.x) / 2.0, y: (a.y + b.y) / 2.0 }
}

/// One dimension as Solid Edge took it.
#[derive(Debug, Clone, PartialEq)]
pub struct DimensionDone {
    /// What it measures.
    pub label: String,
    /// Its name in the variable table.
    pub variable: Option<String>,
    /// `StatusOfDimension` (3 driving, 4 driven, 1/2/5 detached or error).
    pub status: Option<i64>,
    /// Its value, metres or radians.
    pub value: Option<f64>,
}

/// What `se_sketch` added and what Solid Edge refused.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ConstraintReport {
    /// Relations added, in words.
    pub relations: Vec<String>,
    /// Relations refused: what, and Solid Edge's answer.
    pub relations_refused: Vec<(String, String)>,
    /// Dimensions added.
    pub dimensions: Vec<DimensionDone>,
    /// Dimensions refused: what, and Solid Edge's answer.
    pub dimensions_refused: Vec<(String, String)>,
    /// What the rules left open.
    pub free: Vec<String>,
    /// `ProfileSet.IsUnderDefined` after the profile was ended: whether Solid Edge finds the
    /// sketch insufficiently constrained; `None` when it did not answer.
    pub under_defined: Option<bool>,
}

/// `StatusOfDimension` for a driving dimension.
pub const DIM_DRIVING: i64 = 3;
/// `StatusOfDimension` for a driven (reference) dimension.
pub const DIM_DRIVEN: i64 = 4;

#[cfg(test)]
mod tests;
