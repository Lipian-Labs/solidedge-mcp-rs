// SPDX-License-Identifier: MIT OR Apache-2.0
//! The check that a SAFEARRAY holds the kind of element its variant type says.
//!
//! A variant's type word and its array are two separate things: a server can leave the type
//! word alone and hand back an array of another element type (most easily through a
//! by-reference argument, whose array the server replaces). The element size alone does not
//! tell a number from a pointer of the same width, and reading a number as a `BSTR` or an
//! interface pointer is memory-unsafe. So before an array is read, the kind the array itself
//! reports must agree with the kind the type word claims.

use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::SafeArrayGetVartype;
use windows::Win32::System::Variant::{VARENUM, VT_BSTR, VT_DISPATCH, VT_UNKNOWN, VT_VARIANT};

/// What an array element is, as far as reading it safely goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ElementKind {
    /// Plain bytes of a fixed size (numbers, booleans, dates): the size check covers these.
    Plain,
    /// A `BSTR` pointer.
    Text,
    /// An interface pointer (`IDispatch` or `IUnknown`).
    Interface,
    /// A whole `VARIANT`.
    Variant,
}

fn kind_of(element: VARENUM) -> ElementKind {
    if element == VT_BSTR {
        ElementKind::Text
    } else if element == VT_DISPATCH || element == VT_UNKNOWN {
        ElementKind::Interface
    } else if element == VT_VARIANT {
        ElementKind::Variant
    } else {
        ElementKind::Plain
    }
}

/// Whether the array at `psa` may be read as elements of type `claimed`.
///
/// True when the array reports an element type of the same kind. An array that reports no
/// element type is accepted only for plain elements, which the caller's size check covers; an
/// array of pointers always reports its type.
///
/// # Safety
///
/// `psa` must point to a valid SAFEARRAY for the duration of the call.
pub(crate) unsafe fn agrees(psa: *const SAFEARRAY, claimed: VARENUM) -> bool {
    // SAFETY: the caller guarantees `psa` is a valid SAFEARRAY.
    match unsafe { SafeArrayGetVartype(psa) } {
        Ok(actual) => kind_of(actual) == kind_of(claimed),
        Err(_) => kind_of(claimed) == ElementKind::Plain,
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayDestroy};
    use windows::Win32::System::Variant::{VT_I4, VT_R8};

    use super::*;

    /// (the type the array is made with, the type claimed, whether reading is allowed)
    const CASES: [(VARENUM, VARENUM, bool); 8] = [
        (VT_R8, VT_R8, true),
        (VT_R8, VT_BSTR, false),
        (VT_R8, VT_DISPATCH, false),
        (VT_BSTR, VT_R8, false),
        (VT_BSTR, VT_BSTR, true),
        (VT_DISPATCH, VT_UNKNOWN, true),
        (VT_VARIANT, VT_DISPATCH, false),
        (VT_I4, VT_VARIANT, false),
    ];

    #[test]
    fn an_array_is_read_only_as_the_kind_it_reports() {
        for (made, claimed, allowed) in CASES {
            // SAFETY: a new one-element array, checked for null and destroyed below.
            let psa = unsafe { SafeArrayCreateVector(made, 0, 1) };
            assert!(!psa.is_null());
            // SAFETY: `psa` is the valid array made above.
            let answer = unsafe { agrees(psa, claimed) };
            // SAFETY: the array is not used after this.
            unsafe { SafeArrayDestroy(psa) }.unwrap();
            assert_eq!(answer, allowed, "made {made:?}, claimed {claimed:?}");
        }
    }
}
