//! Project interfaces retain arena identity and dispatch through implemented members.
use super::{ArgVal, Interp, Obj, Param, Proc, ProcKind, Value, VbaError, X, compile_err};
impl Interp<'_> {
    pub(super) fn class_supports(&self, concrete: &str, interface: &str) -> bool {
        concrete.eq_ignore_ascii_case(interface)
            || self
                .module_index(concrete)
                .and_then(|mi| self.prog.modules.get(mi))
                .is_some_and(|m| m.implements.iter().any(|i| i.eq_ignore_ascii_case(interface)))
    }
    pub(super) fn cast_class(&self, declared: Option<&str>, value: Value) -> X<Value> {
        let Some(name) = declared.filter(|n| self.module_index(n).is_some_and(|mi| self.classes.contains(&mi))) else { return Ok(value) };
        match value {
            Value::Nothing => Ok(Value::Nothing),
            Value::Object(Obj::Class(mut c)) if self.class_supports(&c.name, name) => {
                c.interface = if c.name.eq_ignore_ascii_case(name) { None } else { Some(name.into()) };
                Ok(Value::Object(Obj::Class(c)))
            }
            _ => Err(self.fail(VbaError::new(13))),
        }
    }
    pub(super) fn validate_contracts(&self) -> X<()> {
        for (mi, m) in self.prog.modules.iter().enumerate() {
            let object_module =
                self.classes.contains(&mi) || self.documents.contains_key(&mi) || self.forms.iter().any(|(n, _)| n.eq_ignore_ascii_case(&m.name));
            if (!m.implements.is_empty() || !m.events.is_empty() || m.vars.iter().any(|(d, _)| d.with_events)) && !object_module {
                return Err(self.fail(compile_err(format!("{}: Implements, Event and WithEvents require an object module", m.name))));
            }
            for interface in &m.implements {
                if !self.classes.contains(&mi) {
                    return Err(self.fail(compile_err("Project interfaces currently require class modules")));
                }
                let contract = self
                    .module_index(interface)
                    .filter(|i| *i != mi && self.classes.contains(i))
                    .and_then(|i| self.prog.modules.get(i))
                    .ok_or_else(|| self.fail(compile_err("Interface is not a project class")))?;
                if !contract.implements.is_empty() || contract.vars.iter().any(|(_, p)| *p) || !contract.events.is_empty() {
                    return Err(self.fail(compile_err(
                        "Interface must expose procedures/properties; inherited interfaces, public fields and events require further support",
                    )));
                }
                for required in contract.procs.iter().filter(|p| p.public) {
                    let name = format!("{}_{}", contract.name, required.name);
                    let found = m
                        .procs
                        .iter()
                        .find(|p| p.kind == required.kind && p.name.eq_ignore_ascii_case(&name))
                        .ok_or_else(|| self.fail(compile_err(format!("{} does not implement {}.{}", m.name, contract.name, required.name))))?;
                    if !parameters(&required.params, &found.params) || !type_equal(required.ret_ty.as_deref(), found.ret_ty.as_deref()) {
                        return Err(self.fail(compile_err(format!("Interface signature mismatch: {}.{}", m.name, name))));
                    }
                }
            }
            for (d, _) in m.vars.iter().filter(|(d, _)| d.with_events) {
                let source =
                    d.ty.as_deref()
                        .and_then(|n| self.module_index(n))
                        .filter(|i| self.classes.contains(i))
                        .and_then(|i| self.prog.modules.get(i))
                        .ok_or_else(|| self.fail(compile_err("WithEvents requires a project event-source class; host/COM event sources are not supported")))?;
                if source.events.is_empty() {
                    return Err(self.fail(compile_err("WithEvents source has no declared events")));
                }
                for (name, params) in &source.events {
                    let handler = format!("{}_{}", d.name, name);
                    if let Some(p) = m.procs.iter().find(|p| p.name.eq_ignore_ascii_case(&handler))
                        && (p.kind != ProcKind::Sub || !parameters(params, &p.params))
                    {
                        return Err(self.fail(compile_err(format!("Event handler signature mismatch: {}.{}", m.name, handler))));
                    }
                }
            }
        }
        Ok(())
    }
    pub(super) fn interface_proc(&self, id: u64, interface: &str, name: &str, kind: Option<ProcKind>) -> X<(usize, usize)> {
        let mi = self.instances.get(&id).map(|i| i.module).ok_or_else(|| self.fail(VbaError::new(91)))?;
        let contract = self.module_index(interface).and_then(|i| self.prog.modules.get(i)).ok_or_else(|| self.fail(VbaError::new(438)))?;
        let accepts = |p: &Proc| kind.map_or(matches!(p.kind, ProcKind::Sub | ProcKind::Function | ProcKind::PropertyGet), |k| p.kind == k);
        if !contract.procs.iter().any(|p| p.public && p.name.eq_ignore_ascii_case(name) && accepts(p)) {
            return Err(self.fail(VbaError::new(438)));
        }
        let target = format!("{}_{}", contract.name, name);
        let pi = self
            .prog
            .modules
            .get(mi)
            .and_then(|m| m.procs.iter().position(|p| p.name.eq_ignore_ascii_case(&target) && accepts(p)))
            .ok_or_else(|| self.fail(VbaError::new(438)))?;
        Ok((mi, pi))
    }
    pub(super) fn interface_member(&mut self, id: u64, interface: &str, name: &str, pos: Vec<ArgVal>, named: Vec<(String, ArgVal)>) -> X<Value> {
        let (mi, pi) = self.interface_proc(id, interface, name, None)?;
        self.call_proc_in(mi, pi, pos, named, Some(id))
    }
    pub(super) fn interface_assign(&mut self, id: u64, interface: &str, name: &str, args: Vec<Value>, value: Value, set: bool) -> X<()> {
        let kind = if set { ProcKind::PropertySet } else { ProcKind::PropertyLet };
        let (mi, pi) = self.interface_proc(id, interface, name, Some(kind))?;
        let mut pos = args.into_iter().map(ArgVal::Val).collect::<Vec<_>>();
        pos.push(ArgVal::Val(value));
        self.call_proc_in(mi, pi, pos, Vec::new(), Some(id)).map(|_| ())
    }
}
fn type_equal(a: Option<&str>, b: Option<&str>) -> bool {
    a.unwrap_or("Variant").eq_ignore_ascii_case(b.unwrap_or("Variant"))
}
pub(super) fn parameters(a: &[Param], b: &[Param]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            a.by_val == b.by_val
                && a.array == b.array
                && a.optional == b.optional
                && a.param_array == b.param_array
                && a.default == b.default
                && type_equal(a.ty.as_deref(), b.ty.as_deref())
        })
}
