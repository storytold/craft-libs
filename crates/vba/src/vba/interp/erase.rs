//! Erase prepares bounded defaults before changing storage. Existing record field slots
//! remain addressable when a callee holds a ByRef argument into a fixed array.
use super::{Array, Interp, Rc, RefCell, Slot, Ty, Value, VbaError, X};

enum Reset {
    Slot(Slot, Value),
    Element(Rc<RefCell<Array>>, usize, Value),
}
impl Interp<'_> {
    pub(super) fn erase_array(&mut self, s: &Slot) -> X<()> {
        let var = s.borrow().clone();
        if !var.array || var.dynamic_array {
            self.ensure_array_unlocked(s)?;
        }
        if !var.array {
            if var.ty == Ty::Variant && matches!(var.value, Value::Array(_)) {
                s.borrow_mut().value = Value::Empty;
                return Ok(());
            }
            return Err(self.fail(VbaError::new(13)));
        }
        if var.dynamic_array {
            s.borrow_mut().value = Value::Empty;
            return Ok(());
        }
        let Value::Array(old) = &var.value else {
            return Err(self.fail(VbaError::new(13)));
        };
        let bounds = old.borrow().bounds.clone();
        let fresh = if var.ty == Ty::Record {
            self.record_array(self.frame()?.module, var.declared.as_deref().ok_or_else(|| self.fail(VbaError::new(13)))?, bounds, 0)?
        } else {
            let value = self.new_array(bounds, var.ty)?;
            self.fixed_value(var.fixed_len, value, true)?
        };
        let mut plan = Vec::new();
        self.erase_plan(&var.value, &fresh, &mut plan, 0)?;
        for change in plan {
            match change {
                Reset::Slot(s, value) => s.borrow_mut().value = value,
                Reset::Element(a, at, value) => {
                    let result = a.borrow_mut().data.get_mut(at).map(|v| *v = value).ok_or_else(|| VbaError::new(9));
                    self.x(result)?;
                }
            }
        }
        Ok(())
    }
    fn erase_plan(&self, old: &Value, fresh: &Value, plan: &mut Vec<Reset>, depth: usize) -> X<()> {
        if depth > 64 || plan.len() > 100_000 {
            return Err(self.fail(VbaError::new(7)));
        }
        match (old, fresh) {
            (Value::Record(old), Value::Record(new)) if old.module == new.module && old.name.eq_ignore_ascii_case(&new.name) => {
                if old.fields.len() != new.fields.len() {
                    return Err(self.fail(VbaError::new(13)));
                }
                for (name, new) in &new.fields {
                    let target = old.fields.get(name).ok_or_else(|| self.fail(VbaError::new(13)))?;
                    let before = target.borrow().value.clone();
                    let after = new.borrow().value.clone();
                    if matches!((&before, &after), (Value::Record(_), Value::Record(_)) | (Value::Array(_), Value::Array(_))) {
                        self.erase_plan(&before, &after, plan, depth + 1)?;
                    } else {
                        plan.push(Reset::Slot(target.clone(), after));
                    }
                }
            }
            (Value::Array(old), Value::Array(new)) => {
                let before = old.borrow();
                let after = new.borrow();
                if before.bounds != after.bounds || before.data.len() != after.data.len() {
                    return Err(self.fail(VbaError::new(13)));
                }
                for (at, (before, after)) in before.data.iter().zip(&after.data).enumerate() {
                    if matches!((before, after), (Value::Record(_), Value::Record(_)) | (Value::Array(_), Value::Array(_))) {
                        self.erase_plan(before, after, plan, depth + 1)?;
                    } else {
                        plan.push(Reset::Element(old.clone(), at, after.clone()));
                    }
                }
            }
            _ => return Err(self.fail(VbaError::new(13))),
        }
        if plan.len() > 100_000 {
            return Err(self.fail(VbaError::new(7)));
        }
        Ok(())
    }
}
