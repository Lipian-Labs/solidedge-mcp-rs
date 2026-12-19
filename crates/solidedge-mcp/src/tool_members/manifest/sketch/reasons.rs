// SPDX-License-Identifier: MIT OR Apache-2.0
//! The libraries of the types `se_sketch` drives, and the reasons more than one of them gives
//! for a member that is not an option of the tool.

/// The library of the profile types.
pub(super) const PART: &str = "SolidEdgePart";
/// The library of the 2D elements, the relations and the dimensions.
pub(super) const SUPPORT: &str = "SolidEdgeFrameworkSupport";

/// The reason given for the member that says what kind of object this is.
pub(super) const OBJECT_TYPE: &str = "the kind of object; the tool knows what it made";
/// The reason given for the members every 2D element has.
pub(super) const ELEMENT: &str =
    "a generic 2D element member; the tool draws each element once from its coordinates";
/// The reason given for how a sketch or one of its elements is shown.
pub(super) const SHOWN: &str = "how the sketch is shown; not an option of drawing it";
