// SPDX-License-Identifier: MIT OR Apache-2.0
//! The typed data an IDL file parses into.

use std::fmt;

/// Everything one IDL source yielded: its libraries and the constructs that were skipped.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ParsedIdl {
    /// The `library` blocks, in source order.
    pub libraries: Vec<Library>,
    /// Constructs that were skipped or only partly understood, in source order.
    pub diagnostics: Vec<Diagnostic>,
}

/// A construct the parser skipped or could only partly read. Parsing went on past it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// The 1-based line where the construct starts.
    pub line: u32,
    /// A short reason, for example `unknown library item 'foo'; skipped`.
    pub message: String,
}

/// A `library Name { ... }` block: one type library.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Library {
    /// The library name.
    pub name: String,
    /// The `uuid(...)` attribute, as written (without the parentheses).
    pub uuid: Option<String>,
    /// The `version(...)` attribute, as written, for example `1.0`.
    pub version: Option<String>,
    /// The `helpstring(...)` attribute.
    pub help_string: Option<String>,
    /// The type libraries named by `importlib("...")`.
    pub imports: Vec<String>,
    /// The types the library defines, in source order. Forward declarations are not listed.
    pub types: Vec<TypeDef>,
}

/// One type a library defines.
#[derive(Debug, Clone, PartialEq)]
pub enum TypeDef {
    /// An `interface` or a `dispinterface` (see [`Interface::kind`]).
    Interface(Interface),
    /// A `coclass`: a creatable class and the interfaces it implements.
    Coclass(Coclass),
    /// An `enum`, usually written as `typedef enum { ... } Name;`.
    Enum(Enum),
    /// A `typedef` that names another type.
    Alias(Alias),
    /// A `struct` or `union`, kept by name only.
    Record(Record),
    /// A `module` block with constants.
    Module(Module),
}

impl TypeDef {
    /// The name of the type.
    #[must_use]
    pub fn name(&self) -> &str {
        match self {
            Self::Interface(t) => &t.name,
            Self::Coclass(t) => &t.name,
            Self::Enum(t) => &t.name,
            Self::Alias(t) => &t.name,
            Self::Record(t) => &t.name,
            Self::Module(t) => &t.name,
        }
    }
}

/// Whether an [`Interface`] was declared with `interface` or `dispinterface`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InterfaceKind {
    /// A vtable (`interface`) declaration; with the `dual` flag it is reachable late-bound too.
    Interface,
    /// A `dispinterface`: reachable only through `IDispatch`.
    Dispinterface,
}

/// Flags from a type's attribute list. Attributes not listed here are ignored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TypeFlags {
    /// `dual`: the interface is reachable both through its vtable and through `IDispatch`.
    pub dual: bool,
    /// `oleautomation`: the interface uses only Automation-compatible types.
    pub oleautomation: bool,
    /// `hidden`: browsers should not show the type.
    pub hidden: bool,
    /// `restricted`: the type is not meant for macro languages.
    pub restricted: bool,
    /// `nonextensible`: the `IDispatch` implementation has no members beyond the listed ones.
    pub nonextensible: bool,
    /// `noncreatable`: the coclass cannot be created with `CoCreateInstance`.
    pub noncreatable: bool,
}

/// An `interface` or `dispinterface`.
#[derive(Debug, Clone, PartialEq)]
pub struct Interface {
    /// The interface name.
    pub name: String,
    /// `interface` or `dispinterface`.
    pub kind: InterfaceKind,
    /// The `uuid(...)` attribute, as written.
    pub uuid: Option<String>,
    /// The base interface after `:`; for the `dispinterface X { interface Y; }` form, `Y`.
    pub base: Option<String>,
    /// The `helpstring(...)` attribute.
    pub help_string: Option<String>,
    /// Flags from the attribute list.
    pub flags: TypeFlags,
    /// The members in source order. `IUnknown`/`IDispatch` plumbing is dropped unless
    /// [`ParseOptions::keep_plumbing`](super::ParseOptions::keep_plumbing) is set.
    pub members: Vec<Member>,
}

/// What a member is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MemberKind {
    /// A plain method.
    Method,
    /// `propget`: reads a property.
    PropGet,
    /// `propput`: writes a property by value.
    PropPut,
    /// `propputref`: writes a property by reference.
    PropPutRef,
    /// A field in the `properties:` section of a `dispinterface`: readable and writable.
    Property,
}

/// Flags from a member's attribute list.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MemberFlags {
    /// `restricted`: not meant for macro languages.
    pub restricted: bool,
    /// `hidden`: browsers should not show the member.
    pub hidden: bool,
    /// `vararg`: the last parameter takes a variable number of arguments.
    pub vararg: bool,
}

/// A method or property of an interface, in its logical (late-bound) shape.
///
/// A vtable member declared `HRESULT Name(..., [out, retval] T* value)` is rewritten to return `T`
/// with the `retval` parameter removed, and one returning `HRESULT` without a `retval` parameter
/// returns `void`; [`Member::returns_hresult`] tells that it happened. `[lcid]` parameters are
/// removed too: `IDispatch::Invoke` fills them in, so a late-bound caller never passes them. The
/// result has the same shape as the `dispinterface` declaration of the same member.
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    /// The member name.
    pub name: String,
    /// The `id(...)` dispatch id. Hex ids from `0x80000000` up read as negative 32-bit numbers.
    pub dispid: Option<i32>,
    /// Method or property accessor.
    pub kind: MemberKind,
    /// The logical return type (see the type-level docs); `void` when nothing is returned.
    pub return_type: TypeRef,
    /// The logical parameters: those a late-bound caller passes, in order.
    pub params: Vec<Param>,
    /// `true` when the declaration returned `HRESULT` and was rewritten to the logical shape.
    pub returns_hresult: bool,
    /// The `helpstring(...)` attribute.
    pub help_string: Option<String>,
    /// Flags from the attribute list.
    pub flags: MemberFlags,
}

/// The direction of a parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ParamDirection {
    /// `[in]`, or no direction attribute.
    In,
    /// `[out]`.
    Out,
    /// `[in, out]`.
    InOut,
}

/// One parameter of a [`Member`].
#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    /// The parameter name; empty when the declaration had none.
    pub name: String,
    /// The declared type.
    pub ty: TypeRef,
    /// `[in]`, `[out]` or `[in, out]`.
    pub direction: ParamDirection,
    /// `[optional]`, or a `defaultvalue(...)` was given.
    pub optional: bool,
    /// The `defaultvalue(...)` text, as written.
    pub default_value: Option<String>,
}

/// A type as written in a declaration: a base type and a pointer depth.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TypeRef {
    /// The type without its trailing `*`s.
    pub base: BaseType,
    /// How many `*` follow the base type.
    pub pointer_depth: u32,
}

/// The base of a [`TypeRef`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum BaseType {
    /// A named type with its words joined by one space, for example `long`, `unsigned long`,
    /// `BSTR`, `VARIANT`, `void` or an interface or enum name.
    Named(String),
    /// `SAFEARRAY(element)`.
    SafeArray(Box<TypeRef>),
}

impl TypeRef {
    /// A named type with no pointers.
    #[must_use]
    pub fn named(name: &str) -> Self {
        Self { base: BaseType::Named(name.to_owned()), pointer_depth: 0 }
    }

    /// `void`.
    #[must_use]
    pub fn void() -> Self {
        Self::named("void")
    }

    /// The same type with one pointer level fewer (no change at depth 0).
    #[must_use]
    pub fn pointee(&self) -> Self {
        Self { base: self.base.clone(), pointer_depth: self.pointer_depth.saturating_sub(1) }
    }

    /// `true` for `void` without pointers.
    #[must_use]
    pub fn is_void(&self) -> bool {
        self.pointer_depth == 0 && matches!(&self.base, BaseType::Named(n) if n == "void")
    }
}

impl fmt::Display for TypeRef {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.base {
            BaseType::Named(name) => f.write_str(name)?,
            BaseType::SafeArray(element) => write!(f, "SAFEARRAY({element})")?,
        }
        for _ in 0..self.pointer_depth {
            f.write_str("*")?;
        }
        Ok(())
    }
}

/// One interface a [`Coclass`] lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoclassInterface {
    /// The interface name.
    pub name: String,
    /// Listed as `dispinterface` rather than `interface`.
    pub is_dispinterface: bool,
    /// `[default]`.
    pub default: bool,
    /// `[source]`: an event interface the class fires rather than implements.
    pub source: bool,
    /// `[restricted]`.
    pub restricted: bool,
}

/// A `coclass`.
#[derive(Debug, Clone, PartialEq)]
pub struct Coclass {
    /// The class name.
    pub name: String,
    /// The `uuid(...)` attribute (the CLSID), as written.
    pub uuid: Option<String>,
    /// The `helpstring(...)` attribute.
    pub help_string: Option<String>,
    /// Flags from the attribute list.
    pub flags: TypeFlags,
    /// The interfaces the class lists, in source order.
    pub interfaces: Vec<CoclassInterface>,
}

/// An enumeration.
#[derive(Debug, Clone, PartialEq)]
pub struct Enum {
    /// The enum name (the `typedef` name when there is one).
    pub name: String,
    /// The `uuid(...)` attribute, as written.
    pub uuid: Option<String>,
    /// The `helpstring(...)` attribute.
    pub help_string: Option<String>,
    /// The values in source order.
    pub values: Vec<EnumValue>,
}

/// One value of an [`Enum`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumValue {
    /// The constant name.
    pub name: String,
    /// The value. Hex literals from `0x80000000` to `0xFFFFFFFF` read as negative 32-bit numbers,
    /// as COM stores enum constants as 32-bit signed integers. A value without `=` is the previous
    /// one plus one.
    pub value: i64,
    /// The `helpstring(...)` attribute, if the value has one.
    pub help_string: Option<String>,
}

/// A `typedef` naming another type.
#[derive(Debug, Clone, PartialEq)]
pub struct Alias {
    /// The new name.
    pub name: String,
    /// The aliased type.
    pub target: TypeRef,
    /// The `helpstring(...)` attribute.
    pub help_string: Option<String>,
}

/// Whether a [`Record`] is a `struct` or a `union`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecordKind {
    /// `struct`.
    Struct,
    /// `union`.
    Union,
}

/// A `struct` or `union`, kept by name only: Automation callers do not build them.
#[derive(Debug, Clone, PartialEq)]
pub struct Record {
    /// The type name (the `typedef` name when there is one).
    pub name: String,
    /// `struct` or `union`.
    pub kind: RecordKind,
    /// The `helpstring(...)` attribute.
    pub help_string: Option<String>,
}

/// A `module` block. Only its constants are kept.
#[derive(Debug, Clone, PartialEq)]
pub struct Module {
    /// The module name.
    pub name: String,
    /// The `helpstring(...)` attribute.
    pub help_string: Option<String>,
    /// The `const` declarations in source order.
    pub constants: Vec<Constant>,
}

/// A `const Type Name = value;` declaration in a [`Module`].
#[derive(Debug, Clone, PartialEq)]
pub struct Constant {
    /// The constant name.
    pub name: String,
    /// The declared type.
    pub ty: TypeRef,
    /// The value, as written.
    pub value: String,
}
