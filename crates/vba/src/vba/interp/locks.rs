//! Scoped storage leases survive forwarding and are released on every stack exit.
use super::{Array, Expr, Interp, R, Rc, RefCell, Slot, Ty, Value, VbaError, X, slot};
use std::cell::Cell;
#[derive(Clone, Debug)]
pub(super) struct ArrayLease {
    _lease: Rc<Lease>,
}
#[derive(Debug)]
struct Lease(Rc<Cell<usize>>);
impl Drop for Lease {
    fn drop(&mut self) {
        self.0.set(self.0.get().saturating_sub(1));
    }
}
impl ArrayLease {
    pub(super) fn new(a: &Rc<RefCell<Array>>) -> Self {
        let n = a.borrow().locks.clone();
        n.set(n.get().saturating_add(1));
        Self { _lease: Rc::new(Lease(n)) }
    }
}
#[derive(Clone, Debug, PartialEq)]
pub(super) struct ElementRef {
    pub array: Rc<RefCell<Array>>,
    pub at: usize,
}
pub(super) fn slot_value(s: &Slot) -> Value {
    let v = s.borrow();
    v.element.as_ref().and_then(|e| e.array.borrow().data.get(e.at).cloned()).unwrap_or_else(|| v.value.clone())
}
pub(super) fn state_type_name(t: Ty) -> &'static str {
    match t {
        Ty::Variant => "Variant",
        Ty::Byte => "Byte",
        Ty::Integer => "Integer",
        Ty::Long => "Long",
        Ty::LongLong => "LongLong",
        Ty::Single => "Single",
        Ty::Double => "Double",
        Ty::Currency => "Currency",
        Ty::Date => "Date",
        Ty::Boolean => "Boolean",
        Ty::String => "String",
        Ty::Object => "Object",
        Ty::Record => "Record",
    }
}
impl Interp<'_> {
    pub(super) fn ensure_array_unlocked(&self, s: &Slot) -> X<()> {
        if let Value::Array(a) = slot_value(s)
            && a.borrow().locks.get() > 0
        {
            return Err(self.fail(VbaError::new(10)));
        }
        Ok(())
    }
    pub(super) fn write_slot(&self, s: &Slot, value: Value) -> X<()> {
        if let Some(e) = s.borrow().element.clone() {
            let r = e.array.borrow_mut().data.get_mut(e.at).map(|v| *v = value.clone()).ok_or_else(|| VbaError::new(9));
            self.x(r)?;
        }
        s.borrow_mut().value = value;
        Ok(())
    }
    // Inspect declaration metadata without evaluating index expressions or property getters.
    pub(super) fn reference_shape(&self, e: &Expr, depth: usize) -> X<Option<(Ty, bool, Option<String>)>> {
        if depth > 64 {
            return Err(self.fail(VbaError::new(7)));
        }
        match e {
            Expr::Name(n) => {
                let Some(s) = self.lookup(n) else { return Ok(None) };
                let v = s.borrow();
                if let Value::Record(r) = &v.value {
                    return Ok(Some((
                        Ty::Record,
                        false,
                        Some(format!("{}.{}", self.prog.modules.get(r.module).map(|m| m.name.as_str()).unwrap_or_default(), r.name)),
                    )));
                }
                if let Value::Array(a) = &v.value
                    && v.ty == Ty::Variant
                    && !v.array
                {
                    let a = a.borrow();
                    let name = a.element.clone();
                    let module = self.frames.last().map(|f| f.module).unwrap_or(0);
                    let ty = self.declared_ty(module, name.as_deref())?;
                    return Ok(Some((ty, true, name)));
                }
                Ok(Some((v.ty, v.array, v.declared.clone())))
            }
            Expr::Call(callee, args) => {
                Ok(self.reference_shape(callee, depth + 1)?.filter(|(_, array, _)| *array).map(|(ty, array, name)| (ty, array && args.is_empty(), name)))
            }
            Expr::Member(obj, field) => {
                let Some((Ty::Record, false, Some(name))) = self.reference_shape(obj, depth + 1)? else { return Ok(None) };
                let module = self.frames.last().map(|f| f.module).unwrap_or(0);
                let Some((mi, decl)) = self.record_def(module, &name)? else { return Ok(None) };
                let Some(f) = decl.fields.iter().find(|f| f.name.eq_ignore_ascii_case(field)) else { return Ok(None) };
                Ok(Some((self.declared_ty(mi, f.ty.as_deref())?, f.dims.is_some(), self.canonical_type(mi, f.ty.as_deref())?)))
            }
            _ => Ok(None),
        }
    }
    pub(super) fn array_reference(&mut self, e: &Expr) -> X<Option<(Slot, Vec<ArrayLease>)>> {
        match e {
            Expr::Name(n) => Ok(self.lookup(n).map(|s| (s, Vec::new()))),
            Expr::Call(callee, args) => {
                let Some((base, mut leases)) = self.array_reference(callee)? else { return Ok(None) };
                let Value::Array(a) = self.read_slot(&base)? else { return Ok(None) };
                if args.is_empty() {
                    return Ok(Some((base, leases)));
                }
                let (vals, named) = self.eval_args(args)?;
                if !named.is_empty() {
                    return Err(self.fail(VbaError::new(450)));
                }
                let idx = self.x(vals.iter().map(Value::to_i64).collect::<R<Vec<_>>>())?;
                let at = self.x(a.borrow().index(&idx))?;
                let value = a.borrow().data.get(at).cloned().ok_or_else(|| self.fail(VbaError::new(9)))?;
                let b = base.borrow();
                let s = slot(value, b.ty);
                {
                    let mut v = s.borrow_mut();
                    v.declared = b.declared.clone();
                    v.fixed_len = b.fixed_len;
                    v.element = Some(ElementRef { array: a.clone(), at });
                }
                leases.push(ArrayLease::new(&a));
                Ok(Some((s, leases)))
            }
            Expr::Member(obj, name) => {
                if let Expr::Name(module) = &**obj
                    && self.lookup(module).is_none()
                    && let Some(mi) = self.module_index(module)
                {
                    if self.classes.contains(&mi) {
                        return Ok(None);
                    }
                    return Ok(self.globals.get(mi).and_then(|g| g.get(&name.to_ascii_lowercase())).cloned().map(|s| (s, Vec::new())));
                }
                if self.reference_shape(obj, 0)?.is_none_or(|(ty, array, _)| ty != Ty::Record || array) {
                    return Ok(None);
                }
                let Some((base, leases)) = self.array_reference(obj)? else { return Ok(None) };
                let Value::Record(r) = self.read_slot(&base)? else { return Ok(None) };
                Ok(r.fields.get(&name.to_ascii_lowercase()).cloned().map(|s| (s, leases)))
            }
            _ => Ok(None),
        }
    }
}
