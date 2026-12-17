// SPDX-License-Identifier: MIT OR Apache-2.0
//! The COM half of the type-library reader: loads a library with `LoadTypeLibEx` and copies every
//! type description into the `Raw*` values of `convert`, which builds the model.

use std::collections::HashSet;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use se_index::idl::{
    Alias, Coclass, CoclassInterface, Constant, Enum, EnumValue, Interface, InterfaceKind, Library,
    Member, MemberKind, Module, Record, RecordKind, TypeDef,
};
use windows::Win32::System::Com::{
    ELEMDESC, ITypeInfo, ITypeLib, TKIND_ALIAS, TKIND_COCLASS, TKIND_DISPATCH, TKIND_ENUM,
    TKIND_INTERFACE, TKIND_MODULE, TKIND_RECORD, TKIND_UNION, TYPEDESC, VAR_CONST,
};
use windows::Win32::System::Ole::{LoadTypeLibEx, QueryPathOfRegTypeLib, REGKIND_NONE};
use windows::Win32::System::Variant::VARIANT;
use windows::core::{BSTR, GUID, PCWSTR};

use super::com::{ComApartment, FuncDesc, LibAttr, TypeAttr, VarDesc};
use super::convert::{
    self, MAX_INTERFACES_PER_COCLASS, MAX_LIBRARY_STRING_BYTES, MAX_MEMBERS_PER_TYPE,
    MAX_PARAMS_PER_MEMBER, MAX_TYPES_PER_LIBRARY, OverCap, Owner, RawFunc, RawParam, RawType,
    RawValue, StringBudget, format_guid, help_string, is_null_guid, paramflag, typeflag, vt,
};
use super::error::TypeLibError;

/// `MEMBERID_NIL`: asks `GetDocumentation` about the type or library itself.
const MEMBERID_NIL: i32 = -1;

/// The deepest `TYPEDESC` nesting followed; real libraries stay within three or four levels.
const MAX_TYPE_DEPTH: u32 = 32;

/// Loads one type library file and converts it. See [`super::read_type_library`].
pub(crate) fn read(path: &Path) -> Result<Library, TypeLibError> {
    // Declared first so it is dropped last, after every COM object below.
    let _apartment = ComApartment::enter().map_err(|source| TypeLibError::ComInit { source })?;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is a NUL-terminated UTF-16 string that outlives the call. `REGKIND_NONE`
    // loads the library without writing anything to the registry.
    let lib = unsafe { LoadTypeLibEx(PCWSTR(wide.as_ptr()), REGKIND_NONE) }
        .map_err(|source| TypeLibError::Load { path: path.to_path_buf(), source })?;
    Reader::new(path, &lib)?.library()
}

/// Names and help text from `GetDocumentation`.
struct Docs {
    name: String,
    help: Option<String>,
}

fn guid_text(guid: &GUID) -> Option<String> {
    let GUID { data1, data2, data3, data4 } = *guid;
    (!is_null_guid(data1, data2, data3, data4)).then(|| format_guid(data1, data2, data3, data4))
}

struct Reader<'a> {
    path: &'a Path,
    lib: &'a ITypeLib,
    /// The library's own GUID, to tell its types from imported ones.
    own_guid: GUID,
    /// The imported libraries in first-seen order, and their GUIDs.
    imports: Vec<String>,
    import_guids: HashSet<GUID>,
    /// Every string copied out of the library is counted here.
    budget: StringBudget,
}

impl<'a> Reader<'a> {
    fn new(path: &'a Path, lib: &'a ITypeLib) -> Result<Self, TypeLibError> {
        let own_guid = LibAttr::of(lib)
            .map_err(|source| TypeLibError::Read {
                path: path.to_path_buf(),
                context: "library attributes".to_owned(),
                source,
            })?
            .guid;
        Ok(Self {
            path,
            lib,
            own_guid,
            imports: Vec::new(),
            import_guids: HashSet::new(),
            budget: StringBudget::new(MAX_LIBRARY_STRING_BYTES),
        })
    }

    fn too_large(&self, context: &dyn Fn() -> String, over: OverCap) -> TypeLibError {
        TypeLibError::TooLarge {
            path: self.path.to_path_buf(),
            context: format!("{}: {}", context(), over.what),
            size: over.size,
            limit: over.limit,
        }
    }

    /// Checks a count against its cap before it is looped over or allocated for.
    fn check(
        &self,
        what: &'static str,
        size: u64,
        limit: u64,
        context: &dyn Fn() -> String,
    ) -> Result<(), TypeLibError> {
        convert::within(what, size, limit).map_err(|over| self.too_large(context, over))
    }

    /// Copies a string out of COM memory (a `BSTR` derefs to its units without copying) through
    /// the library's [`StringBudget`], which checks the caps first.
    fn text(
        &mut self,
        units: &[u16],
        context: &dyn Fn() -> String,
    ) -> Result<String, TypeLibError> {
        let copied = self.budget.copy(units);
        copied.map_err(|over| self.too_large(context, over))
    }

    /// The name and help string of a type (`MEMBERID_NIL`) or of one of its members.
    fn docs(
        &mut self,
        info: &ITypeInfo,
        memid: i32,
        context: &dyn Fn() -> String,
    ) -> Result<Docs, TypeLibError> {
        let mut name = BSTR::new();
        let mut doc = BSTR::new();
        let mut help_context = 0u32;
        // SAFETY: every out pointer points at a live local; the BSTRs the call fills are owned and
        // freed by their `BSTR` values.
        unsafe {
            info.GetDocumentation(
                memid,
                Some(&raw mut name),
                Some(&raw mut doc),
                &raw mut help_context,
                None,
            )
        }
        .map_err(self.fail(context))?;
        Ok(Docs { name: self.text(&name, context)?, help: help_string(self.text(&doc, context)?) })
    }

    /// Turns a COM failure into [`TypeLibError::Read`]; `context` is only built on failure.
    fn fail<F: FnOnce() -> String>(
        &self,
        context: F,
    ) -> impl FnOnce(windows::core::Error) -> TypeLibError + use<'a, F> {
        let path = self.path;
        move |source| TypeLibError::Read { path: path.to_path_buf(), context: context(), source }
    }

    fn malformed(&self, context: String) -> TypeLibError {
        TypeLibError::Malformed { path: self.path.to_path_buf(), context }
    }

    fn library(mut self) -> Result<Library, TypeLibError> {
        let (major, minor) = {
            let attr =
                LibAttr::of(self.lib).map_err(self.fail(|| "library attributes".to_owned()))?;
            (attr.wMajorVerNum, attr.wMinorVerNum)
        };
        let mut name = BSTR::new();
        let mut doc = BSTR::new();
        let mut context = 0u32;
        // SAFETY: every out pointer points at a live local; the BSTRs are owned by their values.
        unsafe {
            self.lib.GetDocumentation(
                MEMBERID_NIL,
                Some(&raw mut name),
                Some(&raw mut doc),
                &raw mut context,
                None,
            )
        }
        .map_err(self.fail(|| "library documentation".to_owned()))?;
        let lib_context = || "library documentation".to_owned();
        let lib_name = self.text(&name, &lib_context)?;
        let lib_help = help_string(self.text(&doc, &lib_context)?);

        // SAFETY: `lib` is a live interface; the call only returns a count.
        let count = unsafe { self.lib.GetTypeInfoCount() };
        let library = || "library".to_owned();
        self.check("types", u64::from(count), MAX_TYPES_PER_LIBRARY, &library)?;
        let mut types = Vec::with_capacity(usize::try_from(count).unwrap_or(0));
        for index in 0..count {
            // SAFETY: `index` is below the count the library reported.
            let info = unsafe { self.lib.GetTypeInfo(index) }
                .map_err(self.fail(|| format!("type {index}")))?;
            types.push(self.type_def(index, &info)?);
        }
        Ok(Library {
            name: lib_name,
            uuid: guid_text(&self.own_guid),
            version: Some(format!("{major}.{minor}")),
            help_string: lib_help,
            imports: std::mem::take(&mut self.imports),
            types,
        })
    }

    fn type_def(&mut self, index: u32, info: &ITypeInfo) -> Result<TypeDef, TypeLibError> {
        let docs = self.docs(info, MEMBERID_NIL, &|| format!("type {index}"))?;
        let type_name = docs.name.clone();
        let where_ = |what: &str| format!("type {index} ({type_name}): {what}");
        let attr = TypeAttr::of(info).map_err(self.fail(|| where_("attributes")))?;
        let members = u64::from(attr.cFuncs).saturating_add(u64::from(attr.cVars));
        self.check("members", members, MAX_MEMBERS_PER_TYPE, &|| where_("type"))?;
        let interfaces = u64::from(attr.cImplTypes);
        self.check("implemented interfaces", interfaces, MAX_INTERFACES_PER_COCLASS, &|| {
            where_("type")
        })?;
        let uuid = guid_text(&attr.guid);
        let bits = attr.wTypeFlags;
        let kind = attr.typekind;
        let ty = if kind == TKIND_ENUM {
            TypeDef::Enum(Enum {
                values: self.enum_values(info, attr.cVars, &where_)?,
                name: docs.name.clone(),
                uuid,
                help_string: docs.help.clone(),
            })
        } else if kind == TKIND_RECORD || kind == TKIND_UNION {
            TypeDef::Record(Record {
                name: docs.name.clone(),
                kind: if kind == TKIND_UNION { RecordKind::Union } else { RecordKind::Struct },
                help_string: docs.help.clone(),
            })
        } else if kind == TKIND_MODULE {
            TypeDef::Module(Module {
                constants: self.constants(info, attr.cVars, &where_)?,
                name: docs.name.clone(),
                help_string: docs.help.clone(),
            })
        } else if kind == TKIND_ALIAS {
            let target = self.raw_type(info, &attr.tdescAlias, 0, &where_("alias target"))?;
            TypeDef::Alias(Alias {
                name: docs.name.clone(),
                target: convert::type_ref(&target),
                help_string: docs.help.clone(),
            })
        } else if kind == TKIND_COCLASS {
            TypeDef::Coclass(Coclass {
                interfaces: self.coclass_interfaces(info, attr.cImplTypes, &where_)?,
                name: docs.name.clone(),
                uuid,
                help_string: docs.help.clone(),
                flags: convert::type_flags(bits, true),
            })
        } else if kind == TKIND_DISPATCH && bits & typeflag::DUAL != 0 {
            // A dual interface is listed once, as its vtable side, which `GetRefTypeOfImplType(-1)`
            // reaches from the dispatch side. Without one it is read as a dispinterface.
            // SAFETY: `info` is a live interface; -1 is the documented index for the other side
            // of a dual interface and fails with an HRESULT otherwise.
            match unsafe { info.GetRefTypeOfImplType(u32::MAX) } {
                Ok(href) => {
                    // SAFETY: `href` came from this type info.
                    let side = unsafe { info.GetRefTypeInfo(href) }
                        .map_err(self.fail(|| where_("vtable side")))?;
                    self.interface(&side, Owner::DualInterface, docs, uuid, &where_)?
                }
                Err(_) => self.interface(info, Owner::Dispinterface, docs, uuid, &where_)?,
            }
        } else if kind == TKIND_DISPATCH {
            self.interface(info, Owner::Dispinterface, docs, uuid, &where_)?
        } else if kind == TKIND_INTERFACE {
            let owner =
                if bits & typeflag::DUAL != 0 { Owner::DualInterface } else { Owner::Interface };
            self.interface(info, owner, docs, uuid, &where_)?
        } else {
            return Err(self.malformed(where_(&format!("unknown type kind {}", kind.0))));
        };
        Ok(ty)
    }

    fn interface(
        &mut self,
        info: &ITypeInfo,
        owner: Owner,
        docs: Docs,
        uuid: Option<String>,
        where_: &dyn Fn(&str) -> String,
    ) -> Result<TypeDef, TypeLibError> {
        let attr = TypeAttr::of(info).map_err(self.fail(|| where_("attributes")))?;
        let members = u64::from(attr.cFuncs).saturating_add(u64::from(attr.cVars));
        self.check("members", members, MAX_MEMBERS_PER_TYPE, &|| where_("vtable side"))?;
        let base = if attr.cImplTypes == 0 {
            None
        } else {
            // SAFETY: index 0 is below `cImplTypes`.
            let href =
                unsafe { info.GetRefTypeOfImplType(0) }.map_err(self.fail(|| where_("base")))?;
            // Resolved for a dispinterface too, so its library (usually the OLE Automation one)
            // is listed as an import, but not kept: the IDL form of a dispinterface has no base.
            let name = self.ref_name(info, href, &where_("base"))?;
            (owner != Owner::Dispinterface).then_some(name)
        };
        let mut members = Vec::new();
        if owner == Owner::Dispinterface {
            for index in 0..u32::from(attr.cVars) {
                members.push(self.property(info, index, where_)?);
            }
        }
        for index in 0..u32::from(attr.cFuncs) {
            let raw = self.function(info, index, where_)?;
            let member = convert::logical_member(raw, owner);
            if !convert::is_plumbing(&member) {
                members.push(member);
            }
        }
        Ok(TypeDef::Interface(Interface {
            name: docs.name,
            kind: if owner == Owner::Dispinterface {
                InterfaceKind::Dispinterface
            } else {
                InterfaceKind::Interface
            },
            uuid,
            base,
            help_string: docs.help,
            flags: convert::type_flags(attr.wTypeFlags, false),
            members,
        }))
    }

    /// A `properties:` field of a dispinterface.
    fn property(
        &mut self,
        info: &ITypeInfo,
        index: u32,
        where_: &dyn Fn(&str) -> String,
    ) -> Result<Member, TypeLibError> {
        let context = || where_(&format!("variable {index}"));
        let desc = VarDesc::of(info, index).map_err(self.fail(context))?;
        let docs = self.docs(info, desc.memid, &context)?;
        let ty = self.raw_type(info, &desc.elemdescVar.tdesc, 0, &context())?;
        Ok(Member {
            name: docs.name,
            dispid: Some(desc.memid),
            kind: MemberKind::Property,
            return_type: convert::type_ref(&ty),
            params: Vec::new(),
            returns_hresult: false,
            help_string: docs.help,
            flags: convert::var_flags(desc.wVarFlags.0),
        })
    }

    fn function(
        &mut self,
        info: &ITypeInfo,
        index: u32,
        where_: &dyn Fn(&str) -> String,
    ) -> Result<RawFunc, TypeLibError> {
        let context = || where_(&format!("function {index}"));
        let desc = FuncDesc::of(info, index).map_err(self.fail(context))?;
        let declared = u64::try_from(desc.cParams).unwrap_or(0);
        self.check("parameters", declared, MAX_PARAMS_PER_MEMBER, &context)?;
        let count = usize::try_from(desc.cParams).unwrap_or(0);
        let elems: &[ELEMDESC] = if count == 0 || desc.lprgelemdescParam.is_null() {
            &[]
        } else {
            // SAFETY: the FUNCDESC holds `cParams` ELEMDESCs at `lprgelemdescParam` (non-null
            // here); the slice borrows `desc`, which keeps them alive until it is released.
            unsafe { std::slice::from_raw_parts(desc.lprgelemdescParam, count) }
        };

        let mut names = vec![BSTR::new(); count.saturating_add(1)];
        let mut got = 0u32;
        // SAFETY: `names` is a live buffer whose length the binding passes as the capacity;
        // `got` receives how many entries were filled, each an owned BSTR.
        unsafe { info.GetNames(desc.memid, &mut names, &raw mut got) }
            .map_err(self.fail(context))?;
        let got = usize::try_from(got).unwrap_or(0);
        let mut filled = Vec::with_capacity(got.min(names.len()));
        for bstr in names.iter().take(got) {
            filled.push(self.text(bstr, &context)?);
        }
        let mut filled = filled.into_iter();
        let name = filled.next().unwrap_or_default();
        let param_names: Vec<String> = filled.collect();
        let param_names = convert::name_params(desc.invkind.0, count, &param_names);
        let help = self.docs(info, desc.memid, &context)?.help;

        let mut params = Vec::with_capacity(count);
        for (elem, name) in elems.iter().zip(param_names) {
            let ty = self.raw_type(info, &elem.tdesc, 0, &context())?;
            // SAFETY: in a FUNCDESC's parameter list the `paramdesc` arm of the ELEMDESC union is
            // the one in use.
            let paramdesc = unsafe { elem.Anonymous.paramdesc };
            let flags = paramdesc.wParamFlags.0;
            let default = if flags & paramflag::HASDEFAULT != 0 && !paramdesc.pparamdescex.is_null()
            {
                // SAFETY: with PARAMFLAG_FHASDEFAULT the non-null `pparamdescex` points at a
                // PARAMDESCEX owned by the FUNCDESC, alive while `desc` is.
                let value = unsafe { &(*paramdesc.pparamdescex).varDefaultValue };
                Some(raw_value(value, &mut self.budget).map_err(|o| self.too_large(&context, o))?)
            } else {
                None
            };
            params.push(RawParam { name, ty, flags, default });
        }
        let ret = self.raw_type(info, &desc.elemdescFunc.tdesc, 0, &context())?;
        Ok(RawFunc {
            name,
            memid: desc.memid,
            invkind: desc.invkind.0,
            flags: desc.wFuncFlags.0,
            params_opt: desc.cParamsOpt,
            ret,
            params,
            help,
        })
    }

    fn enum_values(
        &mut self,
        info: &ITypeInfo,
        count: u16,
        where_: &dyn Fn(&str) -> String,
    ) -> Result<Vec<EnumValue>, TypeLibError> {
        let mut values = Vec::with_capacity(usize::from(count));
        for index in 0..u32::from(count) {
            let context = || where_(&format!("value {index}"));
            let desc = VarDesc::of(info, index).map_err(self.fail(context))?;
            let docs = self.docs(info, desc.memid, &context)?;
            let value = const_value(&desc, &mut self.budget)
                .map_err(|over| self.too_large(&context, over))?
                .as_ref()
                .and_then(convert::enum_value)
                .ok_or_else(|| self.malformed(format!("{}: not an integer constant", context())))?;
            values.push(EnumValue { name: docs.name, value, help_string: docs.help });
        }
        Ok(values)
    }

    fn constants(
        &mut self,
        info: &ITypeInfo,
        count: u16,
        where_: &dyn Fn(&str) -> String,
    ) -> Result<Vec<Constant>, TypeLibError> {
        let mut constants = Vec::with_capacity(usize::from(count));
        for index in 0..u32::from(count) {
            let context = || where_(&format!("constant {index}"));
            let desc = VarDesc::of(info, index).map_err(self.fail(context))?;
            let value = const_value(&desc, &mut self.budget);
            let Some(value) = value.map_err(|over| self.too_large(&context, over))? else {
                continue;
            };
            let docs = self.docs(info, desc.memid, &context)?;
            let ty = self.raw_type(info, &desc.elemdescVar.tdesc, 0, &context())?;
            let value = convert::render_value(&value)
                .ok_or_else(|| self.malformed(format!("{}: value has no IDL form", context())))?;
            constants.push(Constant { name: docs.name, ty: convert::type_ref(&ty), value });
        }
        Ok(constants)
    }

    fn coclass_interfaces(
        &mut self,
        info: &ITypeInfo,
        count: u16,
        where_: &dyn Fn(&str) -> String,
    ) -> Result<Vec<CoclassInterface>, TypeLibError> {
        let mut interfaces = Vec::with_capacity(usize::from(count));
        for index in 0..u32::from(count) {
            let context = where_(&format!("implemented interface {index}"));
            // SAFETY: `index` is below `cImplTypes`.
            let href = unsafe { info.GetRefTypeOfImplType(index) }
                .map_err(self.fail(|| context.clone()))?;
            // SAFETY: as above.
            let flags =
                unsafe { info.GetImplTypeFlags(index) }.map_err(self.fail(|| context.clone()))?.0;
            let name = self.ref_name(info, href, &context)?;
            // SAFETY: `href` came from this type info.
            let target =
                unsafe { info.GetRefTypeInfo(href) }.map_err(self.fail(|| context.clone()))?;
            let target_attr = TypeAttr::of(&target).map_err(self.fail(|| context.clone()))?;
            let is_dispinterface = target_attr.typekind == TKIND_DISPATCH
                && target_attr.wTypeFlags & typeflag::DUAL == 0;
            interfaces.push(CoclassInterface {
                name,
                is_dispinterface,
                default: flags & convert::impltypeflag::DEFAULT != 0,
                source: flags & convert::impltypeflag::SOURCE != 0,
                restricted: flags & convert::impltypeflag::RESTRICTED != 0,
            });
        }
        Ok(interfaces)
    }

    /// The name of the type `href` refers to; records the library it lives in as an import.
    fn ref_name(
        &mut self,
        info: &ITypeInfo,
        href: u32,
        context: &str,
    ) -> Result<String, TypeLibError> {
        // SAFETY: `href` came from this type info's descriptions.
        let target =
            unsafe { info.GetRefTypeInfo(href) }.map_err(self.fail(|| context.to_owned()))?;
        let name = self.docs(&target, MEMBERID_NIL, &|| context.to_owned())?.name;
        self.note_import(&target);
        Ok(name)
    }

    /// Records the library that holds `target` when it is not this one. Best effort: a library
    /// that cannot be identified is simply not listed.
    fn note_import(&mut self, target: &ITypeInfo) {
        let mut lib: Option<ITypeLib> = None;
        let mut index = 0u32;
        // SAFETY: both out pointers point at live locals; the library is returned as an owned
        // interface in `lib`.
        if unsafe { target.GetContainingTypeLib(&raw mut lib, &raw mut index) }.is_err() {
            return;
        }
        let Some(lib) = lib else { return };
        let Ok(attr) = LibAttr::of(&lib) else { return };
        if attr.guid == self.own_guid || !self.import_guids.insert(attr.guid) {
            return;
        }
        // SAFETY: the GUID pointer refers to the live TLIBATTR; the BSTR result is owned.
        let file = unsafe {
            QueryPathOfRegTypeLib(
                &raw const attr.guid,
                attr.wMajorVerNum,
                attr.wMinorVerNum,
                attr.lcid,
            )
        }
        .ok()
        .and_then(|path| self.budget.copy(&path).ok())
        .and_then(|text| {
            let text = text.trim_end_matches('\0');
            PathBuf::from(text).file_name().map(|f| f.to_string_lossy().into_owned())
        });
        let name = match file {
            Some(file) => file,
            None => {
                let mut name = BSTR::new();
                let mut context = 0u32;
                // SAFETY: the out pointers point at live locals; the BSTR is owned.
                let ok = unsafe {
                    lib.GetDocumentation(
                        MEMBERID_NIL,
                        Some(&raw mut name),
                        None,
                        &raw mut context,
                        None,
                    )
                }
                .is_ok();
                if !ok {
                    return;
                }
                let Ok(name) = self.budget.copy(&name) else { return };
                name
            }
        };
        self.imports.push(name);
    }

    /// Copies a `TYPEDESC` tree, resolving user-defined types to their names.
    fn raw_type(
        &mut self,
        info: &ITypeInfo,
        desc: &TYPEDESC,
        depth: u32,
        context: &str,
    ) -> Result<RawType, TypeLibError> {
        if depth > MAX_TYPE_DEPTH {
            return Err(self.malformed(format!("{context}: type nested too deep")));
        }
        let next = depth.saturating_add(1);
        let null = || self.malformed(format!("{context}: null type pointer"));
        Ok(match desc.vt.0 {
            vt::PTR | vt::SAFEARRAY => {
                // SAFETY: for VT_PTR and VT_SAFEARRAY the `lptdesc` arm of the union is in use.
                let inner = unsafe { desc.Anonymous.lptdesc };
                if inner.is_null() {
                    return Err(null());
                }
                // SAFETY: non-null, and owned by the description `desc` belongs to, which the
                // caller keeps alive.
                let inner = self.raw_type(info, unsafe { &*inner }, next, context)?;
                if desc.vt.0 == vt::PTR {
                    RawType::Ptr(Box::new(inner))
                } else {
                    RawType::SafeArray(Box::new(inner))
                }
            }
            vt::CARRAY => {
                // SAFETY: for VT_CARRAY the `lpadesc` arm of the union is in use.
                let array = unsafe { desc.Anonymous.lpadesc };
                if array.is_null() {
                    return Err(null());
                }
                // SAFETY: non-null and owned by the live description, as above.
                let array = unsafe { &*array };
                let dims = usize::from(array.cDims);
                // SAFETY: an ARRAYDESC ends in `cDims` SAFEARRAYBOUNDs laid out from `rgbounds`.
                let bounds = unsafe { std::slice::from_raw_parts(array.rgbounds.as_ptr(), dims) };
                let elem = self.raw_type(info, &array.tdescElem, next, context)?;
                RawType::CArray(Box::new(elem), bounds.iter().map(|b| b.cElements).collect())
            }
            vt::USERDEFINED => {
                // SAFETY: for VT_USERDEFINED the `hreftype` arm of the union is in use.
                let href = unsafe { desc.Anonymous.hreftype };
                RawType::UserDefined(self.ref_name(info, href, context)?)
            }
            other => RawType::Vt(other),
        })
    }
}

/// The value of a `VAR_CONST` variable; `None` for any other kind.
fn const_value(desc: &VarDesc<'_>, budget: &mut StringBudget) -> Result<Option<RawValue>, OverCap> {
    if desc.varkind != VAR_CONST {
        return Ok(None);
    }
    // SAFETY: for VAR_CONST the `lpvarValue` arm of the union is in use.
    let value = unsafe { desc.Anonymous.lpvarValue };
    if value.is_null() {
        return Ok(None);
    }
    // SAFETY: non-null and owned by the VARDESC, which `desc` keeps alive.
    raw_value(unsafe { &*value }, budget).map(Some)
}

/// Copies a constant out of a `VARIANT` without taking ownership of anything in it. A string goes
/// through `budget`, which checks its length before copying it.
fn raw_value(variant: &VARIANT, budget: &mut StringBudget) -> Result<RawValue, OverCap> {
    // SAFETY: the `Anonymous` arm of the outer union is the tagged VARIANT layout that every
    // VARIANT shares (`DECIMAL` overlays it without moving `vt`); reading `vt` is always valid.
    let tagged = unsafe { &variant.Anonymous.Anonymous };
    let value = &tagged.Anonymous;
    // SAFETY: each arm reads only the union field the `vt` tag says is in use. The BSTR is read
    // through a shared reference and not dropped: it still belongs to the variant's owner.
    Ok(unsafe {
        match tagged.vt.0 {
            vt::EMPTY | vt::NULL => RawValue::Empty,
            vt::I1 => RawValue::Int(i64::from(value.cVal)),
            vt::I2 => RawValue::Int(i64::from(value.iVal)),
            vt::I4 | vt::INT | vt::ERROR => RawValue::Int(i64::from(value.lVal)),
            vt::I8 => RawValue::Int(value.llVal),
            vt::BOOL => RawValue::Int(i64::from(value.boolVal.0)),
            vt::UI1 => RawValue::UInt(u64::from(value.bVal)),
            vt::UI2 => RawValue::UInt(u64::from(value.uiVal)),
            vt::UI4 | vt::UINT => RawValue::UInt(u64::from(value.ulVal)),
            vt::UI8 => RawValue::UInt(value.ullVal),
            vt::R4 => RawValue::Float(f64::from(value.fltVal)),
            vt::R8 => RawValue::Float(value.dblVal),
            vt::BSTR => RawValue::Str(budget.copy(&value.bstrVal)?),
            other => RawValue::Other(other),
        }
    })
}
