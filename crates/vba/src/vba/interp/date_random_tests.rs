use super::*;
use crate::{
    fakehost::Book,
    tests::{FakeHost, big_stack},
};
const SOURCE: &str = include_str!("../../../examples/date_random_v37.bas");
#[test]
fn v37_macro_named_arguments_and_rng_checkpoint_roundtrip() {
    big_stack(|| {
        let p = Program::new(&[("M".into(), SOURCE.into())]);
        assert!(p.broken.is_empty(), "{:?}", p.broken);
        let mut h = FakeHost(Book::default());
        let (state, next) = {
            let mut it = Interp::new(&p, &mut h);
            let (m, f) = it.find("Main").unwrap();
            it.run(m, f).unwrap();
            let state = it.export_state().unwrap();
            assert!(state["randomState"].as_u64().unwrap() > 0);
            let next = builtins::call("Rnd", &[], 0, false, &mut it.rnd).unwrap().unwrap();
            (state, next)
        };
        for (at, value) in [
            ("A1", json!(false)),
            ("A2", json!("2024-02-29")),
            ("A3", json!(1)),
            ("A4", json!(53)),
            ("A5", json!(1)),
            ("A6", json!("Single")),
            ("A7", json!(true)),
            ("A8", json!("Date")),
            ("A9", json!(61)),
        ] {
            assert_eq!(h.0.get("Sheet1", at), value, "{at}");
        }
        let previous = h.0.get("Sheet1", "B1");
        let mut it = Interp::new(&p, &mut h);
        it.import_state(&state).unwrap();
        let (m, f) = it.find("InspectSaved").unwrap();
        it.run(m, f).unwrap();
        assert_eq!(builtins::call("Rnd", &[Value::Int(0)], 0, false, &mut it.rnd).unwrap().unwrap(), next);
        drop(it);
        assert_eq!(h.0.get("Sheet1", "C1"), previous);
        let mut it = Interp::new(&p, &mut h);
        it.import_state(&state).unwrap();
        let before = it.export_state().unwrap();
        for bad in [json!(0), json!(-1), json!(1.5), json!("42"), json!(null)] {
            let mut forged = state.clone();
            forged["randomState"] = bad;
            assert!(it.import_state(&forged).is_err());
            assert_eq!(it.export_state().unwrap(), before);
        }
        let mut old = state.clone();
        old.as_object_mut().unwrap().remove("randomState");
        it.import_state(&old).unwrap();
        assert_eq!(it.rnd, super::super::random::DEFAULT);
    });
}
#[test]
fn v37_named_binding_rejects_unknown_duplicate_and_excess_arguments() {
    use crate::vba::strings::bind;
    assert_eq!(bind("DatePart", vec![], vec![("unknown".into(), Value::Int(1))]).unwrap_err().number, 448);
    assert_eq!(bind("DateAdd", vec![Value::str("d")], vec![("Interval".into(), Value::str("m"))]).unwrap_err().number, 450);
    assert_eq!(bind("Rnd", vec![Value::Int(1), Value::Int(2)], vec![]).unwrap_err().number, 450);
    assert_eq!(bind("DateDiff", vec![Value::str("d"), Value::Date(1.0), Value::Date(2.0)], vec![("FirstWeekOfYear".into(), Value::Int(2))]).unwrap().len(), 5);
}
