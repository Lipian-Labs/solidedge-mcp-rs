// SPDX-License-Identifier: MIT OR Apache-2.0
//! The signature check, table-driven over invented index entries: declared types as the index
//! writes them, each refusal, and its sentence; the plan of `out` and `in out` parameters.

use se_com::automation::{ByRefElement, ByRefKind};
use se_index::db::{Direction, MemberDetail, MemberKind, ParamInfo};

use super::*;
use crate::backend::generic::{HandleText, ObjectType, OutputParam};

fn param(name: &str, type_text: &str, optional: bool) -> ParamInfo {
    ParamInfo {
        name: name.to_owned(),
        type_text: Some(type_text.to_owned()),
        direction: Some(Direction::In),
        optional,
        default_value: None,
        description: None,
    }
}

fn detail(kind: MemberKind, accessors: &[&str], params: Vec<ParamInfo>) -> MemberDetail {
    MemberDetail {
        library: "DemoLib".to_owned(),
        type_name: "Widget".to_owned(),
        declared_in: "Widget".to_owned(),
        name: "Spin".to_owned(),
        kind,
        access: None,
        accessors: accessors.iter().map(|a| (*a).to_owned()).collect(),
        dispid: Some(1),
        signature: Some("Spin()".to_owned()),
        return_type: None,
        params,
        other_help_params: Vec::new(),
        hidden: false,
        restricted: false,
        vararg: false,
        description: None,
        kind_line: None,
        returns: None,
        remarks: None,
        syntax: Vec::new(),
        examples: Vec::new(),
        example_text: None,
        see_also: Vec::new(),
        help_page: None,
        help_only: false,
    }
}

fn method(params: Vec<ParamInfo>) -> MemberDetail {
    detail(MemberKind::Method, &["method"], params)
}

fn at() -> MemberRef {
    MemberRef {
        object: ObjectType { name: "Widget".to_owned(), library: "DemoLib".to_owned() },
        member: "Spin".to_owned(),
    }
}

fn named() -> NamedKinds {
    let mut named = NamedKinds::default();
    named.insert("SpinDirection", NamedKind::Enum);
    named.insert("Sprocket", NamedKind::Interface);
    named.insert("Colour", NamedKind::Alias("unsigned long".to_owned()));
    named.insert("Shade", NamedKind::Alias("Colour".to_owned()));
    named.insert("Loop", NamedKind::Alias("Loop".to_owned()));
    named.insert("Point3d", NamedKind::Other);
    named
}

fn plan(kind: CallKind, detail: &MemberDetail, args: &[GenericArg]) -> Result<CallPlan, String> {
    let at = at();
    let named = named();
    let call = SignatureCall { kind, at: &at, args, named: &named };
    check(detail, &call).map_err(|refusal| refusal.to_string())
}

fn run(kind: CallKind, detail: &MemberDetail, args: &[GenericArg]) -> Result<(), String> {
    plan(kind, detail, args).map(|_| ())
}

/// An `out` or `in out` parameter.
fn output(name: &str, type_text: &str, direction: Direction, optional: bool) -> ParamInfo {
    ParamInfo { direction: Some(direction), ..param(name, type_text, optional) }
}

fn int(n: i64) -> GenericArg {
    GenericArg::Scalar(Scalar::Int(n))
}

fn text(t: &str) -> GenericArg {
    GenericArg::Scalar(Scalar::Text(t.to_owned()))
}

fn handle() -> GenericArg {
    GenericArg::Handle(HandleText::parse("obj-1-1-1-1").unwrap())
}

#[test]
fn declared_types_are_classified_coarsely() {
    use ParamClass::*;
    let cases: [(&str, ParamClass); 28] = [
        ("BSTR", Text),
        ("long", Integer),
        ("short", Integer),
        ("unsigned long", Integer),
        ("int64", Integer),
        ("LONG", Integer),
        ("SpinDirection", Integer),
        ("Colour", Integer),
        ("Shade", Integer),
        ("double", Number),
        ("single", Number),
        ("float", Number),
        ("VARIANT_BOOL", Boolean),
        ("VARIANT", Anything),
        ("IDispatch*", Object),
        ("IUnknown*", Object),
        ("Sprocket*", Object),
        ("SAFEARRAY(double)", Array),
        ("SAFEARRAY(double)*", Array),
        ("SAFEARRAY(VARIANT)*", Array),
        // What cannot be passed is refused, never guessed.
        ("SAFEARRAY(IDispatch*)*", Unsupported),
        ("SAFEARRAY(double)**", Unsupported),
        ("long*", Unsupported),
        ("BSTR*", Unsupported),
        ("Sprocket", Unsupported),
        ("Point3d", Unsupported),
        ("Loop", Unsupported),
        ("DATE", Unsupported),
    ];
    let named = named();
    for (type_text, class) in cases {
        assert_eq!(classify(type_text, &named, MAX_ALIAS_DEPTH), class, "{type_text}");
    }
    assert_eq!(classify("Unknown", &NamedKinds::default(), MAX_ALIAS_DEPTH), Unsupported);
    assert_eq!(classify("CURRENCY", &named, MAX_ALIAS_DEPTH), Unsupported);
}

#[test]
fn only_named_types_are_looked_up() {
    let entry = method(vec![
        param("A", "long", false),
        param("B", "SpinDirection", false),
        param("C", "Sprocket*", false),
        param("D", "SAFEARRAY(Colour)*", false),
        param("E", "IDispatch*", false),
        param("F", "SpinDirection", true),
    ]);
    assert_eq!(named_types(&entry), ["Colour", "SpinDirection", "Sprocket"]);
}

#[test]
fn fitting_arguments_pass() {
    let entry = method(vec![
        param("Label", "BSTR", false),
        param("Turns", "double", false),
        param("Direction", "SpinDirection", true),
        param("Target", "Sprocket*", true),
        param("Extra", "VARIANT", true),
    ]);
    let cases: [Vec<GenericArg>; 5] = [
        vec![text("a"), int(2)],
        vec![text("a"), GenericArg::Scalar(Scalar::Number(0.5)), int(1)],
        vec![text("a"), int(2), GenericArg::Missing, handle()],
        vec![text("a"), int(2), int(1), GenericArg::Null, GenericArg::Array(Vec::new())],
        vec![text("a"), int(2), GenericArg::Missing, GenericArg::Missing, handle()],
    ];
    for args in cases {
        assert_eq!(run(CallKind::Call, &entry, &args), Ok(()), "{args:?}");
    }
}

#[test]
fn each_mismatch_is_refused_with_its_own_sentence() {
    let entry = method(vec![
        param("Label", "BSTR", false),
        param("Turns", "double", false),
        param("When", "DATE", true),
        param("Target", "Sprocket*", true),
    ]);
    let cases: [(Vec<GenericArg>, &str); 6] = [
        (
            vec![text("a")],
            "Widget.Spin (library DemoLib) needs at least 2 arguments; 1 given. se_api_member \
             shows its parameters.",
        ),
        (
            vec![text("a"), int(1), GenericArg::Missing, GenericArg::Null, int(5)],
            "Widget.Spin (library DemoLib) takes at most 4 arguments; 5 given. se_api_member \
             shows its parameters.",
        ),
        (
            vec![GenericArg::Missing, int(1)],
            "Argument 1 (Label) of Widget.Spin (library DemoLib) is required; {\"missing\": \
             true} leaves out optional arguments only.",
        ),
        (
            vec![text("a"), text("2")],
            "Argument 2 (Turns) of Widget.Spin (library DemoLib) is declared double and takes a \
             number; a string was given.",
        ),
        (
            vec![text("a"), int(1), GenericArg::Scalar(Scalar::Number(1.0))],
            "Argument 3 (When) of Widget.Spin (library DemoLib) is declared DATE, a type these \
             tools cannot pass yet; nothing was sent.",
        ),
        (
            vec![text("a"), int(1), GenericArg::Missing, int(7)],
            "Argument 4 (Target) of Widget.Spin (library DemoLib) is declared Sprocket* and \
             takes an object handle ({\"handle\": \"obj-...\"}) or null; an integer was given.",
        ),
    ];
    for (args, expected) in cases {
        assert_eq!(run(CallKind::Call, &entry, &args), Err(expected.to_owned()), "{args:?}");
    }
}

#[test]
fn the_member_itself_is_checked_first() {
    let property = detail(MemberKind::Property, &["get", "put"], Vec::new());
    let field = detail(MemberKind::Property, &["field"], Vec::new());
    let write_only = detail(MemberKind::Property, &["put"], Vec::new());
    let event = detail(MemberKind::Event, &["method"], Vec::new());
    let mut help_only = method(Vec::new());
    help_only.help_only = true;
    let mut restricted = method(Vec::new());
    restricted.restricted = true;
    let mut vararg = method(vec![param("Items", "SAFEARRAY(VARIANT)", false)]);
    vararg.vararg = true;
    let output = detail(
        MemberKind::Property,
        &["get"],
        vec![output("Size", "double*", Direction::InOut, false)],
    );
    let plain = method(Vec::new());
    let spin = "Widget.Spin (library DemoLib)";
    let cases: [(CallKind, &MemberDetail, Result<(), String>); 10] = [
        (CallKind::Get, &property, Ok(())),
        (CallKind::Get, &field, Ok(())),
        (
            CallKind::Call,
            &property,
            Err(format!("{spin} is a property, not a method: use se_get.")),
        ),
        (CallKind::Get, &plain, Err(format!("{spin} is a method, not a property: use se_call."))),
        (
            CallKind::Get,
            &write_only,
            Err(format!(
                "{spin} is a property that can only be written, and no tool here writes \
                 properties."
            )),
        ),
        (
            CallKind::Call,
            &event,
            Err(format!("{spin} is an event; events cannot be read or called.")),
        ),
        (
            CallKind::Call,
            &help_only,
            Err(format!(
                "{spin} is known only from the help pages, so there is no signature to check the \
                 arguments against; nothing was sent."
            )),
        ),
        (
            CallKind::Call,
            &restricted,
            Err(format!(
                "{spin} is marked restricted in the type library (not meant for automation \
                 clients); nothing was sent."
            )),
        ),
        (
            CallKind::Call,
            &vararg,
            Err(format!(
                "{spin} takes a variable number of arguments, which these tools do not pass yet."
            )),
        ),
        (
            CallKind::Get,
            &output,
            Err(format!(
                "{spin} has an output parameter passed by reference (argument 1 (Size)); se_get \
                 does not pass those, so nothing was sent. Outputs come back from methods, with \
                 se_call."
            )),
        ),
    ];
    for (kind, entry, expected) in cases {
        let args = if entry.params.is_empty() { Vec::new() } else { vec![int(1)] };
        assert_eq!(run(kind, entry, &args), expected, "{kind:?} {:?}", entry.kind);
    }
}

#[test]
fn the_entry_with_a_signature_is_picked() {
    let mut help_only = method(Vec::new());
    help_only.help_only = true;
    let real = method(vec![param("A", "long", false)]);
    let found = [help_only.clone(), real.clone()];
    assert_eq!(pick(&found), Some(&real));
    assert_eq!(pick(std::slice::from_ref(&help_only)), Some(&help_only));
    assert_eq!(pick(&[]), None);
}

#[test]
fn outputs_are_planned_with_their_declared_type() {
    let entry = method(vec![
        param("Index", "long", false),
        output("Low", "double*", Direction::Out, false),
        output("Faces", "SAFEARRAY(IDispatch*)*", Direction::Out, false),
        output("Params", "SAFEARRAY(double)*", Direction::InOut, false),
        output("Info", "VARIANT*", Direction::Out, true),
    ]);
    let start = GenericArg::Array(vec![Scalar::Number(0.5), Scalar::Int(1)]);
    let args = [int(1), GenericArg::Out, GenericArg::Out, start, GenericArg::Missing];
    let planned = |position, name: &str, element, array| OutputParam {
        position,
        name: name.to_owned(),
        kind: ByRefKind { element, array },
    };
    let outputs = vec![
        planned(1, "Low", ByRefElement::F64, false),
        planned(2, "Faces", ByRefElement::Object, true),
        planned(3, "Params", ByRefElement::F64, true),
    ];
    assert_eq!(plan(CallKind::Call, &entry, &args), Ok(CallPlan { outputs }));
    // Without outputs the plan is empty.
    assert_eq!(plan(CallKind::Call, &method(Vec::new()), &[]), Ok(CallPlan::default()));
}

#[test]
fn in_out_parameters_take_a_start_value_of_their_type() {
    let entry = method(vec![
        output("Turns", "long*", Direction::InOut, false),
        output("Owner", "Sprocket**", Direction::InOut, false),
        output("Label", "BSTR*", Direction::InOut, false),
        output("Any", "VARIANT*", Direction::InOut, false),
    ]);
    let fitting: [Vec<GenericArg>; 3] = [
        vec![int(5), handle(), text("a"), GenericArg::Array(Vec::new())],
        vec![GenericArg::Out, GenericArg::Null, GenericArg::Out, handle()],
        vec![int(-5), GenericArg::Out, text(""), GenericArg::Scalar(Scalar::Bool(true))],
    ];
    for args in fitting {
        assert!(plan(CallKind::Call, &entry, &args).is_ok(), "{args:?}");
    }
}

#[test]
fn each_output_mistake_is_refused_with_its_own_sentence() {
    let entry = method(vec![
        param("Index", "long", false),
        output("Size", "double*", Direction::Out, false),
        output("Turns", "short*", Direction::InOut, true),
        output("When", "DATE*", Direction::Out, true),
    ]);
    let spin = "Widget.Spin (library DemoLib)";
    let short = |given: &str| {
        format!(
            "Argument 3 (Turns) of {spin} is declared short* and takes {{\"out\": true}} or an \
             integer in the range of its type; {given} was given."
        )
    };
    let cases: [(Vec<GenericArg>, String); 6] = [
        (
            vec![GenericArg::Out, GenericArg::Out],
            format!(
                "Argument 1 (Index) of {spin} is not an output; {{\"out\": true}} is taken only \
                 for out and in out parameters."
            ),
        ),
        (
            vec![int(1), GenericArg::Scalar(Scalar::Number(0.5))],
            format!(
                "Argument 2 (Size) of {spin} is an output: give {{\"out\": true}} for it \
                 ({{\"missing\": true}} when it is optional); its value comes back in the answer."
            ),
        ),
        (
            vec![int(1), GenericArg::Missing],
            format!(
                "Argument 2 (Size) of {spin} is required; {{\"missing\": true}} leaves out \
                 optional arguments only."
            ),
        ),
        (vec![int(1), GenericArg::Out, text("a")], short("a string")),
        (vec![int(1), GenericArg::Out, int(70_000)], short("an integer")),
        (
            vec![int(1), GenericArg::Out, GenericArg::Missing, GenericArg::Out],
            format!(
                "Argument 4 (When) of {spin} is an output declared DATE*, a type these tools \
                 cannot pass by reference; nothing was sent."
            ),
        ),
    ];
    for (args, expected) in cases {
        assert_eq!(run(CallKind::Call, &entry, &args), Err(expected), "{args:?}");
    }
}
