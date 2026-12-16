// SPDX-License-Identifier: MIT OR Apache-2.0
//! Tests of `se_index::idl` against hand-written synthetic fixtures. Every expected value below is
//! read off the fixture by hand.

use std::path::{Path, PathBuf};

use se_index::idl::{
    Alias, BaseType, Coclass, CoclassInterface, Constant, Diagnostic, Enum, EnumValue, IdlError,
    Interface, InterfaceKind, Library, MAX_IDL_BYTES, Member, MemberFlags, MemberKind, Module,
    Param, ParamDirection, ParseOptions, ParsedIdl, Record, RecordKind, TypeDef, TypeFlags,
    TypeRef, parse_idl, parse_idl_file,
};

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests").join("fixtures").join("idl").join(name)
}

// `#[cfg(test)]` marks these panicking helpers as test code for clippy (`clippy.toml`).
#[cfg(test)]
fn parse_fixture(name: &str, options: &ParseOptions) -> ParsedIdl {
    parse_idl_file(&fixture(name), options).unwrap()
}

#[cfg(test)]
fn only_library(parsed: &ParsedIdl) -> &Library {
    assert_eq!(parsed.libraries.len(), 1);
    &parsed.libraries[0]
}

#[cfg(test)]
fn find<'a>(library: &'a Library, name: &str) -> &'a TypeDef {
    library.types.iter().find(|t| t.name() == name).unwrap_or_else(|| panic!("no type {name}"))
}

#[cfg(test)]
fn interface<'a>(library: &'a Library, name: &str) -> &'a Interface {
    match find(library, name) {
        TypeDef::Interface(i) => i,
        other => panic!("{name} is not an interface: {other:?}"),
    }
}

fn ty(name: &str, pointer_depth: u32) -> TypeRef {
    TypeRef { base: BaseType::Named(name.to_owned()), pointer_depth }
}

fn param(name: &str, ty: TypeRef, direction: ParamDirection) -> Param {
    Param { name: name.to_owned(), ty, direction, optional: false, default_value: None }
}

fn member(name: &str, dispid: Option<i32>, kind: MemberKind, return_type: TypeRef) -> Member {
    Member {
        name: name.to_owned(),
        dispid,
        kind,
        return_type,
        params: Vec::new(),
        returns_hresult: false,
        help_string: None,
        flags: MemberFlags::default(),
    }
}

fn names(interface: &Interface) -> Vec<&str> {
    interface.members.iter().map(|m| m.name.as_str()).collect()
}

#[test]
fn library_header_and_type_order() {
    let parsed = parse_fixture("synthetic.idl", &ParseOptions::default());
    assert_eq!(parsed.diagnostics, Vec::new());
    let library = only_library(&parsed);
    assert_eq!(library.name, "FixtureLib");
    assert_eq!(library.uuid.as_deref(), Some("0F1E2D3C-0000-4000-8000-00000000A001"));
    assert_eq!(library.version.as_deref(), Some("2.5"));
    assert_eq!(library.help_string.as_deref(), Some("Fixture Type Library"));
    assert_eq!(library.imports, vec!["stdole2.tlb".to_owned()]);
    // The three forward declarations add no types.
    let order: Vec<&str> = library.types.iter().map(TypeDef::name).collect();
    assert_eq!(
        order,
        vec![
            "SpinDirection",
            "GadgetSize",
            "WidgetHandle",
            "FixturePoint",
            "WidgetClass",
            "IWidget",
            "Widget",
            "GadgetEvents",
            "GadgetLimits",
        ]
    );
}

#[test]
fn enums_with_hex_negative_implicit_and_referenced_values() {
    let parsed = parse_fixture("synthetic.idl", &ParseOptions::default());
    let library = only_library(&parsed);
    let value =
        |name: &str, value: i64| EnumValue { name: name.to_owned(), value, help_string: None };
    assert_eq!(
        find(library, "SpinDirection"),
        &TypeDef::Enum(Enum {
            name: "SpinDirection".to_owned(),
            uuid: Some("0F1E2D3C-0000-4000-8000-00000000A002".to_owned()),
            help_string: Some("Spin directions".to_owned()),
            values: vec![
                value("spinLeft", 1),
                value("spinRight", 16),
                value("spinNone", -1),
                // Implicit: the previous value plus one.
                value("spinNext", 0),
                // 0xFFFFFFFE as a 32-bit signed integer.
                value("spinHigh", -2),
                EnumValue {
                    name: "spinAlias".to_owned(),
                    value: 16,
                    help_string: Some("Same as right".to_owned()),
                },
            ],
        })
    );
    assert_eq!(
        find(library, "GadgetSize"),
        &TypeDef::Enum(Enum {
            name: "GadgetSize".to_owned(),
            uuid: None,
            help_string: None,
            values: vec![value("sizeSmall", 0), value("sizeLarge", 1)],
        })
    );
}

#[test]
fn aliases_records_and_modules() {
    let parsed = parse_fixture("synthetic.idl", &ParseOptions::default());
    let library = only_library(&parsed);
    assert_eq!(
        find(library, "WidgetHandle"),
        &TypeDef::Alias(Alias {
            name: "WidgetHandle".to_owned(),
            target: ty("unsigned long", 0),
            help_string: None,
        })
    );
    assert_eq!(
        find(library, "FixturePoint"),
        &TypeDef::Record(Record {
            name: "FixturePoint".to_owned(),
            kind: RecordKind::Struct,
            help_string: Some("A point".to_owned()),
        })
    );
    assert_eq!(
        find(library, "GadgetLimits"),
        &TypeDef::Module(Module {
            name: "GadgetLimits".to_owned(),
            help_string: None,
            constants: vec![
                Constant {
                    name: "MaxGadgets".to_owned(),
                    ty: ty("int", 0),
                    value: "64".to_owned()
                },
                Constant { name: "Skew".to_owned(), ty: ty("double", 0), value: "1.5".to_owned() },
            ],
        })
    );
}

#[test]
fn coclass_default_and_source_interfaces() {
    let parsed = parse_fixture("synthetic.idl", &ParseOptions::default());
    let library = only_library(&parsed);
    let entry = |name: &str, is_dispinterface, default, source, restricted| CoclassInterface {
        name: name.to_owned(),
        is_dispinterface,
        default,
        source,
        restricted,
    };
    assert_eq!(
        find(library, "WidgetClass"),
        &TypeDef::Coclass(Coclass {
            name: "WidgetClass".to_owned(),
            uuid: Some("0F1E2D3C-0000-4000-8000-00000000A003".to_owned()),
            help_string: Some("Widget Class".to_owned()),
            flags: TypeFlags { noncreatable: true, ..TypeFlags::default() },
            interfaces: vec![
                entry("IWidget", false, true, false, false),
                entry("GadgetEvents", true, true, true, false),
                entry("IGadgetEvents", false, false, true, true),
                entry("IGadgets", false, false, false, false),
            ],
        })
    );
}

#[test]
fn dual_interface_header_and_flags() {
    let parsed = parse_fixture("synthetic.idl", &ParseOptions::default());
    let widget = interface(only_library(&parsed), "IWidget");
    assert_eq!(widget.kind, InterfaceKind::Interface);
    assert_eq!(widget.uuid.as_deref(), Some("0F1E2D3C-0000-4000-8000-00000000A004"));
    assert_eq!(widget.base.as_deref(), Some("IDispatch"));
    assert_eq!(widget.help_string.as_deref(), Some("Widget interface"));
    assert_eq!(
        widget.flags,
        TypeFlags {
            dual: true,
            oleautomation: true,
            hidden: true,
            restricted: false,
            nonextensible: true,
            noncreatable: false,
        }
    );
    assert_eq!(names(widget), vec!["Count", "Count", "Spin", "Rewind", "Corners", "_NewEnum"]);
}

#[test]
fn propget_and_propput_pair_in_logical_shape() {
    let parsed = parse_fixture("synthetic.idl", &ParseOptions::default());
    let widget = interface(only_library(&parsed), "IWidget");
    let help = Some("Number of spins".to_owned());
    assert_eq!(
        widget.members[0],
        Member {
            returns_hresult: true,
            help_string: help.clone(),
            ..member("Count", Some(1), MemberKind::PropGet, ty("long", 0))
        }
    );
    assert_eq!(
        widget.members[1],
        Member {
            params: vec![param("pSpins", ty("long", 0), ParamDirection::In)],
            returns_hresult: true,
            help_string: help,
            ..member("Count", Some(1), MemberKind::PropPut, TypeRef::void())
        }
    );
}

#[test]
fn retval_rewrite_drops_lcid_and_keeps_optional_and_default() {
    let parsed = parse_fixture("synthetic.idl", &ParseOptions::default());
    let widget = interface(only_library(&parsed), "IWidget");
    assert_eq!(
        widget.members[2],
        Member {
            params: vec![
                param("Heading", ty("SpinDirection", 0), ParamDirection::In),
                Param { optional: true, ..param("Speed", ty("VARIANT", 0), ParamDirection::In) },
                Param {
                    optional: true,
                    default_value: Some("-1".to_owned()),
                    ..param("Twists", ty("long", 0), ParamDirection::In)
                },
            ],
            returns_hresult: true,
            help_string: Some("Spins the widget".to_owned()),
            ..member("Spin", Some(2), MemberKind::Method, ty("IDispatch", 1))
        }
    );
    assert_eq!(widget.members[2].return_type.to_string(), "IDispatch*");
    // HRESULT without a retval parameter returns void.
    assert_eq!(
        widget.members[3],
        Member {
            returns_hresult: true,
            ..member("Rewind", Some(3), MemberKind::Method, TypeRef::void())
        }
    );
}

#[test]
fn member_without_attributes_and_safearray_parameters() {
    let parsed = parse_fixture("synthetic.idl", &ParseOptions::default());
    let widget = interface(only_library(&parsed), "IWidget");
    let doubles =
        TypeRef { base: BaseType::SafeArray(Box::new(ty("double", 0))), pointer_depth: 1 };
    assert_eq!(doubles.to_string(), "SAFEARRAY(double)*");
    assert_eq!(
        widget.members[4],
        Member {
            params: vec![
                param("Burrs", doubles, ParamDirection::InOut),
                param("Tagline", ty("BSTR", 1), ParamDirection::Out),
            ],
            returns_hresult: true,
            ..member("Corners", None, MemberKind::Method, TypeRef::void())
        }
    );
    // Restricted but not plumbing: kept, with its flags and a negative dispatch id.
    assert_eq!(
        widget.members[5],
        Member {
            returns_hresult: true,
            flags: MemberFlags { restricted: true, hidden: true, vararg: false },
            ..member("_NewEnum", Some(-4), MemberKind::PropGet, ty("IUnknown", 1))
        }
    );
}

#[test]
fn dispinterface_members_without_plumbing() {
    let parsed = parse_fixture("synthetic.idl", &ParseOptions::default());
    let widget = interface(only_library(&parsed), "Widget");
    assert_eq!(widget.kind, InterfaceKind::Dispinterface);
    assert_eq!(widget.base, None);
    assert_eq!(widget.help_string.as_deref(), Some("Widget dispatch interface"));
    assert_eq!(
        names(widget),
        vec!["Tagline", "Count", "Count", "Item", "Keeper", "Mix", "Twirl", "Calibrate"]
    );
    let m = &widget.members;
    assert_eq!(m[0], member("Tagline", Some(16), MemberKind::Property, ty("BSTR", 0)));
    assert_eq!(
        m[1],
        Member {
            help_string: Some("Number of spins".to_owned()),
            ..member("Count", Some(1), MemberKind::PropGet, ty("long", 0))
        }
    );
    assert_eq!(m[2].kind, MemberKind::PropPut);
    assert_eq!(m[2].params, vec![param("rhs", ty("long", 0), ParamDirection::In)]);
    // `id(00000000)`: decimal with leading zeros.
    assert_eq!(m[3].dispid, Some(0));
    assert_eq!(m[3].return_type, ty("IDispatch", 1));
    assert_eq!(m[4].kind, MemberKind::PropPutRef);
    assert_eq!(m[4].params, vec![param("rhs", ty("IDispatch", 1), ParamDirection::In)]);
    assert_eq!(
        m[5],
        Member {
            params: vec![param(
                "Items",
                TypeRef { base: BaseType::SafeArray(Box::new(ty("VARIANT", 0))), pointer_depth: 1 },
                ParamDirection::In,
            )],
            flags: MemberFlags { vararg: true, ..MemberFlags::default() },
            ..member("Mix", Some(5), MemberKind::Method, TypeRef::void())
        }
    );
    // 0xfffffdd8 = -(0x228) = -552.
    assert_eq!(m[6].dispid, Some(-552));
    assert_eq!(m[6].flags, MemberFlags { hidden: true, ..MemberFlags::default() });
    // 0x60000003 = 1_610_612_739; restricted but not one of the seven plumbing names.
    assert_eq!(m[7].dispid, Some(1_610_612_739));
    assert!(m[7].flags.restricted);
    assert!(m.iter().all(|m| !m.returns_hresult));
}

#[test]
fn plumbing_is_kept_on_request() {
    let options = ParseOptions { keep_plumbing: true };
    let parsed = parse_fixture("synthetic.idl", &options);
    let widget = interface(only_library(&parsed), "Widget");
    assert_eq!(
        names(widget),
        vec![
            "Tagline",
            "QueryInterface",
            "AddRef",
            "Release",
            "GetTypeInfoCount",
            "GetTypeInfo",
            "GetIDsOfNames",
            "Invoke",
            "Count",
            "Count",
            "Item",
            "Keeper",
            "Mix",
            "Twirl",
            "Calibrate",
        ]
    );
    let add_ref = &widget.members[2];
    assert_eq!(add_ref.return_type, ty("unsigned long", 0));
    assert_eq!(add_ref.dispid, Some(0x6000_0001));
}

#[test]
fn dispinterface_naming_an_interface() {
    let parsed = parse_fixture("synthetic.idl", &ParseOptions::default());
    let events = interface(only_library(&parsed), "GadgetEvents");
    assert_eq!(events.kind, InterfaceKind::Dispinterface);
    assert_eq!(events.base.as_deref(), Some("IGadgetEvents"));
    assert_eq!(events.uuid.as_deref(), Some("0F1E2D3C-0000-4000-8000-00000000A006"));
    assert!(events.members.is_empty());
}

#[test]
fn crlf_input_parses_the_same() {
    let lf = std::fs::read_to_string(fixture("synthetic.idl")).unwrap().replace("\r\n", "\n");
    let crlf = lf.replace('\n', "\r\n");
    let from_lf = parse_idl(&lf, &ParseOptions::default()).unwrap();
    let from_crlf = parse_idl(&crlf, &ParseOptions::default()).unwrap();
    assert_eq!(from_crlf, from_lf);

    let damaged = std::fs::read_to_string(fixture("damaged.idl")).unwrap().replace("\r\n", "\n");
    let from_lf = parse_idl(&damaged, &ParseOptions::default()).unwrap();
    let from_crlf = parse_idl(&damaged.replace('\n', "\r\n"), &ParseOptions::default()).unwrap();
    assert_eq!(from_crlf.diagnostics, from_lf.diagnostics);
    assert_eq!(from_crlf, from_lf);
}

#[test]
fn file_that_is_not_utf8_reads_as_windows_1252() {
    // A help string with byte 0x96, an en dash in Windows-1252 and invalid as UTF-8.
    let bytes = b"[helpstring(\"one \x96 two\")] library DashLib { };";
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("se-index-cp1252.idl");
    std::fs::write(&path, bytes).unwrap();
    let result = parse_idl_file(&path, &ParseOptions::default());
    std::fs::remove_file(&path).unwrap();
    let parsed = result.unwrap();
    assert_eq!(only_library(&parsed).help_string.as_deref(), Some("one \u{2013} two"));
}

#[test]
fn unknown_constructs_give_diagnostics_and_the_rest_parses() {
    let parsed = parse_fixture("damaged.idl", &ParseOptions::default());
    let diagnostic = |line: u32, message: &str| Diagnostic { line, message: message.to_owned() };
    assert_eq!(
        parsed.diagnostics,
        vec![
            diagnostic(9, "unknown library item 'widgetfactory'; skipped"),
            diagnostic(18, "expected a member name, found '=' in 'IGadgets'; member skipped"),
            diagnostic(26, "enum value '1 << 4' of 'gadgetShifted' not understood; skipped"),
            diagnostic(32, "module function in module 'GadgetHelpers'; skipped"),
        ]
    );
    let library = only_library(&parsed);
    assert_eq!(library.name, "DamagedLib");
    let order: Vec<&str> = library.types.iter().map(TypeDef::name).collect();
    assert_eq!(order, vec!["IGadgets", "GadgetKind", "GadgetHelpers"]);
    let gadgets = interface(library, "IGadgets");
    assert_eq!(names(gadgets), vec!["Count", "Wobble"]);
    assert_eq!(gadgets.members[1].dispid, Some(3));
    let TypeDef::Enum(kinds) = find(library, "GadgetKind") else { panic!("not an enum") };
    let values: Vec<(&str, i64)> =
        kinds.values.iter().map(|v| (v.name.as_str(), v.value)).collect();
    assert_eq!(values, vec![("gadgetOne", 1), ("gadgetTwo", 2)]);
    let TypeDef::Module(helpers) = find(library, "GadgetHelpers") else { panic!("not a module") };
    assert_eq!(helpers.constants.len(), 1);
    assert_eq!(helpers.constants[0].name, "Brim");
}

#[test]
fn input_without_a_library_is_not_idl() {
    let result = parse_idl("just some text, not an interface definition", &ParseOptions::default());
    assert!(matches!(result, Err(IdlError::NotIdl)), "{result:?}");
    assert!(matches!(parse_idl("", &ParseOptions::default()), Err(IdlError::NotIdl)));
}

#[test]
fn input_over_the_size_cap_is_refused() {
    let limit = usize::try_from(MAX_IDL_BYTES).unwrap();
    let source = " ".repeat(limit + 1);
    match parse_idl(&source, &ParseOptions::default()) {
        Err(IdlError::TooLarge { size, limit }) => {
            assert_eq!(size, MAX_IDL_BYTES + 1);
            assert_eq!(limit, MAX_IDL_BYTES);
        }
        other => panic!("expected TooLarge, got {other:?}"),
    }

    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("se-index-oversized.idl");
    let file = std::fs::File::create(&path).unwrap();
    file.set_len(MAX_IDL_BYTES + 1).unwrap();
    drop(file);
    let result = parse_idl_file(&path, &ParseOptions::default());
    std::fs::remove_file(&path).unwrap();
    assert!(
        matches!(result, Err(IdlError::TooLarge { size, .. }) if size == MAX_IDL_BYTES + 1),
        "{result:?}"
    );
}

#[test]
fn missing_file_is_an_io_error_with_its_cause() {
    let path = fixture("no-such-file.idl");
    let error = parse_idl_file(&path, &ParseOptions::default()).unwrap_err();
    assert!(matches!(&error, IdlError::Io { path: p, .. } if p == &path), "{error:?}");
    assert!(std::error::Error::source(&error).is_some());
}

#[test]
fn every_truncation_of_a_fixture_parses_without_panicking() {
    for name in ["synthetic.idl", "damaged.idl"] {
        let source = std::fs::read_to_string(fixture(name)).unwrap();
        for (cut, _) in source.char_indices() {
            // Ok or a hard error are both fine; a panic or a hang is not.
            let _ = parse_idl(&source[..cut], &ParseOptions { keep_plumbing: cut % 2 == 0 });
        }
    }
}

#[test]
fn stray_punctuation_is_skipped() {
    let source = "} ] ) ; [ library Odd { ] ) ; [x( } ; interface ; }; } library Even { };";
    let parsed = parse_idl(source, &ParseOptions::default()).unwrap();
    let names: Vec<&str> = parsed.libraries.iter().map(|l| l.name.as_str()).collect();
    assert!(names.contains(&"Even"), "{parsed:?}");
    assert!(!parsed.diagnostics.is_empty());
}
