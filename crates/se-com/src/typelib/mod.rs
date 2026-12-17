// SPDX-License-Identifier: MIT OR Apache-2.0
//! Reads the Solid Edge automation API from the type libraries every installation carries.
//!
//! Every Solid Edge installation has its type libraries in the `Program` folder: `*.tlb` files,
//! plus a few libraries embedded as resources in DLLs. They describe the same interfaces,
//! dispinterfaces, coclasses, enums, aliases, records and modules as the SDK's IDL files, so they
//! are the primary source of API signatures and need nothing but an installation.
//! [`read_type_library`] fills the same [`se_index::idl`] model the IDL parser produces, in the same
//! logical, late-bound shape (see [`se_index::idl::Member`]): a dual interface is listed once, as
//! its vtable side, with `HRESULT`/`retval` rewritten to the logical return type, `[lcid]`
//! parameters dropped, and the restricted `IUnknown`/`IDispatch` plumbing left out. The library's
//! `imports` lists the files of the libraries its types refer to, best effort.
//!
//! # Finding the libraries
//!
//! - [`find_install_dir`] finds the `Program` folder: `SE_MCP_INSTALL` (the installation root or
//!   its `Program` folder), else the registry entry of the `SolidEdge.Application` automation
//!   server (ProgID, CLSID, `LocalServer32`), which does not depend on the version.
//!   [`find_install_root`] gives the folder above it, where an optional SDK copy lives.
//! - [`find_type_libraries`] lists the `*.tlb` files of a folder.
//! - [`find_registered_type_libraries`] finds the libraries Windows has registered (under
//!   `HKEY_CLASSES_ROOT\TypeLib`) whose file lies in the folder, which is how libraries embedded in
//!   DLLs are found without a list of file names. Walking the import graph of the `*.tlb` files was
//!   considered and rejected: a stand-alone embedded library is imported by nothing.
//! - [`discover_type_libraries`] combines both and adds files the caller names.
//!
//! # Threading
//!
//! Reading needs COM on the calling thread. [`read_type_library`] initialises it for the duration
//! of the call (single-threaded apartment) and undoes it afterwards; on a thread that already has
//! an apartment of either kind it simply uses it. It can therefore be called from any thread, and
//! from several threads at once; nothing is shared between calls. Loading uses `REGKIND_NONE`, so
//! nothing is ever registered.
//!
//! This module exists on Windows only.

mod convert;
mod error;

// COM and registry calls need `unsafe`; these modules opt in, each block with a `// SAFETY:` note.
#[allow(unsafe_code)]
pub(crate) mod com;
#[allow(unsafe_code)]
mod install;
#[allow(unsafe_code)]
mod reader;

use std::path::{Path, PathBuf};

pub use convert::{
    MAX_INTERFACES_PER_COCLASS, MAX_LIBRARY_STRING_BYTES, MAX_MEMBERS_PER_TYPE,
    MAX_PARAMS_PER_MEMBER, MAX_STRING_UNITS, MAX_TYPES_PER_LIBRARY,
};
pub use error::TypeLibError;
use se_index::idl::Library;

/// The environment variable [`find_install_dir`] reads first: the installation root or its
/// `Program` folder.
pub const INSTALL_ENV: &str = install::INSTALL_ENV;

/// Loads one type library (a `.tlb` file, or a `.dll`, `.exe`, `.ocx` or `.olb` with an embedded
/// one; `file.dll\2` names the second library in a file) and converts every type in it to the
/// [`se_index::idl`] model.
///
/// Types come in library order. COM is initialised for the call (see the module docs).
///
/// # Errors
///
/// [`TypeLibError::ComInit`] when COM cannot be initialised, [`TypeLibError::Load`] when the file
/// is missing or holds no type library, [`TypeLibError::Read`] when a description cannot be read
/// (for example a referenced library that is not registered), and [`TypeLibError::Malformed`] when
/// a description breaks the format's rules, and [`TypeLibError::TooLarge`] when a count or string
/// is over one of the caps (`MAX_*` in this module), which are checked before anything is copied.
pub fn read_type_library(path: &Path) -> Result<Library, TypeLibError> {
    reader::read(path)
}

/// Lists the `*.tlb` files directly in `dir`, sorted by path without regard to case.
///
/// # Errors
///
/// [`TypeLibError::Io`] when the folder cannot be listed.
pub fn find_type_libraries(dir: &Path) -> Result<Vec<PathBuf>, TypeLibError> {
    install::find_type_libraries(dir)
}

/// Lists the type libraries registered on this machine whose file lies in `dir` or below it,
/// sorted. This finds the libraries embedded in DLLs and executables, which have no file of their
/// own. Paths are given in long form; a registered `file\N` resource index is kept.
///
/// The registry is only read. A registry that cannot be read yields an empty list.
#[must_use]
pub fn find_registered_type_libraries(dir: &Path) -> Vec<PathBuf> {
    install::find_registered_type_libraries(dir)
}

/// The type libraries to read for the installation folder `dir`: [`find_type_libraries`], then
/// [`find_registered_type_libraries`], then `extra` (files the caller knows about, anywhere),
/// without duplicates, sorted.
///
/// # Errors
///
/// [`TypeLibError::Io`] when `dir` cannot be listed.
pub fn discover_type_libraries(
    dir: &Path,
    extra: &[PathBuf],
) -> Result<Vec<PathBuf>, TypeLibError> {
    install::discover_type_libraries(dir, extra)
}

/// Finds the `Program` folder of the Solid Edge installation.
///
/// When [`INSTALL_ENV`] is set (and not empty) it decides alone: its `Program` subfolder if it has
/// one, else the folder itself, else `None`; an explicit choice never falls back to another
/// installation. Otherwise the registry is asked for the automation server of
/// `SolidEdge.Application` (the ProgID's `CurVer`, its `CLSID`, then that class's
/// `LocalServer32` command), and the folder of that executable is returned. The path is returned
/// in its long form.
#[must_use]
pub fn find_install_dir() -> Option<PathBuf> {
    install::find_install_dir()
}

/// Finds the root folder of the Solid Edge installation: the folder that holds `Program` (and,
/// by convention, an optional `SDK` folder). See [`find_install_dir`].
#[must_use]
pub fn find_install_root() -> Option<PathBuf> {
    find_install_dir().and_then(|program| program.parent().map(Path::to_path_buf))
}
