// SPDX-License-Identifier: MIT OR Apache-2.0
//! RAII guards for COM: the apartment of the calling thread and the descriptions a type library
//! hands out that must be given back with a matching `Release*` call.

use std::marker::PhantomData;
use std::ops::Deref;
use std::ptr::NonNull;

use windows::Win32::Foundation::{E_POINTER, RPC_E_CHANGED_MODE};
use windows::Win32::System::Com::{
    COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize, FUNCDESC, ITypeInfo, ITypeLib,
    TLIBATTR, TYPEATTR, VARDESC,
};

/// COM initialised on the current thread for as long as the guard lives.
///
/// [`ComApartment::enter`] asks for a single-threaded apartment. When the thread already has one
/// (`S_FALSE`) the call is counted and undone on drop, as COM requires; when the thread is already
/// in the multithreaded apartment (`RPC_E_CHANGED_MODE`) that apartment is used as it is and
/// nothing is undone. The guard is neither `Send` nor `Sync`: `CoUninitialize` must run on the
/// thread that initialised.
pub(crate) struct ComApartment {
    uninitialize: bool,
    _not_send: PhantomData<*const ()>,
}

impl ComApartment {
    /// Initialises COM on the calling thread, or joins the apartment it already has.
    pub(crate) fn enter() -> windows::core::Result<Self> {
        // SAFETY: `CoInitializeEx` takes only the reserved null pointer and a flag; any thread may
        // call it, and a successful call is balanced by `CoUninitialize` in `Drop` on this thread.
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr == RPC_E_CHANGED_MODE {
            return Ok(Self { uninitialize: false, _not_send: PhantomData });
        }
        hr.ok()?;
        Ok(Self { uninitialize: true, _not_send: PhantomData })
    }
}

impl Drop for ComApartment {
    fn drop(&mut self) {
        if self.uninitialize {
            // SAFETY: balances the successful `CoInitializeEx` of `enter` on the same thread (the
            // guard is not `Send`). Every COM object the reader created is dropped before the guard,
            // as it is declared first in the functions that hold it.
            unsafe { CoUninitialize() };
        }
    }
}

/// Defines a guard for a structure a COM interface hands out by pointer and must take back.
macro_rules! release_guard {
    ($(#[$doc:meta])* $guard:ident, $owner:ty, $target:ty, $release:ident) => {
        $(#[$doc])*
        pub(crate) struct $guard<'a> {
            owner: &'a $owner,
            ptr: NonNull<$target>,
        }

        impl<'a> $guard<'a> {
            /// Takes ownership of `raw`, which `owner` returned; a null pointer is `E_POINTER`.
            pub(crate) fn new(owner: &'a $owner, raw: *mut $target) -> windows::core::Result<Self> {
                let ptr = NonNull::new(raw).ok_or_else(|| windows::core::Error::from(E_POINTER))?;
                Ok(Self { owner, ptr })
            }
        }

        impl Deref for $guard<'_> {
            type Target = $target;

            fn deref(&self) -> &$target {
                // SAFETY: the pointer is non-null and stays valid until the matching release call
                // in `Drop`; only shared references bounded by `&self` are handed out.
                unsafe { self.ptr.as_ref() }
            }
        }

        impl Drop for $guard<'_> {
            fn drop(&mut self) {
                // SAFETY: the pointer came from the same interface and is released exactly once,
                // here; no reference to it outlives `self`.
                unsafe { self.owner.$release(self.ptr.as_ptr()) };
            }
        }
    };
}

release_guard!(
    /// A `TYPEATTR` from `ITypeInfo::GetTypeAttr`, released with `ReleaseTypeAttr`.
    TypeAttr,
    ITypeInfo,
    TYPEATTR,
    ReleaseTypeAttr
);
release_guard!(
    /// A `FUNCDESC` from `ITypeInfo::GetFuncDesc`, released with `ReleaseFuncDesc`.
    FuncDesc,
    ITypeInfo,
    FUNCDESC,
    ReleaseFuncDesc
);
release_guard!(
    /// A `VARDESC` from `ITypeInfo::GetVarDesc`, released with `ReleaseVarDesc`.
    VarDesc,
    ITypeInfo,
    VARDESC,
    ReleaseVarDesc
);
release_guard!(
    /// A `TLIBATTR` from `ITypeLib::GetLibAttr`, released with `ReleaseTLibAttr`.
    LibAttr,
    ITypeLib,
    TLIBATTR,
    ReleaseTLibAttr
);

impl<'a> TypeAttr<'a> {
    /// Reads the attributes of `info`.
    pub(crate) fn of(info: &'a ITypeInfo) -> windows::core::Result<Self> {
        // SAFETY: `info` is a live interface; the returned pointer is owned by the guard.
        let raw = unsafe { info.GetTypeAttr() }?;
        Self::new(info, raw)
    }
}

impl<'a> FuncDesc<'a> {
    /// Reads function `index` of `info`.
    pub(crate) fn of(info: &'a ITypeInfo, index: u32) -> windows::core::Result<Self> {
        // SAFETY: `info` is a live interface; an index out of range fails with an HRESULT.
        let raw = unsafe { info.GetFuncDesc(index) }?;
        Self::new(info, raw)
    }
}

impl<'a> VarDesc<'a> {
    /// Reads variable `index` of `info`.
    pub(crate) fn of(info: &'a ITypeInfo, index: u32) -> windows::core::Result<Self> {
        // SAFETY: `info` is a live interface; an index out of range fails with an HRESULT.
        let raw = unsafe { info.GetVarDesc(index) }?;
        Self::new(info, raw)
    }
}

impl<'a> LibAttr<'a> {
    /// Reads the attributes of `lib`.
    pub(crate) fn of(lib: &'a ITypeLib) -> windows::core::Result<Self> {
        // SAFETY: `lib` is a live interface; the returned pointer is owned by the guard.
        let raw = unsafe { lib.GetLibAttr() }?;
        Self::new(lib, raw)
    }
}
