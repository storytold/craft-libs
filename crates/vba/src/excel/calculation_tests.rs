//! Original recalculation bridge regressions, MIT OR Apache-2.0.
use super::*;
#[derive(Default)]
struct ControlledHost {
    mode: i32,
    calculated: bool,
    methods: Vec<String>,
}
impl Host for ControlledHost {
    fn call(&mut self, method: &str, p: Json) -> Result<Json, HostError> {
        if method == "host/workbooks" {
            let op = p["op"].as_str().unwrap();
            self.methods.push(op.into());
            if op == "calculation" {
                if let Some(n) = p["mode"].as_i64() {
                    self.mode = n as i32;
                }
                return Ok(json!({"mode":self.mode}));
            }
            assert_eq!(op, "calculate");
            self.calculated = true;
            return Ok(json!({}));
        }
        assert_eq!(method, "host/sync");
        let mut results = Vec::new();
        for action in p["actions"].as_array().unwrap() {
            match action["op"].as_str().unwrap() {
                "load" => results.push(json!({"values":[[if self.calculated {20} else {4}]],"formulas":[["=A1*2"]]})),
                "call" => {
                    self.methods.push(action["method"].as_str().unwrap().into());
                    self.calculated = true;
                    results.push(json!({}));
                }
                "set" => {
                    self.methods.push("write".into());
                    results.push(json!({}));
                }
                _ => panic!("unexpected action"),
            }
        }
        Ok(json!({"results":results}))
    }
}
fn excel() -> Excel {
    let mut x = Excel::default();
    x.sheet_id("Sheet1");
    x.wrote = true;
    x
}
fn range(col: u32) -> XlObj {
    XlObj::Range(XlRange { sheet: 0, r1: 0, c1: col, r2: 0, c2: col })
}
#[test]
fn calculation_v61_mode_roundtrips_and_invalid_arguments_do_not_mutate_host() {
    let mut x = excel();
    let mut h = ControlledHost { mode: -4105, ..Default::default() };
    for mode in [-4135, 2, -4105] {
        x.assign(&mut h, &XlObj::Application, "Calculation", &[], &Value::Long(mode)).unwrap();
        assert_eq!(x.member(&mut h, &XlObj::Application, "Calculation", &[], &[]).unwrap(), Value::Long(mode));
    }
    let before = h.methods.len();
    assert_eq!(x.assign(&mut h, &XlObj::Application, "Calculation", &[], &Value::Long(99)).unwrap_err().number, 1004);
    for target in [XlObj::Application, XlObj::Worksheet(0), range(1)] {
        assert_eq!(x.member(&mut h, &target, "Calculate", &[Value::Int(1)], &[]).unwrap_err().number, 450);
        assert_eq!(x.member(&mut h, &target, "Calculate", &[], &[("bad".into(), Value::Int(1))]).unwrap_err().number, 448);
    }
    assert_eq!(h.methods.len(), before);
    assert_eq!(h.mode, -4105);
}
#[test]
fn calculation_v61_flushes_writes_before_each_scope_and_reads_fresh_values() {
    for target in [XlObj::Application, XlObj::Worksheet(0), range(1)] {
        let mut x = excel();
        let mut h = ControlledHost::default();
        assert_eq!(x.member(&mut h, &range(1), "Value", &[], &[]).unwrap(), Value::Double(4.0));
        x.assign(&mut h, &range(0), "Value", &[], &Value::Int(10)).unwrap();
        // Read and cache the old formula result after the write has been flushed.
        assert_eq!(x.member(&mut h, &range(1), "Value", &[], &[]).unwrap(), Value::Double(4.0));
        x.member(&mut h, &target, "Calculate", &[], &[]).unwrap();
        assert_eq!(x.member(&mut h, &range(1), "Value", &[], &[]).unwrap(), Value::Double(20.0));
        assert_eq!(h.methods, vec!["write", "calculate"]);
    }
}
