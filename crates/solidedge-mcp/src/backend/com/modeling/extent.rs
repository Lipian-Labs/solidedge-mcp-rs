// SPDX-License-Identifier: MIT OR Apache-2.0
//! Through-all, through-next and from/to extrusions (issue 108): the protrusion's add calls,
//! and the check every such protrusion and cutout gets after its add.
//!
//! # Members used
//!
//! Measured on Solid Edge 2026 in a scratch part.
//!
//! - `ExtrudedProtrusions.AddThroughNext(profile, profile side, plane side)` and
//!   `ExtrudedProtrusions.AddThroughAll(profile, profile side, plane side)` (methods): the
//!   arguments of `ExtrudedCutouts.AddThroughAll`. Each answers the new feature. `Models` has
//!   no such call, so the first feature of a part needs a distance.
//! - `ExtrudedProtrusions.AddFromTo` and `ExtrudedCutouts.AddFromTo`: see `from_to`. `Models`
//!   has no from/to call either.
//! - The made feature (`ExtrudedProtrusion` or `ExtrudedCutout`): `Status` (1216476310 OK,
//!   1216476311 failed), `ExtentType` (14 through next, 15 from/to, 16 through all) and
//!   `Delete()`. `ExtentSide` raises for a from/to feature, so it is not read.
//!
//! # A feature with nothing ahead of it
//!
//! With nothing ahead of the profile on the side asked, Solid Edge raises no error: the add
//! answers a feature, its status reads failed and the body's volume stays. So the status is
//! read from the feature the add answered, and the volume is read again. A feature that
//! failed, or left an accurately read volume as it was, is deleted again and the call ends
//! with an error that says to try the other side. The sketch is not touched: it stays
//! registered and visible, as after a refusal. A from/to feature that cannot be made (a cut
//! between planes outside the part) fails the same way and gets the same check; its error
//! names the planes instead of a side.

use se_com::automation::{Handle, Target, Value};

use super::added::after_add;
use super::feature::{ModelCall, PROFILE_SIDE, Part, added_to_model, finish, open_part};
use super::from_to::{self, Planes};
use super::refusal;
use super::registry::Registry;
use super::volume::{VolumeRead, body_facts};
use crate::backend::BackendError;
use crate::backend::com::{Act, Automation, Reader};
use crate::backend::features::FeatureStatus;
use crate::backend::modeling::{
    CUT_VOLUME_TOLERANCE, Extent, ExtrudeSpec, FeatureDone, Needs, Side, VolumeAccuracy,
};

/// The kind of feature made, in words, and the names of the members read from it and called
/// on it, for errors.
pub(super) struct Made {
    /// `protrusion` or `cutout`.
    word: &'static str,
    /// Its `Status`.
    status: &'static str,
    /// Its `ExtentType`.
    extent_type: &'static str,
    /// Its `Delete`.
    delete: &'static str,
}

/// An extruded protrusion.
const PROTRUSION: Made = Made {
    word: "protrusion",
    status: "ExtrudedProtrusion.Status",
    extent_type: "ExtrudedProtrusion.ExtentType",
    delete: "ExtrudedProtrusion.Delete",
};

/// An extruded cutout.
pub(super) const CUTOUT: Made = Made {
    word: "cutout",
    status: "ExtrudedCutout.Status",
    extent_type: "ExtrudedCutout.ExtentType",
    delete: "ExtrudedCutout.Delete",
};

/// Why a from/to feature that was deleted again failed.
const BETWEEN_PLANES: &str = "it cannot be made between those two planes (a cut needs the body \
    between them where the profile reaches)";

/// What a through-all, through-next or from/to add was asked, for its check and its error.
pub(super) struct Through<'a> {
    /// The kind of feature.
    pub(super) made: &'a Made,
    /// Through all, through next, or from and to.
    pub(super) extent: Extent,
    /// The side of the profile plane; not used from and to.
    pub(super) side: Side,
    /// The sketch's profile.
    pub(super) profile: Handle,
    /// The body's volume before the add.
    pub(super) before: VolumeRead,
}

/// Why a feature Solid Edge made was deleted again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Why {
    /// Its status reads failed.
    Failed,
    /// The body's volume, read accurately before and after, did not change.
    NoChange,
}

/// A through-all, through-next or from/to protrusion from the sketch of `spec`. A part with no
/// body yet is refused before anything changes: its first feature needs a distance.
pub(super) fn protrusion<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &Registry,
    spec: &ExtrudeSpec,
) -> Result<FeatureDone, BackendError> {
    let doc = registry.doc(spec.document, Needs::Part)?;
    let profile = registry.sketch(spec.sketch, spec.document)?.profile;
    let (part, existing) = open_part(reader, doc)?;
    if existing == 0 {
        reader.release(part.models);
        return Err(no_body(spec));
    }
    let before = body_facts(reader, part.models)?.volume;
    let (call, planes) = protrusion_call(reader, registry, (spec, profile))?;
    let (made, extent, side) = (&PROTRUSION, spec.extent, spec.side);
    let done = add_through(reader, part, &call, &Through { made, extent, side, profile, before });
    if let Some(planes) = planes {
        planes.release(reader);
    }
    done
}

/// The add call of the protrusion `spec` from `profile`, with the planes fetched for a
/// from/to one, for the caller to release after the call.
fn protrusion_call<A: Automation>(
    reader: &mut Reader<'_, A>,
    registry: &Registry,
    (spec, profile): (&ExtrudeSpec, Handle),
) -> Result<(ModelCall, Option<Planes>), BackendError> {
    let sided =
        || vec![Value::Object(profile), Value::Int(PROFILE_SIDE), Value::Int(spec.side.constant())];
    let (member, method, args, planes) = match spec.extent {
        Extent::FromTo { from, to } => {
            let planes = from_to::planes(reader, registry, (spec.document, from, to))?;
            let args = planes.arguments(profile);
            ("AddFromTo", "ExtrudedProtrusions.AddFromTo", args, Some(planes))
        }
        Extent::ThroughNext => {
            ("AddThroughNext", "ExtrudedProtrusions.AddThroughNext", sided(), None)
        }
        Extent::ThroughAll | Extent::Finite(_) => {
            ("AddThroughAll", "ExtrudedProtrusions.AddThroughAll", sided(), None)
        }
    };
    Ok((ModelCall { collection: "ExtrudedProtrusions", member, method, args }, planes))
}

/// The error for a through-all, through-next or from/to protrusion in a part without a body.
fn no_body(spec: &ExtrudeSpec) -> BackendError {
    let words = spec.extent.words().unwrap_or("such an");
    BackendError::NotFound {
        what: format!(
            "a body in {} for a {words} extrusion to end on (it has no solid yet; the first \
             feature of a part needs a `distance`)",
            spec.document
        ),
    }
}

/// Run `call` on the first model, check the feature it answered and re-read everything. A
/// feature that failed is deleted again and is an error; a good one carries its `ExtentType`.
pub(super) fn add_through<A: Automation>(
    reader: &mut Reader<'_, A>,
    part: Part,
    call: &ModelCall,
    ask: &Through<'_>,
) -> Result<FeatureDone, BackendError> {
    let extent_type = match added_to_model(reader, part.models, call)? {
        Some(feature) => checked(reader, &part, feature, ask)?,
        // No object to read: the feature list's re-read still shows a failed status.
        None => None,
    };
    let mut done = finish(reader, part, ask.profile, call.method)?;
    done.extent_type = extent_type;
    Ok(done)
}

/// The `ExtentType` of the new `feature` when it is good. One that failed is deleted again,
/// and the error says so. Releases `feature`. Every other error says the feature was added.
fn checked<A: Automation>(
    reader: &mut Reader<'_, A>,
    part: &Part,
    feature: Handle,
    ask: &Through<'_>,
) -> Result<Option<i64>, BackendError> {
    let (why, extent_type) = read_back(reader, part, feature, ask).map_err(after_add)?;
    let Some(why) = why else {
        reader.release(feature);
        return Ok(extent_type);
    };
    let kept = match reader.act(Act::Call, feature.into(), "Delete", &[], ask.made.delete) {
        Ok(_) => None,
        Err(e) => Some(refusal(e).map_err(after_add)?),
    };
    reader.release(feature);
    reader.release(part.models);
    Err(undone(ask, why, kept))
}

/// Read the new feature's status and extent type, and the body's volume after it: why the
/// feature must be deleted again, if it must, and its `ExtentType`.
fn read_back<A: Automation>(
    reader: &mut Reader<'_, A>,
    part: &Part,
    feature: Handle,
    ask: &Through<'_>,
) -> Result<(Option<Why>, Option<i64>), BackendError> {
    let target = Target::from(feature);
    let status = reader.integer(target, "Status", ask.made.status)?.map(FeatureStatus::from_raw);
    // A failed feature is deleted at once: nothing else is read from it first, so no later
    // read can fail and leave it in the part.
    if status == Some(FeatureStatus::Failed) {
        return Ok((Some(Why::Failed), None));
    }
    let extent_type = reader.integer(target, "ExtentType", ask.made.extent_type)?;
    let after = body_facts(reader, part.models)?.volume;
    Ok((unchanged(ask.before, after).then_some(Why::NoChange), extent_type))
}

/// Whether two volumes, both read accurately, are the same within [`CUT_VOLUME_TOLERANCE`] of
/// the first. An approximate reading is too coarse to say so, and an unread one says nothing.
fn unchanged(before: VolumeRead, after: VolumeRead) -> bool {
    let accurate = |read: VolumeRead| read.accuracy == VolumeAccuracy::Accurate;
    match (before.volume, after.volume) {
        (Some(b), Some(a)) if accurate(before) && accurate(after) => {
            (a - b).abs() <= b.abs() * CUT_VOLUME_TOLERANCE
        }
        _ => false,
    }
}

/// The error for a feature that was deleted again: why, and what could not be deleted.
fn undone(ask: &Through<'_>, why: Why, kept: Option<String>) -> BackendError {
    let words = ask.extent.words().unwrap_or("finite");
    let reason = match why {
        Why::Failed => "its status reads failed",
        Why::NoChange => "the body's volume did not change",
    };
    let cause = match ask.extent {
        Extent::FromTo { .. } => BETWEEN_PLANES.to_owned(),
        _ => format!(
            "nothing lies ahead of the profile on its {} side (try the other `side`)",
            ask.side.label()
        ),
    };
    let cleaned = kept.map_or_else(
        || "so it was deleted again".to_owned(),
        |kept| format!("and deleting it did not work, so it stays in the feature list ({kept})"),
    );
    BackendError::Failed {
        cause: format!(
            "Solid Edge made the {words} {} with no error, but it failed ({reason}): {cause}, \
             {cleaned}. The sketch was not changed",
            ask.made.word
        ),
    }
}
