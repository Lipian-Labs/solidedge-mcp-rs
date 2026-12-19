// SPDX-License-Identifier: MIT OR Apache-2.0
//! The family of a tapped hole's thread size, read once the size is put and checked, and for a
//! pipe size its label and its table data.
//!
//! # Members used
//!
//! Measured on Solid Edge 2026 with the hole database "ANSI Inch", on hole data whose thread
//! size is put (see `thread`):
//!
//! - `ThreadSetting` (a long, read): 164 a standard thread, 165 a straight pipe thread (e.g.
//!   `1/8-27 NPSM`), 166 a tapered pipe thread (e.g. `1/8-27 NPT`). It follows the size,
//!   whatever `SubType` says. An answer that is none of the three, or none at all, leaves the
//!   family unknown and the hole is made as a standard one;
//! - `SubType` (put, for a pipe size only): `Straight Pipe Thread` or `Tapered Pipe Thread`.
//!   Without it a pipe size keeps the label `Standard Thread` that was put before the size.
//!   Putting it after the size is not harmless: the cosmetic hole stays the same, but a
//!   straight pipe thread is then no longer modelled, and `Standard Thread` put after a pipe
//!   size resets the size's data. So `ThreadDataByDescription` is put once more right after
//!   the label, which restores the size (`1/8-27 NPSM` through 20 mm is then modelled and
//!   removes about 1488 mm^3; the cosmetic volumes are unchanged);
//! - for a pipe size only, read: `InternalThreadDescription` (text), `ThreadExternalDiameter`,
//!   `OutsideEffectiveThreadLength`, `InsideEffectiveThreadLength`, `ThreadHeight` and
//!   `ThreadOffset` (metres), `ThreadLocation` (a long, read-only; 4 is an internal thread)
//!   and `ThreadTaperAngle` (radians). They are table data: putting any of them changes
//!   nothing in the solid (and a taper angle of 3 made the hole cut nothing), so they are
//!   never put. One that is not answered is left out and does not fail the hole.
//!
//! # A tapered pipe thread is not modelled
//!
//! With a tapered pipe size, an `Ex` call with `true` answers a hole whose
//! `CreatePhysicalThread` reads true, but the solid is the same as with a cosmetic thread
//! (`1/8-27 NPT` through 20 mm removed 1288.695 mm^3 both ways). So a modelled thread on such
//! a size is refused here, before any profile or feature exists, and the caller deletes the
//! hole data again.

use se_com::automation::{Handle, Target, Value};

use crate::backend::BackendError;
use crate::backend::com::{Act, Automation, Reader};
use crate::backend::modeling::hole::thread::MAX_THREAD_TEXT;
use crate::backend::modeling::hole::{PipeRead, Thread, ThreadFamily, ThreadRead};
use crate::live::safe_text;

/// The member the thread size is put through; put again after a pipe label.
const SIZE_MEMBER: &str = "ThreadDataByDescription";

/// Read the family of the size on the hole data `data` into `read`; for a pipe size, put its
/// label, the size again and read its table data too. A modelled thread asked on a tapered pipe size is
/// refused, with nothing put.
pub(super) fn classify<A: Automation>(
    reader: &mut Reader<'_, A>,
    data: Handle,
    (thread, read): (&Thread, &mut ThreadRead),
) -> Result<(), BackendError> {
    let t = Target::from(data);
    let setting = reader.integer(t, "ThreadSetting", "HoleData.ThreadSetting")?;
    read.family = setting.and_then(ThreadFamily::from_setting);
    let Some(label) = read.family.and_then(ThreadFamily::pipe_label) else {
        return Ok(());
    };
    if thread.physical && read.is_tapered_pipe() {
        return Err(BackendError::Failed { cause: tapered_not_modelled(thread) });
    }
    let label = [Value::Str(label.to_owned())];
    reader.act(Act::Put, t, "SubType", &label, "HoleData.SubType (put)")?;
    let size = [Value::Str(thread.size.clone())];
    reader.act(Act::Put, t, SIZE_MEMBER, &size, "HoleData.ThreadDataByDescription (put again)")?;
    read.pipe = Some(read_pipe(reader, data)?);
    Ok(())
}

/// Why a modelled thread on a tapered pipe size is refused, without a full stop: the caller
/// adds what became of the hole data.
fn tapered_not_modelled(thread: &Thread) -> String {
    format!(
        "Solid Edge does not model a tapered pipe thread, and the size \"{}\" of the standard \
         \"{}\" is one (Solid Edge reports such a thread as modelled, but the solid is the same \
         as with a cosmetic thread); leave `physical_thread` out for this size",
        safe_text(&thread.size, MAX_THREAD_TEXT),
        safe_text(&thread.standard, MAX_THREAD_TEXT)
    )
}

/// The number the hole data `data` reads for `member`; `None` when it was not answered.
fn number<A: Automation>(
    reader: &mut Reader<'_, A>,
    data: Handle,
    member: &str,
) -> Result<Option<f64>, BackendError> {
    reader.float(data.into(), member, &format!("HoleData.{member}"))
}

/// The table data of the pipe size on the hole data `data`, as it reads now.
fn read_pipe<A: Automation>(
    reader: &mut Reader<'_, A>,
    data: Handle,
) -> Result<PipeRead, BackendError> {
    let t = Target::from(data);
    let what = "HoleData.InternalThreadDescription";
    let description = reader.string(t, "InternalThreadDescription", what)?;
    let external_diameter = number(reader, data, "ThreadExternalDiameter")?;
    let outside_length = number(reader, data, "OutsideEffectiveThreadLength")?;
    let inside_length = number(reader, data, "InsideEffectiveThreadLength")?;
    let height = number(reader, data, "ThreadHeight")?;
    let location = reader.integer(t, "ThreadLocation", "HoleData.ThreadLocation")?;
    let offset = number(reader, data, "ThreadOffset")?;
    let taper_angle_rad = number(reader, data, "ThreadTaperAngle")?;
    Ok(PipeRead {
        description,
        external_diameter,
        outside_length,
        inside_length,
        height,
        location,
        offset,
        taper_angle_rad,
    })
}
