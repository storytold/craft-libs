//! VBA disk layout is bounded, packed and independent of native ABI layout.
#[cfg(test)]
use super::{Failure, Program, slot};

use super::{
    Arg, Array, Currency, Expr, Fail, Interp, R, Rc, RefCell, Slot, Ty, Value, Var, VbaError, X, compile_err, default_of, json, slot_value, state_type_name,
    ty_of,
};
use serde_json::Value as Json;
const MAX: usize = 1 << 20;
impl Interp<'_> {
    pub(super) fn file_lock(&mut self, unlock: bool, number: &Expr, range: Option<&(Expr, Option<Expr>)>) -> X<()> {
        let value = self.eval_value(number)?;
        let number = self.x(value.to_i64())?;
        // Validate the channel first, including sequential modes which ignore the range.
        let info = self.file_call(json!({"op":"info","number":number}))?;
        let sequential = matches!(info.get("mode").and_then(Json::as_str), Some("input" | "output" | "append"));
        let bounds = if let Some((start, end)) = range.filter(|_| !sequential) {
            let value = self.eval_value(start)?;
            let start = self.x(value.to_i32())?;
            let end = if let Some(end) = end {
                let value = self.eval_value(end)?;
                self.x(value.to_i32())?
            } else {
                start
            };
            Some((start, end))
        } else {
            None
        };
        self.file_call(json!({"op":if unlock {"unlock"} else {"lock"},"number":number,"start":bounds.map(|b|b.0),"end":bounds.map(|b|b.1)}))?;
        Ok(())
    }
    pub(super) fn file_call(&mut self, p: Json) -> X<Json> {
        let v = self.host.call("host/file", p).map_err(|e| self.fail(VbaError::with(70, e.message)))?;
        if let Some(e) = v.get("error") {
            return Err(self.fail(VbaError::with(
                e.get("number").and_then(Json::as_i64).and_then(|n| i32::try_from(n).ok()).unwrap_or(57),
                e.get("description").and_then(Json::as_str).unwrap_or("File I/O failed"),
            )));
        }
        Ok(v)
    }
    pub(super) fn file_intrinsic(&mut self, name: &str, args: &[Arg]) -> X<Option<Value>> {
        let name = name.to_ascii_lowercase();
        if !matches!(name.as_str(), "freefile" | "lof" | "seek" | "eof") {
            return Ok(None);
        }
        let (vals, named) = self.eval_args(args)?;
        if !named.is_empty() || vals.len() > 1 || name != "freefile" && vals.len() != 1 {
            return Err(self.fail(VbaError::new(450)));
        }
        if name == "freefile" {
            let high = match vals.first() {
                None => false,
                Some(v) => match self.x(v.to_i64())? {
                    0 => false,
                    1 => true,
                    _ => return Err(self.fail(VbaError::new(5))),
                },
            };
            let v = self.file_call(json!({"op":"freefile","high":high}))?;
            return Ok(Some(Value::Int(v.as_i64().and_then(|n| i16::try_from(n).ok()).ok_or_else(|| self.disk_error(57))?)));
        }
        let n = self.x(vals.first().ok_or_else(|| self.disk_error(450))?.to_i64())?;
        let info = self.file_call(json!({"op":"info","number":n}))?;
        let bytes = info.get("bytes").and_then(Json::as_u64).ok_or_else(|| self.disk_error(57))?;
        let position = info.get("position").and_then(Json::as_u64).ok_or_else(|| self.disk_error(57))?;
        Ok(Some(match name.as_str() {
            "lof" => Value::Long(i32::try_from(bytes).map_err(|_| self.disk_error(6))?),
            "seek" => Value::Long(i32::try_from(position).map_err(|_| self.disk_error(6))?),
            _ => Value::Bool(if info.get("random") == Some(&json!(true)) {
                position.saturating_sub(1).saturating_mul(info.get("length").and_then(Json::as_u64).unwrap_or(1)) >= bytes
            } else {
                position > bytes
            }),
        }))
    }
    pub(super) fn file_transfer(&mut self, write: bool, number: &Expr, position: Option<&Expr>, target: &Expr) -> X<()> {
        let n = self.eval_value(number)?;
        let n = self.x(n.to_i64())?;
        let position = if let Some(e) = position {
            let p = self.eval_value(e)?;
            Some(self.x(p.to_i64())?)
        } else {
            None
        };
        let (s, _leases) = self.array_reference(target)?.ok_or_else(|| self.fail(compile_err("Get/Put requires an addressable variable")))?;
        self.read_slot(&s)?;
        let info = self.file_call(json!({"op":"info","number":n}))?;
        let random = info.get("random") == Some(&json!(true));
        if write {
            let mut out = Vec::new();
            self.encode_var(&s.borrow(), random, false, &mut out, 0)?;
            self.file_call(json!({"op":"write","number":n,"position":position,"data":crate::base64::encode(&out)}))?;
        } else {
            self.ensure_tree_unlocked(&slot_value(&s), 0)?;
            let data = self.file_call(json!({"op":"read","number":n,"position":position}))?;
            let bytes = crate::base64::decode(data.get("data").and_then(Json::as_str).unwrap_or("")).ok_or_else(|| self.disk_error(57))?;
            if bytes.len() > MAX {
                return Err(self.disk_error(7));
            }
            let mut template = s.borrow().clone();
            template.value = self.copy_record_value(&template.value, 0)?;
            let mut at = 0;
            let v = self.decode_var(&template, random, false, &bytes, &mut at, 0).map_err(|failure| {
                // A host read stops before another channel's locked bytes. A short
                // decoder read there is permission denied, rather than physical EOF.
                if failure.err.number == 62 && data.get("locked") == Some(&json!(true)) { self.disk_error(70) } else { failure }
            })?;
            self.store(&s, v, false)?;
            self.file_call(json!({"op":"advance","number":n,"position":data.get("position"),"count":at}))?;
        }
        Ok(())
    }
    fn ensure_tree_unlocked(&self, v: &Value, depth: usize) -> X<()> {
        if depth > 64 {
            return Err(self.disk_error(7));
        }
        match v {
            Value::Array(a) => {
                let a = a.borrow();
                if a.locks.get() > 0 {
                    return Err(self.disk_error(10));
                }
                for v in &a.data {
                    self.ensure_tree_unlocked(v, depth + 1)?;
                }
            }
            Value::Record(r) => {
                for s in r.fields.values() {
                    self.ensure_tree_unlocked(&s.borrow().value, depth + 1)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    fn disk_error(&self, n: i32) -> Fail {
        self.fail(VbaError::new(n))
    }
    fn append(&self, out: &mut Vec<u8>, bytes: &[u8]) -> X<()> {
        if out.len().checked_add(bytes.len()).is_none_or(|n| n > MAX) {
            return Err(self.disk_error(7));
        }
        out.extend_from_slice(bytes);
        Ok(())
    }
    fn ansi(&self, s: &str) -> X<Vec<u8>> {
        let (bytes, _, bad) = encoding_rs::WINDOWS_1252.encode(s);
        if bad {
            return Err(self.fail(VbaError::with(5, "String is not representable in Windows-1252")));
        }
        Ok(bytes.into_owned())
    }
    pub(super) fn disk_size(&mut self, s: &Slot) -> X<usize> {
        let mut out = Vec::new();
        self.encode_var(&s.borrow(), true, false, &mut out, 0)?;
        Ok(out.len())
    }
    fn disk_type(&self, ty: Ty, name: Option<&str>, depth: usize) -> X<()> {
        if depth > 32 {
            return Err(self.disk_error(7));
        }
        if ty == Ty::Object {
            return Err(self.fail(compile_err("Get/Put cannot contain object references")));
        }
        if ty == Ty::Record {
            let module = self.frames.last().map(|f| f.module).unwrap_or(0);
            let (mi, decl) = self.record_def(module, name.ok_or_else(|| self.disk_error(13))?)?.ok_or_else(|| self.disk_error(13))?;
            for field in &decl.fields {
                self.disk_type(self.declared_ty(mi, field.ty.as_deref())?, field.ty.as_deref(), depth + 1)?;
            }
        }
        Ok(())
    }
    fn encode_var(&mut self, v: &Var, random: bool, field: bool, out: &mut Vec<u8>, depth: usize) -> X<()> {
        if depth == 0 {
            self.disk_type(v.ty, v.declared.as_deref(), 0)?;
        }
        if depth > 32 {
            return Err(self.disk_error(7));
        }
        if v.ty == Ty::Object {
            return Err(self.fail(compile_err("Get/Put cannot contain object references")));
        }
        if v.array {
            let Value::Array(a) = &v.value else {
                return Err(self.disk_error(9));
            };
            let a = a.borrow();
            if v.dynamic_array && (random || field) {
                self.append(out, &u16::try_from(a.bounds.len()).map_err(|_| self.disk_error(9))?.to_le_bytes())?;
                for (lo, hi) in &a.bounds {
                    let n = hi.checked_sub(*lo).and_then(|n| n.checked_add(1)).and_then(|n| u32::try_from(n).ok()).ok_or_else(|| self.disk_error(9))?;
                    self.append(out, &n.to_le_bytes())?;
                    self.append(out, &i32::try_from(*lo).map_err(|_| self.disk_error(6))?.to_le_bytes())?;
                }
            }
            for index in disk_indices(&a.bounds, a.data.len()).map_err(|e| self.fail(e))? {
                let mut item = v.clone();
                item.array = false;
                item.dynamic_array = false;
                item.value = a.data.get(index).cloned().ok_or_else(|| self.disk_error(9))?;
                self.encode_var(&item, random, field, out, depth + 1)?;
            }
            return Ok(());
        }
        if v.ty == Ty::Record {
            let Value::Record(r) = &v.value else {
                return Err(self.disk_error(13));
            };
            let decl = self.record_def(r.module, &r.name)?.ok_or_else(|| self.disk_error(13))?.1;
            for f in &decl.fields {
                let s = r.fields.get(&f.name.to_ascii_lowercase()).ok_or_else(|| self.disk_error(13))?;
                self.encode_var(&s.borrow(), random, true, out, depth + 1)?;
            }
            return Ok(());
        }
        if v.ty == Ty::Variant {
            let code = variant_code(&v.value).ok_or_else(|| self.disk_error(13))?;
            self.append(out, &code.to_le_bytes())?;
            if matches!(v.value, Value::Empty | Value::Null) {
                return Ok(());
            }
            let mut item = v.clone();
            item.ty = type_code(code).ok_or_else(|| self.disk_error(13))?;
            item.declared = None;
            return self.encode_var(&item, true, field, out, depth + 1);
        }
        let name = v.declared.as_deref().unwrap_or("").to_ascii_lowercase();
        match (v.ty, &v.value) {
            (Ty::Byte, x) => self.append(out, &[self.x(x.to_byte())?]),
            (Ty::Integer, x) => self.append(out, &self.x(x.to_i16())?.to_le_bytes()),
            (Ty::LongLong, x) => self.append(out, &self.x(x.to_wide())?.to_le_bytes()),
            (Ty::Long, x) => self.append(out, &self.x(x.to_i32())?.to_le_bytes()),
            (Ty::Currency, x) => self.append(out, &self.x(x.to_currency())?.units().to_le_bytes()),
            (Ty::Double, _) if name == "decimal" => Err(self.fail(VbaError::with(5, "Exact Decimal disk encoding is not available"))),
            (Ty::Single, x) => self.append(out, &self.x(x.to_single())?.to_le_bytes()),
            (Ty::Double | Ty::Date, x) => self.append(out, &self.x(x.to_f64())?.to_le_bytes()),
            (Ty::Boolean, x) => self.append(out, &if self.x(x.to_bool())? { -1i16 } else { 0i16 }.to_le_bytes()),
            (Ty::String, Value::Str(s)) => {
                let bytes = self.ansi(s)?;
                if v.fixed_len.is_none() && (random || field) {
                    self.append(out, &u16::try_from(bytes.len()).map_err(|_| self.disk_error(6))?.to_le_bytes())?;
                }
                self.append(out, &bytes)
            }
            _ => Err(self.disk_error(13)),
        }
    }
    fn take<'b>(&self, data: &'b [u8], at: &mut usize, n: usize) -> X<&'b [u8]> {
        let end = at.checked_add(n).filter(|n| *n <= MAX).ok_or_else(|| self.disk_error(7))?;
        let value = data.get(*at..end).ok_or_else(|| self.disk_error(62))?;
        *at = end;
        Ok(value)
    }
    fn number<const N: usize>(&self, data: &[u8], at: &mut usize) -> X<[u8; N]> {
        self.take(data, at, N)?.try_into().map_err(|_| self.disk_error(62))
    }
    fn decode_var(&mut self, v: &Var, random: bool, field: bool, data: &[u8], at: &mut usize, depth: usize) -> X<Value> {
        if depth == 0 {
            self.disk_type(v.ty, v.declared.as_deref(), 0)?;
        }
        if depth > 32 {
            return Err(self.disk_error(7));
        }
        if v.ty == Ty::Object {
            return Err(self.fail(compile_err("Get/Put cannot contain object references")));
        }
        if v.array {
            let old = if let Value::Array(a) = &v.value { Some(a.borrow().clone()) } else { None };
            let bounds = if v.dynamic_array && (random || field) {
                let dims = u16::from_le_bytes(self.number(data, at)?) as usize;
                if dims == 0 || dims > 60 {
                    return Err(self.disk_error(9));
                }
                let mut b = Vec::new();
                for _ in 0..dims {
                    let n = u32::from_le_bytes(self.number(data, at)?) as i64;
                    let lo = i32::from_le_bytes(self.number(data, at)?) as i64;
                    if n == 0 {
                        return Err(self.disk_error(9));
                    }
                    b.push((lo, lo.checked_add(n - 1).ok_or_else(|| self.disk_error(6))?));
                }
                b
            } else {
                old.as_ref().map(|a| a.bounds.clone()).ok_or_else(|| self.disk_error(9))?
            };
            let count = bounds
                .iter()
                .try_fold(1usize, |n, (lo, hi)| {
                    hi.checked_sub(*lo).and_then(|n| n.checked_add(1)).and_then(|n| usize::try_from(n).ok()).and_then(|len| n.checked_mul(len))
                })
                .filter(|n| *n <= 100_000)
                .ok_or_else(|| self.disk_error(7))?;
            let mut a = Array::new(bounds.clone()).map_err(|e| self.fail(e))?;
            a.element = Some(if v.ty == Ty::Long && ty_of(v.declared.as_deref()) == Ty::Object {
                "Long".into()
            } else {
                v.declared.clone().unwrap_or_else(|| state_type_name(v.ty).into())
            });
            for index in disk_indices(&bounds, count).map_err(|e| self.fail(e))? {
                let mut item = v.clone();
                item.array = false;
                item.dynamic_array = false;
                item.value = if v.ty == Ty::Record {
                    self.new_record(self.frame()?.module, v.declared.as_deref().ok_or_else(|| self.disk_error(13))?, 0)?
                } else {
                    old.as_ref().and_then(|a| a.data.get(index)).cloned().unwrap_or_else(|| default_of(v.ty))
                };
                let value = self.decode_var(&item, random, field, data, at, depth + 1)?;
                if let Some(target) = a.data.get_mut(index) {
                    *target = value;
                } else {
                    return Err(self.disk_error(9));
                }
            }
            return Ok(Value::Array(Rc::new(RefCell::new(a))));
        }
        if v.ty == Ty::Record {
            let Value::Record(r) = &v.value else {
                return Err(self.disk_error(13));
            };
            let decl = self.record_def(r.module, &r.name)?.ok_or_else(|| self.disk_error(13))?.1;
            for f in &decl.fields {
                let target = r.fields.get(&f.name.to_ascii_lowercase()).ok_or_else(|| self.disk_error(13))?;
                let template = target.borrow().clone();
                let value = self.decode_var(&template, random, true, data, at, depth + 1)?;
                target.borrow_mut().value = value;
            }
            return Ok(v.value.clone());
        }
        if v.ty == Ty::Variant {
            let code = u16::from_le_bytes(self.number(data, at)?);
            if code == 0 {
                return Ok(Value::Empty);
            }
            if code == 1 {
                return Ok(Value::Null);
            }
            let mut item = v.clone();
            item.ty = type_code(code).ok_or_else(|| self.disk_error(13))?;
            item.declared = if code == 4 { Some("Single".into()) } else { None };
            return self.decode_var(&item, true, field, data, at, depth + 1);
        }
        let name = v.declared.as_deref().unwrap_or("").to_ascii_lowercase();
        Ok(match v.ty {
            Ty::Byte => Value::Byte(self.number::<1>(data, at)?[0]),
            Ty::Integer => Value::Int(i16::from_le_bytes(self.number(data, at)?)),
            Ty::LongLong => Value::LongLong(i64::from_le_bytes(self.number(data, at)?)),
            Ty::Long => Value::Long(i32::from_le_bytes(self.number(data, at)?)),
            Ty::Currency => Value::Currency(Currency::from_units(i64::from_le_bytes(self.number(data, at)?))),
            Ty::Double if name == "decimal" => {
                return Err(self.fail(VbaError::with(5, "Exact Decimal disk encoding is not available")));
            }
            Ty::Single => Value::Single(self.x(crate::vba::single::finite(f32::from_le_bytes(self.number(data, at)?)))?),
            Ty::Double | Ty::Date => {
                let n = f64::from_le_bytes(self.number(data, at)?);
                if !n.is_finite() {
                    return Err(self.disk_error(6));
                }
                if v.ty == Ty::Date { Value::Date(n) } else { Value::Double(n) }
            }
            Ty::Boolean => Value::Bool(i16::from_le_bytes(self.number(data, at)?) != 0),
            Ty::String => {
                let n = if let Some(n) = v.fixed_len {
                    n
                } else if random || field {
                    u16::from_le_bytes(self.number(data, at)?) as usize
                } else {
                    self.x(v.value.to_str())?.encode_utf16().count()
                };
                Value::str(encoding_rs::WINDOWS_1252.decode_without_bom_handling(self.take(data, at, n)?).0.into_owned())
            }
            _ => return Err(self.disk_error(13)),
        })
    }
}
fn variant_code(v: &Value) -> Option<u16> {
    Some(match v {
        Value::Empty => 0,
        Value::Null => 1,
        Value::Byte(_) => 17,
        Value::Int(_) => 2,
        Value::Long(_) => 3,
        Value::Single(_) => 4,
        Value::Double(_) => 5,
        Value::LongLong(_) => 20,
        Value::Currency(_) => 6,
        Value::Date(_) => 7,
        Value::Str(_) => 8,
        Value::Bool(_) => 11,
        _ => return None,
    })
}
fn type_code(n: u16) -> Option<Ty> {
    Some(match n {
        17 => Ty::Byte,
        2 => Ty::Integer,
        3 => Ty::Long,
        20 if usize::BITS == 64 => Ty::LongLong,
        4 => Ty::Single,
        5 => Ty::Double,
        6 => Ty::Currency,
        7 => Ty::Date,
        8 => Ty::String,
        11 => Ty::Boolean,
        _ => return None,
    })
}
fn disk_indices(bounds: &[(i64, i64)], count: usize) -> R<Vec<usize>> {
    if count > 100_000 {
        return Err(VbaError::new(9));
    }
    super::super::value::storage_indices(bounds, count)
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fakehost::Book, tests::FakeHost};
    const SOURCE: &str = r#"
Type Header
 Flag As Byte
 Count As Long
 Tag As String * 4
 Words(1 To 2,1 To 2) As Integer
End Type
Private saved As Header
Sub Init()
 saved.Flag=127:saved.Count=16909060:saved.Tag="café"
 saved.Words(1,1)=11:saved.Words(1,2)=12
 saved.Words(2,1)=21:saved.Words(2,2)=22
End Sub
"#;
    #[test]
    fn packed_udt_bytes_are_little_endian_ansi_and_first_subscript_fastest() {
        let p = Program::new(&[("M".into(), SOURCE.into())]);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        let (m, f) = it.find("M.Init").unwrap();
        it.run(m, f).unwrap();
        let s = it.globals[0]["saved"].clone();
        let mut out = Vec::new();
        it.encode_var(&s.borrow(), false, false, &mut out, 0).unwrap();
        assert_eq!(out, [127, 4, 3, 2, 1, b'c', b'a', b'f', 0xe9, 11, 0, 21, 0, 12, 0, 22, 0]);
        let mut template = s.borrow().clone();
        template.value = it.copy_record_value(&template.value, 0).unwrap();
        let mut at = 0;
        let v = it.decode_var(&template, false, false, &out, &mut at, 0).unwrap();
        assert_eq!(at, 17);
        assert_eq!(v, s.borrow().value);
    }
    #[test]
    fn all_record_truncations_leave_the_original_unchanged() {
        let p = Program::new(&[("M".into(), SOURCE.into())]);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        let (m, f) = it.find("M.Init").unwrap();
        it.run(m, f).unwrap();
        let s = it.globals[0]["saved"].clone();
        let before = it.export_state().unwrap();
        let mut data = Vec::new();
        it.encode_var(&s.borrow(), false, false, &mut data, 0).unwrap();
        for n in 0..data.len() {
            let mut template = s.borrow().clone();
            template.value = it.copy_record_value(&template.value, 0).unwrap();
            assert!(it.decode_var(&template, false, false, &data[..n], &mut 0, 0).is_err());
            assert_eq!(it.export_state().unwrap(), before);
        }
    }
    #[test]
    fn variant_disk_tags_are_explicit_and_objects_are_refused() {
        let p = Program::new(&[]);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        for (v, expected) in [
            (Value::Byte(255), vec![17, 0, 255]),
            (Value::Long(0x10203), vec![3, 0, 3, 2, 1, 0]),
            (Value::str("á"), vec![8, 0, 1, 0, 0xe1]),
            (Value::Bool(true), vec![11, 0, 255, 255]),
        ] {
            let s = slot(v.clone(), Ty::Variant);
            let mut out = Vec::new();
            it.encode_var(&s.borrow(), false, false, &mut out, 0).unwrap();
            assert_eq!(out, expected);
            assert_eq!(it.decode_var(&s.borrow(), false, false, &out, &mut 0, 0).unwrap(), v);
        }
        assert!(it.encode_var(&slot(Value::Nothing, Ty::Object).borrow(), false, false, &mut Vec::new(), 0).is_err());
    }
}
#[cfg(test)]
mod descriptor_tests {
    use super::*;
    use crate::{fakehost::Book, tests::FakeHost};
    #[test]
    fn nested_dynamic_descriptors_and_variable_strings_roundtrip_and_cap_allocation() {
        let source = "Type Block\nSamples() As Long\nTitle As String\nEnd Type\nPrivate saved As Block\nSub Init()\nFill saved.Samples\nsaved.Title=\"á\"\nEnd Sub\nSub Fill(ByRef data() As Long)\nReDim data(-1 To 0)\ndata(-1)=7\ndata(0)=9\nEnd Sub";
        let p = Program::new(&[("M".into(), source.into())]);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        let (m, f) = it.find("M.Init").unwrap();
        it.run(m, f).unwrap();
        let s = it.globals[0]["saved"].clone();
        let mut bytes = Vec::new();
        it.encode_var(&s.borrow(), false, false, &mut bytes, 0).unwrap();
        assert_eq!(bytes, [1, 0, 2, 0, 0, 0, 255, 255, 255, 255, 7, 0, 0, 0, 9, 0, 0, 0, 1, 0, 0xe1]);
        let mut template = s.borrow().clone();
        template.value = it.copy_record_value(&template.value, 0).unwrap();
        let mut at = 0;
        let v = it.decode_var(&template, false, false, &bytes, &mut at, 0).unwrap();
        assert_eq!(at, 21);
        assert_eq!(v, s.borrow().value);
        let mut hostile = bytes;
        hostile[2..6].copy_from_slice(&1_000_000u32.to_le_bytes());
        let mut template = s.borrow().clone();
        template.value = it.copy_record_value(&template.value, 0).unwrap();
        assert_eq!(it.decode_var(&template, false, false, &hostile, &mut 0, 0).unwrap_err().err.number, 7);
    }
}

#[cfg(test)]
mod currency_codec_tests {
    use super::super::currency_tests::SAVED;
    use super::*;
    use crate::{fakehost::Book, tests::FakeHost};
    fn run(it: &mut Interp<'_>, name: &str) -> Result<(), Failure> {
        let (m, f) = it.find(name).unwrap();
        it.run(m, f)
    }
    #[test]
    fn currency_binary_payloads_are_scaled_little_endian_and_variant_tag_six() {
        let p = Program::new(&[("M".into(), SAVED.into())]);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        run(&mut it, "Init").unwrap();
        for value in [Currency::from_units(i64::MIN), Currency::from_units(i64::MAX), Currency::from_units(12345)] {
            for ty in [Ty::Currency, Ty::Variant] {
                let s = slot(Value::Currency(value), ty);
                let mut out = Vec::new();
                it.encode_var(&s.borrow(), false, false, &mut out, 0).unwrap();
                let mut expected = if ty == Ty::Variant { vec![6, 0] } else { vec![] };
                expected.extend(value.units().to_le_bytes());
                assert_eq!(out, expected);
                assert_eq!(it.decode_var(&s.borrow(), false, false, &out, &mut 0, 0).unwrap(), Value::Currency(value));
                for n in 0..out.len() {
                    assert!(it.decode_var(&s.borrow(), false, false, &out[..n], &mut 0, 0).is_err());
                }
            }
        }
        for name in ["prices", "record"] {
            let s = it.globals[0][name].clone();
            let mut out = Vec::new();
            it.encode_var(&s.borrow(), false, false, &mut out, 0).unwrap();
            let mut template = s.borrow().clone();
            template.value = it.copy_record_value(&template.value, 0).unwrap();
            let mut at = 0;
            assert_eq!(it.decode_var(&template, false, false, &out, &mut at, 0).unwrap(), s.borrow().value);
            assert_eq!(at, out.len());
        }
    }
}

#[cfg(test)]
mod numeric_codec_tests {
    use super::*;
    use crate::{fakehost::Book, tests::FakeHost};
    #[test]
    #[cfg(target_pointer_width = "64")]
    fn numeric_v26_binary_longlong_payloads_and_variant_tag_twenty() {
        let p = Program::new(&[("M".into(), "Sub Main()\nEnd Sub".into())]);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        for n in [i64::MIN, i64::MAX, 9007199254740993, 0] {
            for ty in [Ty::LongLong, Ty::Variant] {
                let s = slot(Value::LongLong(n), ty);
                let mut out = Vec::new();
                it.encode_var(&s.borrow(), false, false, &mut out, 0).unwrap();
                let mut expected = if ty == Ty::Variant { vec![20, 0] } else { vec![] };
                expected.extend(n.to_le_bytes());
                assert_eq!(out, expected);
                assert_eq!(it.decode_var(&s.borrow(), false, false, &out, &mut 0, 0).unwrap(), Value::LongLong(n));
                for n in 0..out.len() {
                    assert!(it.decode_var(&s.borrow(), false, false, &out[..n], &mut 0, 0).is_err());
                }
            }
        }
        let s = slot(Value::Decimal(crate::vba::decimal::parse("1e-28").unwrap()), Ty::Variant);
        assert!(it.encode_var(&s.borrow(), false, false, &mut Vec::new(), 0).is_err());
    }
}

#[cfg(test)]
mod single_codec_tests {
    use super::*;
    use crate::{fakehost::Book, tests::FakeHost};
    #[test]
    fn single_v27_binary_payloads_are_four_bytes_with_variant_tag_four() {
        let p = Program::new(&[("M".into(), "Sub Main()\nEnd Sub".into())]);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        for n in [0.0, -0.0, 0.1, f32::MAX, -f32::MAX, f32::from_bits(1)] {
            for ty in [Ty::Single, Ty::Variant] {
                let s = slot(Value::Single(n), ty);
                let mut out = Vec::new();
                it.encode_var(&s.borrow(), false, false, &mut out, 0).unwrap();
                let mut expected = if ty == Ty::Variant { vec![4, 0] } else { vec![] };
                expected.extend(n.to_le_bytes());
                assert_eq!(out, expected);
                let Value::Single(value) = it.decode_var(&s.borrow(), false, false, &out, &mut 0, 0).unwrap() else { panic!("Single required") };
                assert_eq!(value.to_bits(), n.to_bits());
                for length in 0..out.len() {
                    assert!(it.decode_var(&s.borrow(), false, false, &out[..length], &mut 0, 0).is_err());
                }
            }
        }
        for bits in [0x7f800000u32, 0xff800000, 0x7fc00000] {
            let s = slot(Value::Single(0.0), Ty::Single);
            assert!(it.decode_var(&s.borrow(), false, false, &bits.to_le_bytes(), &mut 0, 0).is_err());
        }
    }
}
