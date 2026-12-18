// SPDX-License-Identifier: MIT OR Apache-2.0
//! An object's type identity: the name of its type **and** of the type library that holds it,
//! both from its type information.
//!
//! A type name alone can be ambiguous: several libraries of one server may each define a type
//! of the same name (Solid Edge's API has `Application` in four libraries). The library name
//! tells them apart. It comes from `IDispatch::GetTypeInfo(0)`, then
//! `ITypeInfo::GetContainingTypeLib`, then `ITypeLib::GetDocumentation(MEMBERID_NIL)`.
//! [`Session::type_identity`] follows the rules of [`Session::type_name`] exactly: the same
//! length cap ([`MAX_INFO_UNITS`](super::MAX_INFO_UNITS) UTF-16 units per name), the same
//! error mapping, and the same gone-candidate rule (`gone.rs`) on a handle.

use windows::Win32::System::Com::{IDispatch, ITypeInfo, ITypeLib};
use windows::core::BSTR;

use super::error::AutomationError;
use super::gone::{Asked, confirm_gone, handle_of};
use super::invoke::{self, MEMBERID_NIL, info_absent, info_text, type_info_error};
use super::worker::{Session, Target};

/// The name of an object's type and of the type library that holds it, as its type information
/// reports them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TypeIdentity {
    /// The type's name, for example `PartDocument`.
    pub name: String,
    /// The name of the type library that holds the type, for example `SolidEdgePart`.
    pub library: String,
}

/// The type library that holds the type `info` describes; `None` when it names none.
fn containing_library(info: &ITypeInfo) -> Result<Option<ITypeLib>, AutomationError> {
    let mut lib: Option<ITypeLib> = None;
    let mut index = 0u32;
    // SAFETY: both out pointers point at live locals; the library comes back as an owned
    // interface in `lib`, released when it drops.
    match unsafe { info.GetContainingTypeLib(&raw mut lib, &raw mut index) } {
        Ok(()) => Ok(lib),
        Err(e) if info_absent(&e) => Ok(None),
        Err(e) => Err(type_info_error(e)),
    }
}

/// The name of type library `lib` (`GetDocumentation(MEMBERID_NIL)`); `None` when empty.
fn library_name(lib: &ITypeLib) -> Result<Option<String>, AutomationError> {
    let mut name = BSTR::new();
    let mut context = 0u32;
    // SAFETY: `name` and `context` are live locals the call fills (the BSTR is then owned by
    // `name`); the documentation string and help file are not asked for.
    unsafe {
        lib.GetDocumentation(MEMBERID_NIL, Some(&raw mut name), None, &raw mut context, None)
    }
    .map_err(type_info_error)?;
    info_text(&name, "a type library name, in UTF-16 units")
}

/// The object's type identity from its type information; `None` when it offers none, or no
/// type or library name.
pub(crate) fn type_identity(disp: &IDispatch) -> Result<Option<TypeIdentity>, AutomationError> {
    let Some(info) = invoke::type_info(disp)? else {
        return Ok(None);
    };
    let Some(name) = invoke::info_name(&info)? else {
        return Ok(None);
    };
    let Some(lib) = containing_library(&info)? else {
        return Ok(None);
    };
    Ok(library_name(&lib)?.map(|library| TypeIdentity { name, library }))
}

impl Session {
    /// The type name and library name `target` reports through its type information
    /// (`IDispatch::GetTypeInfo`, then the type library that contains it), or `None` when it
    /// offers none.
    ///
    /// # Errors
    ///
    /// As [`Session::type_name`]: [`AutomationError::StaleHandle`],
    /// [`AutomationError::Disconnected`], [`AutomationError::ObjectGone`] on a handle whose object
    /// went away, the worker errors, [`AutomationError::TooLarge`] for a name past the cap, or
    /// [`AutomationError::Com`] when the type information fails.
    pub fn type_identity(&self, target: Target) -> Result<Option<TypeIdentity>, AutomationError> {
        self.submit("type_identity", move |worker, _| {
            let disp = worker.target(target)?;
            let identity = type_identity(&disp);
            // The same candidate rule as a member call and `type_name`.
            let asked = Asked { object: &disp, target };
            let identity = confirm_gone(asked, invoke::TYPE_INFORMATION, identity);
            drop(disp);
            worker.watch(target, handle_of(target), identity)
        })
    }
}
