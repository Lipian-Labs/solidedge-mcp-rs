// SPDX-License-Identifier: MIT OR Apache-2.0
//! The direction classes of a sketch's lines, which decide what relation or angle fixes each
//! line's direction.

use super::{
    ANGLE_TOLERANCE, ConstraintPlan, Element, Point, Ref, Relation, angle_to_base, line_ends, mid,
};

/// The direction class of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Class {
    Horizontal,
    Vertical,
    Parallel,
    Perpendicular,
    /// Parallel to another slanted line that has its own angle; the leading line's number.
    Group(usize),
    Free,
}

pub(super) fn direction(a: Point, b: Point) -> (f64, f64) {
    let len = a.distance_to(b);
    ((b.x - a.x) / len, (b.y - a.y) / len)
}

pub(super) fn class_of(d: (f64, f64), reference: Option<(f64, f64)>) -> Class {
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

/// Tie free lines that run parallel to each other (a hexagon's third pair of sides) and give
/// the first of each group its angle; closure cannot fix a direction such a pair shares. A
/// line with no partner stays free.
pub(super) fn group_free_lines(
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
