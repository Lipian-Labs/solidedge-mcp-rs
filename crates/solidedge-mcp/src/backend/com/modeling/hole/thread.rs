// SPDX-License-Identifier: MIT OR Apache-2.0
//! The thread of a tapped hole's data: set, read back and checked before any profile or
//! feature exists.
//!
//! # Members used
//!
//! Measured on Solid Edge 2026, on hole data from `HoleDataCollection.Add(33, diameter)` (a
//! regular hole: tapped is a treatment, not a hole type, and a treatment argument to `Add` is
//! not kept). Properties put, in this order:
//!
//! - `Standard` (the hole database's name) and `SubType` (`Standard Thread`);
//! - `TreatmentType` (37, tapped);
//! - `Fit` (text, `Exact`). It must come before the size: without it a thread cannot be
//!   modelled (the hole gets a cosmetic one). A hole made by hand has `Exact`, it reads back
//!   `Exact`, and a cosmetic M6 hole through 20 mm cut the same volume with it as without
//!   (379.77 mm^3), so it is put for every tapped hole;
//! - `ThreadDataByDescription` (the size, e.g. `M6`), which fills `ThreadDescription` (text),
//!   `ThreadNominalDiameter`, `ThreadTapDrillDiameter` and `ThreadMinorDiameter` (metres). The
//!   hole is cut at the minor diameter. `HoleDiameter` is never put after it: that wipes the
//!   thread data;
//! - `ThreadDepthMethod` (44 the full depth of the hole, 16 through all, 13 finite; a
//!   through-next hole gets 16 too) and, when finite, `ThreadDepth` (metres). It reads 13 with
//!   a default depth once the treatment is set, so it is always put;
//! - `IsThreadLeftHanded` (bool);
//! - the hole's options (see `options`), after the size: the diameter the hole is cut at must
//!   be put after `ThreadDataByDescription`. A depth tolerance is put with them (see
//!   `tolerance`).
//!
//! Solid Edge raises no error for an unknown standard or size (see the plain data's `thread`),
//! so the description and diameters are read back and checked. Refused, the hole data is
//! deleted again with `HoleData.Delete()` (a method, no arguments), so nothing is left in the
//! document.
//!
//! Once the size is checked, its family is read, and a pipe size gets its own `SubType` label
//! and its table data read: see `pipe`. A modelled thread on a tapered pipe size is refused
//! there, and its hole data deleted again here.

use se_com::automation::{Handle, Target, Value};

use super::options::put_options;
use super::pipe::classify;
use crate::backend::BackendError;
use crate::backend::com::modeling::refusal;
use crate::backend::com::{Act, Automation, Reader};
use crate::backend::modeling::hole::thread::{
    FIT_EXACT, SUBTYPE_STANDARD_THREAD, TREATMENT_TAPPED,
};
use crate::backend::modeling::hole::{HoleExtent, HoleSpec, Thread, ThreadDepth, ThreadRead};

/// Set the thread of `data`, read it back and check it, and the spacing of `spec`'s centres
/// at its nominal diameter. A refusal deletes `data` again and says whether that worked.
pub(super) fn tap<A: Automation>(
    reader: &mut Reader<'_, A>,
    data: Handle,
    (spec, thread): (&HoleSpec, &Thread),
) -> Result<ThreadRead, BackendError> {
    match set_and_check(reader, data, (spec, thread)) {
        Ok(read) => Ok(read),
        Err(BackendError::Failed { cause }) => Err(drop_data(reader, data, cause)),
        Err(other) => Err(other),
    }
}

/// Put the thread's members and the hole's options, read the thread back and check it, then
/// read its family (and a pipe size's label and table data: see `pipe`).
fn set_and_check<A: Automation>(
    reader: &mut Reader<'_, A>,
    data: Handle,
    (spec, thread): (&HoleSpec, &Thread),
) -> Result<ThreadRead, BackendError> {
    for (member, value) in puts(thread, spec.shape.extent) {
        let what = format!("HoleData.{member} (put)");
        reader.act(Act::Put, data.into(), member, &[value], &what)?;
    }
    put_options(reader, data, spec)?;
    let mut read = read_back(reader, data)?;
    let nominal = read.check(thread).map_err(|cause| BackendError::Failed { cause })?;
    spec.check_spacing(nominal).map_err(|cause| BackendError::Failed { cause })?;
    classify(reader, data, (thread, &mut read))?;
    Ok(read)
}

/// The members to put on the hole data of `thread` for a hole of `extent`, in order.
fn puts(thread: &Thread, extent: HoleExtent) -> Vec<(&'static str, Value)> {
    let mut all = vec![
        ("Standard", Value::Str(thread.standard.clone())),
        ("SubType", Value::Str(SUBTYPE_STANDARD_THREAD.to_owned())),
        ("TreatmentType", Value::Int(TREATMENT_TAPPED)),
        ("Fit", Value::Str(FIT_EXACT.to_owned())),
        ("ThreadDataByDescription", Value::Str(thread.size.clone())),
        ("ThreadDepthMethod", Value::Int(thread.depth_method(extent))),
    ];
    if let ThreadDepth::Finite(depth) = thread.depth {
        all.push(("ThreadDepth", Value::Float(depth)));
    }
    all.push(("IsThreadLeftHanded", Value::Bool(thread.left_handed)));
    all
}

/// The thread's description and diameters as the hole data reads them now; not yet modelled
/// (that is known only once the hole feature exists), and its family not yet read.
fn read_back<A: Automation>(
    reader: &mut Reader<'_, A>,
    data: Handle,
) -> Result<ThreadRead, BackendError> {
    let t = Target::from(data);
    let description = reader.string(t, "ThreadDescription", "HoleData.ThreadDescription")?;
    let nominal = reader.float(t, "ThreadNominalDiameter", "HoleData.ThreadNominalDiameter")?;
    let tap_drill = reader.float(t, "ThreadTapDrillDiameter", "HoleData.ThreadTapDrillDiameter")?;
    let minor = reader.float(t, "ThreadMinorDiameter", "HoleData.ThreadMinorDiameter")?;
    let description = description.unwrap_or_default();
    let (physical, family, pipe) = (false, None, None);
    Ok(ThreadRead { description, nominal, tap_drill, minor, physical, family, pipe })
}

/// Delete refused hole data again and add to `cause` what became of it. Errors about the
/// connection pass unchanged and nothing more is sent.
pub(super) fn drop_data<A: Automation>(
    reader: &mut Reader<'_, A>,
    data: Handle,
    cause: String,
) -> BackendError {
    let fate = match reader.act(Act::Call, data.into(), "Delete", &[], "HoleData.Delete") {
        Ok(_) => "the unused hole data was deleted again".to_owned(),
        Err(e) => match refusal(e) {
            Ok(why) => format!(
                "deleting the unused hole data did not work, so it stays in the document ({why})"
            ),
            Err(other) => return other,
        },
    };
    // The spacing check's sentence ends in a full stop; the thread's do not.
    let cause = cause.trim_end_matches('.');
    let cause = format!("{cause}, so no hole was added at this centre; {fate}");
    BackendError::Failed { cause }
}
