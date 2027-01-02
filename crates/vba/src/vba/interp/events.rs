//! Synchronous project events. Ordered connections live in typed WithEvents slots.
use super::{Arg, ArgVal, Interp, Obj, Slot, Ty, Value, VbaError, X, coerce, compile_err, slot};
impl Interp<'_> {
    pub(super) fn bind_event(&mut self, s: &Slot, value: &Value) -> X<()> {
        let old = s.borrow();
        if old.event_order.is_none() {
            return Ok(());
        }
        if let Value::Object(Obj::Class(c)) = value {
            if c.interface.is_some() {
                return Err(self.fail(VbaError::new(13)));
            }
            if matches!(&old.value,Value::Object(Obj::Class(p)) if p.id==c.id) {
                return Ok(());
            }
        } else if !matches!(value, Value::Nothing) {
            return Err(self.fail(VbaError::new(13)));
        }
        drop(old);
        let order = if matches!(value, Value::Nothing) {
            0
        } else {
            let n = self.next_event;
            self.next_event = n.checked_add(1).ok_or_else(|| self.fail(VbaError::new(7)))?;
            n
        };
        s.borrow_mut().event_order = Some(order);
        Ok(())
    }
    pub(super) fn raise_event(&mut self, name: &str, args: &[Arg]) -> X<()> {
        let f = self.frames.last().ok_or_else(|| self.fail(compile_err("RaiseEvent requires a class receiver")))?;
        let (module, source) = (f.module, f.instance.ok_or_else(|| self.fail(compile_err("RaiseEvent currently requires a project class instance")))?);
        let params = self
            .prog
            .modules
            .get(module)
            .and_then(|m| m.events.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)))
            .map(|(_, p)| p)
            .ok_or_else(|| self.fail(compile_err("Event is not declared in this class")))?;
        if params.len() != args.len() {
            return Err(self.fail(VbaError::new(450)));
        }
        let (actual, _) = self.proc_args(args)?;
        let mut shared = Vec::new();
        for (p, a) in params.iter().zip(actual) {
            if p.array {
                return Err(self.fail(compile_err("Array event arguments require further support")));
            }
            let ty = self.declared_ty(module, p.ty.as_deref())?;
            let value = self.cast_class(p.ty.as_deref(), a.value())?;
            self.validate_record_type(module, p.ty.as_deref(), &value)?;
            let value = self.x(coerce(ty, value))?;
            shared.push(match a {
                ArgVal::Ref(s) if !p.by_val => {
                    if ty != Ty::Variant && s.borrow().ty != ty {
                        return Err(self.fail(VbaError::new(13)));
                    }
                    ArgVal::Ref(s)
                }
                _ if p.by_val => ArgVal::Val(value),
                _ => {
                    let s = slot(value, ty);
                    s.borrow_mut().declared = p.ty.clone();
                    ArgVal::Ref(s)
                }
            });
        }
        let mut sinks = Vec::new();
        for (mi, m) in self.prog.modules.iter().enumerate() {
            let owners = if self.classes.contains(&mi) {
                self.instances.iter().filter(|(_, i)| i.module == mi).map(|(id, i)| (Some(*id), &i.vars)).collect::<Vec<_>>()
            } else {
                self.globals.get(mi).map(|g| vec![(None, g)]).unwrap_or_default()
            };
            for (owner, vars) in owners {
                for (d, _) in m.vars.iter().filter(|(d, _)| d.with_events) {
                    if let Some(s) = vars.get(&d.name.to_ascii_lowercase()) {
                        let v = s.borrow();
                        if let Some(order) = v.event_order.filter(|n| *n > 0)
                            && matches!(&v.value,Value::Object(Obj::Class(c)) if c.id==source)
                        {
                            let handler = format!("{}_{}", d.name, name);
                            if let Some(pi) = m.procs.iter().position(|p| p.name.eq_ignore_ascii_case(&handler)) {
                                sinks.push((order, mi, pi, owner, s.clone()));
                            }
                        }
                    }
                }
            }
        }
        sinks.sort_by_key(|s| s.0);
        for (order, mi, pi, owner, s) in sinks {
            // Earlier callbacks may detach/reconnect a sink; new connections wait for the next firing.
            if s.borrow().event_order != Some(order) {
                continue;
            }
            self.call_proc_in(mi, pi, shared.clone(), Vec::new(), owner)?;
        }
        Ok(())
    }
}
