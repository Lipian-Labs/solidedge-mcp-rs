// SPDX-License-Identifier: MIT OR Apache-2.0
//! The by-reference mapping, table-driven over declared types as the index writes them: each
//! type the table places, and each it refuses. The check of the arguments is tested with the
//! rest of the signature check (`signature/tests.rs`). Every name is invented.

use super::*;

fn named() -> NamedKinds {
    let mut named = NamedKinds::default();
    named.insert("SpinDirection", NamedKind::Enum);
    named.insert("Sprocket", NamedKind::Interface);
    named.insert("Colour", NamedKind::Alias("unsigned long".to_owned()));
    named.insert("Shade", NamedKind::Alias("Colour".to_owned()));
    named.insert("Loop", NamedKind::Alias("Loop".to_owned()));
    named.insert("Grid", NamedKind::Alias("SAFEARRAY(double)".to_owned()));
    named.insert("Point3d", NamedKind::Other);
    named
}

#[test]
fn each_declared_type_maps_to_its_kind_or_is_refused() {
    use ByRefElement::*;
    let one = |element| Some(ByRefKind { element, array: false });
    let many = |element| Some(ByRefKind { element, array: true });
    let cases: [(&str, Option<ByRefKind>); 52] = [
        ("double*", one(F64)),
        ("DOUBLE*", one(F64)),
        ("single*", one(F32)),
        ("float*", one(F32)),
        ("long*", one(I32)),
        ("int*", one(I32)),
        ("LONG*", one(I32)),
        ("SpinDirection*", one(I32)),
        ("unsigned long*", one(U32)),
        ("ULONG*", one(U32)),
        ("Colour*", one(U32)),
        ("Shade*", one(U32)),
        ("short*", one(I16)),
        ("unsigned char*", one(U8)),
        ("VARIANT_BOOL*", one(Bool)),
        ("BSTR*", one(Str)),
        ("VARIANT*", one(Variant)),
        ("IDispatch**", one(Object)),
        ("Sprocket**", one(Object)),
        ("SAFEARRAY(double)*", many(F64)),
        ("SAFEARRAY(long)*", many(I32)),
        ("SAFEARRAY(unsigned char)*", many(U8)),
        ("SAFEARRAY(VARIANT_BOOL)*", many(Bool)),
        ("SAFEARRAY(BSTR)*", many(Str)),
        ("SAFEARRAY(IDispatch*)*", many(Object)),
        ("SAFEARRAY(Sprocket*)*", many(Object)),
        ("SAFEARRAY(SpinDirection)*", many(I32)),
        ("SAFEARRAY(Colour)*", many(U32)),
        ("SAFEARRAY(VARIANT)*", many(Variant)),
        // Not one pointer more than a value type.
        ("double", None),
        ("double**", None),
        ("IDispatch*", None),
        ("Sprocket*", None),
        ("SpinDirection**", None),
        ("SAFEARRAY(double)", None),
        ("SAFEARRAY(double)**", None),
        ("SAFEARRAY(IDispatch)*", None),
        // Types the table cannot place: refused, never guessed.
        ("IUnknown**", None),
        ("DATE*", None),
        ("CURRENCY*", None),
        ("DECIMAL*", None),
        ("char*", None),
        ("int64*", None),
        ("unsigned short*", None),
        ("unsigned int*", None),
        ("Point3d*", None),
        ("Unknown*", None),
        ("Loop*", None),
        ("Grid*", None),
        ("SAFEARRAY(Point3d)*", None),
        ("SAFEARRAY(DATE)*", None),
        ("SAFEARRAY(SAFEARRAY(double))*", None),
    ];
    let named = named();
    for (type_text, expected) in cases {
        assert_eq!(by_ref_kind(type_text, &named), expected, "{type_text}");
    }
}

#[test]
fn a_plan_finds_its_outputs_by_position() {
    let kind = ByRefKind { element: ByRefElement::F64, array: false };
    let low = OutputParam { position: 2, name: "Low".to_owned(), kind };
    let plan = CallPlan { outputs: vec![low.clone()], ..CallPlan::default() };
    assert_eq!(plan.output_at(2), Some(&low));
    assert_eq!(plan.output_at(1), None);
    assert_eq!(CallPlan::default().output_at(0), None);
}
