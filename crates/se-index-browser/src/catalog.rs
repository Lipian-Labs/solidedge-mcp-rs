// SPDX-License-Identifier: MIT OR Apache-2.0
//! What the window shows, read from the index: the rows of a type's member table.
//!
//! Nothing here draws. [`member_rows`] turns one type of the index into table rows through the
//! index's own lookups ([`Index::type_by_name`], [`Index::member`]), so the browser shows what
//! the server's lookup tools answer with: a twin group once, a class with the members of its
//! interfaces, events with the classes that fire them.

use se_index::db::{
    Access, DbError, Direction, Index, MemberDetail, MemberKind, MemberSummary, ParamInfo,
    TypeEntry, TypeKind,
};

/// One parameter of a member, as text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParamRow {
    /// The name.
    pub name: String,
    /// The declared type.
    pub type_text: String,
    /// `in`, `out` or `in out`.
    pub direction: &'static str,
    /// `optional`, or empty.
    pub optional: &'static str,
    /// The default value as written, or empty.
    pub default_value: String,
}

/// One row of the member table: a property, method, event, constant or enumeration value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemberRow {
    /// The member name.
    pub name: String,
    /// `property`, `method`, `event`, `constant` or `value`.
    pub kind: &'static str,
    /// `read-only`, `read-write` or `write-only` for a property, else empty.
    pub access: &'static str,
    /// The canonical signature, or empty for a member known only from help.
    pub signature: String,
    /// The return or property type, or empty.
    pub returns: String,
    /// The type that declares it.
    pub declared_in: String,
    /// The dispatch id.
    pub dispid: Option<i32>,
    /// The accessors declared, for example `get put`.
    pub accessors: String,
    /// The parameters, in order.
    pub params: Vec<ParamRow>,
}

/// The word shown for a kind of type.
#[must_use]
pub fn type_kind_label(kind: TypeKind) -> &'static str {
    match kind {
        TypeKind::Interface => "interface",
        TypeKind::Dispinterface => "dispinterface",
        TypeKind::Coclass => "coclass",
        TypeKind::Enum => "enum",
        TypeKind::Alias => "alias",
        TypeKind::Struct => "struct",
        TypeKind::Union => "union",
        TypeKind::Module => "module",
        TypeKind::HelpOnly => "help only",
    }
}

fn member_kind_label(kind: MemberKind) -> &'static str {
    match kind {
        MemberKind::Method => "method",
        MemberKind::Property => "property",
        MemberKind::Event => "event",
        MemberKind::Constant => "constant",
    }
}

fn access_label(access: Option<Access>) -> &'static str {
    match access {
        Some(Access::ReadOnly) => "read-only",
        Some(Access::ReadWrite) => "read-write",
        Some(Access::WriteOnly) => "write-only",
        None => "",
    }
}

fn param_row(param: ParamInfo) -> ParamRow {
    ParamRow {
        name: param.name,
        type_text: param.type_text.unwrap_or_default(),
        direction: match param.direction {
            Some(Direction::In) => "in",
            Some(Direction::Out) => "out",
            Some(Direction::InOut) => "in out",
            None => "",
        },
        optional: if param.optional { "optional" } else { "" },
        default_value: param.default_value.unwrap_or_default(),
    }
}

/// A row with everything the member lookup knows.
fn detailed_row(detail: MemberDetail) -> MemberRow {
    MemberRow {
        name: detail.name,
        kind: member_kind_label(detail.kind),
        // A constant is read-only by nature: the column is for properties.
        access: if detail.kind == MemberKind::Property { access_label(detail.access) } else { "" },
        signature: detail.signature.unwrap_or_default(),
        returns: detail.return_type.unwrap_or_default(),
        declared_in: detail.declared_in,
        dispid: detail.dispid,
        accessors: detail.accessors.join(" "),
        params: detail.params.into_iter().map(param_row).collect(),
    }
}

/// A row from the type's own listing, for a member the lookup by name answers differently
/// (a method and a property of one name).
fn summary_row(summary: MemberSummary) -> MemberRow {
    MemberRow {
        name: summary.name,
        kind: member_kind_label(summary.kind),
        access: access_label(summary.access),
        signature: summary.signature.unwrap_or_default(),
        returns: String::new(),
        declared_in: summary.declared_in,
        dispid: summary.dispid,
        accessors: String::new(),
        params: Vec::new(),
    }
}

/// The member rows of `entry`: its properties, methods, events and constants in the order the
/// index lists them, then its enumeration values. When `entry` was found only through a member
/// (its own name does not hold the search text), only the rows whose name contains `text`,
/// ignoring the case of ASCII letters, are kept.
///
/// # Errors
///
/// [`DbError`] when the index cannot be read.
pub fn member_rows(
    index: &Index,
    entry: &TypeEntry,
    text: &str,
) -> Result<Vec<MemberRow>, DbError> {
    let library = Some(entry.library.as_str());
    let Some(info) = index.type_by_name(&entry.name, library)?.into_iter().next() else {
        return Ok(Vec::new());
    };
    let needle = text.trim().to_ascii_lowercase();
    let keep = |name: &str| {
        entry.name_matched || needle.is_empty() || name.to_ascii_lowercase().contains(&needle)
    };
    let mut rows = Vec::new();
    let members = [info.properties, info.methods, info.events, info.constants];
    for summary in members.into_iter().flatten().filter(|m| keep(&m.name)) {
        let detail = index
            .member(&entry.name, &summary.name, library)?
            .into_iter()
            .find(|d| d.kind == summary.kind);
        rows.push(match detail {
            Some(detail) => detailed_row(detail),
            None => summary_row(summary),
        });
    }
    for value in info.enum_values.into_iter().filter(|v| keep(&v.name)) {
        let number = value.value.map(|n| n.to_string()).unwrap_or_default();
        rows.push(MemberRow {
            signature: format!("{} = {number}", value.name),
            name: value.name,
            kind: "value",
            access: "",
            returns: String::new(),
            declared_in: info.name.clone(),
            dispid: None,
            accessors: String::new(),
            params: Vec::new(),
        });
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use se_index::db::IndexBuilder;
    use se_index::idl::{ParseOptions, parse_idl};

    use super::*;
    use crate::scratch::Scratch;

    /// A twinned dispinterface with a property, an indexed property and a method, and an
    /// enumeration. Invented for this test.
    const IDL: &str = r#"
        [uuid(7A6B5C4D-0000-4000-8000-00000000E001)]
        library WidgetLib {
            typedef [uuid(7A6B5C4D-0000-4000-8000-00000000E002)]
            enum {
                spinLeft = 1,
                spinRight = 2
            } SpinDirection;
            [uuid(7A6B5C4D-0000-4000-8000-00000000E003)]
            dispinterface Widget {
                properties:
                methods:
                    [id(1), propget] long Size();
                    [id(1), propput] void Size([in] long rhs);
                    [id(2)] double Spin(
                        [in] double Turns,
                        [in, optional, defaultvalue(1)] SpinDirection Heading);
            };
        };
    "#;

    /// The index of [`IDL`] and the folder it lives in.
    fn index(name: &str) -> (Scratch, Index) {
        let scratch = Scratch::new(&format!("catalog-{name}"));
        let path = scratch.path().join("index.sqlite");
        let mut builder = IndexBuilder::create(&path).unwrap();
        for library in &parse_idl(IDL, &ParseOptions::default()).unwrap().libraries {
            builder.add_library(library).unwrap();
        }
        builder.finish().unwrap();
        (scratch, Index::open(&path).unwrap())
    }

    fn entry(index: &Index, text: &str, name: &str) -> TypeEntry {
        index.browse_types(text).unwrap().into_iter().find(|e| e.name == name).unwrap()
    }

    #[test]
    fn a_type_found_by_name_lists_every_member_with_its_details() {
        let (_scratch, index) = index("all");
        let rows = member_rows(&index, &entry(&index, "widget", "Widget"), "widget").unwrap();
        let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Size", "Spin"]);

        let size = &rows[0];
        assert_eq!(
            (size.kind, size.access, size.returns.as_str()),
            ("property", "read-write", "long")
        );
        assert_eq!(size.signature, "Size: long");
        assert_eq!(size.dispid, Some(1));
        assert_eq!(size.accessors, "get put");

        let spin = &rows[1];
        assert_eq!((spin.kind, spin.access, spin.returns.as_str()), ("method", "", "double"));
        assert_eq!(
            spin.params,
            [
                ParamRow {
                    name: "Turns".to_owned(),
                    type_text: "double".to_owned(),
                    direction: "in",
                    optional: "",
                    default_value: String::new(),
                },
                ParamRow {
                    name: "Heading".to_owned(),
                    type_text: "SpinDirection".to_owned(),
                    direction: "in",
                    optional: "optional",
                    default_value: "1".to_owned(),
                },
            ]
        );
    }

    #[test]
    fn a_type_found_through_a_member_lists_only_the_matching_members() {
        let (_scratch, index) = index("filtered");
        let found = entry(&index, "SPIN", "Widget");
        assert!(!found.name_matched);
        let rows = member_rows(&index, &found, "SPIN").unwrap();
        assert_eq!(rows.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["Spin"]);
    }

    #[test]
    fn an_enumeration_lists_its_values() {
        let (_scratch, index) = index("enum");
        let rows = member_rows(&index, &entry(&index, "", "SpinDirection"), "").unwrap();
        let shown: Vec<(&str, &str, &str)> =
            rows.iter().map(|r| (r.name.as_str(), r.kind, r.signature.as_str())).collect();
        assert_eq!(
            shown,
            [("spinLeft", "value", "spinLeft = 1"), ("spinRight", "value", "spinRight = 2")]
        );
    }
}
