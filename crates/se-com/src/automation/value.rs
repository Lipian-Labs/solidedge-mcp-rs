// SPDX-License-Identifier: MIT OR Apache-2.0
//! The plain Rust values the backend trades in: [`Value`], [`Handle`] and the exact number and date
//! types behind `VT_DATE`, `VT_CY` and `VT_DECIMAL`. Nothing here touches COM, so every value can
//! cross threads.

use std::fmt;
use std::str::FromStr;

use super::byref::ByRefElement;

/// `DISP_E_PARAMNOTFOUND` as an `SCODE`: passed as a `VT_ERROR` argument it means "optional
/// argument left out".
pub const MISSING_SCODE: i32 = 0x8002_0004_u32 as i32;

/// A value passed to or returned from a COM member.
///
/// | `VARTYPE` received | `Value` |
/// |---|---|
/// | `VT_EMPTY` | `Empty` |
/// | `VT_NULL` | `Null` |
/// | `VT_DISPATCH` or `VT_UNKNOWN` holding a null pointer | `Nothing` |
/// | `VT_BOOL` | `Bool` |
/// | `VT_I1`, `VT_I2`, `VT_I4`, `VT_I8`, `VT_INT`, `VT_UI1`, `VT_UI2`, `VT_UI4`, `VT_UINT`, `VT_UI8` up to `i64::MAX` | `Int` |
/// | `VT_R4`, `VT_R8` | `Float` |
/// | `VT_BSTR` | `Str` |
/// | `VT_DATE` | `Date` |
/// | `VT_CY` | `Currency` |
/// | `VT_DECIMAL` | `Decimal` |
/// | `VT_ERROR` | `Error` |
/// | `VT_DISPATCH`, or `VT_UNKNOWN` that answers `IDispatch` | `Object` |
/// | `VT_ARRAY` of one dimension, of `VT_VARIANT` or of one of the types above | `Array` |
///
/// Anything else (`VT_BYREF`, arrays of more than one dimension or of arrays, `VT_RECORD`, an
/// `IUnknown` without `IDispatch`, ...) is [`AutomationError::UnsupportedType`](super::AutomationError::UnsupportedType).
///
/// Arguments are sent as: `Int` as `VT_I4` when it fits, else `VT_I8`; `Float` as `VT_R8`; `Str` as
/// `VT_BSTR`; `Nothing` as a null `VT_DISPATCH`; `Array` as a zero-based `VT_ARRAY | VT_VARIANT`;
/// `ObjectArray` as a zero-based `VT_ARRAY | VT_DISPATCH`; `TypedArray` as a zero-based
/// `VT_ARRAY | <element>`; the rest as their own type.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// `VT_EMPTY`: no value.
    Empty,
    /// `VT_NULL`: the database-style null.
    Null,
    /// A null object reference (Visual Basic's `Nothing`).
    Nothing,
    /// `VT_BOOL`.
    Bool(bool),
    /// Any integer type, widened to `i64`.
    Int(i64),
    /// `VT_R4` or `VT_R8`, widened to `f64`.
    Float(f64),
    /// `VT_BSTR`. Invalid UTF-16 is replaced with U+FFFD on the way out.
    Str(String),
    /// `VT_DATE`.
    Date(OleDate),
    /// `VT_CY`.
    Currency(Currency),
    /// `VT_DECIMAL`.
    Decimal(Decimal),
    /// `VT_ERROR`: an `SCODE`. [`Value::MISSING`] leaves an optional argument out.
    Error(i32),
    /// An object, held in the session's handle table.
    Object(Handle),
    /// A one-dimensional array; the lower bound is not kept.
    Array(Vec<Value>),
    /// Arguments only: a one-dimensional, zero-based array of objects sent as a typed
    /// `VT_ARRAY | VT_DISPATCH` SAFEARRAY, for parameters declared `SAFEARRAY(IDispatch*)`
    /// (a `VT_VARIANT` array cannot be coerced to that). Results never take this form: an
    /// array of objects comes back as [`Value::Array`] of [`Value::Object`].
    ObjectArray(Vec<Handle>),
    /// Arguments only: a one-dimensional, zero-based array of one element type, sent as a typed
    /// `VT_ARRAY | <element>` SAFEARRAY (not by reference), for parameters declared
    /// `SAFEARRAY(double)` and the like: Solid Edge refuses a `VT_VARIANT` array there. Each item
    /// must fit the element as a by-reference start value does (a number for `F64` and `F32`, an
    /// integer in range for the integer kinds, ...); one that does not is refused before
    /// anything is sent. Results never take this form.
    TypedArray {
        /// The element type.
        element: ByRefElement,
        /// The items.
        items: Vec<Value>,
    },
}

impl Value {
    /// The "missing optional argument" marker: `VT_ERROR` with `DISP_E_PARAMNOTFOUND`.
    pub const MISSING: Self = Self::Error(MISSING_SCODE);

    /// The object handle, when the value is one.
    #[must_use]
    pub fn as_handle(&self) -> Option<Handle> {
        match self {
            Self::Object(handle) => Some(*handle),
            _ => None,
        }
    }

    /// Whether the value is or contains an object handle.
    pub(crate) fn holds_object(&self) -> bool {
        match self {
            Self::Object(_) | Self::ObjectArray(_) => true,
            Self::Array(items) | Self::TypedArray { items, .. } => {
                items.iter().any(Self::holds_object)
            }
            _ => false,
        }
    }
}

/// An object reference held by a session's worker thread.
///
/// The id names the session, the connection (`epoch`, bumped on every attach), a slot of the
/// handle table and the slot's generation (bumped on every release). A handle from another session,
/// from before a reconnect or already released is therefore refused as stale, and never names
/// another object. It is a plain value: copying it does not add a reference, and it says nothing
/// once the session is gone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Handle {
    pub(crate) session: u32,
    pub(crate) epoch: u32,
    pub(crate) slot: u32,
    pub(crate) generation: u32,
}

impl fmt::Display for Handle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "obj-{}-{}-{}-{}", self.session, self.epoch, self.slot, self.generation)
    }
}

/// The text of a [`Handle`] could not be parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandleParseError;

impl fmt::Display for HandleParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("not a handle (expected obj-<session>-<epoch>-<slot>-<generation>)")
    }
}

impl std::error::Error for HandleParseError {}

impl FromStr for Handle {
    type Err = HandleParseError;

    /// Parses the [`Display`](fmt::Display) form, so a handle can travel as text.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let rest = s.strip_prefix("obj-").ok_or(HandleParseError)?;
        let mut parts = rest.split('-').map(|p| {
            if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
                Err(HandleParseError)
            } else {
                p.parse::<u32>().map_err(|_| HandleParseError)
            }
        });
        let mut next = || parts.next().ok_or(HandleParseError).and_then(|r| r);
        let handle = Self { session: next()?, epoch: next()?, slot: next()?, generation: next()? };
        if parts.next().is_some() {
            return Err(HandleParseError);
        }
        Ok(handle)
    }
}

/// `VT_CY`: a signed amount in ten-thousandths, exact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Currency(pub i64);

impl fmt::Display for Currency {
    /// Exact decimal text with four places, for example `-12.3400`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let sign = if self.0 < 0 { "-" } else { "" };
        let abs = self.0.unsigned_abs();
        write!(f, "{sign}{}.{:04}", abs / 10_000, abs % 10_000)
    }
}

/// `VT_DECIMAL`: a 96-bit unsigned integer, a sign and a power-of-ten scale from 0 to 28. The value
/// is `(-1)^negative * mantissa / 10^scale`, exact.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Decimal {
    /// Whether the value is negative.
    pub negative: bool,
    /// Digits after the decimal point, 0 to [`Decimal::MAX_SCALE`].
    pub scale: u8,
    /// The digits, below 2^96.
    pub mantissa: u128,
}

impl Decimal {
    /// The largest scale `VT_DECIMAL` allows.
    pub const MAX_SCALE: u8 = 28;
    /// One past the largest mantissa (2^96).
    pub const MANTISSA_LIMIT: u128 = 1 << 96;

    /// Whether the fields are within `VT_DECIMAL`'s ranges.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        self.scale <= Self::MAX_SCALE && self.mantissa < Self::MANTISSA_LIMIT
    }
}

impl fmt::Display for Decimal {
    /// Exact decimal text, for example `-1.050` for mantissa 1050, scale 3, negative.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let digits = self.mantissa.to_string();
        let scale = usize::from(self.scale);
        let sign = if self.negative && self.mantissa != 0 { "-" } else { "" };
        if scale == 0 {
            return write!(f, "{sign}{digits}");
        }
        let padded = format!("{digits:0>width$}", width = scale.saturating_add(1));
        let split = padded.len().saturating_sub(scale);
        let (int, frac) = padded.split_at(split);
        write!(f, "{sign}{int}.{frac}")
    }
}

/// `VT_DATE`: an OLE Automation date, kept as the raw `f64` so nothing is lost.
///
/// The whole part counts days from 1899-12-30 (negative before it), and the fraction's absolute
/// value is the time of day, so `-1.25` is 1899-12-29 06:00. [`OleDate::to_civil`] and
/// [`OleDate::from_civil`] convert within the range OLE allows, years 100 to 9999, to the
/// millisecond; no time zone is involved.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OleDate(pub f64);

/// A calendar date and time of day with no time zone, as [`OleDate`] converts it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CivilDateTime {
    /// 100 to 9999.
    pub year: i32,
    /// 1 to 12.
    pub month: u8,
    /// 1 to the length of the month.
    pub day: u8,
    /// 0 to 23.
    pub hour: u8,
    /// 0 to 59.
    pub minute: u8,
    /// 0 to 59.
    pub second: u8,
    /// 0 to 999.
    pub millisecond: u16,
}

/// The first day OLE dates allow, 0100-01-01, as an OLE day number.
const OLE_MIN_DAY: i64 = -657_434;
/// The last day OLE dates allow, 9999-12-31, as an OLE day number.
const OLE_MAX_DAY: i64 = 2_958_465;
/// Days from 1970-01-01 to 1899-12-30.
const OLE_EPOCH_UNIX_DAYS: i64 = -25_569;
const MS_PER_DAY: f64 = 86_400_000.0;

/// Days since 1970-01-01 of a proleptic Gregorian date (H. Hinnant's `days_from_civil`).
/// Callers keep the year within 100 to 9999, so no step can overflow `i64`.
#[allow(clippy::arithmetic_side_effects)]
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 };
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The date of a day number since 1970-01-01 (H. Hinnant's `civil_from_days`). Callers keep the
/// day within the OLE range, so no step can overflow `i64`.
#[allow(clippy::arithmetic_side_effects)]
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

impl OleDate {
    /// The calendar date and time, rounded to the millisecond; `None` outside years 100 to 9999
    /// or for a value that is not finite.
    #[must_use]
    #[allow(clippy::arithmetic_side_effects, clippy::cast_possible_truncation)]
    pub fn to_civil(self) -> Option<CivilDateTime> {
        let value = self.0;
        if !value.is_finite() {
            return None;
        }
        let whole = value.trunc();
        // Checked range first, so the casts below are exact and the integer steps cannot overflow.
        if whole < OLE_MIN_DAY as f64 || whole > OLE_MAX_DAY as f64 {
            return None;
        }
        let mut day = whole as i64;
        let mut ms = ((value - whole).abs() * MS_PER_DAY).round() as i64;
        if ms >= 86_400_000 {
            ms -= 86_400_000;
            day += 1;
        }
        if day > OLE_MAX_DAY {
            return None;
        }
        let (year, month, dom) = civil_from_days(day + OLE_EPOCH_UNIX_DAYS);
        Some(CivilDateTime {
            year: i32::try_from(year).ok()?,
            month: u8::try_from(month).ok()?,
            day: u8::try_from(dom).ok()?,
            hour: u8::try_from(ms / 3_600_000).ok()?,
            minute: u8::try_from(ms / 60_000 % 60).ok()?,
            second: u8::try_from(ms / 1000 % 60).ok()?,
            millisecond: u16::try_from(ms % 1000).ok()?,
        })
    }

    /// The OLE date of a calendar date and time; `None` when a field is out of range.
    #[must_use]
    #[allow(clippy::arithmetic_side_effects, clippy::cast_precision_loss)]
    pub fn from_civil(t: CivilDateTime) -> Option<Self> {
        let leap = (t.year % 4 == 0 && t.year % 100 != 0) || t.year % 400 == 0;
        let month_len = match t.month {
            1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
            4 | 6 | 9 | 11 => 30,
            2 if leap => 29,
            2 => 28,
            _ => return None,
        };
        let valid = (100..=9999).contains(&t.year)
            && (1..=month_len).contains(&t.day)
            && t.hour < 24
            && t.minute < 60
            && t.second < 60
            && t.millisecond < 1000;
        if !valid {
            return None;
        }
        // Fields checked above: every step stays far inside `i64` and `f64`'s exact range.
        let day = days_from_civil(i64::from(t.year), i64::from(t.month), i64::from(t.day))
            - OLE_EPOCH_UNIX_DAYS;
        let ms = i64::from(t.hour) * 3_600_000
            + i64::from(t.minute) * 60_000
            + i64::from(t.second) * 1000
            + i64::from(t.millisecond);
        let fraction = ms as f64 / MS_PER_DAY;
        let value = if day >= 0 { day as f64 + fraction } else { day as f64 - fraction };
        Some(Self(value))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn civil(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> CivilDateTime {
        CivilDateTime { year, month, day, hour, minute, second, millisecond: 0 }
    }

    #[test]
    fn ole_dates_known_values() {
        assert_eq!(OleDate(0.0).to_civil(), Some(civil(1899, 12, 30, 0, 0, 0)));
        assert_eq!(OleDate(1.5).to_civil(), Some(civil(1899, 12, 31, 12, 0, 0)));
        assert_eq!(OleDate(-1.25).to_civil(), Some(civil(1899, 12, 29, 6, 0, 0)));
        assert_eq!(OleDate(2.0).to_civil(), Some(civil(1900, 1, 1, 0, 0, 0)));
        assert_eq!(OleDate(25_569.0).to_civil(), Some(civil(1970, 1, 1, 0, 0, 0)));
        assert_eq!(OleDate(36_526.75).to_civil(), Some(civil(2000, 1, 1, 18, 0, 0)));
        assert_eq!(OleDate(-657_434.0).to_civil(), Some(civil(100, 1, 1, 0, 0, 0)));
        assert_eq!(OleDate(2_958_465.0).to_civil(), Some(civil(9999, 12, 31, 0, 0, 0)));
        assert_eq!(OleDate(-657_435.0).to_civil(), None);
        assert_eq!(OleDate(2_958_466.0).to_civil(), None);
        assert_eq!(OleDate(f64::NAN).to_civil(), None);
        // 2000-02-29 exists, 1900-02-29 does not.
        assert_eq!(OleDate::from_civil(civil(2000, 2, 29, 0, 0, 0)), Some(OleDate(36_585.0)));
        assert_eq!(OleDate::from_civil(civil(1900, 2, 29, 0, 0, 0)), None);
        assert_eq!(OleDate::from_civil(civil(99, 12, 31, 0, 0, 0)), None);
        assert_eq!(OleDate::from_civil(civil(1899, 12, 29, 6, 0, 0)), Some(OleDate(-1.25)));
    }

    #[test]
    fn ole_dates_round_trip() {
        for value in [-657_434.0, -1000.5, -1.25, 0.0, 0.999, 45_000.123_456, 2_958_465.999] {
            let t = OleDate(value).to_civil().unwrap();
            let back = OleDate::from_civil(t).unwrap().0;
            assert!((back - value).abs() < 1.0 / 86_400_000.0, "{value} -> {t:?} -> {back}");
        }
        // Rounding up to midnight carries into the next day.
        let almost = OleDate(1.0 - 1e-12).to_civil().unwrap();
        assert_eq!(almost, civil(1899, 12, 31, 0, 0, 0));
    }

    #[test]
    fn currency_and_decimal_text_is_exact() {
        assert_eq!(Currency(123_400).to_string(), "12.3400");
        assert_eq!(Currency(-5).to_string(), "-0.0005");
        assert_eq!(Currency(i64::MIN).to_string(), "-922337203685477.5808");
        let d = Decimal { negative: true, scale: 3, mantissa: 1050 };
        assert_eq!(d.to_string(), "-1.050");
        assert_eq!(Decimal { negative: false, scale: 5, mantissa: 12 }.to_string(), "0.00012");
        assert_eq!(Decimal { negative: true, scale: 0, mantissa: 0 }.to_string(), "0");
        assert!(!Decimal { negative: false, scale: 29, mantissa: 1 }.is_valid());
        assert!(!Decimal { negative: false, scale: 0, mantissa: 1 << 96 }.is_valid());
    }

    #[test]
    fn handles_print_and_parse() {
        let h = Handle { session: 1, epoch: 2, slot: 3, generation: 4 };
        assert_eq!(h.to_string(), "obj-1-2-3-4");
        assert_eq!("obj-1-2-3-4".parse::<Handle>(), Ok(h));
        for bad in
            ["", "obj-1-2-3", "obj-1-2-3-4-5", "obj-1-2-+3-4", "x-1-2-3-4", "obj-1-2-3-99999999999"]
        {
            assert_eq!(bad.parse::<Handle>(), Err(HandleParseError), "{bad}");
        }
    }

    #[test]
    fn missing_is_disp_e_paramnotfound() {
        assert_eq!(MISSING_SCODE, windows::Win32::Foundation::DISP_E_PARAMNOTFOUND.0);
        assert!(
            Value::Array(vec![
                Value::Int(1),
                Value::Object(Handle { session: 0, epoch: 0, slot: 0, generation: 0 })
            ])
            .holds_object()
        );
        assert!(!Value::Array(vec![Value::Int(1)]).holds_object());
        assert!(Value::ObjectArray(Vec::new()).holds_object());
        let one = Value::Object(Handle { session: 0, epoch: 0, slot: 0, generation: 0 });
        let element = ByRefElement::Object;
        assert!(Value::TypedArray { element, items: vec![one] }.holds_object());
        let items = vec![Value::Float(1.0)];
        assert!(!Value::TypedArray { element: ByRefElement::F64, items }.holds_object());
    }
}
