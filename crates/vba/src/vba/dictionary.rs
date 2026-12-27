//! Bounded Scripting.Dictionary compatibility implemented in Rust, without COM or file access.
use super::value::{Array, ClassRef, Obj, R, Value, VbaError};
use std::cell::RefCell;
use std::rc::Rc;
pub const MAX_ITEMS: usize = 10_000;
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dictionary {
    pub mode: i32,
    pub entries: Vec<(Value, Value)>,
}
fn key(value: &Value, mode: i32) -> R<String> {
    Ok(match value {
        Value::Str(s) if s.len() <= 65536 => format!("s:{}", if mode == 1 { s.to_lowercase() } else { s.to_string() }),
        Value::Single(_) | Value::Byte(_) | Value::Int(_) | Value::Long(_) | Value::Double(_) | Value::Date(_) | Value::Bool(_) => {
            let n = value.to_f64()?;
            if !n.is_finite() {
                return Err(VbaError::new(5));
            }
            format!("n:{:016x}", if n == 0.0 { 0.0f64.to_bits() } else { n.to_bits() })
        }
        Value::Empty => "empty".into(),
        Value::Null => "null".into(),
        Value::Object(Obj::Class(ClassRef { id, .. })) => format!("object:{id}"),
        _ => return Err(VbaError::with(13, "Unsupported dictionary key type")),
    })
}
impl Dictionary {
    fn index(&self, value: &Value) -> R<Option<usize>> {
        let wanted = key(value, self.mode)?;
        for (i, (k, _)) in self.entries.iter().enumerate() {
            if key(k, self.mode)? == wanted {
                return Ok(Some(i));
            }
        }
        Ok(None)
    }
    fn budget(&self, key: &Value, value: &Value, replace: Option<usize>) -> R<()> {
        let cost = |value: &Value| match value {
            Value::Str(s) => s.len().saturating_add(32),
            Value::Array(a) => a
                .try_borrow()
                .map(|a| {
                    a.data.len().saturating_mul(32).saturating_add(
                        a.data.iter().filter_map(|v| if let Value::Str(s) = v { Some(s.len()) } else { None }).fold(0usize, usize::saturating_add),
                    )
                })
                .unwrap_or(usize::MAX),
            _ => 64,
        };
        let mut bytes = cost(key).saturating_add(cost(value));
        for (i, (k, v)) in self.entries.iter().enumerate() {
            if Some(i) != replace {
                bytes = bytes.saturating_add(cost(k)).saturating_add(cost(v));
            }
            if bytes > 4 << 20 {
                return Err(VbaError::new(7));
            }
        }
        if bytes > 4 << 20 {
            return Err(VbaError::new(7));
        }
        Ok(())
    }
    pub fn add(&mut self, key_value: Value, value: Value) -> R<()> {
        if self.index(&key_value)?.is_some() {
            return Err(VbaError::with(457, "This key is already associated with an element"));
        }
        if self.entries.len() >= MAX_ITEMS {
            return Err(VbaError::new(7));
        }
        self.budget(&key_value, &value, None)?;
        self.entries.push((key_value, value));
        Ok(())
    }
    pub fn member(&mut self, name: &str, args: &[Value]) -> R<Value> {
        let n = name.to_ascii_lowercase();
        match (n.as_str(), args) {
            ("count", []) => Ok(Value::Long(self.entries.len() as i32)),
            ("comparemode", []) => Ok(Value::Long(self.mode)),
            ("add", [k, v]) => {
                self.add(k.clone(), v.clone())?;
                Ok(Value::Empty)
            }
            ("exists", [k]) => Ok(Value::Bool(self.index(k)?.is_some())),
            ("remove", [k]) => {
                let i = self.index(k)?.ok_or(VbaError::new(32811))?;
                self.entries.remove(i);
                Ok(Value::Empty)
            }
            ("removeall", []) => {
                self.entries.clear();
                Ok(Value::Empty)
            }
            ("keys" | "items", []) => Ok(Value::Array(Rc::new(RefCell::new(Array::from_vec(
                self.entries.iter().map(|(k, v)| if n == "keys" { k.clone() } else { v.clone() }).collect(),
                0,
            ))))),
            ("item", [k]) => {
                if let Some(i) = self.index(k)? {
                    return self.entries.get(i).map(|(_, v)| v.clone()).ok_or(VbaError::new(5));
                }
                self.add(k.clone(), Value::Empty)?;
                Ok(Value::Empty)
            }
            _ => Err(VbaError::new(if matches!(n.as_str(), "count" | "comparemode" | "add" | "exists" | "remove" | "removeall" | "keys" | "items" | "item") {
                450
            } else {
                438
            })),
        }
    }
    pub fn assign(&mut self, name: &str, args: &[Value], value: Value, text_compare: bool) -> R<()> {
        match (name.to_ascii_lowercase().as_str(), args) {
            ("comparemode", []) if self.entries.is_empty() => {
                let mode = value.to_i32()?;
                self.mode = match mode {
                    -1 => i32::from(text_compare),
                    0 | 1 => mode,
                    _ => return Err(VbaError::new(5)),
                };
                Ok(())
            }
            ("comparemode", []) => Err(VbaError::with(5, "CompareMode cannot change while a dictionary contains data")),
            ("item", [k]) => {
                if let Some(i) = self.index(k)? {
                    self.budget(k, &value, Some(i))?;
                    self.entries.get_mut(i).ok_or(VbaError::new(5))?.1 = value;
                    Ok(())
                } else {
                    self.add(k.clone(), value)
                }
            }
            ("key", [old]) => {
                let index = self.index(old)?.ok_or(VbaError::new(32811))?;
                if self.index(&value)?.is_some_and(|i| i != index) {
                    return Err(VbaError::new(457));
                }
                let item = &self.entries.get(index).ok_or(VbaError::new(5))?.1;
                self.budget(&value, item, Some(index))?;
                self.entries.get_mut(index).ok_or(VbaError::new(5))?.0 = value;
                Ok(())
            }
            _ => Err(VbaError::new(438)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn case_sensitive_default_keys_renaming_and_limits_are_atomic() {
        let mut d = Dictionary::default();
        d.assign("comparemode", &[], Value::Long(1), false).unwrap();
        d.add(Value::str("Coffee"), Value::Long(7)).unwrap();
        assert_eq!(d.member("exists", &[Value::str("COFFEE")]).unwrap(), Value::Bool(true));
        let before = d.clone();
        assert_eq!(d.add(Value::str("coffee"), Value::Int(8)).unwrap_err().number, 457);
        assert_eq!(d, before);
        assert!(d.assign("comparemode", &[], Value::Int(0), false).is_err());
        d.assign("key", &[Value::str("COFFEE")], Value::str("Tea"), false).unwrap();
        assert_eq!(d.member("item", &[Value::str("TEA")]).unwrap(), Value::Long(7));
        assert_eq!(d.member("item", &[Value::str("missing")]).unwrap(), Value::Empty);
        assert_eq!(d.entries.len(), 2);
        let before = d.clone();
        assert!(d.assign("item", &[Value::str("Tea")], Value::str("x".repeat(4 << 20)), false).is_err());
        assert_eq!(d, before);
    }
    #[test]
    fn interpreter_default_items_for_each_and_checkpoints_preserve_dictionary_aliases() {
        let p = crate::vba::Program::new(&[(
            "M".into(),
            r#"
Private d As Object
Private alias As Object
Sub Init()
 Set d=CreateObject("Scripting.Dictionary")
 Set alias=d
 d.CompareMode=vbTextCompare
 d.Add "Coffee",7
 d("Tea")=3
End Sub
Sub NextRun()
 d("COFFEE")=d("Coffee")+2
 Dim k As Variant
 Dim sum As Long
 For Each k In d
  sum=sum+d(k)
 Next k
 Range("A1").Value=sum
 Range("B1").Value=(d Is alias)
 Range("C1").Value=d.Count
 Range("D1").Value=TypeName(d)
End Sub"#
                .into(),
        )]);
        let mut host = crate::tests::FakeHost(crate::fakehost::Book::default());
        let state = {
            let mut it = crate::vba::Interp::new(&p, &mut host);
            let (m, n) = it.find("M.Init").unwrap();
            it.run(m, n).unwrap();
            it.export_state().unwrap()
        };
        let mut it = crate::vba::Interp::new(&p, &mut host);
        it.import_state(&state).unwrap();
        let (m, n) = it.find("M.NextRun").unwrap();
        it.run(m, n).unwrap();
        drop(it);
        assert_eq!(host.0.get("Sheet1", "A1"), serde_json::json!(12));
        assert_eq!(host.0.get("Sheet1", "B1"), serde_json::json!(true));
        assert_eq!(host.0.get("Sheet1", "C1"), serde_json::json!(2));
        assert_eq!(host.0.get("Sheet1", "D1"), serde_json::json!("Dictionary"));
    }
    #[test]
    fn object_is_uses_identity_instead_of_comparing_cyclic_container_contents() {
        let a = Rc::new(RefCell::new(Vec::new()));
        let b = Rc::new(RefCell::new(Vec::new()));
        let av = Value::Object(Obj::Collection(a.clone()));
        let bv = Value::Object(Obj::Collection(b.clone()));
        a.borrow_mut().push((None, av.clone()));
        assert_eq!(super::super::ops::binary(super::super::ast::BinOp::Is, &av, &av, false).unwrap(), Value::Bool(true));
        assert_eq!(super::super::ops::binary(super::super::ast::BinOp::Is, &av, &bv, false).unwrap(), Value::Bool(false));
        a.borrow_mut().clear();
    }
}
