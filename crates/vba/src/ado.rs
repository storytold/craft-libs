//! ADO object handles over the host protocol; no COM ABI or file access in the interpreter.
use crate::{
    host::Host,
    vba::value::{Array, Obj, R, Value, VbaError},
};
use serde_json::{Value as Json, json};
use std::{cell::RefCell, rc::Rc};
#[derive(Clone, Debug, PartialEq)]
pub struct AdoRef {
    pub id: u64,
    pub kind: String,
    pub index: Option<usize>,
}
impl AdoRef {
    pub fn new(id: u64, kind: &str, index: Option<usize>) -> R<Self> {
        if id == 0
            || !matches!(kind, "connection" | "recordset" | "command" | "parameter" | "fields" | "field" | "parameters" | "errors" | "error")
            || index.is_some_and(|i| i >= 100_000)
        {
            return Err(VbaError::new(91));
        }
        Ok(Self { id, kind: kind.into(), index })
    }
    pub fn type_name(&self) -> &str {
        match self.kind.as_str() {
            "connection" => "Connection",
            "recordset" => "Recordset",
            "command" => "Command",
            "parameter" => "Parameter",
            "fields" => "Fields",
            "field" => "Field",
            "parameters" => "Parameters",
            "errors" => "Errors",
            _ => "Error",
        }
    }
    fn json(&self) -> Json {
        json!({"ref":{"id":self.id,"kind":self.kind,"index":self.index}})
    }
}
pub fn kind(name: &str) -> Option<&'static str> {
    let name = name.to_ascii_lowercase();
    let name = name.strip_prefix("adodb.").unwrap_or(&name);
    match name {
        "connection" | "connection.2.8" | "connection.6.0" => Some("connection"),
        "recordset" | "recordset.2.8" | "recordset.6.0" => Some("recordset"),
        "command" | "command.2.8" | "command.6.0" => Some("command"),
        "parameter" => Some("parameter"),
        _ => None,
    }
}
pub fn create(host: &mut dyn Host, kind: &str, progid: &str) -> R<Value> {
    call(host, json!({"op":"create","kind":kind,"progid":progid})).map(|r| r.value)
}
pub struct Reply {
    pub value: Value,
    pub out: Vec<(usize, Value)>,
}
pub fn member(host: &mut dyn Host, o: &AdoRef, name: &str, args: &[Value]) -> R<Reply> {
    let mut budget = 1_usize << 20;
    let args = args.iter().map(|v| encode(v, &mut budget, true)).collect::<R<Vec<_>>>()?;
    call(host, json!({"op":"member","object":o.json(),"member":name.to_ascii_lowercase(),"args":args}))
}
pub fn assign(host: &mut dyn Host, o: &AdoRef, name: &str, args: &[Value], value: &Value) -> R<()> {
    if !args.is_empty() {
        return Err(VbaError::new(450));
    }
    call(host, json!({"op":"set","object":o.json(),"member":name.to_ascii_lowercase(),"value":encode(value, &mut (1_usize << 20), true)?})).map(|_| ())
}
pub fn items(host: &mut dyn Host, o: &AdoRef) -> R<Vec<Value>> {
    let response = host.call("host/ado", json!({"op":"items","object":o.json()})).map_err(|e| VbaError::with(440, e.message))?;
    check(&response)?;
    response.get("value").and_then(Json::as_array).filter(|a| a.len() <= 256).ok_or(VbaError::new(13))?.iter().map(decode).collect()
}
fn check(v: &Json) -> R<()> {
    if let Some(e) = v.get("error") {
        return Err(VbaError::with(
            e.get("number").and_then(Json::as_i64).and_then(|n| i32::try_from(n).ok()).unwrap_or(440),
            e.get("message").and_then(Json::as_str).unwrap_or("ADO provider error"),
        ));
    }
    Ok(())
}
fn call(host: &mut dyn Host, p: Json) -> R<Reply> {
    let r = host.call("host/ado", p).map_err(|e| VbaError::with(440, e.message))?;
    check(&r)?;
    let value = decode(r.get("value").ok_or(VbaError::new(13))?)?;
    let mut out = Vec::new();
    if let Some(outputs) = r.get("out").and_then(Json::as_array).filter(|a| a.len() <= 8) {
        for o in outputs {
            out.push((
                o.get("index").and_then(Json::as_u64).and_then(|n| usize::try_from(n).ok()).filter(|i| *i < 8).ok_or(VbaError::new(13))?,
                decode(o.get("value").ok_or(VbaError::new(13))?)?,
            ));
        }
    }
    Ok(Reply { value, out })
}
fn encode(v: &Value, budget: &mut usize, allow_array: bool) -> R<Json> {
    let cost = if let Value::Str(s) = v { s.len().saturating_mul(6).saturating_add(64) } else { 128 };
    *budget = budget.checked_sub(cost).ok_or(VbaError::new(7))?;
    if !allow_array && matches!(v, Value::Array(_) | Value::Object(_)) {
        return Err(VbaError::new(13));
    }
    Ok(match v {
        Value::Object(Obj::Ado(o)) => o.json(),
        Value::Single(_) | Value::Currency(_) | Value::Decimal(_) | Value::LongLong(_) => {
            return Err(VbaError::with(13, "Exact Single/Currency/Decimal/LongLong ADO parameters require further support; convert explicitly"));
        }
        Value::Missing => json!({"missing":true}),
        Value::Nothing => json!({"nothing":true}),
        Value::Array(a) => {
            let a = a.try_borrow().map_err(|_| VbaError::new(5))?;
            if a.bounds.len() > 2 || a.data.len() > 100_000 {
                return Err(VbaError::new(7));
            }
            let data = a.data.iter().map(|v| encode(v, budget, false)).collect::<R<Vec<_>>>()?;
            json!({"array":{"bounds":a.bounds,"values":data}})
        }
        _ => crate::excel::to_json(v)?,
    })
}
fn decode(v: &Json) -> R<Value> {
    if v.get("com").is_some() {
        return crate::com::decode(v);
    }
    if let Some(h) = v.get("ref") {
        let id = h.get("id").and_then(Json::as_u64).ok_or(VbaError::new(91))?;
        let index = match h.get("index") {
            None | Some(Json::Null) => None,
            Some(n) => Some(n.as_u64().and_then(|n| usize::try_from(n).ok()).ok_or(VbaError::new(91))?),
        };
        return AdoRef::new(id, h.get("kind").and_then(Json::as_str).ok_or(VbaError::new(91))?, index).map(|o| Value::Object(Obj::Ado(o)));
    }
    if v.get("empty") == Some(&json!(true)) {
        return Ok(Value::Empty);
    }
    if v.get("nothing") == Some(&json!(true)) {
        return Ok(Value::Nothing);
    }
    if let Some(a) = v.get("array") {
        let bounds = a
            .get("bounds")
            .and_then(Json::as_array)
            .filter(|a| a.len() <= 2)
            .ok_or(VbaError::new(13))?
            .iter()
            .map(|d| Ok((d.get(0).and_then(Json::as_i64).ok_or(VbaError::new(13))?, d.get(1).and_then(Json::as_i64).ok_or(VbaError::new(13))?)))
            .collect::<R<Vec<_>>>()?;
        let data = a.get("values").and_then(Json::as_array).filter(|a| a.len() <= 100_000).ok_or(VbaError::new(7))?;
        let count = bounds.iter().try_fold(1usize, |n, (lo, hi)| {
            hi.checked_sub(*lo)
                .and_then(|n| n.checked_add(1))
                .and_then(|v| usize::try_from(v).ok())
                .and_then(|v| n.checked_mul(v))
                .filter(|n| *n <= 100_000)
                .ok_or(VbaError::new(7))
        })?;
        if count != data.len() {
            return Err(VbaError::new(13));
        }
        let mut array = Array::new(bounds)?;
        array.data = data
            .iter()
            .map(|v| {
                if v.is_array() || v.is_object() {
                    return Err(VbaError::new(13));
                }
                decode(v)
            })
            .collect::<R<Vec<_>>>()?;
        return Ok(Value::Array(Rc::new(RefCell::new(array))));
    }
    if v.is_array() || v.is_object() {
        return Err(VbaError::new(13));
    }
    Ok(if v.is_null() {
        Value::Null
    } else if let Some(n) = v.as_i64().and_then(|n| i32::try_from(n).ok()) {
        Value::Long(n)
    } else {
        crate::excel::to_value(v)
    })
}
pub fn arguments(kind: &str, member: &str) -> Option<&'static [&'static str]> {
    Some(match (kind, member.to_ascii_lowercase().as_str()) {
        ("connection", "open") => &["ConnectionString", "UserID", "Password", "Options"],
        ("connection", "execute") => &["CommandText", "RecordsAffected", "Options"],
        ("connection", "openschema") => &["QueryType", "Criteria", "SchemaID"],
        ("recordset", "open") => &["Source", "ActiveConnection", "CursorType", "LockType", "Options"],
        ("recordset", "getrows") => &["Rows", "Start", "Fields"],
        ("command", "execute") => &["RecordsAffected", "Parameters", "Options"],
        ("command", "createparameter") => &["Name", "Type", "Direction", "Size", "Value"],
        _ => return None,
    })
}
pub fn constant(name: &str) -> Option<Value> {
    Some(Value::Long(match name.to_ascii_lowercase().as_str() {
        "admodeunknown" => 0,
        "admoderead" => 1,
        "admodewrite" => 2,
        "admodereadwrite" => 3,
        "adstateclosed" => 0,
        "adstateopen" => 1,
        "adopenforwardonly" => 0,
        "adopenkeyset" => 1,
        "adopendynamic" => 2,
        "adopenstatic" => 3,
        "adlockreadonly" => 1,
        "adlockoptimistic" => 3,
        "aduseclient" => 3,
        "aduseserver" => 2,
        "adcmdtext" => 1,
        "adcmdtable" => 2,
        "adcmdunknown" => 8,
        "adexecutenorecords" => 128,
        "adparaminput" => 1,
        "adparamoutput" => 2,
        "adparaminputoutput" => 3,
        "adparamreturnvalue" => 4,
        "adinteger" => 3,
        "adsmallint" => 2,
        "adtinyint" => 16,
        "adunsignedtinyint" => 17,
        "adunsignedsmallint" => 18,
        "adunsignedint" => 19,
        "adunsignedbigint" => 21,
        "addecimal" => 14,
        "adchar" => 129,
        "adwchar" => 130,
        "adbigint" => 20,
        "addouble" => 5,
        "adsingle" => 4,
        "adcurrency" => 6,
        "addate" => 7,
        "adboolean" => 11,
        "advariant" => 12,
        "adnumeric" => 131,
        "advarchar" => 200,
        "advarwchar" => 202,
        "adlongvarchar" => 201,
        "adlongvarwchar" => 203,
        "adgetrowsrest" => -1,
        "adschematables" => 20,
        "adschemacolumns" => 4,
        _ => return None,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn currency_parameters_require_explicit_conversion_before_rpc() {
        let value = Value::Currency(crate::vba::currency::Currency::from_units(i64::MAX));
        assert_eq!(encode(&value, &mut (1 << 20), true).unwrap_err().number, 13);
        assert_eq!(encode(&Value::str(value.to_str().unwrap()), &mut (1 << 20), true).unwrap(), json!("922337203685477.5807"));
    }
    #[test]
    fn array_codec_preserves_field_first_dimensions_null_and_scalars() {
        let v = decode(&json!({"array":{"bounds":[[0,1],[0,1]],"values":[1,2,"one",null]}})).unwrap();
        let Value::Array(a) = v else { panic!("array required") };
        assert_eq!(a.borrow().get(&[0, 1]).unwrap(), Value::Long(2));
        assert_eq!(a.borrow().get(&[1, 0]).unwrap(), Value::str("one"));
        assert_eq!(a.borrow().get(&[1, 1]).unwrap(), Value::Null);
        assert_eq!(encode(&Value::Array(a), &mut (1 << 20), true).unwrap()["array"]["bounds"], json!([[0, 1], [0, 1]]));
    }
    #[test]
    fn cyclic_nested_and_oversized_arrays_are_rejected_before_rpc_or_recursive_copy() {
        let a = Rc::new(RefCell::new(Array::from_vec(vec![Value::Empty], 0)));
        a.borrow_mut().data[0] = Value::Array(a.clone());
        assert!(encode(&Value::Array(a.clone()), &mut (1 << 20), true).is_err());
        a.borrow_mut().data.clear(); // no leaked cycle in the test
        let many = Value::Array(Rc::new(RefCell::new(Array::from_vec(vec![Value::str("x".repeat(65536)); 10], 0))));
        assert!(encode(&many, &mut (1 << 20), true).is_err());
        for v in [
            json!({"array":{"bounds":[[0,0]],"values":[{"array":{}}]}}),
            json!({"array":{"bounds":[[-9223372036854775808_i64,9223372036854775807_i64]],"values":[]}}),
            json!({"ref":{"id":0,"kind":"connection"}}),
        ] {
            assert!(decode(&v).is_err());
        }
    }
}
