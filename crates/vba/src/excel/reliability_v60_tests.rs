//! Original bridge regressions, MIT OR Apache-2.0. No external fixtures.
use super::*;
use crate::vba::value::Obj;
use std::cell::RefCell;

struct NoHost;
impl Host for NoHost {
    fn call(&mut self, _: &str, _: Json) -> Result<Json, HostError> {
        panic!("unexpected host call")
    }
}
fn array(bounds: Vec<(i64, i64)>, data: Vec<Value>) -> Value {
    let mut a = Array::new(bounds).unwrap();
    a.data = data;
    Value::Array(Rc::new(RefCell::new(a)))
}
fn aggregate(name: &str, args: &[Value]) -> R<Value> {
    Excel::default().member(&mut NoHost, &XlObj::WorksheetFunction, name, args, &[])
}
#[test]
fn v60_aggregates_distinguish_scalar_and_array_coercion() {
    let inputs = vec![Value::Bool(true), Value::str("2"), Value::Double(4.0)];
    let collection = array(vec![(-1, 1)], inputs.clone());
    for (name, scalar, stored) in [("sum", 7.0, 4.0), ("average", 7.0 / 3.0, 4.0), ("min", 1.0, 4.0), ("max", 4.0, 4.0), ("count", 3.0, 1.0)] {
        assert_eq!(aggregate(name, &inputs).unwrap(), Value::Double(scalar), "{name}");
        assert_eq!(aggregate(name, std::slice::from_ref(&collection)).unwrap(), Value::Double(stored), "{name}");
    }
    for name in ["sum", "average", "min", "max"] {
        assert_eq!(aggregate(name, &[Value::str("not a number")]).unwrap_err().number, 1004);
        for code in [2007, 2015, 2042] {
            assert_eq!(aggregate(name, &[Value::Error(code)]).unwrap_err().number, 1004);
            let a = array(vec![(1, 2)], vec![Value::Double(10.0), Value::Error(code)]);
            assert_eq!(aggregate(name, &[a]).unwrap_err().number, 1004);
        }
    }
    assert_eq!(aggregate("count", &[Value::Error(2007), Value::str("bad"), Value::Bool(false)]).unwrap(), Value::Double(1.0));
    let a = array(vec![(0, 2)], vec![Value::Error(2007), Value::str("2"), Value::Int(2)]);
    assert_eq!(aggregate("count", &[a]).unwrap(), Value::Double(1.0));
}
#[test]
fn v60_aggregate_empty_arguments_limits_and_overflow_are_explicit() {
    for name in ["sum", "average", "min", "max", "count"] {
        assert_eq!(aggregate(name, &[]).unwrap_err().number, 449);
        assert_eq!(aggregate(name, &vec![Value::Int(1); 31]).unwrap_err().number, 450);
        assert_eq!(
            Excel::default().member(&mut NoHost, &XlObj::WorksheetFunction, name, &[Value::Int(1)], &[("Arg1".into(), Value::Int(2))]).unwrap_err().number,
            448
        );
        assert_eq!(aggregate(name, &[Value::Null]).unwrap_err().number, 94);
    }
    for name in ["sum", "min", "max", "count"] {
        assert_eq!(aggregate(name, &[Value::Empty]).unwrap(), Value::Double(0.0));
    }
    assert_eq!(aggregate("average", &[Value::Empty]).unwrap_err().number, 1004);
    assert_eq!(aggregate("sum", &[Value::Double(f64::MAX), Value::Double(f64::MAX)]).unwrap_err().number, 1004);
    let r = XlRange { sheet: 0, r1: 0, c1: 0, r2: 999, c2: 999 };
    let mut excel = Excel::default();
    // Empty cached sheet avoids any host request while exercising the total range budget.
    excel.used.insert(0, None);
    let r = Value::Object(Obj::Xl(XlObj::Range(r)));
    assert_eq!(excel.member(&mut NoHost, &XlObj::WorksheetFunction, "sum", &[r.clone(), r], &[]).unwrap_err().number, 7);
}
#[test]
fn v60_formula_read_preserves_constants_errors_and_blank_strings() {
    struct RawHost;
    impl Host for RawHost {
        fn call(&mut self, _: &str, p: Json) -> Result<Json, HostError> {
            assert_eq!(p["actions"][0]["props"], json!(["formulas", "values"]));
            Ok(json!({"results":[{"formulas":[[null,null,null],["=A1*2",null,null]],"values":[[10,true,"=literal"],[20,null,{"error":"#DIV/0!"}]]}]}))
        }
    }
    let r = XlRange { sheet: 0, r1: 0, c1: 0, r2: 1, c2: 2 };
    let value = Excel::default().member(&mut RawHost, &XlObj::Range(r), "Formula", &[], &[]).unwrap();
    let Value::Array(a) = value else { panic!("expected matrix") };
    let a = a.borrow();
    assert_eq!(a.bounds, vec![(1, 2), (1, 3)]);
    assert_eq!(a.data, vec![Value::Double(10.0), Value::Bool(true), Value::str("=literal"), Value::str("=A1*2"), Value::str(""), Value::Error(2007)]);
}
#[test]
fn v60_formula_arguments_keep_matrix_shape_bounds_and_escaping() {
    struct Capture(String);
    impl Host for Capture {
        fn call(&mut self, _: &str, p: Json) -> Result<Json, HostError> {
            self.0 = p["actions"][0]["args"][0].as_str().unwrap().to_owned();
            Ok(json!({"results":[200]}))
        }
    }
    let mut h = Capture(String::new());
    let a = array(vec![(-2, -1), (7, 9)], vec![Value::Int(10), Value::Int(100), Value::Bool(true), Value::Int(20), Value::Int(200), Value::str("a\";b,c")]);
    Excel::default().worksheet_function(&mut h, "index", &[a, Value::Int(2), Value::Int(2)], &[]).unwrap();
    assert_eq!(h.0, "=INDEX({10,100,TRUE;20,200,\"a\"\";b,c\"},2,2)");
    let a = array(vec![(4, 6)], vec![Value::Int(10), Value::Empty, Value::Int(30)]);
    Excel::default().worksheet_function(&mut h, "index", &[a, Value::Int(1), Value::Int(3)], &[]).unwrap();
    assert_eq!(h.0, "=INDEX({10,0,30},1,3)");
    for bounds in [vec![(0, -1)], vec![(0, 0), (0, 0), (0, 0)]] {
        let a = Array::new(bounds).unwrap();
        let a = Value::Array(Rc::new(RefCell::new(a)));
        assert_eq!(Excel::default().worksheet_function(&mut NoHost, "index", &[a, Value::Int(1)], &[]).unwrap_err().number, 1004);
    }
}

#[test]
fn v60_aggregate_reference_errors_do_not_depend_on_cverr_mapping() {
    let r = XlRange { sheet: 0, r1: 0, c1: 0, r2: 2, c2: 0 };
    let arg = Value::Object(Obj::Xl(XlObj::Range(r)));
    for token in ["#DIV/0!", "#CALC!", "#BUSY!"] {
        let mut excel = Excel::default();
        for (row, value) in [json!(10), json!(token), json!({"error":token})].into_iter().enumerate() {
            excel.cache.insert((0, row as u32, 0), (value, Cached { formula: false }));
        }
        for name in ["sum", "average", "min", "max"] {
            assert_eq!(excel.member(&mut NoHost, &XlObj::WorksheetFunction, name, std::slice::from_ref(&arg), &[]).unwrap_err().number, 1004);
        }
        assert_eq!(excel.member(&mut NoHost, &XlObj::WorksheetFunction, "count", std::slice::from_ref(&arg), &[]).unwrap(), Value::Double(1.0));
    }
}
