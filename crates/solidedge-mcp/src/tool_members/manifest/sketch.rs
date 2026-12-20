// SPDX-License-Identifier: MIT OR Apache-2.0
//! The manifest of `se_sketch`, from `backend/com/modeling/sketch.rs` (the profile and its
//! elements) with `sketch/axes.rs` (the construction lines on an angled plane) and
//! `sketch/frame.rs` (the sketch's frame), `constrain.rs` (the relations and dimensions),
//! `naming.rs` (the name and formula of a dimension) and `unfinished.rs` (the clean-up), and
//! the arguments of `live/modeling.rs` (`SketchArgs`) and `live/variable_set.rs`
//! (`DimensionNameArg`). One file per type.
//!
//! A sketch is one profile set (`ProfileSets.Add`) with one profile on the base reference
//! plane of `plane` (`Profiles.Add`). `elements` gives the lines, arcs and circles, each to
//! one add call of its collection; `axis` gives one more line, which
//! `Profile.SetAxisOfRevolution` takes. The relations and the driving dimensions are not
//! arguments: the tool works them out from the geometry (`backend/constraints.rs`), so their
//! add calls are used, except `Relations2d.AddEqual`, which takes the pairs of `equal`. On an
//! angled plane the base axes are two lines the tool draws, makes construction elements
//! (`Profile.ToggleConstruction`) and fixes (`Relations2d.AddFix`); on a made plane the
//! sketch's frame is read with `Profile.Convert2DCoordinate`.
//! `dimension_names` names a made dimension and gives it a formula; an offered member of
//! `Dimension` names the field of one entry, as in `dimension_names.name`.
//!
//! Not applicable: what any collection or object has, how a sketch, a line or a dimension is
//! shown, the annotations and pictures a profile can hold, the generic members of a 2D
//! element (the tool draws each element once from its coordinates), and the ends of a line,
//! which `elements` gives to the add call.
//!
//! Left unlisted, so they count as missing: the other element kinds (ellipses, elliptical
//! arcs, splines, conics, points, text, boundaries, patterns, blocks), the other ways to add a
//! line, an arc or a circle (fillets and chamfers among them), projecting or including edges
//! and faces, offsets, the other ways to make construction elements, trimming and extending
//! a line, a name for the sketch, turning it into a sketch of the feature tree, the other
//! relations, the other dimensions and their axis, and on a made dimension its tolerances,
//! its limits and discrete values, its comment, exposing it, and the other ways to say what it
//! measures.
//!
//! Types left out though the code touches them: the part document (`RefPlanes`,
//! `ProfileSets`, and `Name` to tell a closed document), `RefPlanes` and `RefPlane` (the
//! three base planes are a given of the document; other tools pick them the same way), the
//! window and view the tool frames, and `Relation2d`, which is released unread. `Arc2d` and
//! `Circle2d` are left out because the tool calls no member on them: it only passes them on.
//! The variable table is not driven here; `se_variable_set` has it.

mod arcs_2d;
mod circles_2d;
mod dimension;
mod dimensions;
mod line_2d;
mod lines_2d;
mod profile;
mod profile_set;
mod profile_sets;
mod profiles;
mod reasons;
mod relations_2d;

use super::ToolManifest;

/// The manifest of `se_sketch`.
pub(super) const SE_SKETCH: ToolManifest = ToolManifest {
    tool: "se_sketch",
    types: &[
        profile_sets::PROFILE_SETS,
        profile_set::PROFILE_SET,
        profiles::PROFILES,
        profile::PROFILE,
        lines_2d::LINES_2D,
        line_2d::LINE_2D,
        arcs_2d::ARCS_2D,
        circles_2d::CIRCLES_2D,
        relations_2d::RELATIONS_2D,
        dimensions::DIMENSIONS,
        dimension::DIMENSION,
    ],
};

#[cfg(test)]
mod tests;
