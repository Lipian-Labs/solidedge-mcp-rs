// SPDX-License-Identifier: MIT OR Apache-2.0
//! Through-all and through-next extrusions (issue 108): the protrusion's add calls, and the
//! check every such protrusion and cutout gets after its add.
//!
//! # Members used
//!
//! Measured on Solid Edge 2026 in a scratch part.
//!
//! - `ExtrudedProtrusions.AddThroughNext(profile, profile side, plane side)` and
//!   `ExtrudedProtrusions.AddThroughAll(profile, profile side, plane side)` (methods): the
//!   arguments of `ExtrudedCutouts.AddThroughAll`. Each answers the new feature. `Models` has
//!   no such call, so the first feature of a part needs a distance.
//! - The made feature (`ExtrudedProtrusion` or `ExtrudedCutout`): `Status` (1216476310 OK,
//!   1216476311 failed), `ExtentType` (14 through next, 16 through all) and `Delete()`.
//!
//! # A feature with nothing ahead of it
//!
//! With nothing ahead of the profile on the side asked, Solid Edge raises no error: the add
//! answers a feature, its status reads failed and the body's volume stays. So the status is
//! read from the feature the add answered, and the volume is read again. A feature that
//! failed, or left an accurately read volume as it was, is deleted again and the call ends
//! with an error that says to try the other side. The sketch is not touched: it stays
//! registered and visible, as after a refusal.

use se_com::automation::{Handle, Target, Value};

use super::added::after_add;
use super::feature::{ModelCall, PROFILE_SIDE, Part, added_to_model, finish, open_part};
use super::refusal;
use super::volume::{VolumeRead, body_facts};
use crate::backend::BackendError;
use crate::backend::com::{Act, Automation, Reader};
use crate::backend::features::FeatureStatus;
use crate::backend::modeling::{
    CUT_VOLUME_TOLERANCE, Extent, ExtrudeSpec, FeatureDone, Side, VolumeAccuracy,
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

/// What a through-all or through-next add was asked, for its check and its error.
pub(super) struct Through<'a> {
    /// The kind of feature.
    pub(super) made: &'a Made,
    /// Through all or through next.
    pub(super) extent: Extent,
    /// The side of the profile plane.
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

/// A through-all or through-next protrusion from `profile` in the part `doc`. A part with no
/// body yet is refused before anything changes: its first feature needs a distance.
pub(super) fn protrusion<A: Automation>(
    reader: &mut Reader<'_, A>,
    (doc, profile): (Handle, Handle),
    spec: &ExtrudeSpec,
) -> Result<FeatureDone, BackendError> {
    let (part, existing) = open_part(reader, doc)?;
    if existing == 0 {
        reader.release(part.models);
        return Err(no_body(spec));
    }
    let before = body_facts(reader, part.models)?.volume;
    let (member, method) = match spec.extent {
        Extent::ThroughNext => ("AddThroughNext", "ExtrudedProtrusions.AddThroughNext"),
        Extent::ThroughAll | Extent::Finite(_) => {
            ("AddThroughAll", "ExtrudedProtrusions.AddThroughAll")
        }
    };
    let args = vec![
        Value::Object(profile),
        Value::Int(PROFILE_SIDE),
        Value::Int(spec.side.constant()),
    ];
    let call = ModelCall { collection: "ExtrudedProtrusions", member, method, args };
    let (made, extent, side) = (&PROTRUSION, spec.extent, spec.side);
    add_through(reader, part, &call, &Through { made, extent, side, profile, before })
}

/// The error for a through-all or through-next protrusion in a part without a body.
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
    let extent_type = reader.integer(target, "ExtentType", ask.made.extent_type)?;
    if status == Some(FeatureStatus::Failed) {
        return Ok((Some(Why::Failed), extent_type));
    }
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
    let cleaned = kept.map_or_else(
        || "so it was deleted again".to_owned(),
        |kept| format!("and deleting it did not work, so it stays in the feature list ({kept})"),
    );
    BackendError::Failed {
        cause: format!(
            "Solid Edge made the {words} {} with no error, but it failed ({reason}): nothing \
             lies ahead of the profile on its {} side (try the other `side`), {cleaned}. The \
             sketch was not changed",
            ask.made.word,
            ask.side.label()
        ),
    }
}
