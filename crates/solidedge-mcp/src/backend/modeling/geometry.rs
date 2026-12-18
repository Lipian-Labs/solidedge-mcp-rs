// SPDX-License-Identifier: MIT OR Apache-2.0
//! The geometry checks [`SketchSpec::new`](super::SketchSpec::new) runs before anything is
//! sent: numbers in range, element sizes, and closed chains with their joints and loops.

use super::{
    Element, Joint, KEY_ARC_START, KEY_LINE_START, MAX_COORDINATE_M, MAX_ELEMENTS, Point,
    TOLERANCE_M,
};

fn check_number(value: f64, what: &str) -> Result<(), String> {
    if !value.is_finite() || value.abs() > MAX_COORDINATE_M {
        return Err(format!(
            "{what} is {value}, which is not a finite number within {MAX_COORDINATE_M} m."
        ));
    }
    Ok(())
}

pub(super) fn check_point(p: Point, what: &str) -> Result<(), String> {
    check_number(p.x, what)?;
    check_number(p.y, what)
}

/// Check the elements; the joints of their chains and each element's loop number.
pub(super) fn check_elements(elements: &[Element]) -> Result<(Vec<Joint>, Vec<usize>), String> {
    if elements.is_empty() {
        return Err("`elements` is empty: give lines, arcs or circles.".to_owned());
    }
    if elements.len() > MAX_ELEMENTS {
        return Err(format!(
            "{} elements given; a sketch takes at most {MAX_ELEMENTS}.",
            elements.len()
        ));
    }
    check_sizes(elements)?;
    // Every open end must meet exactly one other open end.
    let ends = open_ends(elements);
    let mut joints = Vec::new();
    let mut parent: Vec<usize> = (0..elements.len()).collect();
    for (i, &(at, p, key)) in ends.iter().enumerate() {
        let meeting = meeting_ends(&ends, i);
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

/// Check every element's numbers and size: finite and in range, a line with a length, an arc
/// on one radius that does not end where it starts, a circle with a radius.
pub(super) fn check_sizes(elements: &[Element]) -> Result<(), String> {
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
    Ok(())
}

/// One open end of a line or arc: its element, its point and its key-point number.
pub(super) type End = (usize, Point, i64);

/// The open ends of the lines and arcs, two per element in order; a circle has none.
pub(super) fn open_ends(elements: &[Element]) -> Vec<End> {
    elements
        .iter()
        .enumerate()
        .filter_map(|(at, e)| e.ends().map(|ends| ends.map(|(p, k)| (at, p, k))))
        .flatten()
        .collect()
}

/// The other ends that lie on end `i` of `ends`, within [`TOLERANCE_M`].
pub(super) fn meeting_ends(ends: &[End], i: usize) -> Vec<&End> {
    let Some(&(_, p, _)) = ends.get(i) else {
        return Vec::new();
    };
    ends.iter()
        .enumerate()
        .filter(|(j, other)| *j != i && other.1.distance_to(p) <= TOLERANCE_M)
        .map(|(_, other)| other)
        .collect()
}

/// The root of `e`'s set.
pub(super) fn find(parent: &mut [usize], mut e: usize) -> usize {
    while let Some(&p) = parent.get(e) {
        if p == e {
            break;
        }
        e = p;
    }
    e
}

/// Join the sets of `a` and `b`.
pub(super) fn union(parent: &mut [usize], a: usize, b: usize) {
    let (ra, rb) = (find(parent, a), find(parent, b));
    if let Some(slot) = parent.get_mut(ra) {
        *slot = rb;
    }
}
