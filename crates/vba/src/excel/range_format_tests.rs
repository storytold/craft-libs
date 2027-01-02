use super::*;
use crate::host::HostError;

#[derive(Default)]
struct RecordingHost {
    actions: Vec<Json>,
    property: Json,
}
impl Host for RecordingHost {
    fn call(&mut self, method: &str, params: Json) -> Result<Json, HostError> {
        assert_eq!(method, "host/sync");
        let actions = params["actions"].as_array().unwrap();
        self.actions.extend_from_slice(actions);
        Ok(json!({"results":actions.iter().map(|a| {
            if a["op"] == "load" {
                let key=a["props"][0].as_str().unwrap();
                json!({key:self.property})
            } else { json!({}) }
        }).collect::<Vec<_>>()}))
    }
}
fn range() -> XlObj {
    XlObj::Range(XlRange { sheet: 0, r1: 0, c1: 0, r2: 1, c2: 1 })
}

#[test]
fn range_v28_alignment_constants_match_public_excel_values() {
    use crate::vba::builtins::constant;
    for (names, expected) in [
        ("xlCenter xlHAlignCenter xlVAlignCenter", -4108),
        ("xlLeft xlHAlignLeft", -4131),
        ("xlRight xlHAlignRight", -4152),
        ("xlGeneral xlHAlignGeneral", 1),
        ("xlFill xlHAlignFill", 5),
        ("xlJustify xlHAlignJustify xlVAlignJustify", -4130),
        ("xlDistributed xlHAlignDistributed xlVAlignDistributed", -4117),
        ("xlCenterAcrossSelection xlHAlignCenterAcrossSelection", 7),
        ("xlTop xlVAlignTop", -4160),
        ("xlBottom xlVAlignBottom", -4107),
    ] {
        for name in names.split_whitespace() {
            assert_eq!(constant(name).unwrap().to_i32().unwrap(), expected, "{name}");
        }
    }
}

#[test]
fn range_v28_named_across_and_invalid_arguments_do_not_reach_host() {
    let mut x = Excel::default();
    x.sheet_id("Sheet1");
    let mut h = RecordingHost::default();
    x.member(&mut h, &range(), "Merge", &[], &[("aCrOsS".into(), Value::Bool(true))]).unwrap();
    assert_eq!(h.actions.last().unwrap()["args"], json!([true]));
    let count = h.actions.len();
    for (name, pos, named, code) in [
        ("Merge", vec![], vec![("bad".into(), Value::Bool(true))], 448),
        ("Merge", vec![Value::Bool(false)], vec![("Across".into(), Value::Bool(true))], 450),
        ("Merge", vec![], vec![("Across".into(), Value::Bool(true)), ("Across".into(), Value::Bool(false))], 450),
        ("UnMerge", vec![Value::Bool(true)], vec![], 450),
        ("MergeArea", vec![], vec![], 1004),
    ] {
        assert_eq!(x.member(&mut h, &range(), name, &pos, &named).unwrap_err().number, code);
    }
    assert_eq!(h.actions.len(), count);
}

#[test]
fn range_v28_mixed_formatting_is_null_and_merge_clears_plain_cache() {
    let mut x = Excel::default();
    x.sheet_id("Sheet1");
    let mut h = RecordingHost::default();
    for name in ["MergeCells", "WrapText", "HorizontalAlignment", "VerticalAlignment"] {
        assert!(matches!(x.member(&mut h, &range(), name, &[], &[]).unwrap(), Value::Null));
    }
    x.cache.insert((0, 1, 1), (json!(42), Cached { formula: false }));
    x.member(&mut h, &range(), "Merge", &[], &[]).unwrap();
    assert!(!x.cache.contains_key(&(0, 1, 1)));
    for name in ["WrapText", "MergeCells", "HorizontalAlignment", "VerticalAlignment"] {
        assert_eq!(x.assign(&mut h, &range(), name, &[], &Value::Null).unwrap_err().number, 94);
    }
    assert_eq!(x.assign(&mut h, &range(), "HorizontalAlignment", &[], &Value::Long(123)).unwrap_err().number, 1004);
}
