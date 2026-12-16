// SPDX-License-Identifier: MIT OR Apache-2.0
//! The pure half of the type-library reader: plain Rust values in, [`se_index::idl`] model out.
//!
//! The COM half (`reader.rs`) copies what it needs out of the `TYPEDESC`, `FUNCDESC` and `VARDESC`
//! structures into the `Raw*` values below and hands them here, so every rule that decides what the
//! model looks like is unit-tested without COM. The rules reproduce the logical shape the IDL parser
//! gives the same library as dumped to IDL text (see [`se_index::idl::Member`]).

use se_index::idl::{
    BaseType, Member, MemberFlags, MemberKind, Param, ParamDirection, TypeFlags, TypeRef,
};

/// `VARENUM` values used here (`wtypes.h`). Kept local so the pure half needs no bindings.
pub(crate) mod vt {
    pub(crate) const EMPTY: u16 = 0;
    pub(crate) const NULL: u16 = 1;
    pub(crate) const I2: u16 = 2;
    pub(crate) const I4: u16 = 3;
    pub(crate) const R4: u16 = 4;
    pub(crate) const R8: u16 = 5;
    pub(crate) const CY: u16 = 6;
    pub(crate) const DATE: u16 = 7;
    pub(crate) const BSTR: u16 = 8;
    pub(crate) const DISPATCH: u16 = 9;
    pub(crate) const ERROR: u16 = 10;
    pub(crate) const BOOL: u16 = 11;
    pub(crate) const VARIANT: u16 = 12;
    pub(crate) const UNKNOWN: u16 = 13;
    pub(crate) const DECIMAL: u16 = 14;
    pub(crate) const I1: u16 = 16;
    pub(crate) const UI1: u16 = 17;
    pub(crate) const UI2: u16 = 18;
    pub(crate) const UI4: u16 = 19;
    pub(crate) const I8: u16 = 20;
    pub(crate) const UI8: u16 = 21;
    pub(crate) const INT: u16 = 22;
    pub(crate) const UINT: u16 = 23;
    pub(crate) const VOID: u16 = 24;
    pub(crate) const HRESULT: u16 = 25;
    pub(crate) const PTR: u16 = 26;
    pub(crate) const SAFEARRAY: u16 = 27;
    pub(crate) const CARRAY: u16 = 28;
    pub(crate) const USERDEFINED: u16 = 29;
    pub(crate) const LPSTR: u16 = 30;
    pub(crate) const LPWSTR: u16 = 31;
    pub(crate) const INT_PTR: u16 = 37;
    pub(crate) const UINT_PTR: u16 = 38;
}

/// `TYPEFLAGS` bits (`oaidl.h`).
pub(crate) mod typeflag {
    pub(crate) const CANCREATE: u16 = 0x2;
    pub(crate) const HIDDEN: u16 = 0x10;
    pub(crate) const DUAL: u16 = 0x40;
    pub(crate) const NONEXTENSIBLE: u16 = 0x80;
    pub(crate) const OLEAUTOMATION: u16 = 0x100;
    pub(crate) const RESTRICTED: u16 = 0x200;
}

/// `FUNCFLAGS` bits; the `VARFLAGS` bits for restricted and hidden have the same values.
pub(crate) mod funcflag {
    pub(crate) const RESTRICTED: u16 = 0x1;
    pub(crate) const HIDDEN: u16 = 0x40;
}

/// `VARFLAGS` bits.
pub(crate) mod varflag {
    pub(crate) const HIDDEN: u16 = 0x40;
    pub(crate) const RESTRICTED: u16 = 0x80;
}

/// `PARAMFLAGS` bits.
pub(crate) mod paramflag {
    pub(crate) const IN: u16 = 0x1;
    pub(crate) const OUT: u16 = 0x2;
    pub(crate) const LCID: u16 = 0x4;
    pub(crate) const RETVAL: u16 = 0x8;
    pub(crate) const OPT: u16 = 0x10;
    pub(crate) const HASDEFAULT: u16 = 0x20;
}

/// `INVOKEKIND` values.
pub(crate) mod invoke {
    pub(crate) const PROPERTYGET: i32 = 2;
    pub(crate) const PROPERTYPUT: i32 = 4;
    pub(crate) const PROPERTYPUTREF: i32 = 8;
}

/// `IMPLTYPEFLAGS` bits.
pub(crate) mod impltypeflag {
    pub(crate) const DEFAULT: i32 = 0x1;
    pub(crate) const SOURCE: i32 = 0x2;
    pub(crate) const RESTRICTED: i32 = 0x4;
}

/// The longest single string copied out of a type library (a name, help string, string constant
/// or default value), in UTF-16 code units: 64 Ki. Real help strings stay in the low thousands.
pub const MAX_STRING_UNITS: u64 = 64 * 1024;

/// The most type descriptions read from one library: 64 Ki. Real libraries hold a few thousand at
/// most.
pub const MAX_TYPES_PER_LIBRARY: u64 = 64 * 1024;

/// The most members (functions plus variables, enum values or module constants) read from one
/// type description: 16 Ki.
pub const MAX_MEMBERS_PER_TYPE: u64 = 16 * 1024;

/// The most parameters read for one function: 1 Ki. Automation calls use a few dozen at most.
pub const MAX_PARAMS_PER_MEMBER: u64 = 1024;

/// The most interfaces read for one coclass: 1 Ki.
pub const MAX_INTERFACES_PER_COCLASS: u64 = 1024;

/// The most string data copied out of one library, counted as UTF-16 bytes (two per code unit)
/// over every string the reader copies: 256 MiB, far above the tens of MiB a large library needs.
pub const MAX_LIBRARY_STRING_BYTES: u64 = 256 * 1024 * 1024;

/// A count or size over one of the caps above.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OverCap {
    /// What was counted, for example `parameters of a member`.
    pub(crate) what: &'static str,
    /// The size found.
    pub(crate) size: u64,
    /// The cap it broke.
    pub(crate) limit: u64,
}

/// Checks a count or size against its cap before anything is read or allocated for it.
pub(crate) fn within(what: &'static str, size: u64, limit: u64) -> Result<(), OverCap> {
    if size > limit { Err(OverCap { what, size, limit }) } else { Ok(()) }
}

/// The running total of string data copied out of one library, against
/// [`MAX_LIBRARY_STRING_BYTES`] (or another limit in tests).
#[derive(Debug)]
pub(crate) struct StringBudget {
    used: u64,
    limit: u64,
}

impl StringBudget {
    /// A budget of `limit` UTF-16 bytes.
    pub(crate) fn new(limit: u64) -> Self {
        Self { used: 0, limit }
    }

    /// The UTF-16 bytes copied so far.
    #[cfg(test)]
    pub(crate) fn used(&self) -> u64 {
        self.used
    }

    /// Copies one string, after checking its length against [`MAX_STRING_UNITS`] and the running
    /// total against the budget. Every string the reader copies out of COM memory goes through
    /// here; `units` is borrowed (a `BSTR` derefs to its UTF-16 units without copying), so nothing
    /// is copied before both checks pass. Unpaired surrogates become U+FFFD.
    pub(crate) fn copy(&mut self, units: &[u16]) -> Result<String, OverCap> {
        let len = u64::try_from(units.len()).unwrap_or(u64::MAX);
        within("string length (UTF-16 units)", len, MAX_STRING_UNITS)?;
        let total = self.used.saturating_add(len.saturating_mul(2));
        within("string data in the library (UTF-16 bytes)", total, self.limit)?;
        self.used = total;
        Ok(String::from_utf16_lossy(units))
    }
}

/// The `IUnknown` and `IDispatch` members dropped as plumbing when `restricted`, as the IDL parser
/// does by default.
const PLUMBING: [&str; 7] = [
    "QueryInterface",
    "AddRef",
    "Release",
    "GetTypeInfoCount",
    "GetTypeInfo",
    "GetIDsOfNames",
    "Invoke",
];

/// The name the IDL dump gives a property-put parameter the type library leaves unnamed.
const UNNAMED_PUT_PARAM: &str = "rhs";

/// A `TYPEDESC` tree copied out of COM memory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RawType {
    /// A base `VARENUM` (`VT_I4`, `VT_BSTR`, ...) without pointers.
    Vt(u16),
    /// `VT_PTR` to the inner type.
    Ptr(Box<RawType>),
    /// `VT_SAFEARRAY` of the inner type.
    SafeArray(Box<RawType>),
    /// `VT_CARRAY` of the inner type with its dimensions.
    CArray(Box<RawType>, Vec<u32>),
    /// `VT_USERDEFINED`, already resolved to the referenced type's name.
    UserDefined(String),
}

/// A constant value (a parameter default, an enum or module constant) copied out of a `VARIANT`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RawValue {
    /// A signed integer of any width, `VT_BOOL` as its stored `0`/`-1` included.
    Int(i64),
    /// An unsigned integer of any width.
    UInt(u64),
    /// `VT_R4` or `VT_R8`.
    Float(f64),
    /// `VT_BSTR`.
    Str(String),
    /// `VT_EMPTY` or `VT_NULL`.
    Empty,
    /// Any other `VARENUM`; the value is not rendered.
    Other(u16),
}

/// One parameter of a [`RawFunc`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RawParam {
    /// The name from `GetNames`; empty when the library has none.
    pub(crate) name: String,
    /// The declared type.
    pub(crate) ty: RawType,
    /// `PARAMFLAGS` bits.
    pub(crate) flags: u16,
    /// The default value when `PARAMFLAG_FHASDEFAULT` is set.
    pub(crate) default: Option<RawValue>,
}

/// A `FUNCDESC` with its names and help string, copied out of COM memory.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RawFunc {
    /// The member name.
    pub(crate) name: String,
    /// `FUNCDESC::memid`.
    pub(crate) memid: i32,
    /// `FUNCDESC::invkind`.
    pub(crate) invkind: i32,
    /// `FUNCDESC::wFuncFlags`.
    pub(crate) flags: u16,
    /// `FUNCDESC::cParamsOpt`; `-1` marks a `vararg` function.
    pub(crate) params_opt: i16,
    /// The declared return type.
    pub(crate) ret: RawType,
    /// The declared parameters in order.
    pub(crate) params: Vec<RawParam>,
    /// The help string, if any.
    pub(crate) help: Option<String>,
}

/// The shape of the interface a member belongs to, which decides how it is rewritten.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Owner {
    /// A pure `dispinterface`: the declaration already has the late-bound shape.
    Dispinterface,
    /// The vtable side of a `dual` interface: `HRESULT` rewritten, dispatch ids kept.
    DualInterface,
    /// A vtable-only `interface`: `HRESULT` rewritten; it has no dispatch ids.
    Interface,
}

/// The IDL spelling of a base `VARENUM`, as the type model writes it. `VT_DISPATCH` and
/// `VT_UNKNOWN` carry their own pointer level, as in `IDispatch*`.
pub(crate) fn vt_type(vt_value: u16) -> TypeRef {
    let name = match vt_value {
        vt::EMPTY => "EMPTY",
        vt::NULL => "NULL",
        vt::I2 => "short",
        vt::I4 => "long",
        vt::R4 => "single",
        vt::R8 => "double",
        vt::CY => "CURRENCY",
        vt::DATE => "DATE",
        vt::BSTR => "BSTR",
        vt::DISPATCH => return TypeRef { pointer_depth: 1, ..TypeRef::named("IDispatch") },
        vt::ERROR => "SCODE",
        vt::BOOL => "VARIANT_BOOL",
        vt::VARIANT => "VARIANT",
        vt::UNKNOWN => return TypeRef { pointer_depth: 1, ..TypeRef::named("IUnknown") },
        vt::DECIMAL => "DECIMAL",
        vt::I1 => "char",
        vt::UI1 => "unsigned char",
        vt::UI2 => "unsigned short",
        vt::UI4 => "unsigned long",
        vt::I8 => "int64",
        vt::UI8 => "uint64",
        vt::INT => "int",
        vt::UINT => "unsigned int",
        vt::VOID => "void",
        vt::HRESULT => "HRESULT",
        vt::LPSTR => "LPSTR",
        vt::LPWSTR => "LPWSTR",
        vt::INT_PTR => "INT_PTR",
        vt::UINT_PTR => "UINT_PTR",
        other => return TypeRef::named(&format!("VT_{other}")),
    };
    TypeRef::named(name)
}

/// Converts a `TYPEDESC` tree to the model's [`TypeRef`]. A C array keeps only its element type,
/// as the IDL parser drops the `[n]` suffix of a declarator.
pub(crate) fn type_ref(raw: &RawType) -> TypeRef {
    match raw {
        RawType::Vt(value) => vt_type(*value),
        RawType::Ptr(inner) => {
            let inner = type_ref(inner);
            TypeRef { pointer_depth: inner.pointer_depth.saturating_add(1), base: inner.base }
        }
        RawType::SafeArray(inner) => {
            TypeRef { base: BaseType::SafeArray(Box::new(type_ref(inner))), pointer_depth: 0 }
        }
        RawType::CArray(inner, _) => type_ref(inner),
        RawType::UserDefined(name) => TypeRef::named(name),
    }
}

/// Maps `TYPEATTR::wTypeFlags` to the model's flags. `noncreatable` is the absence of
/// `TYPEFLAG_FCANCREATE` and applies to coclasses only.
pub(crate) fn type_flags(bits: u16, is_coclass: bool) -> TypeFlags {
    let has = |flag: u16| bits & flag != 0;
    TypeFlags {
        dual: has(typeflag::DUAL),
        oleautomation: has(typeflag::OLEAUTOMATION),
        hidden: has(typeflag::HIDDEN),
        restricted: has(typeflag::RESTRICTED),
        nonextensible: has(typeflag::NONEXTENSIBLE),
        noncreatable: is_coclass && !has(typeflag::CANCREATE),
    }
}

/// Maps `FUNCDESC::wFuncFlags` and `cParamsOpt` to the model's member flags.
pub(crate) fn func_flags(bits: u16, params_opt: i16) -> MemberFlags {
    MemberFlags {
        restricted: bits & funcflag::RESTRICTED != 0,
        hidden: bits & funcflag::HIDDEN != 0,
        vararg: params_opt == -1,
    }
}

/// Maps `VARDESC::wVarFlags` to the model's member flags.
pub(crate) fn var_flags(bits: u16) -> MemberFlags {
    MemberFlags {
        restricted: bits & varflag::RESTRICTED != 0,
        hidden: bits & varflag::HIDDEN != 0,
        vararg: false,
    }
}

/// Maps `FUNCDESC::invkind` to the member kind.
pub(crate) fn member_kind(invkind: i32) -> MemberKind {
    match invkind {
        invoke::PROPERTYGET => MemberKind::PropGet,
        invoke::PROPERTYPUT => MemberKind::PropPut,
        invoke::PROPERTYPUTREF => MemberKind::PropPutRef,
        _ => MemberKind::Method,
    }
}

/// Maps `PARAMFLAGS` to a direction: in and out is in-out, out alone is out, anything else
/// (in alone, or no flag at all) is in.
pub(crate) fn param_direction(flags: u16) -> ParamDirection {
    match (flags & paramflag::IN != 0, flags & paramflag::OUT != 0) {
        (true, true) => ParamDirection::InOut,
        (false, true) => ParamDirection::Out,
        _ => ParamDirection::In,
    }
}

/// Renders a constant as the IDL text writes it: integers in decimal, strings quoted with `\` and
/// `"` escaped. `None` for a value with no IDL spelling.
pub(crate) fn render_value(value: &RawValue) -> Option<String> {
    match value {
        RawValue::Int(v) => Some(v.to_string()),
        RawValue::UInt(v) => Some(v.to_string()),
        RawValue::Float(v) => Some(v.to_string()),
        RawValue::Str(s) => {
            let mut out = String::with_capacity(s.len().saturating_add(2));
            out.push('"');
            for c in s.chars() {
                if matches!(c, '"' | '\\') {
                    out.push('\\');
                }
                out.push(c);
            }
            out.push('"');
            Some(out)
        }
        RawValue::Empty => Some("0".to_owned()),
        RawValue::Other(_) => None,
    }
}

/// The value of an enum constant under the model's rule: COM stores enum constants as 32-bit
/// signed integers, so an unsigned value from `0x80000000` to `0xFFFFFFFF` reads as negative.
/// `None` for a non-integer value.
pub(crate) fn enum_value(value: &RawValue) -> Option<i64> {
    match value {
        RawValue::Int(v) => Some(*v),
        RawValue::UInt(v) => match u32::try_from(*v) {
            Ok(small) => Some(i64::from(i32::from_ne_bytes(small.to_ne_bytes()))),
            Err(_) => i64::try_from(*v).ok(),
        },
        RawValue::Float(_) | RawValue::Str(_) | RawValue::Empty | RawValue::Other(_) => None,
    }
}

/// Formats a GUID the way the IDL `uuid(...)` attribute writes it: upper-case hex, no braces.
pub(crate) fn format_guid(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> String {
    let [a, b, c, d, e, f, g, h] = data4;
    format!(
        "{data1:08X}-{data2:04X}-{data3:04X}-{a:02X}{b:02X}-{c:02X}{d:02X}{e:02X}{f:02X}{g:02X}{h:02X}"
    )
}

/// `true` for an all-zero GUID, which the IDL dump leaves out.
pub(crate) fn is_null_guid(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> bool {
    data1 == 0 && data2 == 0 && data3 == 0 && data4 == [0; 8]
}

/// An empty help string counts as none, as the IDL dump omits `helpstring("")`.
pub(crate) fn help_string(text: String) -> Option<String> {
    (!text.is_empty()).then_some(text)
}

/// Gives each parameter a name from `names` (the parameter names `GetNames` returned, without the
/// member name), in order. A property put or put-reference whose last parameter has no name gets
/// `rhs`, as the IDL dump writes it.
pub(crate) fn name_params(invkind: i32, count: usize, names: &[String]) -> Vec<String> {
    let put = matches!(invkind, invoke::PROPERTYPUT | invoke::PROPERTYPUTREF);
    let mut out: Vec<String> = names.iter().take(count).cloned().collect();
    while out.len() < count {
        let last = out.len().saturating_add(1) == count;
        out.push(if put && last { UNNAMED_PUT_PARAM.to_owned() } else { String::new() });
    }
    out
}

/// Rewrites a function to the model's logical, late-bound shape (see [`Member`]): on a vtable
/// interface a function returning `HRESULT` returns its first `retval` parameter's pointee, or
/// `void`; `lcid` parameters are dropped everywhere. A vtable-only interface has no dispatch ids.
pub(crate) fn logical_member(raw: RawFunc, owner: Owner) -> Member {
    let declared = type_ref(&raw.ret);
    let hresult = owner != Owner::Dispinterface && declared == TypeRef::named("HRESULT");
    let mut logical_return = None;
    let mut params = Vec::with_capacity(raw.params.len());
    for param in raw.params {
        if param.flags & paramflag::LCID != 0 {
            continue;
        }
        let ty = type_ref(&param.ty);
        if hresult && param.flags & paramflag::RETVAL != 0 && logical_return.is_none() {
            logical_return = Some(ty.pointee());
            continue;
        }
        let default_value = if param.flags & paramflag::HASDEFAULT != 0 {
            param.default.as_ref().and_then(render_value)
        } else {
            None
        };
        params.push(Param {
            name: param.name,
            ty,
            direction: param_direction(param.flags),
            optional: param.flags & paramflag::OPT != 0 || default_value.is_some(),
            default_value,
        });
    }
    Member {
        name: raw.name,
        dispid: (owner != Owner::Interface).then_some(raw.memid),
        kind: member_kind(raw.invkind),
        return_type: if hresult { logical_return.unwrap_or_else(TypeRef::void) } else { declared },
        params,
        returns_hresult: hresult,
        help_string: raw.help,
        flags: func_flags(raw.flags, raw.params_opt),
    }
}

/// `true` for the restricted `IUnknown`/`IDispatch` members the model leaves out.
pub(crate) fn is_plumbing(member: &Member) -> bool {
    member.flags.restricted && PLUMBING.contains(&member.name.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ptr(inner: RawType) -> RawType {
        RawType::Ptr(Box::new(inner))
    }

    fn param(name: &str, ty: RawType, flags: u16) -> RawParam {
        RawParam { name: name.to_owned(), ty, flags, default: None }
    }

    fn func(name: &str, invkind: i32, ret: RawType, params: Vec<RawParam>) -> RawFunc {
        RawFunc {
            name: name.to_owned(),
            memid: 7,
            invkind,
            flags: 0,
            params_opt: 0,
            ret,
            params,
            help: Some("Does a thing.".to_owned()),
        }
    }

    fn utf16(text: &str) -> Vec<u16> {
        text.encode_utf16().collect()
    }

    #[test]
    fn caps_reject_only_what_is_over_the_limit() {
        assert_eq!(within("things", 0, 3), Ok(()));
        assert_eq!(within("things", 3, 3), Ok(()));
        assert_eq!(within("things", 4, 3), Err(OverCap { what: "things", size: 4, limit: 3 }));
        assert_eq!(within("x", u64::MAX, MAX_TYPES_PER_LIBRARY).unwrap_err().size, u64::MAX);
        // An `i16` parameter count and a `u16` member or interface count can exceed their caps.
        assert!(within("p", u64::from(i16::MAX.unsigned_abs()), MAX_PARAMS_PER_MEMBER).is_err());
        assert!(within("m", u64::from(u16::MAX), MAX_MEMBERS_PER_TYPE).is_err());
        assert!(within("i", u64::from(u16::MAX), MAX_INTERFACES_PER_COCLASS).is_err());
    }

    #[test]
    fn string_budget_copies_and_counts_utf16_bytes() {
        let mut budget = StringBudget::new(1_000);
        assert_eq!(budget.copy(&utf16("Gadget")).as_deref(), Ok("Gadget"));
        assert_eq!(budget.used(), 12);
        assert_eq!(budget.copy(&[]).as_deref(), Ok(""));
        assert_eq!(budget.used(), 12);
        // An unpaired surrogate is replaced, not an error.
        assert_eq!(budget.copy(&[0x61, 0xD800]).as_deref(), Ok("a\u{FFFD}"));
        assert_eq!(budget.used(), 16);
    }

    #[test]
    fn string_budget_refuses_a_long_string_before_copying() {
        let mut budget = StringBudget::new(u64::MAX);
        let cap = usize::try_from(MAX_STRING_UNITS).unwrap();
        assert!(budget.copy(&vec![0x41; cap]).is_ok());
        let error = budget.copy(&vec![0x41; cap + 1]).unwrap_err();
        assert_eq!(error.size, MAX_STRING_UNITS + 1);
        assert_eq!(error.limit, MAX_STRING_UNITS);
        // The refused string is not counted.
        assert_eq!(budget.used(), MAX_STRING_UNITS * 2);
    }

    #[test]
    fn string_budget_refuses_the_string_that_crosses_the_total() {
        let mut budget = StringBudget::new(10);
        assert!(budget.copy(&utf16("abcd")).is_ok());
        let error = budget.copy(&utf16("xyz")).unwrap_err();
        assert_eq!(error, OverCap { what: error.what, size: 14, limit: 10 });
        assert_eq!(budget.used(), 8);
        assert!(budget.copy(&utf16("x")).is_ok());
        assert_eq!(budget.used(), 10);
    }

    #[test]
    fn base_types_are_spelled_as_in_idl() {
        assert_eq!(vt_type(vt::I4).to_string(), "long");
        assert_eq!(vt_type(vt::I2).to_string(), "short");
        assert_eq!(vt_type(vt::R8).to_string(), "double");
        assert_eq!(vt_type(vt::R4).to_string(), "single");
        assert_eq!(vt_type(vt::BSTR).to_string(), "BSTR");
        assert_eq!(vt_type(vt::BOOL).to_string(), "VARIANT_BOOL");
        assert_eq!(vt_type(vt::VARIANT).to_string(), "VARIANT");
        assert_eq!(vt_type(vt::UI4).to_string(), "unsigned long");
        assert_eq!(vt_type(vt::UI1).to_string(), "unsigned char");
        assert_eq!(vt_type(vt::VOID).to_string(), "void");
        assert_eq!(vt_type(vt::HRESULT).to_string(), "HRESULT");
        assert_eq!(
            vt_type(vt::DISPATCH),
            TypeRef { pointer_depth: 1, ..TypeRef::named("IDispatch") }
        );
        assert_eq!(vt_type(vt::UNKNOWN).to_string(), "IUnknown*");
        assert_eq!(vt_type(200).to_string(), "VT_200");
    }

    #[test]
    fn pointers_safearrays_and_user_types() {
        assert_eq!(type_ref(&ptr(ptr(RawType::Vt(vt::BSTR)))).to_string(), "BSTR**");
        assert_eq!(type_ref(&ptr(RawType::Vt(vt::DISPATCH))).to_string(), "IDispatch**");
        let array = RawType::SafeArray(Box::new(RawType::Vt(vt::R8)));
        assert_eq!(
            type_ref(&array),
            TypeRef {
                base: BaseType::SafeArray(Box::new(TypeRef::named("double"))),
                pointer_depth: 0
            }
        );
        assert_eq!(type_ref(&ptr(array)).to_string(), "SAFEARRAY(double)*");
        let user = ptr(RawType::UserDefined("Gadget".to_owned()));
        assert_eq!(type_ref(&user).to_string(), "Gadget*");
        let carray = RawType::CArray(Box::new(RawType::Vt(vt::I2)), vec![4]);
        assert_eq!(type_ref(&carray).to_string(), "short");
    }

    #[test]
    fn type_flags_map_bit_by_bit() {
        let bits = typeflag::DUAL | typeflag::OLEAUTOMATION | typeflag::HIDDEN;
        assert_eq!(
            type_flags(bits, false),
            TypeFlags { dual: true, oleautomation: true, hidden: true, ..TypeFlags::default() }
        );
        let bits = typeflag::RESTRICTED | typeflag::NONEXTENSIBLE;
        assert_eq!(
            type_flags(bits, false),
            TypeFlags { restricted: true, nonextensible: true, ..TypeFlags::default() }
        );
        // An interface never reads as noncreatable; a coclass without FCANCREATE does.
        assert!(!type_flags(0, false).noncreatable);
        assert!(type_flags(0, true).noncreatable);
        assert!(!type_flags(typeflag::CANCREATE, true).noncreatable);
    }

    #[test]
    fn member_flags_and_kinds() {
        assert_eq!(
            func_flags(funcflag::RESTRICTED | funcflag::HIDDEN, 0),
            MemberFlags { restricted: true, hidden: true, vararg: false }
        );
        assert!(func_flags(0, -1).vararg);
        assert!(!func_flags(0, 2).vararg);
        assert_eq!(
            var_flags(varflag::HIDDEN),
            MemberFlags { restricted: false, hidden: true, vararg: false }
        );
        assert!(var_flags(varflag::RESTRICTED).restricted);
        assert_eq!(member_kind(1), MemberKind::Method);
        assert_eq!(member_kind(2), MemberKind::PropGet);
        assert_eq!(member_kind(4), MemberKind::PropPut);
        assert_eq!(member_kind(8), MemberKind::PropPutRef);
    }

    #[test]
    fn directions() {
        assert_eq!(param_direction(0), ParamDirection::In);
        assert_eq!(param_direction(paramflag::IN), ParamDirection::In);
        assert_eq!(param_direction(paramflag::OUT), ParamDirection::Out);
        assert_eq!(param_direction(paramflag::IN | paramflag::OUT), ParamDirection::InOut);
        assert_eq!(param_direction(paramflag::OUT | paramflag::RETVAL), ParamDirection::Out);
    }

    #[test]
    fn values_render_as_idl_text() {
        assert_eq!(render_value(&RawValue::Int(-1)).as_deref(), Some("-1"));
        assert_eq!(render_value(&RawValue::UInt(42)).as_deref(), Some("42"));
        assert_eq!(render_value(&RawValue::Float(0.5)).as_deref(), Some("0.5"));
        assert_eq!(render_value(&RawValue::Str(String::new())).as_deref(), Some("\"\""));
        assert_eq!(
            render_value(&RawValue::Str("a \"b\" \\c".to_owned())).as_deref(),
            Some(r#""a \"b\" \\c""#)
        );
        assert_eq!(render_value(&RawValue::Empty).as_deref(), Some("0"));
        assert_eq!(render_value(&RawValue::Other(vt::DISPATCH)), None);
    }

    #[test]
    fn enum_values_follow_the_32_bit_rule() {
        assert_eq!(enum_value(&RawValue::Int(5)), Some(5));
        assert_eq!(enum_value(&RawValue::Int(-3)), Some(-3));
        assert_eq!(enum_value(&RawValue::UInt(0x7FFF_FFFF)), Some(2_147_483_647));
        assert_eq!(enum_value(&RawValue::UInt(0x8000_0000)), Some(-2_147_483_648));
        assert_eq!(enum_value(&RawValue::UInt(0xFFFF_FFFC)), Some(-4));
        assert_eq!(enum_value(&RawValue::UInt(0x1_0000_0000)), Some(4_294_967_296));
        assert_eq!(enum_value(&RawValue::Str("x".to_owned())), None);
    }

    #[test]
    fn guids_are_upper_case_without_braces() {
        let data4 = [0x80, 0x00, 0x00, 0xAA, 0x00, 0x6D, 0x2E, 0xA4];
        assert_eq!(
            format_guid(0x0000_0001, 0x0002, 0x0003, data4),
            "00000001-0002-0003-8000-00AA006D2EA4"
        );
        assert!(is_null_guid(0, 0, 0, [0; 8]));
        assert!(!is_null_guid(0, 0, 0, data4));
    }

    #[test]
    fn empty_help_is_none() {
        assert_eq!(help_string(String::new()), None);
        assert_eq!(help_string(" ".to_owned()).as_deref(), Some(" "));
    }

    #[test]
    fn unnamed_put_parameter_is_rhs() {
        let names = ["Index".to_owned()];
        assert_eq!(name_params(invoke::PROPERTYPUT, 2, &names), ["Index", "rhs"]);
        assert_eq!(name_params(invoke::PROPERTYPUTREF, 1, &[]), ["rhs"]);
        assert_eq!(name_params(1, 2, &names), ["Index", ""]);
        assert_eq!(name_params(invoke::PROPERTYGET, 1, &["A".to_owned(), "B".to_owned()]), ["A"]);
    }

    #[test]
    fn vtable_member_is_rewritten_to_the_logical_shape() {
        let raw = func(
            "Girth",
            invoke::PROPERTYGET,
            RawType::Vt(vt::HRESULT),
            vec![
                param("Index", RawType::Vt(vt::VARIANT), paramflag::IN),
                param("locale", RawType::Vt(vt::I4), paramflag::IN | paramflag::LCID),
                param("value", ptr(RawType::Vt(vt::I4)), paramflag::OUT | paramflag::RETVAL),
            ],
        );
        let member = logical_member(raw, Owner::DualInterface);
        assert_eq!(member.name, "Girth");
        assert_eq!(member.dispid, Some(7));
        assert_eq!(member.kind, MemberKind::PropGet);
        assert_eq!(member.return_type, TypeRef::named("long"));
        assert!(member.returns_hresult);
        assert_eq!(
            member.params,
            vec![Param {
                name: "Index".to_owned(),
                ty: TypeRef::named("VARIANT"),
                direction: ParamDirection::In,
                optional: false,
                default_value: None,
            }]
        );
        assert_eq!(member.help_string.as_deref(), Some("Does a thing."));
    }

    #[test]
    fn hresult_without_retval_returns_void_and_vtable_only_has_no_dispid() {
        let raw = func("Reset", 1, RawType::Vt(vt::HRESULT), Vec::new());
        let member = logical_member(raw, Owner::Interface);
        assert!(member.return_type.is_void());
        assert!(member.returns_hresult);
        assert_eq!(member.dispid, None);
    }

    #[test]
    fn dispinterface_member_is_kept_as_declared() {
        let out = param("result", ptr(RawType::Vt(vt::I4)), paramflag::OUT | paramflag::RETVAL);
        let raw = func("Spin", 1, RawType::Vt(vt::HRESULT), vec![out]);
        let member = logical_member(raw, Owner::Dispinterface);
        assert_eq!(member.return_type.to_string(), "HRESULT");
        assert!(!member.returns_hresult);
        assert_eq!(member.params.len(), 1);
        assert_eq!(member.params[0].direction, ParamDirection::Out);
        assert_eq!(member.params[0].ty.to_string(), "long*");
    }

    #[test]
    fn optional_and_default_parameters() {
        let mut with_default =
            param("Count", RawType::Vt(vt::I4), paramflag::IN | paramflag::HASDEFAULT);
        with_default.default = Some(RawValue::Int(-1));
        let mut flagged_without_value =
            param("Label", RawType::Vt(vt::BSTR), paramflag::IN | paramflag::HASDEFAULT);
        flagged_without_value.default = None;
        let raw = func(
            "Make",
            1,
            RawType::Vt(vt::VOID),
            vec![
                param("Hint", RawType::Vt(vt::VARIANT), paramflag::IN | paramflag::OPT),
                with_default,
                flagged_without_value,
            ],
        );
        let member = logical_member(raw, Owner::Dispinterface);
        assert!(member.params[0].optional);
        assert_eq!(member.params[0].default_value, None);
        assert!(member.params[1].optional);
        assert_eq!(member.params[1].default_value.as_deref(), Some("-1"));
        assert!(!member.params[2].optional);
        assert_eq!(member.return_type, TypeRef::void());
    }

    #[test]
    fn plumbing_is_recognised_only_when_restricted() {
        let mut raw = func("QueryInterface", 1, RawType::Vt(vt::VOID), Vec::new());
        raw.flags = funcflag::RESTRICTED;
        assert!(is_plumbing(&logical_member(raw.clone(), Owner::Dispinterface)));
        raw.flags = 0;
        assert!(!is_plumbing(&logical_member(raw, Owner::Dispinterface)));
        let mut other = func("Spin", 1, RawType::Vt(vt::VOID), Vec::new());
        other.flags = funcflag::RESTRICTED;
        assert!(!is_plumbing(&logical_member(other, Owner::Dispinterface)));
    }
}
