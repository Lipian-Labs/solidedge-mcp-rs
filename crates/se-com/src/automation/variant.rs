// SPDX-License-Identifier: MIT OR Apache-2.0
//! `VARIANT` <-> [`Value`] conversion, on the worker thread only.
//!
//! Every `VARIANT` this module builds, and every one a call hands back, lives in an
//! [`OwnedVariant`], which clears it exactly once when dropped. Conversion out of a `VARIANT` only
//! borrows it: strings are copied, objects are cloned (`AddRef`), and the owner's clear releases
//! the original. Results are converted in two steps: [`from_variant`] copies everything into a
//! [`Raw`] tree that still holds `IDispatch` objects, and [`into_value`] then moves those objects
//! into the handle table. The worker uses the gap between the two to drop the result of a call
//! nobody waits for any more (see `worker`).

use std::mem::ManuallyDrop;

use windows::Win32::Foundation::{
    DECIMAL, DECIMAL_0, DECIMAL_0_0, DECIMAL_1, E_NOINTERFACE, E_OUTOFMEMORY, SysAllocStringLen,
    VARIANT_BOOL,
};
use windows::Win32::System::Com::{CY, IDispatch, SAFEARRAY};
use windows::Win32::System::Ole::{
    SafeArrayAccessData, SafeArrayCreateVector, SafeArrayGetDim, SafeArrayGetElemsize,
    SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayPutElement, SafeArrayUnaccessData,
};
use windows::Win32::System::Variant::{
    VARENUM, VARIANT, VARIANT_0_0, VARIANT_0_0_0, VT_ARRAY, VT_BOOL, VT_BSTR, VT_BYREF, VT_CY,
    VT_DATE, VT_DECIMAL, VT_DISPATCH, VT_EMPTY, VT_ERROR, VT_I1, VT_I2, VT_I4, VT_I8, VT_INT,
    VT_NULL, VT_R4, VT_R8, VT_TYPEMASK, VT_UI1, VT_UI2, VT_UI4, VT_UI8, VT_UINT, VT_UNKNOWN,
    VT_VARIANT,
};
use windows::core::{BSTR, IUnknown, Interface};

use super::array_kind;
use super::byref::{self, Making};
use super::error::AutomationError;
use super::handles::HandleTable;
use super::invoke::is_disconnect;
use super::value::{Currency, Decimal, Handle, OleDate, Value};

/// The longest string converted in either direction, in UTF-16 units (1 Mi units, 2 MiB).
pub const MAX_STRING_UNITS: usize = 1 << 20;
/// The most string data one request's arguments or one result may carry, in UTF-16 units.
pub const MAX_TOTAL_STRING_UNITS: usize = 4 << 20;
/// The most elements one request's arguments or one result may carry, over all arrays.
pub const MAX_ARRAY_ELEMENTS: usize = 1 << 16;

/// `VARIANT_TRUE`.
const VARIANT_TRUE: VARIANT_BOOL = VARIANT_BOOL(-1);
/// The sign bit of `DECIMAL::sign`.
const DECIMAL_NEGATIVE: u8 = 0x80;

/// A `VARIANT` this code owns, cleared exactly once when dropped.
///
/// The clearing is done by the `windows` crate itself: its `VARIANT` implements `Drop` with
/// `VariantClear` (`windows` 0.101, `extensions/Win32/System/Variant.rs`), so this wrapper adds no
/// `Drop` of its own (that would clear twice). The variant is zero-initialised (`VT_EMPTY`) and
/// then filled either by this module with values it owns (a fresh BSTR, an AddRef'd interface, a
/// SAFEARRAY it created) or by a callee through [`OwnedVariant::as_out`], which hands ownership to
/// the caller; either way the wrapper is the only owner. Borrowed views of variants this code does
/// not own are kept in `ManuallyDrop` so they are never cleared.
#[repr(transparent)]
pub(crate) struct OwnedVariant(VARIANT);

impl OwnedVariant {
    /// A `VT_EMPTY` variant, ready to be filled by a call.
    pub(crate) fn empty() -> Self {
        Self(VARIANT::default())
    }

    /// The variant, for reading.
    pub(crate) fn get(&self) -> &VARIANT {
        &self.0
    }

    /// The variant, for a call to fill. It must be `VT_EMPTY` (as from [`OwnedVariant::empty`])
    /// so nothing is overwritten without being cleared.
    pub(crate) fn as_out(&mut self) -> *mut VARIANT {
        &raw mut self.0
    }

    /// Gives up ownership: the caller (a test double handing a result back) must see that the
    /// variant is cleared once.
    #[cfg(test)]
    pub(crate) fn into_raw(self) -> VARIANT {
        let this = ManuallyDrop::new(self);
        // SAFETY: `this` is never dropped, so the bitwise copy is the only owner from here on.
        unsafe { std::ptr::read(&raw const this.0) }
    }

    /// A variant of type `vt` whose payload `fill` writes.
    pub(crate) fn with(vt: VARENUM, fill: impl FnOnce(&mut VARIANT_0_0_0)) -> Self {
        let mut v = VARIANT::default();
        let inner = header_mut(&mut v);
        inner.vt = vt;
        fill(&mut inner.Anonymous);
        Self(v)
    }
}

/// The `vt` header and payload of a variant, for writing.
pub(crate) fn header_mut(v: &mut VARIANT) -> &mut VARIANT_0_0 {
    // SAFETY: the `Anonymous` arm of `VARIANT_0` is the header-plus-payload view every variant
    // has (the `decVal` arm overlays the same bytes); both arms are plain data, so a mutable view
    // of initialised memory is defined, and writes through it never drop anything (`ManuallyDrop`
    // payload fields).
    unsafe { &mut v.Anonymous.Anonymous }
}

/// The type of a variant, with its flag bits.
pub(crate) fn vartype(v: &VARIANT) -> u16 {
    // SAFETY: every variant starts with the `vt` field; the `decVal` arm overlaps it with
    // `wReserved`, which `VT_DECIMAL` variants set to `VT_DECIMAL`. Reading a `u16` is always
    // defined for initialised memory.
    unsafe { v.Anonymous.Anonymous.vt.0 }
}

/// A converted result that may still hold objects; see the module docs.
pub(crate) enum Raw {
    /// A value with no object in it.
    Plain(Value),
    /// An object, still owned by this thread.
    Object(IDispatch),
    /// An array whose elements may hold objects.
    Array(Vec<Raw>),
}

/// Counts what one conversion copies, against the per-request caps.
pub(crate) struct Budget {
    string_units: usize,
    elements: usize,
}

impl Budget {
    pub(crate) fn new() -> Self {
        Self { string_units: 0, elements: 0 }
    }

    fn string(&mut self, units: usize) -> Result<(), AutomationError> {
        if units > MAX_STRING_UNITS {
            return Err(too_large("a string, in UTF-16 units", units, MAX_STRING_UNITS));
        }
        self.string_units = self.string_units.saturating_add(units);
        if self.string_units > MAX_TOTAL_STRING_UNITS {
            return Err(too_large(
                "the string data of one request or result, in UTF-16 units",
                self.string_units,
                MAX_TOTAL_STRING_UNITS,
            ));
        }
        Ok(())
    }

    pub(crate) fn elements(&mut self, count: usize) -> Result<(), AutomationError> {
        self.elements = self.elements.saturating_add(count);
        if self.elements > MAX_ARRAY_ELEMENTS {
            return Err(too_large(
                "the array elements of one request or result",
                self.elements,
                MAX_ARRAY_ELEMENTS,
            ));
        }
        Ok(())
    }
}

fn too_large(what: &'static str, size: usize, limit: usize) -> AutomationError {
    AutomationError::TooLarge {
        what,
        size: u64::try_from(size).unwrap_or(u64::MAX),
        limit: u64::try_from(limit).unwrap_or(u64::MAX),
    }
}

fn unsupported(vartype: u16, context: &str) -> AutomationError {
    AutomationError::UnsupportedType { vartype, context: context.to_owned() }
}

fn com(context: &str, source: windows::core::Error) -> AutomationError {
    AutomationError::Com { hresult: source.code().0, context: context.to_owned(), source }
}

/// A new `BSTR` holding `units`, or a typed error when it cannot be allocated.
///
/// `BSTR::from_wide` (`windows-strings` 0.101) is not used: it asserts on a failed allocation and
/// unwraps the length conversion, so out of memory would panic. `SysAllocStringLen` returns null
/// instead, which is checked here; the length is checked to fit its `u32` first, so the length
/// conversion inside the `windows` binding cannot fail. An empty string is the null `BSTR`, which
/// COM defines as the empty string, and allocates nothing.
pub(crate) fn alloc_bstr(units: &[u16], context: &str) -> Result<BSTR, AutomationError> {
    if units.is_empty() {
        return Ok(BSTR::new());
    }
    if u32::try_from(units.len()).is_err() {
        return Err(too_large("a string, in UTF-16 units", units.len(), MAX_STRING_UNITS));
    }
    // SAFETY: `units` is a live slice whose length fits `u32` (checked above); the call copies it
    // into a new string and returns it owned, or null when out of memory. The returned `BSTR`
    // owns the pointer and frees it once when dropped.
    let bstr = unsafe { SysAllocStringLen(Some(units)) };
    if bstr.is_empty() {
        return Err(com(context, E_OUTOFMEMORY.into()));
    }
    Ok(bstr)
}

/// Converts a value into a variant that is sent to the server. `resolve` gives the object behind a
/// handle; it is called only for `Value::Object`.
pub(crate) fn to_variant(
    value: &Value,
    budget: &mut Budget,
    resolve: &dyn Fn(Handle) -> Result<IDispatch, AutomationError>,
    context: &str,
) -> Result<OwnedVariant, AutomationError> {
    Ok(match value {
        Value::Empty => OwnedVariant::with(VT_EMPTY, |_| {}),
        Value::Null => OwnedVariant::with(VT_NULL, |_| {}),
        Value::Nothing => OwnedVariant::with(VT_DISPATCH, |p| p.pdispVal = ManuallyDrop::new(None)),
        Value::Bool(b) => OwnedVariant::with(VT_BOOL, |p| {
            p.boolVal = if *b { VARIANT_TRUE } else { VARIANT_BOOL(0) };
        }),
        Value::Int(i) => match i32::try_from(*i) {
            Ok(small) => OwnedVariant::with(VT_I4, |p| p.lVal = small),
            Err(_) => OwnedVariant::with(VT_I8, |p| p.llVal = *i),
        },
        Value::Float(f) => OwnedVariant::with(VT_R8, |p| p.dblVal = *f),
        Value::Str(s) => {
            let units: Vec<u16> = s.encode_utf16().collect();
            budget.string(units.len())?;
            let bstr = alloc_bstr(&units, context)?;
            OwnedVariant::with(VT_BSTR, |p| p.bstrVal = ManuallyDrop::new(bstr))
        }
        Value::Date(OleDate(d)) => OwnedVariant::with(VT_DATE, |p| p.date = *d),
        Value::Currency(Currency(c)) => OwnedVariant::with(VT_CY, |p| p.cyVal = CY { int64: *c }),
        Value::Decimal(d) => decimal_variant(d, context)?,
        Value::Error(scode) => OwnedVariant::with(VT_ERROR, |p| p.scode = *scode),
        Value::Object(handle) => {
            let disp = resolve(*handle)?;
            OwnedVariant::with(VT_DISPATCH, |p| p.pdispVal = ManuallyDrop::new(Some(disp)))
        }
        Value::Array(items) => array_variant(items, budget, resolve, context)?,
        Value::ObjectArray(handles) => object_array_variant(handles, budget, resolve, context)?,
        Value::TypedArray { element, items } => {
            byref::typed_array(*element, items, &mut Making { budget, resolve, context })?
        }
    })
}

/// A zero-based `VT_ARRAY | VT_DISPATCH` of the objects behind `handles`.
fn object_array_variant(
    handles: &[Handle],
    budget: &mut Budget,
    resolve: &dyn Fn(Handle) -> Result<IDispatch, AutomationError>,
    context: &str,
) -> Result<OwnedVariant, AutomationError> {
    budget.elements(handles.len())?;
    let count = u32::try_from(handles.len())
        .map_err(|_| too_large("an array", handles.len(), MAX_ARRAY_ELEMENTS))?;
    // SAFETY: creates a new one-dimensional array of interface pointers, all null; ownership
    // passes to the variant below at once, so every exit path destroys it (and releases every
    // element put into it) through `VariantClear`.
    let psa = unsafe { SafeArrayCreateVector(VT_DISPATCH, 0, count) };
    if psa.is_null() {
        return Err(com(context, E_OUTOFMEMORY.into()));
    }
    let array = OwnedVariant::with(VARENUM(VT_ARRAY.0 | VT_DISPATCH.0), |p| p.parray = psa);
    for (index, handle) in handles.iter().enumerate() {
        let disp = resolve(*handle)?;
        let index = i32::try_from(index)
            .map_err(|_| too_large("an array", handles.len(), MAX_ARRAY_ELEMENTS))?;
        // SAFETY: `psa` is the live one-dimensional `VT_DISPATCH` array created above (owned by
        // `array`) and `index` is within its bounds. For an interface array
        // `SafeArrayPutElement` takes the interface pointer itself and `AddRef`s it, so the
        // array holds its own reference and `disp` releases ours when dropped.
        unsafe { SafeArrayPutElement(psa, &raw const index, disp.as_raw().cast_const()) }
            .map_err(|e| com(context, e))?;
    }
    Ok(array)
}

fn decimal_variant(d: &Decimal, context: &str) -> Result<OwnedVariant, AutomationError> {
    if !d.is_valid() {
        return Err(AutomationError::OutOfRange {
            context: format!(
                "{context}: decimal scale {} or mantissa over VT_DECIMAL's range",
                d.scale
            ),
        });
    }
    let hi = u32::try_from(d.mantissa >> 64).map_err(|_| AutomationError::OutOfRange {
        context: format!("{context}: decimal mantissa"),
    })?;
    let lo = u64::try_from(d.mantissa & u128::from(u64::MAX)).unwrap_or(0);
    let mut v = VARIANT::default();
    // `decVal` covers the whole variant; its `wReserved` is where `vt` lives, so it is written
    // first and `vt` after it.
    v.Anonymous.decVal = DECIMAL {
        wReserved: 0,
        Anonymous1: DECIMAL_0 {
            Anonymous: DECIMAL_0_0 {
                scale: d.scale,
                sign: if d.negative { DECIMAL_NEGATIVE } else { 0 },
            },
        },
        Hi32: hi,
        Anonymous2: DECIMAL_1 { Lo64: lo },
    };
    let mut owned = OwnedVariant(v);
    let inner = header_mut(&mut owned.0);
    inner.vt = VT_DECIMAL;
    Ok(owned)
}

fn array_variant(
    items: &[Value],
    budget: &mut Budget,
    resolve: &dyn Fn(Handle) -> Result<IDispatch, AutomationError>,
    context: &str,
) -> Result<OwnedVariant, AutomationError> {
    budget.elements(items.len())?;
    let nested = |item: &Value| {
        matches!(item, Value::Array(_) | Value::ObjectArray(_) | Value::TypedArray { .. })
    };
    if items.iter().any(nested) {
        return Err(unsupported(
            VT_ARRAY.0 | VT_VARIANT.0,
            &format!("{context}: an array inside an array"),
        ));
    }
    let count = u32::try_from(items.len())
        .map_err(|_| too_large("an array", items.len(), MAX_ARRAY_ELEMENTS))?;
    // SAFETY: creates a new one-dimensional array of `VARIANT`s, all `VT_EMPTY`; ownership passes
    // to the variant below at once, so every exit path destroys it through `VariantClear`.
    let psa = unsafe { SafeArrayCreateVector(VT_VARIANT, 0, count) };
    if psa.is_null() {
        return Err(com(context, E_OUTOFMEMORY.into()));
    }
    let array = OwnedVariant::with(VARENUM(VT_ARRAY.0 | VT_VARIANT.0), |p| p.parray = psa);
    for (index, item) in items.iter().enumerate() {
        let element = to_variant(item, budget, resolve, context)?;
        let index = i32::try_from(index)
            .map_err(|_| too_large("an array", items.len(), MAX_ARRAY_ELEMENTS))?;
        // SAFETY: `psa` is the live one-dimensional array created above (owned by `array`), and
        // `index` is within its bounds. `SafeArrayPutElement` copies the variant (`VariantCopy`),
        // so `element` keeps its own copy and clears it when dropped at the end of this iteration.
        unsafe {
            SafeArrayPutElement(psa, &raw const index, element.get() as *const VARIANT as *const _)
        }
        .map_err(|e| com(context, e))?;
    }
    Ok(array)
}

/// Copies a variant into a [`Raw`] tree; the variant is only borrowed.
pub(crate) fn from_variant(
    v: &VARIANT,
    budget: &mut Budget,
    context: &str,
) -> Result<Raw, AutomationError> {
    from_variant_at(v, budget, context, false)
}

fn from_variant_at(
    v: &VARIANT,
    budget: &mut Budget,
    context: &str,
    in_array: bool,
) -> Result<Raw, AutomationError> {
    let vt = vartype(v);
    if vt & VT_BYREF.0 != 0 {
        return Err(unsupported(vt, context));
    }
    if vt & VT_ARRAY.0 != 0 {
        if in_array || vt & !(VT_ARRAY.0 | VT_TYPEMASK.0) != 0 {
            return Err(unsupported(vt, context));
        }
        // SAFETY: a `VT_ARRAY` variant holds a SAFEARRAY pointer (possibly null) in `parray`.
        let psa = unsafe { v.Anonymous.Anonymous.Anonymous.parray };
        return array_from(psa, vt, budget, context);
    }
    let base = VARENUM(vt);
    // SAFETY (every read of `p` below): `vt` names the arm of the payload union the server
    // initialised, and each arm is read only under its own `VT_*` constant.
    let p: &VARIANT_0_0_0 = unsafe { &v.Anonymous.Anonymous.Anonymous };
    let plain = |value| Ok(Raw::Plain(value));
    match base {
        VT_EMPTY => plain(Value::Empty),
        VT_NULL => plain(Value::Null),
        // SAFETY: see above.
        VT_I1 => plain(Value::Int(i64::from(unsafe { p.cVal }))),
        // SAFETY: see above.
        VT_I2 => plain(Value::Int(i64::from(unsafe { p.iVal }))),
        // SAFETY: see above.
        VT_I4 => plain(Value::Int(i64::from(unsafe { p.lVal }))),
        // SAFETY: see above.
        VT_INT => plain(Value::Int(i64::from(unsafe { p.intVal }))),
        // SAFETY: see above.
        VT_I8 => plain(Value::Int(unsafe { p.llVal })),
        // SAFETY: see above.
        VT_UI1 => plain(Value::Int(i64::from(unsafe { p.bVal }))),
        // SAFETY: see above.
        VT_UI2 => plain(Value::Int(i64::from(unsafe { p.uiVal }))),
        // SAFETY: see above.
        VT_UI4 => plain(Value::Int(i64::from(unsafe { p.ulVal }))),
        // SAFETY: see above.
        VT_UINT => plain(Value::Int(i64::from(unsafe { p.uintVal }))),
        VT_UI8 => {
            // SAFETY: see above.
            let u = unsafe { p.ullVal };
            let i = i64::try_from(u).map_err(|_| AutomationError::OutOfRange {
                context: format!("{context}: VT_UI8 value {u} is over i64::MAX"),
            })?;
            plain(Value::Int(i))
        }
        // SAFETY: see above.
        VT_R4 => plain(Value::Float(f64::from(unsafe { p.fltVal }))),
        // SAFETY: see above.
        VT_R8 => plain(Value::Float(unsafe { p.dblVal })),
        // SAFETY: see above.
        VT_BOOL => plain(Value::Bool(unsafe { p.boolVal }.0 != 0)),
        VT_BSTR => {
            // SAFETY: see above; the BSTR stays owned by the variant and is only read here.
            let units: &[u16] = unsafe { &p.bstrVal };
            budget.string(units.len())?;
            plain(Value::Str(String::from_utf16_lossy(units)))
        }
        // SAFETY: see above.
        VT_DATE => plain(Value::Date(OleDate(unsafe { p.date }))),
        // SAFETY: see above.
        VT_CY => plain(Value::Currency(Currency(unsafe { p.cyVal.int64 }))),
        VT_DECIMAL => {
            // SAFETY: a `VT_DECIMAL` variant is the `decVal` arm, which covers the whole variant.
            let d = unsafe { v.Anonymous.decVal };
            // SAFETY: both arms of each `DECIMAL` union are plain integers of the same size.
            let (scale, sign, lo) = unsafe {
                (d.Anonymous1.Anonymous.scale, d.Anonymous1.Anonymous.sign, d.Anonymous2.Lo64)
            };
            let decimal = Decimal {
                negative: sign & DECIMAL_NEGATIVE != 0,
                scale,
                mantissa: (u128::from(d.Hi32) << 64) | u128::from(lo),
            };
            if !decimal.is_valid() {
                return Err(AutomationError::OutOfRange {
                    context: format!("{context}: VT_DECIMAL with scale {scale}"),
                });
            }
            plain(Value::Decimal(decimal))
        }
        // SAFETY: see above.
        VT_ERROR => plain(Value::Error(unsafe { p.scode })),
        VT_DISPATCH => {
            // SAFETY: see above; cloning the interface adds a reference this code owns, and the
            // variant keeps its own.
            let disp: Option<IDispatch> = unsafe { (*p.pdispVal).clone() };
            Ok(disp.map_or(Raw::Plain(Value::Nothing), Raw::Object))
        }
        VT_UNKNOWN => {
            // SAFETY: see above; as for `VT_DISPATCH`.
            let unknown: Option<IUnknown> = unsafe { (*p.punkVal).clone() };
            match unknown {
                None => plain(Value::Nothing),
                Some(unknown) => unknown.cast::<IDispatch>().map(Raw::Object).map_err(|e| {
                    let hr = e.code();
                    if hr == E_NOINTERFACE {
                        unsupported(vt, &format!("{context} (IUnknown without IDispatch)"))
                    } else if is_disconnect(hr) {
                        // The object's server is gone: the session must drop its handles.
                        AutomationError::Disconnected { member: context.to_owned(), hresult: hr.0 }
                    } else {
                        com(&format!("{context} (asking an IUnknown for IDispatch)"), e)
                    }
                }),
            }
        }
        _ => Err(unsupported(vt, context)),
    }
}

/// The element size a SAFEARRAY of `vt` must have.
fn element_size(vt: VARENUM) -> Option<usize> {
    Some(match vt {
        VT_I1 | VT_UI1 => 1,
        VT_I2 | VT_UI2 | VT_BOOL => 2,
        VT_I4 | VT_UI4 | VT_INT | VT_UINT | VT_R4 | VT_ERROR => 4,
        VT_I8 | VT_UI8 | VT_R8 | VT_DATE | VT_CY => 8,
        VT_BSTR | VT_DISPATCH | VT_UNKNOWN => size_of::<usize>(),
        VT_DECIMAL => size_of::<DECIMAL>(),
        VT_VARIANT => size_of::<VARIANT>(),
        _ => return None,
    })
}

/// Holds `SafeArrayAccessData` until dropped.
struct ArrayAccess {
    psa: *mut SAFEARRAY,
    data: *const u8,
}

impl ArrayAccess {
    fn new(psa: *mut SAFEARRAY, context: &str) -> Result<Self, AutomationError> {
        let mut data = std::ptr::null_mut();
        // SAFETY: `psa` is a non-null SAFEARRAY owned by a variant that outlives this guard; the
        // lock is undone in `Drop`.
        unsafe { SafeArrayAccessData(psa, &raw mut data) }.map_err(|e| com(context, e))?;
        Ok(Self { psa, data: data.cast_const().cast() })
    }
}

impl Drop for ArrayAccess {
    fn drop(&mut self) {
        // SAFETY: balances the successful `SafeArrayAccessData` of `new`, once.
        let _ = unsafe { SafeArrayUnaccessData(self.psa) };
    }
}

fn array_from(
    psa: *mut SAFEARRAY,
    vt: u16,
    budget: &mut Budget,
    context: &str,
) -> Result<Raw, AutomationError> {
    if psa.is_null() {
        return Ok(Raw::Array(Vec::new()));
    }
    // SAFETY: `psa` is the non-null SAFEARRAY of a variant this code borrows for the whole call.
    let dims = unsafe { SafeArrayGetDim(psa) };
    if dims != 1 {
        return Err(unsupported(vt, &format!("{context} (array of {dims} dimensions)")));
    }
    let element_vt = VARENUM(vt & VT_TYPEMASK.0);
    let expected = element_size(element_vt).ok_or_else(|| unsupported(vt, context))?;
    // SAFETY: as above.
    if !unsafe { array_kind::agrees(psa, element_vt) } {
        return Err(unsupported(vt, &format!("{context} (array of another element type)")));
    }
    // SAFETY: as above; dimension 1 exists.
    let actual = unsafe { SafeArrayGetElemsize(psa) };
    if usize::try_from(actual).ok() != Some(expected) {
        return Err(unsupported(vt, &format!("{context} (element size {actual})")));
    }
    // SAFETY: as above.
    let lower = unsafe { SafeArrayGetLBound(psa, 1) }.map_err(|e| com(context, e))?;
    // SAFETY: as above.
    let upper = unsafe { SafeArrayGetUBound(psa, 1) }.map_err(|e| com(context, e))?;
    let count =
        usize::try_from(i64::from(upper).saturating_sub(i64::from(lower)).saturating_add(1))
            .unwrap_or(0);
    budget.elements(count)?;
    if count == 0 {
        return Ok(Raw::Array(Vec::new()));
    }
    let access = ArrayAccess::new(psa, context)?;
    let mut items = Vec::with_capacity(count);
    for index in 0..count {
        let offset = index
            .checked_mul(expected)
            .ok_or_else(|| too_large("an array", count, MAX_ARRAY_ELEMENTS))?;
        // SAFETY: the array is locked by `access`, holds `count` elements of `expected` bytes
        // (both checked above), and `index < count`, so the element lies inside its data block.
        let element = unsafe { access.data.add(offset) };
        let item = if element_vt == VT_VARIANT {
            // SAFETY: the element is an initialised `VARIANT`, borrowed while the lock is held.
            let variant = unsafe { &*element.cast::<VARIANT>() };
            from_variant_at(variant, budget, context, true)?
        } else {
            // A bitwise view of the element as a variant of its type, so one code path converts
            // both. The view is never cleared (`ManuallyDrop`; a dropped `VARIANT` would run
            // `VariantClear`): the array keeps owning what the element points at, and
            // `from_variant_at` only copies or clones (`AddRef`) from it.
            let mut view = ManuallyDrop::new(VARIANT::default());
            let target: *mut u8 = if element_vt == VT_DECIMAL {
                (&raw mut *view).cast()
            } else {
                let inner = header_mut(&mut view);
                (&raw mut inner.Anonymous).cast()
            };
            // SAFETY: `element` points at `expected` readable bytes (see above); `target` is the
            // payload of a local variant with room for every type `element_size` accepts (a
            // `DECIMAL` fills the whole variant and its `vt` is written after the copy).
            unsafe { std::ptr::copy_nonoverlapping(element, target, expected) };
            let inner = header_mut(&mut view);
            inner.vt = element_vt;
            from_variant_at(&view, budget, context, true)?
        };
        items.push(item);
    }
    drop(access);
    Ok(Raw::Array(items))
}

/// The number of objects in `raw`: how many handles moving it into the table takes.
pub(crate) fn object_count(raw: &Raw) -> usize {
    match raw {
        Raw::Plain(_) => 0,
        Raw::Object(_) => 1,
        Raw::Array(items) => items.iter().map(object_count).fold(0, usize::saturating_add),
    }
}

/// Moves the objects of `raw` into the handle table. On failure (a full table) the handles this
/// call added are taken out again, so nothing is left behind.
pub(crate) fn into_value(
    raw: Raw,
    table: &mut HandleTable<IDispatch>,
) -> Result<Value, AutomationError> {
    let mut added = Vec::new();
    let result = insert(raw, table, &mut added);
    if result.is_err() {
        for handle in added {
            let _ = table.remove(handle);
        }
    }
    result
}

fn insert(
    raw: Raw,
    table: &mut HandleTable<IDispatch>,
    added: &mut Vec<Handle>,
) -> Result<Value, AutomationError> {
    match raw {
        Raw::Plain(value) => Ok(value),
        Raw::Object(disp) => {
            let handle = table.insert(disp)?;
            added.push(handle);
            Ok(Value::Object(handle))
        }
        Raw::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                out.push(insert(item, table, added)?);
            }
            Ok(Value::Array(out))
        }
    }
}
