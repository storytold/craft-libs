//! Addressable LSet/RSet targets share the normal typed store and scoped array leases.
use super::{ArrayLease, ElementRef, Expr, Interp, Obj, R, Slot, Ty, Value, VbaError, X, compile_err, slot};
impl Interp<'_> {
    pub(super) fn align_set(&mut self, right: bool, target: &Expr, source: &Expr) -> X<()> {
        // A bound class field keeps its owning instance alive while RHS procedures execute.
        let depth = self.eval_depth;
        self.eval_depth = depth.saturating_add(1);
        let result = self.align_set_inner(right, target, source);
        self.eval_depth = depth;
        result
    }
    fn align_set_inner(&mut self, right: bool, target: &Expr, source: &Expr) -> X<()> {
        if let Expr::Name(n) = target {
            self.var(n)?;
        }
        let (slot, _leases) = self.alignment_reference(target)?.ok_or_else(|| self.fail(compile_err("LSet/RSet requires a stored variable")))?;
        let (ty, array) = {
            let v = slot.borrow();
            (v.ty, v.array)
        };
        if array || !matches!(ty, Ty::String | Ty::Variant | Ty::Record) || right && ty == Ty::Record {
            return Err(self.fail(compile_err("LSet requires String, Variant or UDT; RSet requires String or Variant")));
        }
        let original = self.read_slot(&slot)?;
        if let Value::Record(record) = original {
            if right {
                return Err(self.fail(VbaError::new(13)));
            }
            let value = self.eval(source)?;
            let Value::Record(other) = value else { return Err(self.fail(VbaError::new(13))) };
            return self.lset_record(&record, &other);
        }
        let Value::Str(original) = original else { return Err(self.fail(VbaError::new(13))) };
        let length = original.encode_utf16().count();
        let value = self.eval_value(source)?;
        let replacement = self.x(super::super::strings::string(&value))?;
        let text = self.x(super::super::strings::align(&replacement, length, right))?;
        self.store(&slot, Value::str(text), false)
    }
    pub(super) fn alignment_reference(&mut self, expr: &Expr) -> X<Option<(Slot, Vec<ArrayLease>)>> {
        match expr {
            Expr::Name(_) => self.array_reference(expr),
            Expr::Call(base, args) => {
                let Some((base, mut leases)) = self.alignment_reference(base)? else { return Ok(None) };
                let Value::Array(array) = self.read_slot(&base)? else { return Ok(None) };
                if args.is_empty() {
                    return Ok(Some((base, leases)));
                }
                let (values, named) = self.eval_args(args)?;
                if !named.is_empty() {
                    return Err(self.fail(VbaError::new(450)));
                }
                let indices = self.x(values.iter().map(Value::to_i64).collect::<R<Vec<_>>>())?;
                let at = self.x(array.borrow().index(&indices))?;
                let value = array.borrow().data.get(at).cloned().ok_or_else(|| self.fail(VbaError::new(9)))?;
                let metadata = base.borrow();
                let element = slot(value, metadata.ty);
                {
                    let mut v = element.borrow_mut();
                    v.declared = metadata.declared.clone();
                    v.fixed_len = metadata.fixed_len;
                    v.element = Some(ElementRef { array: array.clone(), at });
                }
                leases.push(ArrayLease::new(&array));
                Ok(Some((element, leases)))
            }
            Expr::Member(object, name) => {
                if let Expr::Name(module) = &**object
                    && self.lookup(module).is_none()
                    && self.module_index(module).is_some()
                {
                    return self.array_reference(expr);
                }
                if self.reference_shape(object, 0)?.is_some_and(|(ty, array, _)| ty == Ty::Record && !array) {
                    return self.array_reference(expr);
                }
                let value = self.eval(object)?;
                self.alignment_member(&value, name).map(|slot| slot.map(|s| (s, Vec::new())))
            }
            Expr::WithMember(name) => {
                let value = self.with_object()?;
                self.alignment_member(&value, name).map(|slot| slot.map(|s| (s, Vec::new())))
            }
            _ => Ok(None),
        }
    }
    fn alignment_member(&self, value: &Value, name: &str) -> X<Option<Slot>> {
        Ok(match value {
            Value::Record(record) => record.fields.get(&name.to_ascii_lowercase()).cloned(),
            Value::Object(Obj::Class(class)) if class.interface.is_none() => {
                let instance = self.instances.get(&class.id).ok_or_else(|| self.fail(VbaError::new(91)))?;
                let module = self.prog.modules.get(instance.module).ok_or_else(|| self.fail(VbaError::new(438)))?;
                let internal = self.frames.last().is_some_and(|f| f.module == instance.module && f.instance.is_some());
                if module.vars.iter().any(|(d, public)| d.name.eq_ignore_ascii_case(name) && (*public || internal)) {
                    instance.vars.get(&name.to_ascii_lowercase()).cloned()
                } else {
                    None
                }
            }
            _ => None,
        })
    }
}
