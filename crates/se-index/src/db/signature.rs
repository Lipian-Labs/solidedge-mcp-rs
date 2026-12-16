// SPDX-License-Identifier: MIT OR Apache-2.0
//! Logical members and their canonical signature text.
//!
//! A property declared as a `propget` plus a `propput` / `propputref` (or as a dispinterface
//! property field) becomes one logical member whose access follows from the accessors present.
//!
//! The signature is one compact line per member, rendered from the model:
//!
//! - method: `Spin(Heading: SpinDirection, [Speed: VARIANT], [Twists: long = -1]) -> IDispatch*`;
//!   a method returning nothing has no `-> ...` part;
//! - property: `Count: long`; a property with index parameters: `Item(Index: long): VARIANT`;
//! - event (a member of an interface a coclass lists as `[source]`): `Wobbled(Amount: double)`.
//!
//! A parameter is `Name: Type`, prefixed `out ` or `in out ` for those directions, wrapped in
//! `[...]` when optional, with ` = value` for a default value and `...` before the name of the
//! last parameter of a `vararg` member. Types are written as in the IDL (`BSTR*`,
//! `SAFEARRAY(double)*`).

use crate::idl::{Member, MemberKind, Param, ParamDirection};

use super::text::present;

/// What a logical member is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LogicalKind {
    Method,
    Property,
}

/// The access of a property, from the accessors it declares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Access {
    ReadOnly,
    ReadWrite,
    WriteOnly,
}

impl Access {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read-only",
            Self::ReadWrite => "read-write",
            Self::WriteOnly => "write-only",
        }
    }
}

/// Member flag bits stored in `members.flags`.
pub(crate) const FLAG_RESTRICTED: i64 = 1;
pub(crate) const FLAG_HIDDEN: i64 = 2;
pub(crate) const FLAG_VARARG: i64 = 4;

/// One logical member of an interface.
#[derive(Debug, Clone)]
pub(crate) struct LogicalMember<'a> {
    pub(crate) name: &'a str,
    pub(crate) kind: LogicalKind,
    pub(crate) access: Option<Access>,
    pub(crate) accessors: Vec<&'static str>,
    pub(crate) dispid: Option<i32>,
    /// The property type, or the method's return type; `None` for a method returning nothing.
    pub(crate) value_type: Option<String>,
    pub(crate) params: Vec<&'a Param>,
    pub(crate) flags: i64,
    pub(crate) help_string: Option<&'a str>,
}

fn accessor_name(kind: MemberKind) -> &'static str {
    match kind {
        MemberKind::Method => "method",
        MemberKind::PropGet => "get",
        MemberKind::PropPut => "put",
        MemberKind::PropPutRef => "putref",
        MemberKind::Property => "field",
    }
}

fn flags_of(member: &Member) -> i64 {
    let mut flags = 0;
    if member.flags.restricted {
        flags |= FLAG_RESTRICTED;
    }
    if member.flags.hidden {
        flags |= FLAG_HIDDEN;
    }
    if member.flags.vararg {
        flags |= FLAG_VARARG;
    }
    flags
}

/// Merge an interface's members into logical members, in order of first appearance. Methods and
/// properties of the same name stay apart; accessors of one property merge.
pub(crate) fn logical_members(members: &[Member]) -> Vec<LogicalMember<'_>> {
    // (lower-case name, is property) -> the accessors, in order.
    let mut order: Vec<(String, bool)> = Vec::new();
    let mut groups: Vec<Vec<&Member>> = Vec::new();
    for member in members {
        let is_property = member.kind != MemberKind::Method;
        let key = (member.name.to_lowercase(), is_property);
        if let Some(index) = order.iter().position(|k| *k == key) {
            if let Some(group) = groups.get_mut(index) {
                group.push(member);
            }
        } else {
            order.push(key);
            groups.push(vec![member]);
        }
    }
    groups.into_iter().filter_map(|group| merge(&group)).collect()
}

fn merge<'a>(accessors: &[&'a Member]) -> Option<LogicalMember<'a>> {
    let first = *accessors.first()?;
    let mut flags = 0;
    let mut names: Vec<&'static str> = Vec::new();
    for member in accessors {
        flags |= flags_of(member);
        let name = accessor_name(member.kind);
        if !names.contains(&name) {
            names.push(name);
        }
    }
    let dispid = accessors.iter().find_map(|m| m.dispid);
    let help_string = accessors.iter().find_map(|m| present(m.help_string.as_deref()));
    if first.kind == MemberKind::Method {
        let value_type = (!first.return_type.is_void()).then(|| first.return_type.to_string());
        return Some(LogicalMember {
            name: &first.name,
            kind: LogicalKind::Method,
            access: None,
            accessors: names,
            dispid,
            value_type,
            params: first.params.iter().collect(),
            flags,
            help_string,
        });
    }
    let field = accessors.iter().find(|m| m.kind == MemberKind::Property);
    let get = accessors.iter().find(|m| m.kind == MemberKind::PropGet);
    let put =
        accessors.iter().find(|m| matches!(m.kind, MemberKind::PropPut | MemberKind::PropPutRef));
    let readable = field.is_some() || get.is_some();
    let writable = field.is_some() || put.is_some();
    let access = match (readable, writable) {
        (true, true) => Access::ReadWrite,
        (true, false) => Access::ReadOnly,
        _ => Access::WriteOnly,
    };
    let (value_type, params) = if let Some(source) = field.or(get) {
        (Some(source.return_type.to_string()), source.params.iter().collect())
    } else if let Some(put) = put {
        // The last parameter of a put is the value; the ones before it are indices.
        let (value, indices) = match put.params.split_last() {
            Some((value, indices)) => (Some(value.ty.to_string()), indices.iter().collect()),
            None => (None, Vec::new()),
        };
        (value, indices)
    } else {
        (None, Vec::new())
    };
    Some(LogicalMember {
        name: &first.name,
        kind: LogicalKind::Property,
        access: Some(access),
        accessors: names,
        dispid,
        value_type,
        params,
        flags,
        help_string,
    })
}

/// One parameter in signature form (see the module docs).
pub(crate) fn render_param(param: &Param, variadic: bool) -> String {
    let mut out = String::new();
    match param.direction {
        ParamDirection::In => {}
        ParamDirection::Out => out.push_str("out "),
        ParamDirection::InOut => out.push_str("in out "),
    }
    if variadic {
        out.push_str("...");
    }
    if param.name.is_empty() {
        out.push_str(&param.ty.to_string());
    } else {
        out.push_str(&param.name);
        out.push_str(": ");
        out.push_str(&param.ty.to_string());
    }
    if let Some(default) = &param.default_value {
        out.push_str(" = ");
        out.push_str(default);
    }
    if param.optional { format!("[{out}]") } else { out }
}

fn render_params(params: &[&Param], vararg: bool) -> String {
    let last = params.len().checked_sub(1);
    params
        .iter()
        .enumerate()
        .map(|(i, p)| render_param(p, vararg && Some(i) == last))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The canonical signature of a logical member; `event` renders a method as an event.
pub(crate) fn signature(member: &LogicalMember<'_>, event: bool) -> String {
    let params = render_params(&member.params, member.flags & FLAG_VARARG != 0);
    match member.kind {
        LogicalKind::Method => {
            let mut out = format!("{}({params})", member.name);
            if !event && let Some(ty) = &member.value_type {
                out.push_str(" -> ");
                out.push_str(ty);
            }
            out
        }
        LogicalKind::Property => {
            let ty = member.value_type.as_deref().unwrap_or("VARIANT");
            if member.params.is_empty() {
                format!("{}: {ty}", member.name)
            } else {
                format!("{}({params}): {ty}", member.name)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::idl::{MemberFlags, TypeRef};

    fn member(name: &str, kind: MemberKind, ret: &str, params: Vec<Param>) -> Member {
        Member {
            name: name.into(),
            dispid: Some(7),
            kind,
            return_type: TypeRef::named(ret),
            params,
            returns_hresult: false,
            help_string: Some(" ".into()),
            flags: MemberFlags::default(),
        }
    }

    fn param(name: &str, ty: &str, optional: bool, default: Option<&str>) -> Param {
        Param {
            name: name.into(),
            ty: TypeRef::named(ty),
            direction: ParamDirection::In,
            optional,
            default_value: default.map(Into::into),
        }
    }

    #[test]
    fn put_only_property_is_write_only_and_indexed() {
        let members = [member(
            "Label",
            MemberKind::PropPut,
            "void",
            vec![param("Index", "long", false, None), param("rhs", "BSTR", false, None)],
        )];
        let logical = logical_members(&members);
        assert_eq!(logical.len(), 1);
        assert_eq!(logical[0].access, Some(Access::WriteOnly));
        assert_eq!(logical[0].help_string, None);
        assert_eq!(signature(&logical[0], false), "Label(Index: long): BSTR");
    }

    #[test]
    fn method_signature_with_optional_default_and_out() {
        let mut out = param("Result", "BSTR*", false, None);
        out.direction = ParamDirection::Out;
        let members = [member(
            "Turn",
            MemberKind::Method,
            "double",
            vec![param("Rate", "double", true, Some("2")), out],
        )];
        let logical = logical_members(&members);
        assert_eq!(
            signature(&logical[0], false),
            "Turn([Rate: double = 2], out Result: BSTR*) -> double"
        );
        assert_eq!(signature(&logical[0], true), "Turn([Rate: double = 2], out Result: BSTR*)");
    }
}
