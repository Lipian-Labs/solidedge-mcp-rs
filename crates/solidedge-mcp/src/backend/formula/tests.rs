// SPDX-License-Identifier: MIT OR Apache-2.0
//! Names, formulas, loops and refusal codes without Solid Edge. Every name is invented.

use super::*;

fn table(entries: &[(&str, &str)]) -> Vec<TableEntry> {
    entries
        .iter()
        .map(|&(name, formula)| TableEntry { name: name.to_owned(), formula: formula.to_owned() })
        .collect()
}

#[test]
fn names_are_whole_identifiers_in_order_of_first_use() {
    assert_eq!(names_used("Width/2 + Height*Width"), ["Width", "Height"]);
    assert_eq!(names_used("Width_2 - Width"), ["Width_2", "Width"]);
    assert_eq!(names_used("(A+B)*c"), ["A", "B", "c"]);
}

#[test]
fn names_differing_only_in_case_are_one_name() {
    assert_eq!(names_used("width + WIDTH + Width"), ["width"]);
    assert!(same("TubeOD", "tubeod"));
    assert!(!same("TubeOD", "TubeID"));
}

#[test]
fn function_names_are_skipped_but_their_arguments_are_read() {
    assert_eq!(names_used("IF(Width > 2, INT(Height), Depth)"), ["Width", "Height", "Depth"]);
    assert_eq!(names_used("sin (Angle)"), ["Angle"]);
}

#[test]
fn strings_and_numbers_with_glued_units_are_skipped() {
    assert_eq!(names_used("\"Width\" + Height"), ["Height"]);
    assert_eq!(names_used("2in + 1e3 + .5mm"), Vec::<String>::new());
    assert_eq!(names_used("Width2 * 3"), ["Width2"]);
    // A unit after a space reads as a name; it matters only when the table has it.
    assert_eq!(names_used("2 in"), ["in"]);
    assert_eq!(names_used("\"open"), Vec::<String>::new());
}

#[test]
fn a_formula_using_its_own_name_is_the_shortest_loop() {
    let path = find_loop("Width", "width + 1", &[]).unwrap();
    assert_eq!(loop_text(&path), "Width -> Width");
}

#[test]
fn a_two_step_loop_is_printed_whole() {
    let t = table(&[("Width", "2 in"), ("TubeOD", "Width")]);
    let path = find_loop("Width", "TubeOD", &t).unwrap();
    assert_eq!(loop_text(&path), "Width -> TubeOD -> Width");
}

#[test]
fn a_longer_loop_through_a_dimension_keeps_the_table_spelling() {
    let t = table(&[("Width", "1"), ("A", "width*2"), ("V101", "a"), ("B", "V101 + 1")]);
    let path = find_loop("WIDTH", "b / 2", &t).unwrap();
    assert_eq!(loop_text(&path), "WIDTH -> B -> V101 -> A -> WIDTH");
}

#[test]
fn the_shortest_of_two_loops_is_reported() {
    let t = table(&[("Width", "1"), ("Far", "Mid"), ("Mid", "Width"), ("Near", "Width")]);
    let path = find_loop("Width", "Far + Near", &t).unwrap();
    assert_eq!(loop_text(&path), "Width -> Near -> Width");
}

#[test]
fn the_old_formula_of_the_name_does_not_count() {
    // Width uses TubeOD today; the new formula drops that, so no loop remains.
    let t = table(&[("Width", "TubeOD"), ("TubeOD", "3 in")]);
    assert_eq!(find_loop("Width", "4 in", &t), None);
    assert_eq!(find_loop("TubeOD", "5 in", &t), None);
}

#[test]
fn chains_without_a_way_back_are_no_loop() {
    let t = table(&[("Width", "2 in"), ("Half", "Width/2"), ("Quarter", "Half/2")]);
    assert_eq!(find_loop("Height", "Quarter + Half", &t), None);
    assert_eq!(find_loop("Width", "Unknown * 2", &t), None);
    // Loops among other names that never reach the edited one are not its concern.
    let t = table(&[("P", "Q"), ("Q", "P")]);
    assert_eq!(find_loop("Width", "P", &t), None);
}

#[test]
fn a_name_inside_a_longer_name_or_a_string_closes_no_loop() {
    let t = table(&[("Width", "1"), ("WidthMax", "Width + 1"), ("Label", "\"Width\"")]);
    assert_eq!(find_loop("Width", "WidthMax2 + Label", &t), None);
    let path = find_loop("Width", "INT(WidthMax)", &t).unwrap();
    assert_eq!(loop_text(&path), "Width -> WidthMax -> Width");
}

#[test]
fn dependents_are_the_entries_that_use_the_name_directly() {
    let t = table(&[
        ("Width", "2 in"),
        ("Half", "width/2"),
        ("Quarter", "Half/2"),
        ("V12", "IF(Width > 1, Width, 1)"),
    ]);
    assert_eq!(dependents("Width", &t), ["Half", "V12"]);
    assert_eq!(dependents("Quarter", &t), Vec::<String>::new());
}

#[test]
fn names_must_start_with_a_letter_and_stay_short() {
    for good in ["Width", "w", "Tube_OD", "A1_b2"] {
        assert!(check_name(good, "name").is_ok(), "{good}");
    }
    let long = "a".repeat(MAX_NAME_CHARS.checked_add(1).unwrap());
    for bad in ["", "1Width", "_Width", "Tube OD", "Tube-OD", "Größe", long.as_str()] {
        let err = check_name(bad, "name").unwrap_err();
        assert!(err.contains("must start with a letter"), "{bad}: {err}");
    }
    assert!(check_name(&"a".repeat(MAX_NAME_CHARS), "name").is_ok());
}

#[test]
fn formulas_must_not_be_blank_long_or_links() {
    for good in ["Width/2", "2 in", "IF(Width > 1, 2, 3)", "\"text\""] {
        assert!(check_formula(good, "formula").is_ok(), "{good}");
    }
    assert!(check_formula("  ", "formula").unwrap_err().contains("blank"));
    let long = "1".repeat(MAX_FORMULA_CHARS.checked_add(1).unwrap());
    assert!(check_formula(&long, "formula").unwrap_err().contains("longer than"));
    for link in ["@'C:\\parts\\base.par'!Width", " @Width", "'base.par'!Width"] {
        let err = check_formula(link, "formula").unwrap_err();
        assert!(err.contains("links between files are not supported yet"), "{link}: {err}");
    }
    assert!(check_formula("Width\n+1", "formula").unwrap_err().contains("control"));
}

#[test]
fn the_four_refusal_codes_have_words_and_others_have_none() {
    let cases = [
        (0x8001_0019_u32, FormulaRefusal::UsesItself, "uses Width itself"),
        (0x8001_0007_u32, FormulaRefusal::Loop, "would close a loop"),
        (0x8001_0006_u32, FormulaRefusal::UnknownName, "does not have"),
        (0x8001_0005_u32, FormulaRefusal::NameExists, "already used"),
    ];
    for (code, refusal, words) in cases {
        let scode = code as i32;
        assert_eq!(FormulaRefusal::from_scode(scode), Some(refusal));
        assert_eq!(refusal.scode(), scode);
        let text = refusal.words("Width");
        assert!(text.contains(words), "{text}");
        assert!(text.contains(&format!("{code:#010X}")), "{text}");
    }
    assert_eq!(FormulaRefusal::from_scode(0x8000_4005_u32 as i32), None);
    assert_eq!(FormulaRefusal::from_scode(0), None);
}
