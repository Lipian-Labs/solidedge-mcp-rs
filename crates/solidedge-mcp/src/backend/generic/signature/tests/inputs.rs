// SPDX-License-Identifier: MIT OR Apache-2.0
//! Input arrays of objects and inputs written with one pointer: how each declared shape is
//! classed, what stays refused, the plan that names the arrays of objects, and each refusal's
//! sentence. Every name is invented.

use super::*;

/// The named types of the parent tests, with an alias of an array and an alias of a pointer.
fn more_named() -> NamedKinds {
    let mut named = named();
    named.insert("Grid", NamedKind::Alias("SAFEARRAY(double)".to_owned()));
    named.insert("Handle", NamedKind::Alias("double*".to_owned()));
    named
}

fn handle_at(slot: u32) -> HandleText {
    HandleText::parse(&format!("obj-1-1-{slot}-1")).unwrap()
}

fn objects(slots: &[u32]) -> GenericArg {
    GenericArg::ObjectArray(slots.iter().map(|slot| handle_at(*slot)).collect())
}

fn number(value: f64) -> GenericArg {
    GenericArg::Scalar(Scalar::Number(value))
}

#[test]
fn arrays_of_objects_and_inputs_with_one_pointer_are_classified() {
    use ParamClass::*;
    let cases: [(&str, ParamClass); 18] = [
        ("SAFEARRAY(IDispatch*)", ObjectArray),
        ("SAFEARRAY(IDispatch*)*", ObjectArray),
        ("SAFEARRAY(IUnknown*)", ObjectArray),
        ("SAFEARRAY(IUnknown*)*", ObjectArray),
        ("SAFEARRAY(Sprocket*)", ObjectArray),
        ("SAFEARRAY(Sprocket*)*", ObjectArray),
        // An input with one pointer takes the value the type without it takes.
        ("double*", Number),
        ("single*", Number),
        ("long*", Integer),
        ("unsigned long*", Integer),
        ("BSTR*", Text),
        ("VARIANT_BOOL*", Boolean),
        ("VARIANT*", Anything),
        ("SpinDirection*", Integer),
        ("Colour*", Integer),
        ("Shade*", Integer),
        // Unchanged: an array of plain values with one pointer, an object with one.
        ("SAFEARRAY(double)*", Array),
        ("Sprocket*", Object),
    ];
    let named = more_named();
    for (type_text, class) in cases {
        assert_eq!(classify(type_text, &named, MAX_ALIAS_DEPTH), class, "{type_text}");
    }
}

#[test]
fn other_pointers_and_arrays_stay_refused() {
    let refused = [
        "SAFEARRAY(IDispatch*)**",
        "SAFEARRAY(Sprocket*)**",
        "SAFEARRAY(IDispatch)",
        "SAFEARRAY(Sprocket)*",
        "SAFEARRAY(SAFEARRAY(IDispatch*))",
        "SAFEARRAY(double*)",
        "double**",
        "SpinDirection**",
        "IDispatch**",
        "Sprocket**",
        "DATE*",
        "CURRENCY*",
        "void*",
        "Point3d*",
        "Unknown*",
        "Loop*",
        "Grid*",
        "Handle",
        "Handle*",
    ];
    let named = more_named();
    for type_text in refused {
        let class = classify(type_text, &named, MAX_ALIAS_DEPTH);
        assert_eq!(class, ParamClass::Unsupported, "{type_text}");
    }
}

/// A method taking an array of objects, an array of interfaces, and inputs with one pointer.
fn spin() -> MemberDetail {
    method(vec![
        param("Faces", "SAFEARRAY(IDispatch*)", false),
        param("Gears", "SAFEARRAY(Sprocket*)*", false),
        param("Size", "double*", false),
        param("Way", "SpinDirection*", false),
        param("Label", "BSTR*", true),
        param("Any", "VARIANT*", true),
    ])
}

#[test]
fn fitting_arguments_pass_and_the_plan_names_the_arrays_of_objects() {
    let entry = spin();
    let cases: [(Vec<GenericArg>, Vec<usize>); 3] = [
        (vec![objects(&[1, 2]), objects(&[3]), number(0.5), int(1)], vec![0, 1]),
        (
            vec![GenericArg::Array(Vec::new()), objects(&[3]), int(2), int(0), text("a")],
            vec![0, 1],
        ),
        (
            vec![
                objects(&[1]),
                GenericArg::Array(Vec::new()),
                number(1.5),
                int(1),
                GenericArg::Missing,
                objects(&[4]),
            ],
            vec![0, 1],
        ),
    ];
    for (args, object_arrays) in cases {
        let expected = CallPlan { object_arrays, ..CallPlan::default() };
        assert_eq!(plan(CallKind::Call, &entry, &args), Ok(expected), "{args:?}");
    }
    // A get takes them too.
    let faces = vec![param("Faces", "SAFEARRAY(IDispatch*)", false)];
    let property = detail(MemberKind::Property, &["get"], faces);
    let expected = CallPlan { object_arrays: vec![0], ..CallPlan::default() };
    assert_eq!(plan(CallKind::Get, &property, &[objects(&[1])]), Ok(expected));
}

#[test]
fn each_wrong_argument_is_refused_with_its_own_sentence() {
    let entry = spin();
    let spin = "Widget.Spin (library DemoLib)";
    let faces = |given: &str| {
        format!(
            "Argument 1 (Faces) of {spin} is declared SAFEARRAY(IDispatch*) and takes an array \
             of object handles ([{{\"handle\": \"obj-...\"}}, ...], empty allowed); {given} was \
             given."
        )
    };
    let rest = [objects(&[3]), number(0.5), int(1)];
    let with_first = |first: GenericArg| {
        std::iter::once(first).chain(rest.iter().cloned()).collect::<Vec<GenericArg>>()
    };
    let cases: [(Vec<GenericArg>, String); 6] = [
        (with_first(GenericArg::Array(vec![Scalar::Int(1)])), faces("an array")),
        (with_first(handle()), faces("an object handle")),
        (with_first(GenericArg::Null), faces("null")),
        (
            vec![objects(&[1]), objects(&[3]), text("0.5"), int(1)],
            format!(
                "Argument 3 (Size) of {spin} is declared double* and takes a number; a string \
                 was given."
            ),
        ),
        (
            vec![objects(&[1]), objects(&[3]), number(0.5), number(1.5)],
            format!(
                "Argument 4 (Way) of {spin} is declared SpinDirection* and takes an integer; a \
                 number was given."
            ),
        ),
        (
            vec![objects(&[1]), objects(&[3]), objects(&[4]), int(1)],
            format!(
                "Argument 3 (Size) of {spin} is declared double* and takes a number; an array of \
                 object handles was given."
            ),
        ),
    ];
    for (args, expected) in cases {
        assert_eq!(run(CallKind::Call, &entry, &args), Err(expected), "{args:?}");
    }
}

#[test]
fn a_plain_array_parameter_does_not_take_object_handles() {
    let entry = method(vec![param("Values", "SAFEARRAY(double)*", false)]);
    assert_eq!(
        run(CallKind::Call, &entry, &[objects(&[1])]),
        Err("Argument 1 (Values) of Widget.Spin (library DemoLib) is declared \
             SAFEARRAY(double)* and takes an array; an array of object handles was given."
            .to_owned())
    );
}

#[test]
fn inputs_still_refused_say_their_type() {
    let entry = method(vec![
        param("Deep", "SAFEARRAY(IDispatch*)**", true),
        param("When", "DATE*", true),
        param("Twice", "double**", true),
    ]);
    let spin = "Widget.Spin (library DemoLib)";
    let unsupported = |at: &str, type_text: &str| {
        format!(
            "{at} of {spin} is declared {type_text}, a type these tools cannot pass yet; \
             nothing was sent."
        )
    };
    let cases: [(Vec<GenericArg>, String); 3] = [
        (vec![objects(&[1])], unsupported("Argument 1 (Deep)", "SAFEARRAY(IDispatch*)**")),
        (vec![GenericArg::Missing, number(1.0)], unsupported("Argument 2 (When)", "DATE*")),
        (
            vec![GenericArg::Missing, GenericArg::Missing, number(1.0)],
            unsupported("Argument 3 (Twice)", "double**"),
        ),
    ];
    for (args, expected) in cases {
        assert_eq!(run(CallKind::Call, &entry, &args), Err(expected), "{args:?}");
    }
}

#[test]
fn an_in_out_array_of_objects_takes_object_handles_as_its_start() {
    let entry = method(vec![
        output("Faces", "SAFEARRAY(IDispatch*)*", Direction::InOut, false),
        output("Items", "SAFEARRAY(VARIANT)*", Direction::InOut, true),
    ]);
    for args in [
        vec![objects(&[1, 2])],
        vec![GenericArg::Array(Vec::new()), objects(&[3])],
        vec![GenericArg::Out, GenericArg::Out],
    ] {
        assert!(plan(CallKind::Call, &entry, &args).is_ok(), "{args:?}");
    }
    assert_eq!(
        run(CallKind::Call, &entry, &[GenericArg::Array(vec![Scalar::Int(1)])]),
        Err("Argument 1 (Faces) of Widget.Spin (library DemoLib) is declared \
             SAFEARRAY(IDispatch*)* and takes {\"out\": true} or an array of object handles \
             ([{\"handle\": \"obj-...\"}, ...]); an array was given."
            .to_owned())
    );
}
