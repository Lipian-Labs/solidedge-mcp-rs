// SPDX-License-Identifier: MIT OR Apache-2.0
//! `Application.DisplayAlerts` for the alerts guard (`crate::alerts`), and the check that turns
//! it on after each attach.
//!
//! Reading never attaches: with no session yet, or a session whose worker holds no root object
//! (never attached, or the connection was lost), the answer is `None`. It never waits for the
//! `calls` lock either: while another call runs it answers busy at once, so the checks around a
//! tool that does not need Solid Edge (`se_sdk_install`, say) never wait for a stuck call.
//! Writing goes through the session like any call, takes the `calls` lock (waiting for a call
//! that is still running rather than slipping in beside it) and may attach.
//!
//! The attach check: after every call made through `ComBackend::run` or `run_model`, the
//! session's connection epoch (it changes on every attach) is compared with the one last
//! checked. On a new epoch, so when the server attached or attached again after Solid Edge
//! restarted, `DisplayAlerts` is read and turned on when it is off. A failure is a warning on
//! stderr and the next call tries again. A write marks its epoch as checked, so the check never
//! undoes alerts the guard turned off for a call.

use std::sync::{PoisonError, TryLockError};

use se_com::automation::{AutomationError, Session, Target, Value};

use super::{ComBackend, degrades, fatal};
use crate::backend::BackendError;

/// The member.
const MEMBER: &str = "DisplayAlerts";
/// The member as errors name it.
const WHAT: &str = "Application.DisplayAlerts";

/// The connection epoch whose alerts were last checked.
#[derive(Debug, Default)]
pub(super) struct AttachCheck {
    epoch: Option<u32>,
}

impl AttachCheck {
    /// After a call: on a new connection epoch, turn alerts on when they are off.
    pub(super) fn after_call(&mut self, session: &Session) {
        let Some(epoch) = connected_epoch(session) else {
            return;
        };
        if self.epoch == Some(epoch) {
            return;
        }
        match ensure_on(session) {
            Ok(()) => self.epoch = Some(epoch),
            Err(error) => crate::alerts::warn(&format!(
                "DisplayAlerts could not be checked after attaching to Solid Edge ({error}); \
                 the next call tries again."
            )),
        }
    }

    /// Count the current connection as checked.
    fn mark(&mut self, session: &Session) {
        if let Some(epoch) = connected_epoch(session) {
            self.epoch = Some(epoch);
        }
    }
}

/// The session's connection epoch, `None` when it is not attached or cannot say.
fn connected_epoch(session: &Session) -> Option<u32> {
    session.status().ok().filter(|status| status.connected).map(|status| status.epoch)
}

/// Turn alerts on when a read shows them off.
fn ensure_on(session: &Session) -> Result<(), BackendError> {
    if !read_flag(session)? {
        put_flag(session, true)?;
    }
    Ok(())
}

/// Read `DisplayAlerts` on the root (attached already).
fn read_flag(session: &Session) -> Result<bool, BackendError> {
    match session.get(Target::Root, MEMBER, &[]) {
        Ok(Value::Bool(on)) => Ok(on),
        Ok(Value::Int(0)) => Ok(false),
        Ok(Value::Int(-1 | 1)) => Ok(true),
        Ok(_) => Err(BackendError::Unsupported { what: format!("{WHAT} as true or false") }),
        Err(error) => Err(member_error(error)),
    }
}

/// Set `DisplayAlerts` on the root (attaching first when needed).
fn put_flag(session: &Session, on: bool) -> Result<(), BackendError> {
    session.put(Target::Root, MEMBER, &[], Value::Bool(on)).map_err(member_error)
}

/// An error of the member: one about the connection as such, any other as a failure of it.
fn member_error(error: AutomationError) -> BackendError {
    if degrades(&error) {
        BackendError::Failed { cause: format!("{WHAT} failed: {error}") }
    } else {
        fatal(error, WHAT)
    }
}

impl ComBackend {
    /// [`crate::backend::Backend::alerts`]: never attaches.
    pub(super) fn read_alerts(&self) -> Result<Option<bool>, BackendError> {
        let _calls = match self.calls.try_lock() {
            Ok(calls) => calls,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => {
                return Err(BackendError::Busy {
                    detail: "another call to it from this server is still running".to_owned(),
                });
            }
        };
        let Some(session) = self.existing_session() else {
            return Ok(None);
        };
        let status = session.status().map_err(|e| fatal(e, "the session status"))?;
        if !status.connected {
            return Ok(None);
        }
        read_flag(&session).map(Some)
    }

    /// [`crate::backend::Backend::set_alerts`]: may attach; marks the connection as checked.
    pub(super) fn write_alerts(&self, on: bool) -> Result<(), BackendError> {
        let mut calls = self.calls.lock().unwrap_or_else(PoisonError::into_inner);
        let session = self.session()?;
        put_flag(&session, on)?;
        calls.attach.mark(&session);
        Ok(())
    }
}
