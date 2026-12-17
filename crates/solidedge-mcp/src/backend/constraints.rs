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
//! - parallel, between other slanted lines that run the same way;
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
//! - the same angle for the first line of every other group of parallel slanted lines;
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
    /// Parallel to another slanted line that has its own angle; the leading line's number.
    Group(usize),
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
            Class::Parallel | Class::Group(_) | Class::Free => {}
        }
    }
    group_free_lines(&mut plan, elements, &mut classes);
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
    let followed = plan.relations.iter().any(|x| match *x {
        Relation::Parallel(to, _) | Relation::Perpendicular(to, _) => {
            reference.is_some_and(|(r, _)| r == to)
        }
        _ => false,
    });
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
                        [Class::Horizontal, Class::Vertical, Class::Parallel, Class::Perpendicular]
                            .into_iter()
                            .chain(members.iter().map(|&i| Class::Group(i)));
                    skipped.extend(
                        classes_in_order
                            .filter_map(|class| {
                                members
                                    .iter()
                                    .copied()
                                    .rfind(|&i| classes.get(i).copied().flatten() == Some(class))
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

/// Tie free lines that run parallel to each other (a hexagon's third pair of sides) and give
/// the first of each group its angle; closure cannot fix a direction such a pair shares. A
/// line with no partner stays free.
fn group_free_lines(
    plan: &mut ConstraintPlan,
    elements: &[Element],
    classes: &mut [Option<Class>],
) {
    let free: Vec<(usize, Point, Point)> = elements
        .iter()
        .enumerate()
        .filter(|(i, _)| classes.get(*i).copied().flatten() == Some(Class::Free))
        .filter_map(|(i, e)| line_ends(e).map(|(a, b)| (i, a, b)))
        .collect();
    for &(i, a, b) in &free {
        let d = direction(a, b);
        let parallel = |&&(_, c, e): &&(usize, Point, Point)| {
            class_of(direction(c, e), Some(d)) == Class::Parallel
        };
        if free.iter().filter(parallel).count() < 2 {
            plan.free.push(format!(
                "no direction relation on element {} (its angle follows from its loop's lengths, \
                 if at all)",
                i.saturating_add(1)
            ));
            continue;
        }
        let leader = free.iter().find(parallel).map_or(i, |l| l.0);
        if leader == i {
            plan.dimensions.push(angle_to_base(Ref::Element(i), mid(a, b)));
        } else {
            plan.relations.push(Relation::Parallel(Ref::Element(leader), Ref::Element(i)));
        }
        if let Some(slot) = classes.get_mut(i) {
            *slot = Some(Class::Group(leader));
        }
    }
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
mod tests {
    use super::*;
    use crate::backend::modeling::DocId;

    fn p(x: f64, y: f64) -> Point {
        Point { x, y }
    }

    fn line(a: (f64, f64), b: (f64, f64)) -> Element {
        Element::Line { start: p(a.0, a.1), end: p(b.0, b.1) }
    }

    fn count<T>(items: &[T], f: impl Fn(&T) -> bool) -> usize {
        items.iter().filter(|x| f(x)).count()
    }

    #[test]
    fn a_rectangle_gets_hv_relations_two_lengths_and_a_location() {
        let rect = vec![
            line((0.01, 0.02), (0.05, 0.02)),
            line((0.05, 0.02), (0.05, 0.04)),
            line((0.05, 0.04), (0.01, 0.04)),
            line((0.01, 0.04), (0.01, 0.02)),
        ];
        let spec = SketchSpec::new(DocId(1), 1, rect, None).unwrap();
        let plan = plan(&spec);
        let r = &plan.relations;
        assert_eq!(count(r, |x| matches!(x, Relation::Keypoint(..))), 4);
        assert_eq!(count(r, |x| matches!(x, Relation::Horizontal(_))), 2);
        assert_eq!(count(r, |x| matches!(x, Relation::Vertical(_))), 2);
        let d = &plan.dimensions;
        // Lines 1 and 2 are dimensioned; 3 and 4 are fixed by the closure.
        assert_eq!(
            d.iter().filter(|x| matches!(x, Dimension::Length(_))).collect::<Vec<_>>(),
            [&Dimension::Length(Ref::Element(0)), &Dimension::Length(Ref::Element(1))]
        );
        assert_eq!(count(d, |x| matches!(x, Dimension::Distance { .. })), 2);
        assert_eq!(plan.free.len(), 2, "{:?}", plan.free);
        assert!(plan.needs_base());
    }

    #[test]
    fn a_corner_at_the_origin_is_tied_by_point_on_relations() {
        let rect = vec![
            line((0.0, 0.0), (0.04, 0.0)),
            line((0.04, 0.0), (0.04, 0.02)),
            line((0.04, 0.02), (0.0, 0.02)),
            line((0.0, 0.02), (0.0, 0.0)),
        ];
        let plan = plan(&SketchSpec::new(DocId(1), 1, rect, None).unwrap());
        assert_eq!(count(&plan.relations, |x| matches!(x, Relation::PointOn(_, 0, _))), 2);
        assert_eq!(count(&plan.dimensions, |x| matches!(x, Dimension::Distance { .. })), 0);
    }

    #[test]
    fn an_annulus_on_an_axis_is_concentric_with_two_diameters() {
        let annulus = vec![
            Element::Circle { centre: p(0.0381, 0.0), radius: 0.015_875 },
            Element::Circle { centre: p(0.0381, 0.0), radius: 0.015 },
        ];
        let axis = Some((p(0.0, -0.0254), p(0.0, 0.0254)));
        let plan = plan(&SketchSpec::new(DocId(1), 3, annulus, axis).unwrap());
        assert_eq!(
            plan.relations,
            [
                Relation::Concentric(Ref::Element(0), Ref::Element(1)),
                Relation::Colinear(Ref::Axis, Ref::BaseY),
                Relation::PointOn(Ref::Element(0), KEY_CENTRE, Ref::BaseX),
            ]
        );
        assert_eq!(count(&plan.dimensions, |x| matches!(x, Dimension::Diameter(_))), 2);
        assert_eq!(count(&plan.dimensions, |x| matches!(x, Dimension::Distance { .. })), 2);
        assert_eq!(count(&plan.dimensions, |x| *x == Dimension::Length(Ref::Axis)), 1);
        assert_eq!(plan.dimensions.len(), 5);
    }

    #[test]
    fn a_slanted_section_is_tied_to_its_axis() {
        // A stepped half section along a 45 degree axis.
        let c = std::f64::consts::FRAC_1_SQRT_2;
        let (t, u) = ((-c, c), (c, c));
        let e = (1.5 * c, 1.5 * c);
        let pt = |s: f64, n: f64| (e.0 + s * t.0 + n * u.0, e.1 + s * t.1 + n * u.1);
        let pts =
            [pt(0.0, 0.6), pt(1.0, 0.6), pt(1.0, 0.8), pt(0.4, 0.8), pt(0.4, 0.65), pt(0.0, 0.65)];
        let lines: Vec<Element> = (0..6).map(|i| line(pts[i], pts[(i + 1) % 6])).collect();
        let axis = Some((p(pt(0.0, 0.0).0, pt(0.0, 0.0).1), p(pt(1.0, 0.0).0, pt(1.0, 0.0).1)));
        let plan = plan(&SketchSpec::new(DocId(1), 1, lines, axis).unwrap());
        let r = &plan.relations;
        assert_eq!(count(r, |x| matches!(x, Relation::Keypoint(..))), 6);
        assert_eq!(count(r, |x| matches!(x, Relation::Parallel(Ref::Axis, _))), 3);
        assert_eq!(count(r, |x| matches!(x, Relation::Perpendicular(Ref::Axis, _))), 3);
        let d = &plan.dimensions;
        assert_eq!(count(d, |x| matches!(x, Dimension::Length(Ref::Element(_)))), 4);
        assert_eq!(count(d, |x| matches!(x, Dimension::Length(Ref::Axis))), 1);
        assert_eq!(count(d, |x| matches!(x, Dimension::Angle { to: Ref::Axis, .. })), 1);
        assert_eq!(count(d, |x| matches!(x, Dimension::Distance { .. })), 4);
        assert_eq!(d.len(), 10);
        assert_eq!(r.len(), 12);
    }

    #[test]
    fn tangent_arcs_and_equal_pairs() {
        // A slot: two lines and two half circles, tangent at every joint.
        let slot = vec![
            line((0.0, 0.0), (0.02, 0.0)),
            Element::Arc { centre: p(0.02, 0.005), start: p(0.02, 0.0), end: p(0.02, 0.01) },
            line((0.02, 0.01), (0.0, 0.01)),
            Element::Arc { centre: p(0.0, 0.005), start: p(0.0, 0.01), end: p(0.0, 0.0) },
        ];
        let spec = SketchSpec::new(DocId(1), 1, slot, None).unwrap().with_equal(&[[2, 4]]).unwrap();
        let plan = plan(&spec);
        assert_eq!(count(&plan.relations, |x| matches!(x, Relation::Tangent(..))), 4);
        assert_eq!(count(&plan.relations, |x| matches!(x, Relation::Equal(..))), 1);
        assert_eq!(count(&plan.dimensions, |x| matches!(x, Dimension::Radius(_))), 1);
        // Mixed loop: both lines dimensioned, flagged as possibly redundant.
        assert_eq!(count(&plan.dimensions, |x| matches!(x, Dimension::Length(_))), 2);
        assert!(plan.free.iter().any(|f| f.contains("mixes lines and arcs")));
        assert!(
            SketchSpec::new(
                DocId(1),
                1,
                vec![Element::Circle { centre: p(0.0, 0.0), radius: 1.0 }],
                None
            )
            .unwrap()
            .with_equal(&[[1, 1]])
            .is_err()
        );
    }

    #[test]
    fn closure_fixes_two_lengths_or_one_free_line() {
        // Two parallel tapers among horizontal and vertical lines: three direction classes
        // with two or more lines, but closure still fixes only two lengths.
        let pts =
            [(0.01, 0.02), (0.02, 0.02), (0.03, 0.03), (0.03, 0.04), (0.02, 0.03), (0.01, 0.03)];
        let outline = |pts: &[(f64, f64)]| -> Vec<Element> {
            (0..pts.len()).map(|i| line(pts[i], pts[(i + 1) % pts.len()])).collect()
        };
        let tapered = plan(&SketchSpec::new(DocId(1), 1, outline(&pts), None).unwrap());
        let lengths = |p: &ConstraintPlan| {
            p.dimensions
                .iter()
                .filter_map(|d| match d {
                    Dimension::Length(Ref::Element(i)) => Some(*i),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(lengths(&tapered), [0, 1, 2, 3]);
        // One chamfer that nothing follows: it alone is left to the closure.
        let pts = [(0.01, 0.02), (0.04, 0.02), (0.04, 0.03), (0.03, 0.04), (0.01, 0.04)];
        let chamfered = plan(&SketchSpec::new(DocId(1), 1, outline(&pts), None).unwrap());
        assert_eq!(lengths(&chamfered), [0, 1, 3, 4]);
        assert_eq!(count(&chamfered.dimensions, |x| matches!(x, Dimension::Angle { .. })), 0);
    }

    #[test]
    fn a_dimension_must_measure_what_was_drawn() {
        let elements = vec![Element::Circle { centre: p(0.0381, -0.02), radius: 0.01 }];
        let axis = Some((p(0.0, 0.0), p(0.03, 0.04)));
        let spec = SketchSpec::new(DocId(1), 1, elements, axis).unwrap();
        let circle = Ref::Element(0);
        assert!(Dimension::Diameter(circle).measures(&spec, 0.02));
        assert!(!Dimension::Diameter(circle).measures(&spec, 0.01));
        let at = p(0.0381, -0.02);
        let from = |base| Dimension::Distance { base, along: p(0.0, 0.0), to: circle, at };
        assert!(from(Ref::BaseY).measures(&spec, 0.0381));
        assert!(!from(Ref::BaseY).measures(&spec, 0.054_006_75));
        assert!(from(Ref::BaseX).measures(&spec, 0.02));
        let angle = Dimension::Angle { along: p(0.0, 0.0), to: Ref::Axis, at: p(0.015, 0.02) };
        let drawn = (4.0_f64 / 3.0).atan();
        assert!(angle.measures(&spec, drawn));
        assert!(angle.measures(&spec, std::f64::consts::PI - drawn));
        assert!(!angle.measures(&spec, drawn + 0.1));
        assert!(!angle.measures(&spec, f64::NAN));
        assert!(Dimension::Length(Ref::Axis).measures(&spec, 0.05));
    }

    #[test]
    fn a_free_angle_is_reported() {
        // A triangle with one horizontal side and two slanted, non-perpendicular sides.
        let tri = vec![
            line((0.01, 0.01), (0.05, 0.01)),
            line((0.05, 0.01), (0.02, 0.04)),
            line((0.02, 0.04), (0.01, 0.01)),
        ];
        let plan = plan(&SketchSpec::new(DocId(1), 1, tri, None).unwrap());
        assert!(plan.free.iter().any(|f| f.contains("on element 3")), "{:?}", plan.free);
        // Nothing follows the slanted side, so its angle is left to the lengths.
        assert_eq!(count(&plan.dimensions, |x| matches!(x, Dimension::Angle { .. })), 0);
        assert_eq!(count(&plan.dimensions, |x| matches!(x, Dimension::Length(_))), 3);
    }
}
