//! Fixed-length strings use UTF-16 lengths and bounded allocations.
use super::{Array, Expr, Interp, Rc, RefCell, Slot, Value, VarDecl, VbaError, X, compile_err};
impl Interp<'_> {
    pub(super) fn fixed_length(&mut self, module: usize, expr: &Expr) -> X<usize> {
        let v = self.const_value(module, expr)?;
        let n = self.x(v.to_i64())?;
        usize::try_from(n).ok().filter(|n| (1..=65526).contains(n)).ok_or_else(|| self.fail(compile_err("Fixed String length must be 1..65526")))
    }
    pub(super) fn configure_fixed(&mut self, module: usize, d: &VarDecl, s: &Slot) -> X<()> {
        let Some(expr) = &d.fixed_len else { return Ok(()) };
        let n = self.fixed_length(module, expr)?;
        let v = self.fixed_value(Some(n), s.borrow().value.clone(), true)?;
        let mut s = s.borrow_mut();
        s.fixed_len = Some(n);
        s.value = v;
        Ok(())
    }
    pub(super) fn fixed_value(&mut self, length: Option<usize>, value: Value, initialize: bool) -> X<Value> {
        let Some(length) = length else { return Ok(value) };
        match value {
            Value::Array(a) => {
                let a = a.borrow();
                if a.data.iter().any(|v| !matches!(v, Value::Str(_))) {
                    return Err(self.fail(VbaError::new(13)));
                }
                self.record_charge_bytes(a.data.len().checked_mul(length).ok_or_else(|| self.fail(VbaError::new(7)))?)?;
                let data = a.data.iter().cloned().map(|v| self.fixed_value(Some(length), v, initialize)).collect::<X<Vec<_>>>()?;
                Ok(Value::Array(Rc::new(RefCell::new(Array { bounds: a.bounds.clone(), data, element: a.element.clone(), ..Array::default() }))))
            }
            Value::Str(s) => {
                self.record_charge_bytes(length.saturating_mul(3))?;
                let mut result = String::new();
                let mut units = 0;
                if !initialize {
                    for c in s.chars() {
                        if units == length {
                            break;
                        }
                        units += c.len_utf16();
                        if units > length {
                            return Err(self.fail(VbaError::with(13, "Fixed String truncation splits a UTF-16 surrogate pair")));
                        }
                        result.push(c);
                    }
                }
                result.extend(std::iter::repeat_n(if initialize { '\0' } else { ' ' }, length - units));
                Ok(Value::str(result))
            }
            _ => Err(self.fail(VbaError::new(13))),
        }
    }
}
