//! Deep value copying and public object module UDT boxing with retained type identity.
use super::{Arg, Interp, Obj, Ty, Value, VbaError, X, builtins};
impl Interp<'_> {
    pub(super) fn public_record(&self, mi: usize, name: &str) -> bool {
        self.classes.contains(&mi)
            && self.prog.modules.get(mi).is_some_and(|m| m.exposed && m.records.iter().any(|r| r.public && r.name.eq_ignore_ascii_case(name)))
    }
    pub(super) fn variant_copy(&mut self, v: &Value, boxing: bool) -> X<Value> {
        self.variant_allowed(v, boxing, 0)?;
        self.copy_record_value(v, 0)
    }
    fn variant_allowed(&self, v: &Value, boxing: bool, depth: usize) -> X<()> {
        if depth > 32 {
            return Err(self.fail(VbaError::new(7)));
        }
        match v {
            Value::Record(r) if boxing && !self.public_record(r.module, &r.name) => {
                Err(self.fail(VbaError::with(13, "Only public UDTs in exposed object modules can be boxed in Variant")))
            }
            Value::Array(a) => {
                let a = a.borrow();
                if boxing
                    && let Some(n) = &a.element
                    && let Some((mi, r)) = self.record_def(self.frames.last().map(|f| f.module).unwrap_or(0), n)?
                    && !self.public_record(mi, &r.name)
                {
                    return Err(self.fail(VbaError::new(13)));
                }
                for v in &a.data {
                    self.variant_allowed(v, boxing, depth + 1)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
    pub(super) fn variant_intrinsic(&mut self, name: &str, args: &[Arg]) -> X<Option<Value>> {
        let name = name.to_ascii_lowercase();
        if !matches!(name.as_str(), "vartype" | "typename" | "len") || args.len() != 1 {
            return Ok(None);
        }
        let Some(e) = args.first().filter(|a| a.name.is_none()).and_then(|a| a.value.as_ref()) else { return Ok(None) };
        // Only addressable variable/record/array paths are inspected here.
        let Some((s, _leases)) = self.array_reference(e)? else { return Ok(None) };
        let value = self.read_slot(&s)?;
        match value {
            Value::Array(a) if name == "vartype" || name == "typename" => {
                let a = a.borrow();
                let n = a.element.as_deref().unwrap_or("Variant");
                let n = if n.eq_ignore_ascii_case("LongPtr") { if usize::BITS == 64 { "LongLong" } else { "Long" } } else { n };
                let mi = self.frames.last().map(|f| f.module).unwrap_or(0);
                let code = if self.record_def(mi, n)?.is_some() {
                    36
                } else {
                    match n.to_ascii_lowercase().as_str() {
                        "byte" => 17,
                        "integer" => 2,
                        "long" => 3,
                        "longptr" if usize::BITS == 32 => 3,
                        "longptr" | "longlong" => 20,
                        "single" => 4,
                        "double" => 5,
                        "currency" => 6,
                        "decimal" => 14,
                        "string" => 8,
                        "boolean" => 11,
                        "date" => 7,
                        "variant" => 12,
                        _ => 9,
                    }
                };
                Ok(Some(if name == "vartype" { Value::Int(8192 + code) } else { Value::str(format!("{}()", n.rsplit('.').next().unwrap_or(n))) }))
            }
            Value::Record(_) if name == "vartype" => {
                if s.borrow().ty != Ty::Variant {
                    return Err(self.fail(VbaError::new(13)));
                }
                Ok(Some(Value::Int(36)))
            }
            Value::Record(_) if name == "len" => Ok(Some(Value::Long(i32::try_from(self.disk_size(&s)?).map_err(|_| self.fail(VbaError::new(6)))?))),
            other => {
                let other = if name == "typename" && matches!(other, Value::Object(Obj::Class(_) | Obj::Ado(_) | Obj::Com(_))) {
                    other
                } else {
                    self.deref_arg(other)?
                };
                let base = self.module().map(|m| m.option_base).unwrap_or(0);
                let text = self.compare_text();
                builtins::call(&name, &[other], base, text, &mut self.rnd).map(|r| self.x(r)).transpose()
            }
        }
    }
}
