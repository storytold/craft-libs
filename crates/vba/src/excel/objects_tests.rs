use super::*;
use crate::host::HostError;
use crate::vba::value::Obj;
#[derive(Default)]
struct NoHost;
impl Host for NoHost {
    fn call(&mut self, _: &str, _: Json) -> Result<Json, HostError> {
        panic!("pure range operation unexpectedly called the host")
    }
}
fn r(a: &str) -> Value {
    let (r1, c1, r2, c2) = parse_a1(a).unwrap();
    Value::Object(Obj::Xl(XlObj::Range(XlRange { sheet: 0, r1, c1, r2, c2 })))
}
fn xl(v: Value) -> XlObj {
    let Value::Object(Obj::Xl(o)) = v else { panic!("not an Excel object") };
    o
}
fn count(x: &mut Excel, o: &XlObj) -> f64 {
    x.member(&mut NoHost, o, "Count", &[], &[]).unwrap().to_f64().unwrap()
}
#[test]
fn union_removes_overlap_and_intersection_includes_all_operands() {
    let mut x = Excel::default();
    let o = xl(x.combine_ranges("union", &[r("A1:B3"), r("B2:C4"), r("A1")], &[]).unwrap());
    assert_eq!(count(&mut x, &o), 10.);
    let o = xl(x.combine_ranges("intersect", &[Value::Object(Obj::Xl(o)), r("B1:C4"), r("B2:C3")], &[]).unwrap());
    assert_eq!(count(&mut x, &o), 4.);
    assert!(matches!(x.combine_ranges("intersect", &[r("A1"), r("C3")], &[]).unwrap(), Value::Nothing));
}
#[test]
fn algebra_is_bounded_and_does_not_expand_whole_columns_or_duplicate_cells() {
    let mut x = Excel::default();
    let o = xl(x.combine_ranges("union", &[r("A:A"), r("A:A"), r("B:B")], &[]).unwrap());
    assert_eq!(count(&mut x, &o), 2. * f64::from(MAX_ROWS));
    assert_eq!(x.combine_ranges("union", &[r("A1")], &[]).unwrap_err().number, 449);
    let mut other = xl(r("B2"));
    if let XlObj::Range(r) = &mut other {
        r.sheet = 1;
    }
    assert_eq!(x.combine_ranges("union", &[r("A1"), Value::Object(Obj::Xl(other))], &[]).unwrap_err().number, 1004);
    assert_eq!(x.combine_ranges("union", &[Value::Nothing, r("A1")], &[]).unwrap_err().number, 13);
    let many = (0..4097).map(|n| XlRange { sheet: 0, r1: n * 2, c1: 0, r2: n * 2, c2: 0 }).collect::<Vec<_>>();
    let many = Value::Object(Obj::Xl(XlObj::MultiRange(many.into())));
    assert_eq!(x.combine_ranges("union", &[many, r("Z1")], &[]).unwrap_err().number, 1004);
}
#[test]
fn named_union_and_address_a1_r1c1_respect_parameters() {
    let mut x = Excel::default();
    let o = xl(x.combine_ranges("union", &[], &[("Arg2".into(), r("C3")), ("Arg1".into(), r("A1"))]).unwrap());
    let got = x.member(&mut NoHost, &o, "Address", &[], &[("RowAbsolute".into(), Value::Bool(false)), ("ColumnAbsolute".into(), Value::Bool(false))]).unwrap();
    assert_eq!(got.to_str().unwrap(), "A1,C3");
    let got = x
        .member(&mut NoHost, &xl(r("C3:D4")), "Address", &[Value::Bool(false), Value::Bool(false), Value::Long(-4150)], &[("RelativeTo".into(), r("B2"))])
        .unwrap();
    assert_eq!(got.to_str().unwrap(), "R[1]C[1]:R[2]C[2]");
    assert_eq!(x.member(&mut NoHost, &xl(r("A:A")), "Address", &[], &[]).unwrap().to_str().unwrap(), "$A:$A");
    assert_eq!(x.member(&mut NoHost, &o, "Address", &[], &[("typo".into(), Value::Bool(true))]).unwrap_err().number, 448);
}
#[test]
fn multi_area_offsets_keep_all_areas_and_unsafe_operations_are_refused() {
    let mut x = Excel::default();
    let o = xl(x.combine_ranges("union", &[r("A1"), r("D3")], &[]).unwrap());
    let shifted = xl(x.member(&mut NoHost, &o, "Offset", &[], &[("ColumnOffset".into(), Value::Long(1))]).unwrap());
    assert_eq!(x.member(&mut NoHost, &shifted, "Address", &[], &[]).unwrap().to_str().unwrap(), "$B$1,$E$3");
    for method in ["Copy", "Sort", "Delete", "Insert", "Select"] {
        assert_eq!(x.member(&mut NoHost, &o, method, &[], &[]).unwrap_err().number, 1004);
    }
    let areas = xl(x.member(&mut NoHost, &o, "Areas", &[], &[]).unwrap());
    assert_eq!(x.default_call(&mut NoHost, &areas, &[Value::Long(i32::MIN)]).unwrap_err().number, 9);
}
#[test]
fn quoted_multi_area_addresses_and_external_references_keep_sheet_identity() {
    struct Metadata;
    impl Host for Metadata {
        fn call(&mut self, method: &str, p: Json) -> Result<Json, HostError> {
            assert_eq!(method, "host/sync");
            Ok(json!({"results":p["actions"].as_array().unwrap().iter().map(|a|match a["props"][0].as_str().unwrap_or(""){
    "items"=>json!({"items":[{"name":"Odd, O'Brien"}]}),
    "name"=>json!({"name":"Book.xlsm"}),
    _=>panic!("unexpected metadata read")
   }).collect::<Vec<_>>()}))
        }
    }
    let mut x = Excel::default();
    x.sheet_id("Sheet1");
    let o = x.range_text(&mut Metadata, 0, "'odd, o''brien'!A1,'odd, o''brien'!D2", 0).unwrap();
    assert_eq!(
        x.member(&mut Metadata, &o, "Address", &[], &[("External".into(), Value::Bool(true))]).unwrap().to_str().unwrap(),
        "'[Book.xlsm]Odd, O''Brien'!$A$1,'[Book.xlsm]Odd, O''Brien'!$D$2"
    );
    assert_eq!(x.sheets, vec!["Sheet1", "Odd, O'Brien"]);
    let a = r("A1");
    let mut b = xl(r("A1"));
    if let XlObj::Range(r) = &mut b {
        r.sheet = 1;
    }
    assert_eq!(x.range_object(&mut NoHost, 0, &[a, Value::Object(Obj::Xl(b))]).unwrap_err().number, 1004);
}

#[test]
fn v40_pagesetup_parent_is_readonly_and_print_arguments_are_checked_without_host_calls() {
    let mut x = Excel::default();
    x.sheets.push("Sheet1".into());
    let ps = XlObj::PageSetup(0);
    assert_eq!(x.member(&mut NoHost, &ps, "Parent", &[], &[]).unwrap(), Value::Object(Obj::Xl(XlObj::Worksheet(0))));
    assert_eq!(x.assign(&mut NoHost, &ps, "Parent", &[], &Value::Nothing).unwrap_err().number, 438);
    assert_eq!(x.member(&mut NoHost, &XlObj::Workbook, "PrintOut", &[], &[("Bogus".into(), Value::Int(1))]).unwrap_err().number, 448);
    assert_eq!(x.member(&mut NoHost, &XlObj::Workbook, "Colors", &[Value::Int(0)], &[]).unwrap_err().number, 9);
    assert_eq!(x.member(&mut NoHost, &XlObj::Application, "InchesToPoints", &[Value::Double(0.5)], &[]).unwrap(), Value::Double(36.));
}

#[test]
fn v40_rows_and_columns_accept_relative_string_spans_and_check_sheet_bounds() {
    let mut x = Excel::default();
    let base = XlRange { sheet: 0, r1: 4, c1: 3, r2: 8, c2: 5 };
    let column = xl(x.member(&mut NoHost, &XlObj::Columns(base), "Item", &[Value::str("B:D")], &[]).unwrap());
    assert_eq!(column, XlObj::Range(XlRange { sheet: 0, r1: 4, c1: 4, r2: 8, c2: 6 }));
    let row = xl(x.member(&mut NoHost, &XlObj::Rows(base), "Item", &[Value::str("2:4")], &[]).unwrap());
    assert_eq!(row, XlObj::Range(XlRange { sheet: 0, r1: 5, c1: 3, r2: 7, c2: 5 }));
    for (o, a) in [(XlObj::Columns(base), Value::str("A1")), (XlObj::Rows(base), Value::str("B:C")), (XlObj::Columns(base), Value::str("XFD:XFE"))] {
        assert_eq!(x.member(&mut NoHost, &o, "Item", &[a], &[]).unwrap_err().number, 1004);
    }
}
