// SPDX-License-Identifier: MIT OR Apache-2.0
//! Asking an object whether it is gone, but only while somebody waits for the answer.
//!
//! After an error that may mean "the object is gone", the worker probes the object that was
//! called and then the root ([`invoke::probe`]; `worker.rs` has the rules). A probe is a real call
//! into the server, and a call that was accepted cannot be stopped. So once the caller of the
//! running request has timed out, no probe is made ([`probe_awaited`]): the answer would reach
//! nobody, and a server that takes the probe and never returns would keep the worker busy for
//! nothing (issue #61). The caller's state comes from the message filter's call scope
//! ([`filter::caller_gone`]), which the worker sets for every request and the caller marks when
//! it gives up.

use windows::Win32::System::Com::IDispatch;

use super::error::AutomationError;
use super::filter;
use super::invoke::{self, Liveness};
use super::value::Handle;
use super::worker::Target;

/// The handle a request addresses, `None` for the root.
pub(crate) fn handle_of(target: Target) -> Option<Handle> {
    match target {
        Target::Root => None,
        Target::Object(handle) => Some(handle),
    }
}

/// The object a request was made on, and what it addresses, for [`confirm_gone`].
#[derive(Clone, Copy)]
pub(crate) struct Asked<'a> {
    /// The object the request was made on.
    pub(crate) object: &'a IDispatch,
    /// What the request addresses.
    pub(crate) target: Target,
}

/// Probes `object` ([`invoke::probe`]) when the caller of the running request still waits;
/// `None`, without any call, when it has timed out. `None` means the liveness is unknown, not
/// that the object is gone.
pub(crate) fn probe_awaited(object: &IDispatch) -> Option<Liveness> {
    if filter::caller_gone() {
        return None;
    }
    Some(invoke::probe(object))
}

/// Confirms a gone candidate ([`invoke::gone_candidate`]): probes the object the request was made
/// on once. Only [`Liveness::Gone`] turns the error into a [`AutomationError::Disconnected`]
/// naming `member`, for the worker's `watch` to decide on (on a handle, the root probe next). Any
/// other answer, busy or failed included, keeps the original error, so a live object loses
/// nothing: no handle is released and the session stays.
pub(crate) fn confirm_gone<T>(
    asked: Asked<'_>,
    member: &str,
    result: Result<T, AutomationError>,
) -> Result<T, AutomationError> {
    let error = match result {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };
    let on_handle = handle_of(asked.target).is_some();
    let hresult = match invoke::gone_candidate(&error, on_handle) {
        Some(hresult) => hresult,
        None => return Err(error),
    };
    match probe_awaited(asked.object) {
        Some(Liveness::Gone) => {
            Err(AutomationError::Disconnected { member: member.to_owned(), hresult })
        }
        // No probe (the caller timed out) leaves the liveness unknown, as a busy or failed probe
        // does, and gets the same outcome: the original error, with nothing released. A handle
        // that is in fact dead is found by the next call on it, whose caller waits.
        None | Some(Liveness::Alive | Liveness::Busy | Liveness::Failed) => Err(error),
    }
}
