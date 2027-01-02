//! Original language regressions, MIT OR Apache-2.0. No external fixtures.
use super::{
    builtins,
    value::{Array, Value},
};
use crate::{
    fakehost::Book,
    tests::{FakeHost, big_stack},
    vba::{Interp, Program},
};
use serde_json::json;
use std::{cell::RefCell, rc::Rc};

fn call(name: &str, args: &[Value]) -> Value {
    builtins::call(name, args, 1, true, &mut 1).unwrap().unwrap()
}
fn fails(name: &str, args: &[Value], number: i32) {
    assert_eq!(builtins::call(name, args, 0, false, &mut 1).unwrap().unwrap_err().number, number);
}
fn book(source: &str) -> Book {
    let source = source.to_string();
    big_stack(move || {
        let program = Program::new(&[("M".into(), source)]);
        assert!(program.broken.is_empty(), "{:?}", program.broken);
        let mut host = FakeHost(Book::default());
        let mut it = Interp::new(&program, &mut host);
        let (m, p) = it.find("Main").unwrap();
        it.run(m, p).unwrap();
        drop(it);
        host.0
    })
}

#[test]
fn v59_weekday_honors_each_first_day_null_and_negative_ole_time() {
    for offset in 0..7 {
        let date = Value::Date(builtins::date_serial(2026, 12, 21) + f64::from(offset));
        for first in 1..=7 {
            assert_eq!(call("Weekday", &[date.clone(), Value::Int(first)]), call("DatePart", &[Value::str("w"), date.clone(), Value::Int(first)]));
        }
    }
    assert_eq!(call("Weekday", &[Value::Null]), Value::Null);
    assert_eq!(call("Weekday", &[Value::Date(-0.5)]), call("Weekday", &[Value::Date(0.0)]));
    fails("Weekday", &[Value::Date(0.0), Value::Int(8)], 5);
    fails("Weekday", &[Value::Date(0.0), Value::Int(0)], 5);
    fails("Weekday", &[Value::Date(0.0), Value::Int(1), Value::Int(1)], 450);
}

#[test]
fn v59_localized_names_match_date_formats_and_rotate_weekdays() {
    let date = Value::Date(builtins::date_serial(2026, 12, 21));
    assert_eq!(call("MonthName", &[Value::Int(12)]), call("Format", &[date.clone(), Value::str("mmmm")]));
    assert_eq!(call("MonthName", &[Value::Int(12), Value::Bool(true)]), call("Format", &[date.clone(), Value::str("mmm")]));
    for first in 1..=7 {
        let day = call("Weekday", &[date.clone(), Value::Int(first)]);
        assert_eq!(call("WeekdayName", &[day, Value::Bool(false), Value::Int(first)]), call("Format", &[date.clone(), Value::str("dddd")]));
    }
    assert_eq!(call("WeekdayName", &[Value::Int(2), Value::Bool(true)]), call("Format", &[date, Value::str("ddd")]));
    fails("MonthName", &[Value::Int(0)], 5);
    fails("MonthName", &[Value::Int(13)], 5);
    fails("WeekdayName", &[Value::Int(0)], 5);
    fails("MonthName", &[Value::Null], 94);
}

#[test]
fn v59_partition_boundaries_rounding_padding_and_large_long_values() {
    let p = |n, s, e, i| call("Partition", &[Value::Long(n), Value::Long(s), Value::Long(e), Value::Long(i)]);
    assert_eq!(p(22, 0, 99, 10), Value::str(" 20: 29"));
    assert_eq!(p(-1, 0, 99, 10), Value::str("   : -1"));
    assert_eq!(p(100, 0, 99, 10), Value::str("100:   "));
    assert_eq!(p(1009, 100, 1010, 20), Value::str("1000:1010"));
    assert_eq!(p(-3, 0, 99, 1), Value::str(" -3: -3"));
    assert_eq!(call("Partition", &[Value::Double(24.5), Value::Int(0), Value::Int(99), Value::Int(5)]), p(24, 0, 99, 5));
    assert_eq!(call("Partition", &[Value::Double(25.5), Value::Int(0), Value::Int(99), Value::Int(5)]), p(26, 0, 99, 5));
    assert_eq!(p(i32::MAX, 0, i32::MAX, 2), Value::str("2147483646:2147483647"));
    assert_eq!(call("Partition", &[Value::Null, Value::Int(0), Value::Int(10), Value::Int(2)]), Value::Null);
    fails("Partition", &[Value::Int(0), Value::Int(1), Value::Int(1), Value::Int(1)], 5);
    fails("Partition", &[Value::Int(0), Value::Int(0), Value::Int(1), Value::Int(0)], 5);
}

#[test]
fn v59_filter_rebases_strings_preserves_source_and_returns_typed_empty_array() {
    let input = Value::Array(Rc::new(RefCell::new(Array::from_vec(vec![Value::str("Alpha"), Value::str("beta"), Value::str("ALPINE")], 5))));
    let result = call("Filter", &[input.clone(), Value::str("alp"), Value::Bool(true), Value::Int(-1)]);
    let Value::Array(a) = &result else { panic!("array expected") };
    assert_eq!(a.borrow().bounds, vec![(0, 1)]);
    assert_eq!(a.borrow().data, vec![Value::str("Alpha"), Value::str("ALPINE")]);
    let Value::Array(inherited) = call("Filter", &[input.clone(), Value::str("alp")]) else { panic!("array expected") };
    assert_eq!(inherited.borrow().data.len(), 2);
    assert_eq!(result.type_name(), "String()");
    assert_eq!(call("VarType", &[result]), Value::Int(8200));
    let Value::Array(a) = call("Filter", &[input.clone(), Value::str("alp"), Value::Bool(true), Value::Int(0)]) else { panic!("array expected") };
    assert_eq!(a.borrow().bounds, vec![(0, -1)]);
    assert!(a.borrow().data.is_empty());
    let Value::Array(a) = call("Filter", &[input.clone(), Value::str(""), Value::Bool(false)]) else { panic!("array expected") };
    assert!(a.borrow().data.is_empty());
    let Value::Array(a) = &input else { panic!("array expected") };
    assert_eq!(a.borrow().bounds, vec![(5, 7)]);
    assert_eq!(a.borrow().data.len(), 3);
    fails("Filter", &[input, Value::str(""), Value::Bool(true), Value::Int(2)], 5);
    let matrix = Value::Array(Rc::new(RefCell::new(Array::new(vec![(0, 1), (0, 1)]).unwrap())));
    fails("Filter", &[matrix, Value::str("a")], 13);
}

#[test]
fn v59_switch_selects_first_pair_and_still_evaluates_later_arguments() {
    assert_eq!(call("Switch", &[]), Value::Null);
    assert_eq!(call("Switch", &[Value::Null, Value::Int(1), Value::Bool(true), Value::Int(2), Value::Bool(true), Value::Int(3)]), Value::Int(2));
    assert_eq!(call("Switch", &[Value::Bool(false), Value::Int(1)]), Value::Null);
    fails("Switch", &[Value::Bool(true)], 450);
    let b = book(
        r#"Sub Main()
On Error Resume Next
Range("A1").Value=Switch(True,1,False,1/0)
Range("A2").Value=Err.Number
End Sub"#,
    );
    assert_eq!(b.get("Sheet1", "A2"), json!(11));
}

#[test]
fn v59_named_arguments_current_error_and_counta_work_in_real_macros() {
    let b = book(
        r#"Option Explicit
Sub Main()
 Dim a As Variant
 Range("A1").Value=Error()
 On Error Resume Next
 Err.Raise 5,,"custom failure"
 Range("A2").Value=Error()
 Range("A3").Value=Error(ErrorNumber:=11)
 Range("A4").Value=Err.Number
 Err.Clear
 Range("A5").Value=Error
 Error 9
 Range("A6").Value=Err.Number
 Err.Clear
 Range("A7").Value=Weekday(Date:=DateSerial(2026,12,21),FirstDayOfWeek:=vbMonday)
 Range("A8").Value=Partition(Interval:=10,Stop:=99,Start:=0,Number:=22)
 a=Filter(Compare:=vbTextCompare,Match:="A",SourceArray:=Array("cat","dog","ANT"))
 Range("A9").Value=Join(a,",")
 Range("A10").Value=WorksheetFunction.CountA(Array("a","",3,True,CVErr(2007),Empty))
 Range("A11").Value=WorksheetFunction.CountA("abc","",False,CVErr(2007))
 Range("A12").Value=MonthName(Abbreviate:=True,Month:=12)
 Range("A13").Value=WeekdayName(FirstDayOfWeek:=vbMonday,Weekday:=1)
 Range("A14").Value=Switch(False,0,True,7,True,9)
End Sub"#,
    );
    for (cell, value) in [
        ("A1", json!("")),
        ("A2", json!("custom failure")),
        ("A3", json!("Division by zero")),
        ("A4", json!(5)),
        ("A5", json!("")),
        ("A6", json!(9)),
        ("A7", json!(1)),
        ("A8", json!(" 20: 29")),
        ("A9", json!("cat,ANT")),
        ("A10", json!(5.0)),
        ("A11", json!(4.0)),
        ("A14", json!(7)),
    ] {
        assert_eq!(b.get("Sheet1", cell), value, "{cell}");
    }
}
