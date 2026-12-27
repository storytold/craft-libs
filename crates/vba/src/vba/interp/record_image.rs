//! LSet's implementation-defined UDT image: packed little endian, UTF-16 fixed strings.
//! It is deliberately independent of Get/Put disk encoding and the Windows native ABI.
use super::{Currency, Fail, Interp, Rc, RefCell, Slot, Ty, Value, Var, VbaError, X};
use crate::vba::value::Record;
const MAX: usize = 1 << 20;
impl Interp<'_> {
    fn image_error(&self) -> Fail {
        self.fail(VbaError::with(5, "LSet record images require fixed-size, reference-free fields"))
    }
    fn image_append(&self, bytes: &mut Vec<u8>, value: &[u8]) -> X<()> {
        if bytes.len().checked_add(value.len()).is_none_or(|n| n > MAX) {
            return Err(self.fail(VbaError::new(7)));
        }
        bytes.extend_from_slice(value);
        Ok(())
    }
    fn image_record(&self, record: &Record, bytes: &mut Vec<u8>, depth: usize) -> X<()> {
        if depth > 32 {
            return Err(self.fail(VbaError::new(7)));
        }
        let (_, decl) = self.record_def(record.module, &record.name)?.ok_or_else(|| self.image_error())?;
        for field in &decl.fields {
            let slot = record.fields.get(&field.name.to_ascii_lowercase()).ok_or_else(|| self.image_error())?;
            self.image_var(&slot.borrow(), bytes, depth + 1)?;
        }
        Ok(())
    }
    fn image_var(&self, var: &Var, bytes: &mut Vec<u8>, depth: usize) -> X<()> {
        if depth > 32 {
            return Err(self.fail(VbaError::new(7)));
        }
        if var.dynamic_array {
            return Err(self.image_error());
        }
        if var.array {
            let Value::Array(array) = &var.value else { return Err(self.image_error()) };
            let array = array.borrow();
            for value in &array.data {
                let mut item = var.clone();
                item.array = false;
                item.value = value.clone();
                self.image_var(&item, bytes, depth + 1)?;
            }
            return Ok(());
        }
        match (var.ty, &var.value) {
            (Ty::Record, Value::Record(record)) => self.image_record(record, bytes, depth + 1),
            (Ty::Byte, Value::Byte(n)) => self.image_append(bytes, &[*n]),
            (Ty::Integer, Value::Int(n)) => self.image_append(bytes, &n.to_le_bytes()),
            (Ty::Long, Value::Long(n)) => self.image_append(bytes, &n.to_le_bytes()),
            (Ty::LongLong, Value::LongLong(n)) => self.image_append(bytes, &n.to_le_bytes()),
            (Ty::Single, Value::Single(n)) => self.image_append(bytes, &n.to_le_bytes()),
            (Ty::Double, Value::Double(n)) | (Ty::Date, Value::Date(n)) => self.image_append(bytes, &n.to_le_bytes()),
            (Ty::Currency, Value::Currency(n)) => self.image_append(bytes, &n.units().to_le_bytes()),
            (Ty::Boolean, Value::Bool(n)) => self.image_append(bytes, &if *n { -1i16 } else { 0i16 }.to_le_bytes()),
            (Ty::String, Value::Str(text)) if var.fixed_len.is_some_and(|n| text.encode_utf16().count() == n) => {
                for unit in text.encode_utf16() {
                    self.image_append(bytes, &unit.to_le_bytes())?;
                }
                Ok(())
            }
            _ => Err(self.image_error()),
        }
    }
    fn image_take<const N: usize>(&self, bytes: &[u8], at: &mut usize) -> X<[u8; N]> {
        let end = at.checked_add(N).ok_or_else(|| self.fail(VbaError::new(7)))?;
        let value = bytes.get(*at..end).and_then(|b| b.try_into().ok()).ok_or_else(|| self.image_error())?;
        *at = end;
        Ok(value)
    }
    fn image_value(&mut self, var: &Var, bytes: &[u8], at: &mut usize, depth: usize) -> X<Value> {
        if depth > 32 {
            return Err(self.fail(VbaError::new(7)));
        }
        if var.array {
            let Value::Array(array) = &var.value else { return Err(self.image_error()) };
            let mut array = array.borrow().clone();
            self.record_charge(array.data.len())?;
            for value in &mut array.data {
                let mut item = var.clone();
                item.array = false;
                item.value = value.clone();
                *value = self.image_value(&item, bytes, at, depth + 1)?;
            }
            return Ok(Value::Array(Rc::new(RefCell::new(array))));
        }
        Ok(match var.ty {
            Ty::Byte => Value::Byte(self.image_take::<1>(bytes, at)?[0]),
            Ty::Integer => Value::Int(i16::from_le_bytes(self.image_take(bytes, at)?)),
            Ty::Long => Value::Long(i32::from_le_bytes(self.image_take(bytes, at)?)),
            Ty::LongLong => Value::LongLong(i64::from_le_bytes(self.image_take(bytes, at)?)),
            Ty::Currency => Value::Currency(Currency::from_units(i64::from_le_bytes(self.image_take(bytes, at)?))),
            Ty::Boolean => Value::Bool(i16::from_le_bytes(self.image_take(bytes, at)?) != 0),
            Ty::Single => Value::Single(self.x(crate::vba::single::finite(f32::from_le_bytes(self.image_take(bytes, at)?)))?),
            Ty::Double | Ty::Date => {
                let n = f64::from_le_bytes(self.image_take(bytes, at)?);
                if !n.is_finite() || var.ty == Ty::Date && !(-657435.0..2958466.0).contains(&n) {
                    return Err(self.fail(VbaError::new(6)));
                }
                if var.ty == Ty::Date { Value::Date(n) } else { Value::Double(n) }
            }
            Ty::String => {
                let count = var.fixed_len.ok_or_else(|| self.image_error())?;
                self.record_charge_bytes(count.saturating_mul(3))?;
                let mut units = Vec::with_capacity(count);
                for _ in 0..count {
                    units.push(u16::from_le_bytes(self.image_take(bytes, at)?));
                }
                Value::str(String::from_utf16(&units).map_err(|_| self.fail(VbaError::new(13)))?)
            }
            Ty::Record => {
                let value = self.copy_record_value(&var.value, 0)?;
                let Value::Record(record) = &value else { return Err(self.image_error()) };
                let mut plan = Vec::new();
                self.image_plan(record, bytes, at, &mut plan, depth + 1)?;
                for (slot, value) in plan {
                    self.write_slot(&slot, value)?;
                }
                value
            }
            _ => return Err(self.image_error()),
        })
    }
    fn image_plan(&mut self, record: &Record, bytes: &[u8], at: &mut usize, plan: &mut Vec<(Slot, Value)>, depth: usize) -> X<()> {
        if depth > 32 {
            return Err(self.fail(VbaError::new(7)));
        }
        let (_, decl) = self.record_def(record.module, &record.name)?.ok_or_else(|| self.image_error())?;
        for field in &decl.fields {
            let slot = record.fields.get(&field.name.to_ascii_lowercase()).ok_or_else(|| self.image_error())?.clone();
            let template = slot.borrow().clone();
            self.ensure_array_unlocked(&slot)?;
            if !template.array
                && let Value::Record(inner) = &template.value
            {
                self.image_plan(inner, bytes, at, plan, depth + 1)?;
            } else {
                let value = self.image_value(&template, bytes, at, depth + 1)?;
                self.record_charge(1)?;
                plan.push((slot, value));
            }
        }
        Ok(())
    }
    pub(super) fn lset_record(&mut self, target: &Record, source: &Record) -> X<()> {
        let (mut destination, mut replacement) = (Vec::new(), Vec::new());
        self.image_record(target, &mut destination, 0)?;
        self.image_record(source, &mut replacement, 0)?;
        self.record_charge_bytes(destination.len().saturating_add(replacement.len()))?;
        let n = destination.len().min(replacement.len());
        if let (Some(dst), Some(src)) = (destination.get_mut(..n), replacement.get(..n)) {
            dst.copy_from_slice(src);
        }
        let mut plan = Vec::new();
        let mut at = 0;
        self.image_plan(target, &destination, &mut at, &mut plan, 0)?;
        // All conversion, allocation and lock checks precede writes to live target fields.
        for (slot, value) in plan {
            self.write_slot(&slot, value)?;
        }
        Ok(())
    }
}
