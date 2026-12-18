// SPDX-License-Identifier: MIT OR Apache-2.0
//! A sketch that fails removes what it added (issue 60). `se_sketch` adds one profile set
//! (`ProfileSets.Add`) and everything else of the sketch lives in it, so the profile set is the
//! outermost object the call created and the one deleted (`ProfileSet.Delete()`, a method
//! without arguments). The clean-up is best effort: its own failure is told next to the
//! original error, never instead of it. After a lost connection nothing is sent.

use se_com::automation::Handle;

use super::added::noted;
use crate::backend::BackendError;
use crate::backend::com::{Act, Automation, Reader};
use crate::backend::modeling::Leftover;

/// Delete the profile set `set` an unfinished sketch added, and say what became of it.
pub(super) fn remove_set<A: Automation>(reader: &mut Reader<'_, A>, set: Handle) -> Leftover {
    match reader.act(Act::Call, set.into(), "Delete", &[], "ProfileSet.Delete") {
        Ok(_) => Leftover::Removed,
        Err(e) => Leftover::Kept(reason(&e)),
    }
}

/// `error` of a step after `set` was added, with what became of the set once deleted. A lost
/// connection passes unchanged and nothing is sent.
pub(super) fn abandon<A: Automation>(
    reader: &mut Reader<'_, A>,
    set: Handle,
    error: BackendError,
) -> BackendError {
    if matches!(error, BackendError::Disconnected { .. }) {
        return error;
    }
    let leftover = remove_set(reader, set);
    noted(error, &leftover.clause())
}

/// Why a delete failed, as a short clause without a full stop.
fn reason(error: &BackendError) -> String {
    match error {
        BackendError::Failed { cause } => cause.clone(),
        other => other.to_string().trim_end_matches('.').to_owned(),
    }
}
