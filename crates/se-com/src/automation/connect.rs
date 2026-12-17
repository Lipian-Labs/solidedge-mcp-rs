// SPDX-License-Identifier: MIT OR Apache-2.0
//! The attach step: how the worker gets its root object. Never launches anything.

use std::fmt;

use windows::Win32::Foundation::{CO_E_CLASSSTRING, MK_E_UNAVAILABLE, REGDB_E_CLASSNOTREG};
use windows::Win32::System::Com::{CLSIDFromProgID, IDispatch};
use windows::Win32::System::Ole::GetActiveObject;
use windows::core::{IUnknown, Interface, PCWSTR};

use super::error::AutomationError;

/// The ProgID of Solid Edge's application object.
pub const SOLID_EDGE_PROG_ID: &str = "SolidEdge.Application";

/// The longest ProgID Windows allows (39 characters, per the `ProgID` documentation).
pub const MAX_PROG_ID_LEN: usize = 39;

/// Produces the root object of a session. Runs on the worker thread, inside its single-threaded
/// apartment, and is called again after every disconnect, so the object never leaves that
/// thread.
///
/// [`ActiveObject`] attaches to a running server and is the only connector the crate offers; tests
/// supply their own to drive objects that ship with Windows or test doubles. Closures of the right
/// shape are connectors too.
pub trait Connector: Send + 'static {
    /// Returns the root object, or why there is none.
    ///
    /// # Errors
    ///
    /// Whatever stops the attach, typically [`AutomationError::NotRunning`].
    fn connect(&mut self) -> Result<IDispatch, AutomationError>;
}

impl<F> Connector for F
where
    F: FnMut() -> Result<IDispatch, AutomationError> + Send + 'static,
{
    fn connect(&mut self) -> Result<IDispatch, AutomationError> {
        self()
    }
}

/// Attaches to the running object of a ProgID with `GetActiveObject`, the object the server put in
/// the running object table. It never creates or launches anything.
#[derive(Clone, PartialEq, Eq)]
pub struct ActiveObject {
    prog_id: String,
}

impl fmt::Debug for ActiveObject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ActiveObject").field(&self.prog_id).finish()
    }
}

impl ActiveObject {
    /// A connector for `prog_id`, checked first: 1 to [`MAX_PROG_ID_LEN`] characters, ASCII
    /// letters, digits and dots, starting with a letter.
    ///
    /// # Errors
    ///
    /// [`AutomationError::InvalidName`] when the ProgID breaks those rules.
    pub fn new(prog_id: &str) -> Result<Self, AutomationError> {
        let refuse = |reason| {
            Err(AutomationError::InvalidName {
                name: prog_id.chars().take(MAX_PROG_ID_LEN.saturating_add(1)).collect(),
                reason,
            })
        };
        let Some(first) = prog_id.chars().next() else {
            return refuse("empty ProgID");
        };
        if prog_id.len() > MAX_PROG_ID_LEN {
            return refuse("a ProgID has at most 39 characters");
        }
        if !first.is_ascii_alphabetic() {
            return refuse("a ProgID starts with an ASCII letter");
        }
        if !prog_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '.') {
            return refuse("a ProgID holds only ASCII letters, digits and dots");
        }
        Ok(Self { prog_id: prog_id.to_owned() })
    }

    /// The connector for [`SOLID_EDGE_PROG_ID`].
    #[must_use]
    pub fn solid_edge() -> Self {
        Self { prog_id: SOLID_EDGE_PROG_ID.to_owned() }
    }

    /// The ProgID.
    #[must_use]
    pub fn prog_id(&self) -> &str {
        &self.prog_id
    }
}

impl Connector for ActiveObject {
    fn connect(&mut self) -> Result<IDispatch, AutomationError> {
        let prog_id = &self.prog_id;
        // A plain NUL-terminated buffer rather than `HSTRING`, whose allocation asserts (panics)
        // when out of memory.
        let name: Vec<u16> = prog_id.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `name` is a NUL-terminated wide string that outlives the call; it only reads
        // the registry.
        let clsid = unsafe { CLSIDFromProgID(PCWSTR(name.as_ptr())) }.map_err(|source| {
            if source.code() == CO_E_CLASSSTRING || source.code() == REGDB_E_CLASSNOTREG {
                AutomationError::UnknownProgId { prog_id: prog_id.clone(), source }
            } else {
                AutomationError::AttachFailed { prog_id: prog_id.clone(), source }
            }
        })?;
        let mut unknown: Option<IUnknown> = None;
        // SAFETY: `clsid` and `unknown` are live locals; on success the call stores an AddRef'd
        // interface in `unknown`, which then owns it. `GetActiveObject` only looks the class up in
        // the running object table and never starts a server.
        unsafe { GetActiveObject(&raw const clsid, None, &raw mut unknown) }.map_err(|source| {
            if source.code() == MK_E_UNAVAILABLE {
                AutomationError::NotRunning { prog_id: prog_id.clone() }
            } else {
                AutomationError::AttachFailed { prog_id: prog_id.clone(), source }
            }
        })?;
        let unknown =
            unknown.ok_or_else(|| AutomationError::NotRunning { prog_id: prog_id.clone() })?;
        unknown
            .cast::<IDispatch>()
            .map_err(|source| AutomationError::AttachFailed { prog_id: prog_id.clone(), source })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prog_ids_are_checked() {
        assert!(ActiveObject::new("SolidEdge.Application").is_ok());
        assert!(ActiveObject::new("Scripting.Dictionary.1").is_ok());
        for bad in ["", ".x", "a b", "a\\b", "a{b}", &"a".repeat(40)] {
            assert!(
                matches!(ActiveObject::new(bad), Err(AutomationError::InvalidName { .. })),
                "{bad:?}"
            );
        }
        assert_eq!(ActiveObject::solid_edge().prog_id(), SOLID_EDGE_PROG_ID);
    }
}
