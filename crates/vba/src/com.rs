//! Late-bound COM references transported through the host. No native interface enters the VM.
use crate::{
    host::Host,
    vba::value::{Obj, R, Value, VbaError},
};
use serde_json::{Value as Json, json};
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComRef {
    pub id: u64,
}
impl ComRef {
    pub fn new(id: u64) -> R<Self> {
        if id == 0 { Err(VbaError::new(91)) } else { Ok(Self { id }) }
    }
}
pub fn create(host: &mut dyn Host, progid: &str) -> R<Value> {
    if progid.is_empty() || progid.len() > 128 || progid.contains('\0') {
        return Err(VbaError::with(5, "Invalid COM ProgID"));
    }
    call(host, json!({"op":"create","progid":progid}))
}
pub fn attach(host: &mut dyn Host, progid: &str) -> R<Value> {
    if progid.is_empty() || progid.len() > 128 || progid.contains('\0') {
        return Err(VbaError::with(5, "Invalid COM ProgID"));
    }
    call(host, json!({"op":"attach","progid":progid}))
}
pub fn bind(host: &mut dyn Host, path: &str, progid: Option<&str>) -> R<Value> {
    if path.is_empty() || path.len() > 4096 || path.contains('\0') || progid.is_some_and(|n| n.is_empty() || n.len() > 128 || n.contains('\0')) {
        return Err(VbaError::new(5));
    }
    call(host, json!({"op":"bind","path":path,"progid":progid}))
}
pub fn member_typed(host: &mut dyn Host, o: &ComRef, name: &str, args: &[Value], kind: i32) -> R<Value> {
    if !matches!(kind, 1 | 2) || args.len() > 32 {
        return Err(VbaError::new(450));
    }
    let mut budget = 1usize << 20;
    let args = args.iter().map(|v| encode(v, &mut budget)).collect::<R<Vec<_>>>()?;
    call(host, json!({"op":"member","object":{"com":o.id},"member":name,"args":args,"invokeKind":if kind == 1 { "method" } else { "get" }}))
}
pub fn member(host: &mut dyn Host, o: &ComRef, name: &str, args: &[Value]) -> R<Value> {
    if args.len() > 32 {
        return Err(VbaError::new(450));
    }
    let mut budget = 1usize << 20;
    let args = args.iter().map(|v| encode(v, &mut budget)).collect::<R<Vec<_>>>()?;
    call(host, json!({"op":"member","object":{"com":o.id},"member":name,"args":args}))
}
pub fn assign(host: &mut dyn Host, o: &ComRef, name: &str, args: &[Value], value: &Value) -> R<()> {
    assign_typed(host, o, name, args, value, false)
}
pub fn assign_typed(host: &mut dyn Host, o: &ComRef, name: &str, args: &[Value], value: &Value, by_ref: bool) -> R<()> {
    if args.len() > 32 {
        return Err(VbaError::new(450));
    }
    if by_ref && !matches!(value, Value::Object(Obj::Com(_)) | Value::Nothing) {
        return Err(VbaError::new(424));
    }
    let mut budget = 1usize << 20;
    let args = args.iter().map(|v| encode(v, &mut budget)).collect::<R<Vec<_>>>()?;
    let value = encode(value, &mut budget)?;
    call(host, json!({"op":"set","object":{"com":o.id},"member":name,"args":args,"value":value,"invokeKind":if by_ref {"set"} else {"let"}})).map(|_| ())
}
fn encode(v: &Value, budget: &mut usize) -> R<Json> {
    let cost = if let Value::Str(s) = v { s.len().saturating_mul(6).saturating_add(64) } else { 128 };
    *budget = budget.checked_sub(cost).ok_or(VbaError::new(7))?;
    Ok(match v {
        Value::Object(Obj::Com(o)) => json!({"com":o.id}),
        Value::Empty => json!({"empty":true}),
        Value::Nothing => json!({"nothing":true}),
        Value::Missing => return Err(VbaError::with(3251, "COM optional Missing/ByRef arguments require further support")),
        Value::Single(_) | Value::Decimal(_) | Value::LongLong(_) | Value::Currency(_) | Value::Array(_) | Value::Null | Value::Object(_) | Value::Date(_) => {
            return Err(VbaError::with(13, "This COM value type requires further support"));
        }
        _ => crate::excel::to_json(v)?,
    })
}
pub fn decode(v: &Json) -> R<Value> {
    if let Some(id) = v.get("com").and_then(Json::as_u64) {
        return ComRef::new(id).map(|o| Value::Object(Obj::Com(o)));
    }
    if v.get("empty") == Some(&json!(true)) {
        return Ok(Value::Empty);
    }
    if v.get("nothing") == Some(&json!(true)) {
        return Ok(Value::Nothing);
    }
    if v.is_object() || v.is_array() || v.is_null() {
        return Err(VbaError::new(13));
    }
    Ok(if let Some(n) = v.as_i64().and_then(|n| i32::try_from(n).ok()) { Value::Long(n) } else { crate::excel::to_value(v) })
}
fn call(host: &mut dyn Host, p: Json) -> R<Value> {
    let r = host.call("host/com", p).map_err(|e| VbaError::with(440, e.message))?;
    if let Some(e) = r.get("error") {
        return Err(VbaError::with(
            e.get("number").and_then(Json::as_i64).and_then(|v| i32::try_from(v).ok()).unwrap_or(440),
            e.get("message").and_then(Json::as_str).unwrap_or("COM error"),
        ));
    }
    decode(r.get("value").ok_or(VbaError::new(13))?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn codec_rejects_arrays_missing_null_and_cross_backend_handles() {
        for value in [
            Value::Single(0.1),
            Value::Currency(crate::vba::currency::Currency::from_units(i64::MAX)),
            Value::Missing,
            Value::Null,
            Value::Date(0.),
            Value::Object(Obj::Ado(crate::ado::AdoRef::new(1, "connection", None).unwrap())),
        ] {
            assert!(encode(&value, &mut (1 << 20)).is_err());
        }
        assert_eq!(decode(&json!({"com":1})).unwrap(), Value::Object(Obj::Com(ComRef::new(1).unwrap())));
        assert!(decode(&json!({"com":0})).is_err());
        assert!(encode(&Value::str("x".repeat(65536)), &mut 32).is_err());
    }
    #[test]
    fn indexed_putref_nothing_and_getobject_transport_are_distinct() {
        #[derive(Default)]
        struct Recording(Vec<Json>);
        impl Host for Recording {
            fn call(&mut self, method: &str, p: Json) -> Result<Json, crate::host::HostError> {
                assert_eq!(method, "host/com");
                let reply = if p["op"] == "bind" || p["op"] == "attach" || p["op"] == "create" { json!({"com":7}) } else { json!({"empty":true}) };
                self.0.push(p);
                Ok(json!({"value":reply}))
            }
        }
        let mut h = Recording::default();
        let o = ComRef::new(1).unwrap();
        let reference = Value::Object(Obj::Com(ComRef::new(2).unwrap()));
        assign_typed(&mut h, &o, "Item", &[Value::Long(3)], &reference, true).unwrap();
        assert_eq!(h.0[0]["invokeKind"], "set");
        assert_eq!(h.0[0]["args"], json!([3]));
        assert_eq!(h.0[0]["value"], json!({"com":2}));
        assign_typed(&mut h, &o, "Link", &[], &Value::Nothing, true).unwrap();
        assert_eq!(h.0[1]["value"], json!({"nothing":true}));
        assign_typed(&mut h, &o, "Item", &[Value::Long(3)], &Value::Long(9), false).unwrap();
        assert_eq!(h.0[2]["invokeKind"], "let");
        assert_eq!(h.0[2]["value"], 9);
        bind(&mut h, "document.bin", None).unwrap();
        assert_eq!(h.0[3]["op"], "bind");
        assert!(h.0[3]["progid"].is_null());
        attach(&mut h, "Example.App").unwrap();
        assert_eq!(h.0[4]["op"], "attach");
        assert_eq!(assign_typed(&mut h, &o, "Link", &[], &Value::Long(1), true).unwrap_err().number, 424);
        assert_eq!(h.0.len(), 5);
    }
}
