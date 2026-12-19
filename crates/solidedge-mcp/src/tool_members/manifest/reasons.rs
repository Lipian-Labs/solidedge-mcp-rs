// SPDX-License-Identifier: MIT OR Apache-2.0
//! Reasons the manifests of the feature tools share for the members a made feature and its
//! collection have whatever the feature is. Worded as `hole` words the same groups.

/// The reason given for the ways to add a feature in synchronous modeling.
pub(super) const SYNCHRONOUS: &str = "synchronous modeling; the tool works in ordered mode";
/// The reason given for the members that take or give several bodies.
pub(super) const MULTI_BODY: &str = "multi-body targets; the tool works on the one design body";
/// The reason given for the topology of a made feature.
pub(super) const TOPOLOGY: &str = "a topology query on the made feature; not an option of it";
/// The reason given for the suppression members the tool does not read.
pub(super) const SUPPRESSION: &str = "se_feature_suppress owns suppression";
/// The reason given for the facts of a made feature the tool does not need.
pub(super) const FEATURE_QUERY: &str = "a feature query; the tool reads Status";
/// The reason given for how a made feature is shown.
pub(super) const DISPLAY: &str = "display of the made feature; not an option of it";
/// The reason given for the members that move a made feature in the feature tree.
pub(super) const TREE_EDIT: &str = "a feature tree edit; not an option of the feature";
/// The reason given for the members that read or change what a made feature was built from.
pub(super) const EDITING: &str = "for editing a made feature; the tool places new ones";
/// The reason given for the depth of a made feature.
pub(super) const DEPTH_GIVEN: &str =
    "the depth of the made feature; `distance` gives it to the add call";
/// The reason given for the angle of a made revolved feature.
pub(super) const ANGLE_GIVEN: &str =
    "the angle of the made feature; `angle_deg` gives it to the add call";
/// The reason given for the member that tells one kind of variable table entry from another.
pub(super) const ENTRY_KIND: &str = "the kind of table entry; se_variables reads it";
