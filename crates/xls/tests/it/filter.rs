//! AutoFilter criteria, each record assembled here from [MS-XLS] 2.4.6 and 2.5.19; no Excel-produced file is used.

use super::common;

use common::{bof, cat, compound, eof, read_xls, rec, u16s};
use craft_xls::{CellError, FilterColumn, FilterCondition, FilterCriteria, FilterValue, Operator};

fn columns(sheet_records: &[Vec<u8>]) -> Vec<FilterColumn> {
    let xf = rec(0x00E0, &cat(&[&u16s(&[0, 0, 0]), &[0; 14]]));
    let globals = |pos: u32| cat(&[&bof(0x0005), &xf, &rec(0x0085, &cat(&[&pos.to_le_bytes(), &[0, 0, 6, 0], b"Sheet1"])), &eof()]);
    let sheet = cat(&[&bof(0x0010), &sheet_records.concat(), &eof()]);
    let stream = cat(&[&globals(globals(0).len() as u32), &sheet]);
    read_xls(&compound("Workbook", &stream)).unwrap().0.sheets[0].filter_columns.clone()
}

type Doper = [u8; 10];

fn number(sign: u8, n: f64) -> Doper {
    let mut d = [0u8; 10];
    d[0] = 4;
    d[1] = sign;
    d[2..].copy_from_slice(&n.to_le_bytes());
    d
}

/// An RK operand holding the integer `n`.
fn rk_int(sign: u8, n: i32) -> Doper {
    let mut d = [0u8; 10];
    d[0] = 2;
    d[1] = sign;
    d[2..6].copy_from_slice(&(((n as u32) << 2) | 2).to_le_bytes());
    d
}

/// A string operand of `len` characters; its text follows the record's DOPERs.
fn string(sign: u8, len: u8) -> Doper {
    let mut d = [0u8; 10];
    d[0] = 6;
    d[1] = sign;
    d[6] = len;
    d
}

fn bool_or_error(sign: u8, value: u8, is_error: bool) -> Doper {
    let mut d = [0u8; 10];
    d[0] = 8;
    d[1] = sign;
    d[2] = value;
    d[3] = u8::from(is_error);
    d
}

fn special(vt: u8) -> Doper {
    let mut d = [0u8; 10];
    d[0] = vt;
    d[1] = 2;
    d
}

/// An AutoFilter record: the column, the flags, the DOPERs, then the strings of the string DOPERs (compressed characters).
fn af(column: u16, flags: u16, d: [Doper; 2], strings: &[&str]) -> Vec<u8> {
    let tail: Vec<u8> = strings.iter().flat_map(|s| [&[0u8][..], s.as_bytes()].concat()).collect();
    rec(0x009E, &cat(&[&u16s(&[column, flags]), &d[0], &d[1], &tail]))
}

const OR: u16 = 0x0001;
const UNUSED: Doper = [0; 10];

fn cond(op: Operator, value: FilterValue) -> FilterCondition {
    FilterCondition { op, value }
}

#[test]
fn one_or_two_comparisons_with_their_operators_and_join() {
    // Signs: 1 <, 2 =, 3 <=, 4 >, 5 <>, 6 >=.
    let cols = columns(&[af(2, 0, [number(4, 5.5), rk_int(3, 9)], &[]), af(0, OR, [rk_int(1, -3), number(6, 0.25)], &[])]);
    let [and, or] = &cols[..] else { panic!("{cols:?}") };
    assert_eq!(and.column, 2);
    let FilterCriteria::Compare { first, second, or: joined } = &and.criteria else { panic!("{:?}", and.criteria) };
    assert_eq!(
        (first.clone(), second.clone(), *joined),
        (cond(Operator::Greater, FilterValue::Number(5.5)), Some(cond(Operator::LessOrEqual, FilterValue::Number(9.0))), false)
    );
    let FilterCriteria::Compare { first, second, or: joined } = &or.criteria else { panic!("{:?}", or.criteria) };
    assert_eq!(
        (first.clone(), second.clone(), *joined),
        (cond(Operator::Less, FilterValue::Number(-3.0)), Some(cond(Operator::GreaterOrEqual, FilterValue::Number(0.25))), true)
    );
}

#[test]
fn string_operands_take_their_text_from_the_tail_in_order() {
    let cols = columns(&[af(1, 0, [string(2, 3), string(5, 4)], &["abc", "wxyz"])]);
    let FilterCriteria::Compare { first, second, .. } = &cols[0].criteria else { panic!("{:?}", cols[0].criteria) };
    assert_eq!(*first, cond(Operator::Equal, FilterValue::Text("abc".into())));
    assert_eq!(*second, Some(cond(Operator::NotEqual, FilterValue::Text("wxyz".into()))));
}

#[test]
fn an_empty_string_operand_still_has_its_flag_byte_in_the_tail() {
    // The string of a string DOPER is an XLUnicodeStringNoCch, whose flag byte is there even for zero characters.
    let cols = columns(&[af(0, 0, [string(2, 0), string(5, 3)], &["", "abc"])]);
    let FilterCriteria::Compare { first, second, .. } = &cols[0].criteria else { panic!("{:?}", cols[0].criteria) };
    assert_eq!(*first, cond(Operator::Equal, FilterValue::Text(String::new())));
    assert_eq!(*second, Some(cond(Operator::NotEqual, FilterValue::Text("abc".into()))));
}

#[test]
fn blanks_non_blanks_booleans_and_errors() {
    let cols = columns(&[af(0, 0, [special(0x0C), special(0x0E)], &[]), af(1, 0, [bool_or_error(2, 1, false), bool_or_error(2, 0x2A, true)], &[])]);
    let FilterCriteria::Compare { first, second, .. } = &cols[0].criteria else { panic!() };
    assert_eq!((first.value.clone(), second.as_ref().map(|c| c.value.clone())), (FilterValue::Blanks, Some(FilterValue::NonBlanks)));
    let FilterCriteria::Compare { first, second, .. } = &cols[1].criteria else { panic!() };
    assert_eq!(first.value, FilterValue::Bool(true));
    assert_eq!(second.as_ref().map(|c| c.value.clone()), Some(FilterValue::Error(CellError::NA)));
}

#[test]
fn top_ten_says_top_or_bottom_items_or_percent_and_ignores_the_conditions() {
    let top10 = 0x0010;
    let (top, percent) = (0x0020, 0x0040);
    let cols = columns(&[af(0, top10 | top | (10 << 7), [UNUSED; 2], &[]), af(1, top10 | percent | (25 << 7), [UNUSED; 2], &[])]);
    assert_eq!(cols[0].criteria, FilterCriteria::Top10 { top: true, percent: false, count: 10 });
    assert_eq!(cols[1].criteria, FilterCriteria::Top10 { top: false, percent: true, count: 25 });
}

#[test]
fn a_column_without_a_usable_condition_or_with_a_cut_record_is_left_out() {
    let good = af(3, 0, [number(4, 1.0), UNUSED], &[]);
    let mut cut = af(4, 0, [string(2, 5), UNUSED], &["abc"]);
    cut.truncate(cut.len() - 1);
    let n = cut.len() - 4;
    cut[2..4].copy_from_slice(&(n as u16).to_le_bytes());
    let cols = columns(&[af(0, 0, [UNUSED; 2], &[]), cut, good]);
    assert_eq!(cols.iter().map(|c| c.column).collect::<Vec<_>>(), [3]);
}

#[test]
fn a_second_comparison_that_cannot_be_read_leaves_the_column_out() {
    // Sign 7 names no comparison.
    let cols = columns(&[af(0, 0, [number(4, 5.0), number(7, 1.0)], &[]), af(1, 0, [number(4, 5.0), UNUSED], &[])]);
    assert_eq!(cols.iter().map(|c| c.column).collect::<Vec<_>>(), [1]);
}

#[test]
fn the_criteria_of_a_custom_view_are_not_the_sheets() {
    let cols = columns(&[
        af(0, 0, [number(4, 5.0), UNUSED], &[]),
        rec(0x01AA, &[0; 8]),
        af(1, 0, [number(1, 0.0), UNUSED], &[]),
        rec(0x01AB, &[]),
        af(2, 0, [number(2, 1.0), UNUSED], &[]),
    ]);
    assert_eq!(cols.iter().map(|c| c.column).collect::<Vec<_>>(), [0, 2]);
}

#[test]
fn the_number_of_filtered_columns_is_capped() {
    let many: Vec<Vec<u8>> = (0..300).map(|n| af(n, 0, [number(4, 5.0), UNUSED], &[])).collect();
    assert_eq!(columns(&many).len(), 256);
}
