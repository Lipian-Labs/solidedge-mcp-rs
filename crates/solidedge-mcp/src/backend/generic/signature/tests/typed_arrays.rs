// SPDX-License-Identifier: MIT OR Apache-2.0
//! Input arrays of plain values: the plan records each one's element type from the
//! by-reference table, an array of `VARIANT` (or of a type the table cannot place) is left to
//! go as an array of variants, and an item of another type is refused with its own sentence.
//! Every name is invented.

use super::*;
use crate::backend::generic::InputArray;

/// The named types of the parent tests, with an alias of an array of doubles.
fn more_named() -> NamedKinds {
    let mut named = named();
    named.insert("Grid", NamedKind::Alias("SAFEARRAY(double)".to_owned()));
    named
}

fn plan_with(entry: &MemberDetail, args: &[GenericArg]) -> Result<CallPlan, String> {
    let at = at();
    let named = more_named();
    let call = SignatureCall { kind: CallKind::Call, at: &at, args, named: &named };
    check(entry, &call).map_err(|refusal| refusal.to_string())
}

fn array(items: Vec<Scalar>) -> GenericArg {
    GenericArg::Array(items)
}

fn typed(position: usize, element: ByRefElement) -> InputArray {
    InputArray { position, element }
}

#[test]
fn the_plan_records_the_element_type_of_each_input_array() {
    let entry = method(vec![
        param("A", "SAFEARRAY(double)", false),
        param("B", "SAFEARRAY(long)*", false),
        param("C", "SAFEARRAY(SpinDirection)", false),
        param("D", "SAFEARRAY(BSTR)", false),
        param("E", "SAFEARRAY(VARIANT_BOOL)*", false),
        param("F", "SAFEARRAY(VARIANT)", false),
        param("G", "SAFEARRAY(Colour)", false),
        param("H", "Grid", false),
        param("I", "SAFEARRAY(int64)", false),
    ]);
    let args = [
        array(vec![Scalar::Int(1), Scalar::Number(2.5)]),
        array(vec![Scalar::Int(3)]),
        array(vec![Scalar::Int(0)]),
        array(vec![Scalar::Text("a".to_owned())]),
        array(vec![Scalar::Bool(true)]),
        array(vec![Scalar::Text("x".to_owned()), Scalar::Int(1)]),
        array(vec![Scalar::Int(7)]),
        array(Vec::new()),
        array(vec![Scalar::Int(1)]),
    ];
    let typed_arrays = vec![
        typed(0, ByRefElement::F64),
        typed(1, ByRefElement::I32),
        typed(2, ByRefElement::I32),
        typed(3, ByRefElement::Str),
        typed(4, ByRefElement::Bool),
        typed(6, ByRefElement::U32),
        typed(7, ByRefElement::F64),
    ];
    // F (an array of VARIANT) and I (no entry in the table) stay arrays of variants.
    let expected = CallPlan { typed_arrays, ..CallPlan::default() };
    assert_eq!(plan_with(&entry, &args), Ok(expected));
}

#[test]
fn an_item_of_another_type_is_refused_with_its_own_sentence() {
    let refused = |type_text: &str, takes: &str, given: &str| {
        format!(
            "Argument 1 (Values) of Widget.Spin (library DemoLib) is declared {type_text} and \
             takes {takes}; {given} was given."
        )
    };
    let cases = [
        (
            "SAFEARRAY(double)",
            array(vec![Scalar::Number(1.0), Scalar::Text("x".to_owned())]),
            refused("SAFEARRAY(double)", "an array of numbers", "an array holding a string"),
        ),
        (
            "SAFEARRAY(long)*",
            array(vec![Scalar::Number(1.5)]),
            refused(
                "SAFEARRAY(long)*",
                "an array of integers in the range of its type",
                "an array holding a number",
            ),
        ),
        (
            "SAFEARRAY(SpinDirection)",
            array(vec![Scalar::Int(5_000_000_000)]),
            refused(
                "SAFEARRAY(SpinDirection)",
                "an array of integers in the range of its type",
                "an array holding an integer out of range",
            ),
        ),
        (
            "SAFEARRAY(VARIANT_BOOL)*",
            array(vec![Scalar::Int(1)]),
            refused(
                "SAFEARRAY(VARIANT_BOOL)*",
                "an array of booleans (true or false)",
                "an array holding an integer",
            ),
        ),
    ];
    for (type_text, arg, expected) in cases {
        let entry = method(vec![param("Values", type_text, false)]);
        assert_eq!(plan_with(&entry, &[arg]), Err(expected), "{type_text}");
    }
}
