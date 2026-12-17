// SPDX-License-Identifier: MIT OR Apache-2.0
//! The attach step: how the worker gets its root object.
//!
//! [`ActiveObject`] only attaches to a server that runs and never launches anything; it is what
//! Solid Edge is reached through, so Solid Edge itself is never started. [`CreatedObject`] is the
//! one exception, kept apart on purpose: it asks COM for a new object of an out-of-process
//! server (`CoCreateInstance` with `CLSCTX_LOCAL_SERVER`), which starts the server when it does
//! not run, or hands out the running one. It is meant for helper servers that run hidden and end
//! by themselves when the last reference goes (Design Manager), never for Solid Edge.

use std::fmt;

use windows::Win32::Foundation::{CO_E_CLASSSTRING, MK_E_UNAVAILABLE, REGDB_E_CLASSNOTREG};
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, CLSIDFromProgID, CoCreateInstance, IDispatch,
};
use windows::Win32::System::Ole::GetActiveObject;
use windows::core::{GUID, IUnknown, Interface, PCWSTR};

use super::error::AutomationError;

/// The ProgID of Solid Edge's application object.
pub const SOLID_EDGE_PROG_ID: &str = "SolidEdge.Application";

/// The longest ProgID Windows allows (39 characters, per the `ProgID` documentation).
pub const MAX_PROG_ID_LEN: usize = 39;

/// Produces the root object of a session. Runs on the worker thread, inside its single-threaded
/// apartment, and is called again after every disconnect, so the object never leaves that
/// thread.
///
/// [`ActiveObject`] attaches to a running server; [`CreatedObject`] creates an object of a helper
/// server (and may start it). Tests supply their own connectors to drive objects that ship with
/// Windows or test doubles. Closures of the right shape are connectors too.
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
        check_prog_id(prog_id)?;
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
        let clsid = class_id(prog_id).map_err(|source| {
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

/// Checks a ProgID: 1 to [`MAX_PROG_ID_LEN`] characters, ASCII letters, digits and dots, starting
/// with a letter.
fn check_prog_id(prog_id: &str) -> Result<(), AutomationError> {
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
    Ok(())
}

/// The class id registered for `prog_id`; only reads the registry.
fn class_id(prog_id: &str) -> windows::core::Result<GUID> {
    // A plain NUL-terminated buffer rather than `HSTRING`, whose allocation asserts (panics)
    // when out of memory.
    let name: Vec<u16> = prog_id.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `name` is a NUL-terminated wide string that outlives the call; it only reads the
    // registry.
    unsafe { CLSIDFromProgID(PCWSTR(name.as_ptr())) }
}

/// The ProgID of Design Manager's application object, the helper server that reads and changes
/// the links between Solid Edge files without opening them in Solid Edge.
pub const DESIGN_MANAGER_PROG_ID: &str = "DesignManager.Application";

/// Creates a new object of an out-of-process server with `CoCreateInstance` and
/// `CLSCTX_LOCAL_SERVER`. Unlike [`ActiveObject`] this STARTS the server when it does not run;
/// when it runs, COM usually hands out the running process, which may be one the user has open.
///
/// Use it only for helper servers that run without a window and end by themselves once every
/// reference is released, such as Design Manager ([`CreatedObject::design_manager`]); Solid Edge
/// is never reached through it. Whoever uses it must not quit the server or change its
/// visibility, since the process may be the user's: dropping the session that holds it releases
/// every reference, and the server ends on its own when nobody else uses it.
#[derive(Clone, PartialEq, Eq)]
pub struct CreatedObject {
    prog_id: String,
}

impl fmt::Debug for CreatedObject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("CreatedObject").field(&self.prog_id).finish()
    }
}

impl CreatedObject {
    /// A connector for `prog_id`, checked as [`ActiveObject::new`] checks it.
    ///
    /// # Errors
    ///
    /// [`AutomationError::InvalidName`] when the ProgID breaks the rules.
    pub fn new(prog_id: &str) -> Result<Self, AutomationError> {
        check_prog_id(prog_id)?;
        Ok(Self { prog_id: prog_id.to_owned() })
    }

    /// The connector for [`DESIGN_MANAGER_PROG_ID`].
    #[must_use]
    pub fn design_manager() -> Self {
        Self { prog_id: DESIGN_MANAGER_PROG_ID.to_owned() }
    }

    /// The ProgID.
    #[must_use]
    pub fn prog_id(&self) -> &str {
        &self.prog_id
    }
}

impl Connector for CreatedObject {
    fn connect(&mut self) -> Result<IDispatch, AutomationError> {
        let prog_id = &self.prog_id;
        let clsid = class_id(prog_id).map_err(|source| {
            if source.code() == CO_E_CLASSSTRING || source.code() == REGDB_E_CLASSNOTREG {
                AutomationError::UnknownProgId { prog_id: prog_id.clone(), source }
            } else {
                AutomationError::CreateFailed { prog_id: prog_id.clone(), source }
            }
        })?;
        // SAFETY: `clsid` is a live local that outlives the call, there is no outer object, and
        // on success the returned interface is AddRef'd and owned by the result. With
        // `CLSCTX_LOCAL_SERVER` the object lives in the server's own process; COM may start it.
        let created: windows::core::Result<IDispatch> =
            unsafe { CoCreateInstance(&raw const clsid, None, CLSCTX_LOCAL_SERVER) };
        created.map_err(|source| {
            if source.code() == REGDB_E_CLASSNOTREG {
                AutomationError::UnknownProgId { prog_id: prog_id.clone(), source }
            } else {
                AutomationError::CreateFailed { prog_id: prog_id.clone(), source }
            }
        })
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

    #[test]
    fn created_objects_check_their_prog_id() {
        assert_eq!(CreatedObject::design_manager().prog_id(), DESIGN_MANAGER_PROG_ID);
        assert!(CreatedObject::new(DESIGN_MANAGER_PROG_ID).is_ok());
        for bad in ["", "1abc", "a b", &"a".repeat(40)] {
            assert!(
                matches!(CreatedObject::new(bad), Err(AutomationError::InvalidName { .. })),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn an_unknown_prog_id_is_not_created() {
        use crate::automation::{Session, SessionOptions};
        let connector = CreatedObject::new("SeComTest.NoSuchServer.1").unwrap();
        let session = Session::start(connector, SessionOptions::default()).unwrap();
        let err = session.attach().unwrap_err();
        assert!(matches!(err, AutomationError::UnknownProgId { .. }), "{err:?}");
        assert!(err.hresult().is_some());
    }
}
