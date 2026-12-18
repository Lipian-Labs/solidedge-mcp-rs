// SPDX-License-Identifier: MIT OR Apache-2.0
//! By-reference arguments (`VT_BYREF`), for methods with `out` and `in out` parameters.
//!
//! # Storage
//!
//! A server writes a by-reference argument through a pointer, so what is sent is a
//! `VT_BYREF | <type>` variant whose pointer names storage this code owns: one [`OwnedVariant`]
//! per argument (a [`Slot`]), boxed so its address cannot change, holding a value of the
//! element's own type: zero, an empty string, a null object, `VT_EMPTY` or an empty array, or
//! the caller's start value. The `VT_BYREF` variant points at the storage's payload, or for
//! `VT_VARIANT` at the whole storage variant. Every slot is built before any pointer is taken
//! and lives until the call has returned and the slots are read back, like a result
//! ([`variant::from_variant`]). Dropping a slot clears it (`VariantClear`), which frees whatever
//! is there then, the start value or what the server wrote (a string, an array, an object), on
//! every path, errors included. The `VT_BYREF` variants own nothing: `VariantClear` leaves the
//! data of a by-reference variant alone.
//!
//! # Types
//!
//! The type cannot be learnt from the call: a `double*` output sent as a plain `VT_R8` succeeds
//! and comes back unchanged, and a by-reference `VARIANT` where `double*` is declared is a type
//! mismatch (both measured on Solid Edge 2026). So the caller names the type ([`ByRefKind`]),
//! from the declared one.

use std::ffi::c_void;

use windows::Win32::Foundation::E_OUTOFMEMORY;
use windows::Win32::System::Com::IDispatch;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
use windows::Win32::System::Variant::{
    VARENUM, VARIANT, VT_ARRAY, VT_BOOL, VT_BSTR, VT_BYREF, VT_DISPATCH, VT_EMPTY, VT_I2, VT_I4,
    VT_R4, VT_R8, VT_UI1, VT_UI4, VT_VARIANT,
};

use super::error::AutomationError;
use super::value::{Handle, Value};
use super::variant::{self, Budget, MAX_ARRAY_ELEMENTS, OwnedVariant, Raw, header_mut};

/// The type a by-reference argument points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ByRefElement {
    /// `double`: `VT_R8`.
    F64,
    /// `single` or `float`: `VT_R4`.
    F32,
    /// `long`, `int` or an enumeration: `VT_I4`.
    I32,
    /// `unsigned long`: `VT_UI4`.
    U32,
    /// `short`: `VT_I2`.
    I16,
    /// `unsigned char`: `VT_UI1`.
    U8,
    /// `VARIANT_BOOL`: `VT_BOOL`.
    Bool,
    /// `BSTR`: `VT_BSTR`.
    Str,
    /// An object: `VT_DISPATCH`.
    Object,
    /// `VARIANT`: `VT_VARIANT`.
    Variant,
}

impl ByRefElement {
    /// The `VARTYPE` of one element.
    fn vartype(self) -> VARENUM {
        match self {
            Self::F64 => VT_R8,
            Self::F32 => VT_R4,
            Self::I32 => VT_I4,
            Self::U32 => VT_UI4,
            Self::I16 => VT_I2,
            Self::U8 => VT_UI1,
            Self::Bool => VT_BOOL,
            Self::Str => VT_BSTR,
            Self::Object => VT_DISPATCH,
            Self::Variant => VT_VARIANT,
        }
    }
}

/// What a by-reference argument points at: one element, or a one-dimensional array of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ByRefKind {
    /// The element type.
    pub element: ByRefElement,
    /// Whether it is a `SAFEARRAY` of elements (sent as `VT_BYREF | VT_ARRAY | <element>`).
    pub array: bool,
}

impl ByRefKind {
    /// The `VARTYPE` sent: `VT_BYREF`, `VT_ARRAY` for an array, and the element's.
    #[must_use]
    pub fn sent_vartype(self) -> u16 {
        let array = if self.array { VT_ARRAY.0 } else { 0 };
        VT_BYREF.0 | array | self.element.vartype().0
    }

    /// Whether the reference points at the whole storage variant (`VT_BYREF | VT_VARIANT`)
    /// rather than at its payload.
    fn points_at_whole(self) -> bool {
        self.element == ByRefElement::Variant && !self.array
    }
}

/// A by-reference argument: what it points at and what it holds before the call.
#[derive(Debug, Clone, PartialEq)]
pub struct ByRef {
    /// What it points at.
    pub kind: ByRefKind,
    /// The value the server finds (an `in out` parameter); `None` starts from zero, an empty
    /// string, a null object, `VT_EMPTY` or an empty array. A number for `F64` and `F32`, an
    /// integer in range for the integer kinds, [`Value::Bool`], [`Value::Str`], an object or
    /// [`Value::Nothing`] for `Object`, anything but an array for `Variant`; for an array a
    /// [`Value::Array`] of such items.
    pub start: Option<Value>,
}

/// One positional argument of [`Session::call_by_ref`](super::Session::call_by_ref).
#[derive(Debug, Clone, PartialEq)]
pub enum Argument {
    /// Passed by value, as [`Session::call`](super::Session::call) passes its arguments.
    Value(Value),
    /// Passed by reference and read back after the call.
    ByRef(ByRef),
}

/// What [`Session::call_by_ref`](super::Session::call_by_ref) answers.
#[derive(Debug, Clone, PartialEq)]
pub struct CallOutputs {
    /// The return value ([`Value::Empty`] for a method with none).
    pub value: Value,
    /// Each by-reference argument as the server left it, in the order they were passed; objects
    /// in the session's handle table, arrays as [`Value::Array`], a null object as
    /// [`Value::Nothing`].
    pub outputs: Vec<Value>,
}

/// Gives the object behind a handle.
pub(crate) type Resolve<'a> = &'a dyn Fn(Handle) -> Result<IDispatch, AutomationError>;

fn com(context: &str, source: windows::core::Error) -> AutomationError {
    AutomationError::Com { hresult: source.code().0, context: context.to_owned(), source }
}

/// A start value that does not fit the kind.
fn mismatch(kind: ByRefKind, context: &str) -> AutomationError {
    AutomationError::UnsupportedType {
        vartype: kind.sent_vartype(),
        context: format!("{context}: a value of another type than declared"),
    }
}

fn out_of_range(context: &str, value: i64) -> AutomationError {
    AutomationError::OutOfRange {
        context: format!("{context}: value {value} does not fit the parameter's type"),
    }
}

/// An integer narrowed to `T`, or [`AutomationError::OutOfRange`].
fn narrow<T: TryFrom<i64>>(value: i64, context: &str) -> Result<T, AutomationError> {
    T::try_from(value).map_err(|_| out_of_range(context, value))
}

/// A number as `f64`; an integer may lose its last digits past 2^53, as any `double` does.
#[allow(clippy::cast_precision_loss)]
fn as_f64(value: &Value) -> Option<f64> {
    match value {
        Value::Float(f) => Some(*f),
        Value::Int(i) => Some(*i as f64),
        _ => None,
    }
}

/// The zero of an element type: 0, a null (empty) string, a null object; `VT_EMPTY` for a
/// variant.
fn zero(element: ByRefElement) -> OwnedVariant {
    let vt = match element {
        ByRefElement::Variant => VT_EMPTY,
        other => other.vartype(),
    };
    // `with` starts from a zeroed variant.
    OwnedVariant::with(vt, |_| {})
}

/// A `VT_R8` or `VT_R4` holding a number.
fn float(kind: ByRefKind, value: &Value, context: &str) -> Result<OwnedVariant, AutomationError> {
    let f = as_f64(value).ok_or_else(|| mismatch(kind, context))?;
    if kind.element == ByRefElement::F32 {
        // Out of `f32`'s range becomes infinite, as a server's own conversion does.
        #[allow(clippy::cast_possible_truncation)]
        let single = f as f32;
        return Ok(OwnedVariant::with(VT_R4, |p| p.fltVal = single));
    }
    Ok(OwnedVariant::with(VT_R8, |p| p.dblVal = f))
}

/// A `VT_I4`, `VT_UI4`, `VT_I2` or `VT_UI1` holding an integer in its range.
fn integer(kind: ByRefKind, value: &Value, context: &str) -> Result<OwnedVariant, AutomationError> {
    let Value::Int(n) = value else {
        return Err(mismatch(kind, context));
    };
    let n = *n;
    Ok(match kind.element {
        ByRefElement::U32 => {
            let v: u32 = narrow(n, context)?;
            OwnedVariant::with(VT_UI4, |p| p.ulVal = v)
        }
        ByRefElement::I16 => {
            let v: i16 = narrow(n, context)?;
            OwnedVariant::with(VT_I2, |p| p.iVal = v)
        }
        ByRefElement::U8 => {
            let v: u8 = narrow(n, context)?;
            OwnedVariant::with(VT_UI1, |p| p.bVal = v)
        }
        _ => {
            let v: i32 = narrow(n, context)?;
            OwnedVariant::with(VT_I4, |p| p.lVal = v)
        }
    })
}

/// What building a slot needs besides its kind and value.
pub(crate) struct Making<'a> {
    /// The request's caps on strings and array elements.
    pub(crate) budget: &'a mut Budget,
    /// Gives the object behind a handle.
    pub(crate) resolve: Resolve<'a>,
    /// The argument, for errors ("Item argument 2").
    pub(crate) context: &'a str,
}

/// One element of `kind`'s type holding `start`, or the zero of the type.
fn element(
    kind: ByRefKind,
    start: Option<&Value>,
    making: &mut Making<'_>,
) -> Result<OwnedVariant, AutomationError> {
    let Some(value) = start else {
        return Ok(zero(kind.element));
    };
    match kind.element {
        ByRefElement::F64 | ByRefElement::F32 => float(kind, value, making.context),
        ByRefElement::I32 | ByRefElement::U32 | ByRefElement::I16 | ByRefElement::U8 => {
            integer(kind, value, making.context)
        }
        ByRefElement::Bool | ByRefElement::Str | ByRefElement::Object | ByRefElement::Variant => {
            passed_as_is(kind, value, making)
        }
    }
}

/// A start value whose variant [`variant::to_variant`] already builds with the right type.
fn passed_as_is(
    kind: ByRefKind,
    value: &Value,
    making: &mut Making<'_>,
) -> Result<OwnedVariant, AutomationError> {
    let fits = match kind.element {
        ByRefElement::Bool => matches!(value, Value::Bool(_)),
        ByRefElement::Str => matches!(value, Value::Str(_)),
        ByRefElement::Object => matches!(value, Value::Object(_) | Value::Nothing),
        // Inside an array a variant cannot be an array itself; on its own it can.
        ByRefElement::Variant => {
            let array = matches!(
                value,
                Value::Array(_) | Value::ObjectArray(_) | Value::TypedArray { .. }
            );
            !kind.array || !array
        }
        _ => false,
    };
    if !fits {
        return Err(mismatch(kind, making.context));
    }
    variant::to_variant(value, making.budget, making.resolve, making.context)
}

/// What `SafeArrayPutElement` takes for one element of `element_kind`: the address of the
/// value for numbers, booleans and variants, the string or interface pointer itself for
/// `VT_BSTR` and `VT_DISPATCH`. `None` for a null string or object, which a new array holds
/// already.
fn element_pointer(item: &OwnedVariant, element_kind: ByRefElement) -> Option<*const c_void> {
    let whole: *const VARIANT = item.get();
    // SAFETY: `item` is a live variant of the element's type (built by `element`); only the
    // address of its payload is taken here.
    let payload = unsafe { &raw const item.get().Anonymous.Anonymous.Anonymous };
    let payload: *const c_void = payload.cast();
    match element_kind {
        ByRefElement::Variant => Some(whole.cast()),
        ByRefElement::Str | ByRefElement::Object => {
            // SAFETY: a `VT_BSTR` or `VT_DISPATCH` payload is one pointer (the string, or the
            // interface), read here as plain bits; the variant keeps owning it.
            let pointer = unsafe { *payload.cast::<*const c_void>() };
            (!pointer.is_null()).then_some(pointer)
        }
        _ => Some(payload),
    }
}

/// A zero-based array of `kind`'s element type holding `start` (an empty one without).
fn array(
    kind: ByRefKind,
    start: Option<&Value>,
    making: &mut Making<'_>,
) -> Result<OwnedVariant, AutomationError> {
    let items: &[Value] = match start {
        None => &[],
        Some(Value::Array(items)) => items,
        Some(_) => return Err(mismatch(kind, making.context)),
    };
    filled(kind, items, making)
}

/// A plain (not by-reference) zero-based `VT_ARRAY | <element>` holding `items`: the variant of
/// [`Value::TypedArray`], built like a by-reference array's storage and owned like any argument.
///
/// # Errors
///
/// An item that does not fit the element ([`AutomationError::UnsupportedType`], its `VARTYPE`
/// without `VT_BYREF`, or [`AutomationError::OutOfRange`]), too many items, or a failure to
/// build the array.
pub(crate) fn typed_array(
    element: ByRefElement,
    items: &[Value],
    making: &mut Making<'_>,
) -> Result<OwnedVariant, AutomationError> {
    let kind = ByRefKind { element, array: true };
    filled(kind, items, making).map_err(|error| match error {
        AutomationError::UnsupportedType { vartype, context } => {
            AutomationError::UnsupportedType { vartype: vartype & !VT_BYREF.0, context }
        }
        other => other,
    })
}

/// A zero-based array of `kind`'s element type holding `items`.
fn filled(
    kind: ByRefKind,
    items: &[Value],
    making: &mut Making<'_>,
) -> Result<OwnedVariant, AutomationError> {
    making.budget.elements(items.len())?;
    let too_large = || AutomationError::TooLarge {
        what: "an array",
        size: u64::try_from(items.len()).unwrap_or(u64::MAX),
        limit: u64::try_from(MAX_ARRAY_ELEMENTS).unwrap_or(u64::MAX),
    };
    let count = u32::try_from(items.len()).map_err(|_| too_large())?;
    // SAFETY: creates a new one-dimensional array of `count` zeroed elements of the element's
    // type (0, null strings and objects, `VT_EMPTY` variants); ownership passes to the variant
    // below at once, so every exit path destroys it, and every element put in, through
    // `VariantClear`.
    let psa = unsafe { SafeArrayCreateVector(kind.element.vartype(), 0, count) };
    if psa.is_null() {
        return Err(com(making.context, E_OUTOFMEMORY.into()));
    }
    let storage_type = VARENUM(VT_ARRAY.0 | kind.element.vartype().0);
    let owned = OwnedVariant::with(storage_type, |p| p.parray = psa);
    for (index, item) in items.iter().enumerate() {
        let value = element(kind, Some(item), making)?;
        let index = i32::try_from(index).map_err(|_| too_large())?;
        let Some(pv) = element_pointer(&value, kind.element) else {
            continue;
        };
        // SAFETY: `psa` is the live one-dimensional array of the element's type created above
        // (owned by `owned`), `index` is within its bounds, and `pv` is what
        // `SafeArrayPutElement` takes for that type (`element_pointer`). The array keeps its own
        // copy (a copied string, an `AddRef`ed interface, a `VariantCopy`); `value` clears its own.
        unsafe { SafeArrayPutElement(psa, &raw const index, pv) }
            .map_err(|e| com(making.context, e))?;
    }
    Ok(owned)
}

/// The storage of one by-reference argument; see the module docs.
pub(crate) struct Slot {
    storage: Box<OwnedVariant>,
    kind: ByRefKind,
}

impl Slot {
    /// The storage for `byref`, holding its start value.
    pub(crate) fn new(byref: &ByRef, making: &mut Making<'_>) -> Result<Self, AutomationError> {
        let start = byref.start.as_ref();
        let storage = if byref.kind.array {
            array(byref.kind, start, making)?
        } else {
            element(byref.kind, start, making)?
        };
        Ok(Self { storage: Box::new(storage), kind: byref.kind })
    }

    /// The `VT_BYREF` argument that points into this slot. It owns nothing, and it must be gone
    /// before the slot is read or dropped (`invoke` drops its arguments when `Invoke` returns).
    pub(crate) fn reference(&mut self) -> OwnedVariant {
        // `OwnedVariant` is `repr(transparent)` over `VARIANT`.
        let whole: *mut VARIANT = (&raw mut *self.storage).cast();
        let target: *mut c_void = if self.kind.points_at_whole() {
            whole.cast()
        } else {
            // SAFETY: `whole` points at the live, boxed variant this slot owns, and no other
            // reference to it exists while this one is used.
            let header = header_mut(unsafe { &mut *whole });
            (&raw mut header.Anonymous).cast()
        };
        OwnedVariant::with(VARENUM(self.kind.sent_vartype()), |p| p.byref = target)
    }

    /// The slot as the server left it, copied like a result; the slot keeps owning it.
    pub(crate) fn read(&self, budget: &mut Budget, context: &str) -> Result<Raw, AutomationError> {
        variant::from_variant(self.storage.get(), budget, context)
    }
}
