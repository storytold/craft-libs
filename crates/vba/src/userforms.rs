//! Modeless UserForms over the host protocol. Designers and control state belong to the host.
use crate::{
    host::Host,
    vba::value::{Obj, R, Value, VbaError},
};
use serde_json::{Value as Json, json};
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub struct FormObject {
    pub collection: Option<Rc<str>>,
    pub name: Rc<str>,
    pub control: Option<Rc<str>>,
}

pub fn form(name: &str) -> Value {
    Value::Object(Obj::Form(FormObject { collection: None, name: name.into(), control: None }))
}
pub fn control(name: &str, control: &str) -> Value {
    Value::Object(Obj::Form(FormObject { collection: None, name: name.into(), control: Some(control.into()) }))
}

fn call(host: &mut dyn Host, o: &FormObject, op: &str, member: &str, value: Json, args: Vec<Json>) -> R<Json> {
    host.call(
        "host/userform",
        json!({"form":o.name.as_ref(),"control":o.control.as_deref(),"collection":o.collection.as_deref(),"op":op,"member":member,"value":value,"args":args}),
    )
    .map_err(|e| VbaError::with(438, e.message))
}

pub fn member(host: &mut dyn Host, o: &FormObject, name: &str, args: &[Value]) -> R<Value> {
    let member = name.to_ascii_lowercase();
    if o.collection.is_some()
        || matches!(member.as_str(), "pages" | "controls")
            && (o.control.is_some()
                || args.is_empty()
                || matches!(
                    args.first(),
                    Some(
                        Value::Byte(_)
                            | Value::Int(_)
                            | Value::Long(_)
                            | Value::Single(_)
                            | Value::Double(_)
                            | Value::Currency(_)
                            | Value::LongLong(_)
                            | Value::Decimal(_)
                    )
                ))
    {
        let args = args.iter().map(crate::excel::to_json).collect::<R<Vec<_>>>()?;
        let result = call(host, o, if o.collection.is_some() { "collection" } else { "container" }, &member, Json::Null, args)?;
        return object_value(o, &result);
    }
    if o.control.is_none() {
        match member.as_str() {
            "show" => {
                let mode = if args.is_empty() {
                    1
                } else if args.len() == 1 {
                    args.first().ok_or(VbaError::new(449))?.to_i32()?
                } else {
                    return Err(VbaError::new(450));
                };
                if !matches!(mode, 0 | 1) {
                    return Err(VbaError::new(5));
                }
                call(host, o, "call", "show", Json::Null, vec![json!(mode)])?;
                return Ok(Value::Empty);
            }
            "hide" | "unload" => {
                call(host, o, "call", &member, Json::Null, Vec::new())?;
                return Ok(Value::Empty);
            }
            "caption" | "visible" | "width" | "height" | "name" => {}
            "controls" => {
                let name = args.first().ok_or(VbaError::new(449))?.to_str()?;
                let canonical = call(host, o, "control", &name, Json::Null, Vec::new())?;
                return Ok(control(&o.name, canonical.as_str().ok_or(VbaError::new(438))?));
            }
            _ => {
                let canonical = call(host, o, "control", name, Json::Null, Vec::new())?;
                return Ok(control(&o.name, canonical.as_str().ok_or(VbaError::new(438))?));
            }
        }
    }
    let op = if matches!(member.as_str(), "additem" | "removeitem" | "clear") { "call" } else { "get" };
    let args = args.iter().map(crate::excel::to_json).collect::<R<Vec<_>>>()?;
    let result = call(host, o, op, &member, Json::Null, args)?;
    if matches!(member.as_str(), "list" | "column") && result.is_array() {
        array_value(&result)
    } else if op == "get" && result.is_null() {
        Ok(Value::Null)
    } else {
        object_value(o, &result)
    }
}

fn object_value(o: &FormObject, result: &Json) -> R<Value> {
    if result.get("$formControl").is_some() {
        let control = result.get("$formControl").and_then(Json::as_str).map(Rc::from);
        let collection = result.get("collection").and_then(Json::as_str).map(Rc::from);
        return Ok(Value::Object(Obj::Form(FormObject { name: o.name.clone(), control, collection })));
    }
    Ok(crate::excel::to_value(result))
}
pub fn items(host: &mut dyn Host, o: &FormObject) -> R<Vec<Value>> {
    if o.collection.is_none() {
        return Err(VbaError::new(438));
    }
    let result = call(host, o, "collection", "_items", Json::Null, vec![])?;
    let rows = result.as_array().filter(|r| r.len() <= 256).ok_or(VbaError::new(7))?;
    rows.iter().map(|r| object_value(o, r)).collect()
}

pub fn assign(host: &mut dyn Host, o: &FormObject, name: &str, args: &[Value], value: &Value) -> R<()> {
    if o.collection.is_some() {
        return Err(VbaError::new(438));
    }
    let args = args.iter().map(crate::excel::to_json).collect::<R<Vec<_>>>()?;
    call(host, o, "set", &name.to_ascii_lowercase(), array_json(value)?, args).map(|_| ())
}

// Only scalar, rectangular, bounded data crosses the process boundary. Array bounds
// are normalized to zero for list properties, independently of VBA's Option Base.
fn array_json(value: &Value) -> R<Json> {
    let Value::Array(array) = value else { return crate::excel::to_json(value) };
    let array = array.borrow();
    let [(lo1, hi1), (lo2, hi2)] = array.bounds.as_slice() else { return Err(VbaError::with(13, "List/Column requires a two-dimensional array")) };
    let height = hi1.checked_sub(*lo1).and_then(|n| n.checked_add(1)).ok_or(VbaError::new(7))?;
    let width = hi2.checked_sub(*lo2).and_then(|n| n.checked_add(1)).ok_or(VbaError::new(7))?;
    if !(0..=10_000).contains(&height) || !(0..=10_000).contains(&width) || array.data.len() > 100_000 {
        return Err(VbaError::new(7));
    }
    let mut rows = Vec::new();
    let mut bytes = 0usize;
    for row in *lo1..=*hi1 {
        let mut values = Vec::new();
        for col in *lo2..=*hi2 {
            let v = crate::excel::to_json(&array.get(&[row, col])?)?;
            bytes = bytes.saturating_add(v.as_str().map(str::len).unwrap_or(0) + 32);
            if bytes > 4 << 20 {
                return Err(VbaError::new(7));
            }
            values.push(v);
        }
        rows.push(Json::Array(values));
    }
    Ok(Json::Array(rows))
}
fn array_value(value: &Json) -> R<Value> {
    use crate::vba::value::Array;
    use std::cell::RefCell;
    let rows = value.as_array().ok_or(VbaError::new(13))?;
    let width = rows.first().and_then(Json::as_array).map(Vec::len).unwrap_or(0);
    if rows.len() > 10_000 || width > 10_000 || rows.len().saturating_mul(width) > 100_000 {
        return Err(VbaError::new(7));
    }
    let mut array = Array::new(vec![(0, rows.len() as i64 - 1), (0, width as i64 - 1)])?;
    for (r, row) in rows.iter().enumerate() {
        let row = row.as_array().filter(|r| r.len() == width).ok_or(VbaError::new(13))?;
        for (c, value) in row.iter().enumerate() {
            if value.is_array() || value.is_object() {
                return Err(VbaError::new(13));
            }
            array.set(&[r as i64, c as i64], crate::excel::to_value(value))?;
        }
    }
    Ok(Value::Array(Rc::new(RefCell::new(array))))
}

pub fn load(host: &mut dyn Host, o: &FormObject) -> R<bool> {
    call(host, o, "call", "load", Json::Null, Vec::new()).map(|v| v.as_bool().unwrap_or(false))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        fakehost::Book,
        host::HostError,
        vba::interp::{Interp, Program},
    };

    #[derive(Default)]
    struct Forms {
        book: Book,
        value: Json,
        shown: bool,
        initialized: bool,
    }
    impl Host for Forms {
        fn call(&mut self, method: &str, p: Json) -> Result<Json, HostError> {
            if method != "host/userform" {
                return self.book.handle(method, &p).map_err(|(code, message, data)| HostError { code, message, data });
            }
            let reply = match (p["op"].as_str(), p["member"].as_str()) {
                (Some("control"), Some(name)) if name.eq_ignore_ascii_case("Amount") => json!("Amount"),
                (Some("call"), Some("load")) => {
                    let init = !self.initialized;
                    self.initialized = true;
                    json!(init)
                }
                (Some("call"), Some("show")) => {
                    self.shown = true;
                    Json::Null
                }
                (Some("call"), Some("hide" | "unload")) => {
                    self.shown = false;
                    Json::Null
                }
                (Some("set"), Some("value")) => {
                    self.value = p["value"].clone();
                    Json::Null
                }
                (Some("get"), Some("value")) => self.value.clone(),
                _ => return Err(HostError { code: 438, message: "unknown form member".into(), data: Json::Null }),
            };
            Ok(reply)
        }
    }

    fn run(host: &mut Forms, source: &str, procedure: &str) -> Result<(), crate::vba::interp::Failure> {
        let program=Program::new(&[("Module1".into(),source.into()),("Entry".into(),"Private Sub UserForm_Initialize()\n Me.Amount.Value = \"21\"\nEnd Sub\nPrivate Sub Save_Click()\n Range(\"A1\").Value=CDbl(Amount.Value)*2\nEnd Sub\n".into())]);
        let mut it = Interp::new(&program, host);
        it.register_forms(&json!([{"name":"Entry","controls":["Amount"]}]));
        let (m, p) = it.find(procedure).unwrap();
        it.run(m, p)
    }

    #[test]
    fn collection_properties_cannot_be_written_through_the_owner_control() {
        let mut host = Forms::default();
        let Value::Object(Obj::Form(mut object)) = control("Entry", "Amount") else { panic!("object") };
        object.collection = Some("controls".into());
        assert!(assign(&mut host, &object, "value", &[], &Value::str("forged")).is_err());
        assert!(host.value.is_null());
    }
    #[test]
    fn modeless_initialization_controls_events_and_hide() {
        let mut host = Forms::default();
        let code = "Sub Open()\n Entry.Show vbModeless\nEnd Sub\nSub Close()\n Entry.Hide\nEnd Sub";
        run(&mut host, code, "Module1.Open").unwrap();
        assert!(host.shown);
        assert_eq!(host.value, "21");
        host.value = json!("32");
        run(&mut host, code, "Entry.Save_Click").unwrap();
        assert_eq!(host.book.get("Sheet1", "A1"), json!(64.0));
        run(&mut host, code, "Module1.Open").unwrap();
        assert_eq!(host.value, "32", "Initialize runs once per load, not once per event");
        run(&mut host, code, "Module1.Close").unwrap();
        assert!(!host.shown);
    }

    #[test]
    fn programmatic_text_changes_raise_change_once_and_same_value_does_not_recurse() {
        let mut host = Forms::default();
        let code = "Private hits As Long\nPrivate Sub UserForm_Initialize()\n Me.Amount.Value=\"21\"\nEnd Sub\nPrivate Sub Amount_Change()\n hits=hits+1\n Range(\"A1\").Value=hits\n Me.Amount.Value=Me.Amount.Value\nEnd Sub";
        let prog = Program::new(&[
            ("Entry".into(), code.into()),
            ("Module1".into(), "Sub Go()\nEntry.Show vbModeless\nEntry.Amount.Value=\"32\"\nEntry.Amount.Value=\"32\"\nEnd Sub".into()),
        ]);
        let mut it = Interp::new(&prog, &mut host);
        it.register_forms(&json!([{"name":"Entry","controls":["Amount"]}]));
        let (m, p) = it.find("Module1.Go").unwrap();
        it.run(m, p).unwrap();
        assert_eq!(host.book.get("Sheet1", "A1"), json!(2));
    }
    #[test]
    fn modal_show_is_refused_before_initialization() {
        let mut host = Forms::default();
        let error = run(&mut host, "Sub Open()\n Entry.Show\nEnd Sub", "Module1.Open").unwrap_err();
        assert_eq!(error.number, 445);
        assert!(error.message.contains("vba.start"));
        assert!(!host.initialized);
        assert!(!host.shown);
    }
    #[test]
    fn list_arrays_normalize_bounds_and_refuse_unbounded_or_nonrectangular_data() {
        use crate::vba::value::Array;
        use std::cell::RefCell;
        let mut a = Array::new(vec![(1, 2), (4, 5)]).unwrap();
        a.set(&[1, 4], Value::str("Tea")).unwrap();
        a.set(&[2, 5], Value::Double(9.5)).unwrap();
        let wire = array_json(&Value::Array(Rc::new(RefCell::new(a)))).unwrap();
        assert_eq!(wire, json!([["Tea", null], [null, 9.5]]));
        let Value::Array(back) = array_value(&wire).unwrap() else { panic!("expected array") };
        assert_eq!(back.borrow().bounds, vec![(0, 1), (0, 1)]);
        assert_eq!(back.borrow().get(&[1, 1]).unwrap(), Value::Double(9.5));
        assert!(array_value(&json!([[1], [2, 3]])).is_err());
        let empty = Array { bounds: vec![(0, 1_000_000_000), (0, -1)], data: Vec::new(), ..Array::default() };
        assert!(array_json(&Value::Array(Rc::new(RefCell::new(empty)))).is_err());
    }

    #[test]
    fn interpreter_forwards_indexed_setters_and_preserves_null() {
        #[derive(Default)]
        struct Capture {
            book: Book,
            calls: Vec<Json>,
        }
        impl Host for Capture {
            fn call(&mut self, method: &str, p: Json) -> Result<Json, HostError> {
                if method != "host/userform" {
                    return self.book.handle(method, &p).map_err(|(code, message, data)| HostError { code, message, data });
                }
                self.calls.push(p.clone());
                Ok(match (p["op"].as_str(), p["member"].as_str()) {
                    (Some("control"), _) => json!("Catalog"),
                    (Some("get"), Some("list")) => json!([[101, "Coffee"], [102, "Tea"]]),
                    _ => Json::Null,
                })
            }
        }
        let mut host = Capture::default();
        let program = Program::new(&[(
            "Entry".into(),
            r#"Sub Test()
    Catalog.List(1, 2) = 9.5
    Catalog.Selected(2) = True
    Dim data As Variant
    data = Catalog.List
    Range("A1").Value = data(1,1)
    Range("A2").Value = IsNull(Catalog.Value)
    Catalog.List = Range("A1:A2").Value
End Sub"#
                .into(),
        )]);
        let mut it = Interp::new(&program, &mut host);
        it.register_forms(&json!([{"name":"Entry","controls":["Catalog"]}]));
        let (m, p) = it.find("Entry.Test").unwrap();
        it.run(m, p).unwrap();
        assert!(host.calls.iter().any(|p| p["member"] == "list" && p["args"] == json!([1, 2]) && p["value"] == 9.5));
        assert!(host.calls.iter().any(|p| p["member"] == "selected" && p["args"] == json!([2]) && p["value"] == true));
        assert_eq!(host.book.get("Sheet1", "A1"), json!("Tea"));
        assert_eq!(host.book.get("Sheet1", "A2"), json!(true));
        assert!(host.calls.iter().any(|p| p["op"] == "set" && p["member"] == "list" && p["value"] == json!([["Tea"], [true]])));
    }
}
