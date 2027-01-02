//! Original depreciation and language binding regressions, MIT OR Apache-2.0.
use super::{builtins, value::Value};
fn call(name: &str, args: &[Value]) -> Value {
    builtins::call(name, args, 0, false, &mut 1).unwrap().unwrap()
}
fn fail(name: &str, args: &[Value], number: i32) {
    assert_eq!(builtins::call(name, args, 0, false, &mut 1).unwrap().unwrap_err().number, number);
}
#[test]
fn v62_depreciation_preserves_amount_and_accelerates_early_periods() {
    let (cost, salvage, life) = (12000.0, 2000.0, 5);
    let args = [Value::Double(cost), Value::Double(salvage), Value::Int(life)];
    let yearly = call("SLN", &args).to_f64().unwrap();
    assert_eq!(yearly * f64::from(life), cost - salvage);
    let mut total = 0.0;
    let mut previous = f64::INFINITY;
    for period in 1..=life {
        let mut a = args.to_vec();
        a.push(Value::Int(period));
        let v = call("SYD", &a).to_f64().unwrap();
        assert!(v < previous);
        previous = v;
        total += v;
    }
    assert!((total - (cost - salvage)).abs() < 1e-9);
    assert_eq!(call("SLN", &[Value::str("100"), Value::Empty, Value::Int(5)]), Value::Double(20.0));
    assert_eq!(call("SLN", &[Value::Int(100), Value::Int(100), Value::Int(5)]), Value::Double(0.0));
}
#[test]
fn v62_financial_functions_validate_required_arguments_domains_and_finite_results() {
    for (name, n) in [("SLN", 3), ("SYD", 4)] {
        let mut a = vec![Value::Double(10.0); n];
        fail(name, &a[..n - 1], 449);
        a.push(Value::Int(1));
        fail(name, &a, 450);
        a.pop();
        a[0] = Value::Missing;
        fail(name, &a, 449);
        a[0] = Value::Null;
        fail(name, &a, 94);
        a[0] = Value::str("bad");
        fail(name, &a, 13);
        a[0] = Value::Error(2007);
        fail(name, &a, 13);
        a[0] = Value::Double(f64::INFINITY);
        fail(name, &a, 6);
        a[0] = Value::Int(100);
        a[1] = Value::Int(0);
        a[2] = Value::Int(0);
        fail(name, &a, 5);
    }
    fail("SYD", &[Value::Int(100), Value::Int(0), Value::Int(0), Value::Null], 94);
    for period in [0.0, -1.0, 6.0] {
        fail("SYD", &[Value::Int(100), Value::Int(0), Value::Int(5), Value::Double(period)], 5);
    }
    fail("SLN", &[Value::Double(f64::MAX), Value::Int(0), Value::Double(0.5)], 6);
}
#[test]
fn v62_depreciation_named_arguments_run_in_the_language() {
    crate::tests::big_stack(|| {
        let source = "Sub Main()\nRange(\"A1\").Value=SLN(Life:=5,Cost:=12000,Salvage:=2000)\nRange(\"A2\").Value=SYD(Period:=5,Life:=5,Salvage:=2000,Cost:=12000)\nRange(\"A3\").Value=TypeName(SLN(100,0,5))\nEnd Sub";
        let program = super::Program::new(&[("M".into(), source.into())]);
        assert!(program.broken.is_empty(), "{:?}", program.broken);
        let mut host = crate::tests::FakeHost(crate::fakehost::Book::default());
        let mut interp = super::Interp::new(&program, &mut host);
        let (m, p) = interp.find("Main").unwrap();
        interp.run(m, p).unwrap();
        drop(interp);
        assert_eq!(host.0.get("Sheet1", "A1"), serde_json::json!(2000.0));
        assert!((host.0.get("Sheet1", "A2").as_f64().unwrap() - 10000.0 / 15.0).abs() < 1e-9);
        assert_eq!(host.0.get("Sheet1", "A3"), serde_json::json!("Double"));
    });
}
