//! Bounded user-defined value types. Copying a record copies its fields and array data;
//! object references inside it retain their usual identities.
use super::{
    Array, HashMap, Interp, R, Rc, RecordDecl, RefCell, Slot, Ty, Value, VarDecl, VbaError, X, array_slot, coerce, compile_err, default_of, slot, ty_of,
};
use crate::vba::value::Record;

impl<'a> Interp<'a> {
    pub(super) fn enum_member(&mut self, name: &str, member: &str) -> X<Option<Value>> {
        self.enum_member_in(self.frames.last().map(|f| f.module).unwrap_or(0), name, member)
    }
    pub(super) fn enum_member_in(&mut self, here: usize, name: &str, member: &str) -> X<Option<Value>> {
        let mut found = None;
        let indices = std::iter::once(here).chain((0..self.prog.modules.len()).filter(|mi| *mi != here));
        for mi in indices {
            let Some(m) = self.prog.modules.get(mi) else {
                continue;
            };
            if m.enums.iter().any(|(n, p, items)| n.eq_ignore_ascii_case(name) && (mi == here || *p) && items.iter().any(|n| n.eq_ignore_ascii_case(member))) {
                if found.is_some() && mi != here {
                    return Err(self.fail(compile_err("Ambiguous Enum name")));
                }
                found = Some(mi);
                if mi == here {
                    break;
                }
            }
        }
        let Some(mi) = found else { return Ok(None) };
        let expr = self
            .prog
            .modules
            .get(mi)
            .and_then(|m| m.consts.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(member)))
            .map(|(_, e, _)| e)
            .ok_or_else(|| self.fail(compile_err("Unknown Enum member")))?;
        self.const_value(mi, expr).map(Some)
    }
    pub(super) fn assign_record_fields(&mut self, dst: &Record, src: &Record) -> X<()> {
        if dst.module != src.module || !dst.name.eq_ignore_ascii_case(&src.name) {
            return Err(self.fail(VbaError::new(13)));
        }
        for (name, slot) in &src.fields {
            let target = dst.fields.get(name).ok_or_else(|| self.fail(VbaError::new(13)))?;
            let v = slot.borrow().value.clone();
            let set = matches!(v, Value::Object(_) | Value::Nothing);
            self.store(target, v, set)?;
        }
        Ok(())
    }
    pub(super) fn record_def(&self, module: usize, name: &str) -> X<Option<(usize, &'a RecordDecl)>> {
        let (qualifier, name) = match name.rsplit_once('.') {
            Some((m, n)) => (Some(m), n),
            None => (None, name),
        };
        if qualifier.is_none()
            && let Some(d) = self.prog.modules.get(module).and_then(|m| m.records.iter().find(|d| d.name.eq_ignore_ascii_case(name)))
        {
            return Ok(Some((module, d)));
        }
        let mut found = None;
        for (mi, m) in self.prog.modules.iter().enumerate() {
            if qualifier.is_some_and(|q| !q.eq_ignore_ascii_case(&m.name)) {
                continue;
            }
            for d in &m.records {
                if d.name.eq_ignore_ascii_case(name) && (mi == module || d.public) {
                    if mi == module {
                        return Ok(Some((mi, d)));
                    }
                    if found.is_some() {
                        return Err(self.fail(compile_err("Ambiguous Type name")));
                    }
                    found = Some((mi, d));
                }
            }
        }
        Ok(found)
    }
    pub(super) fn declared_ty(&self, module: usize, name: Option<&str>) -> X<Ty> {
        let Some(name) = name else { return Ok(Ty::Variant) };
        if self.record_def(module, name)?.is_some() {
            return Ok(Ty::Record);
        }
        let (qualifier, n) = name.rsplit_once('.').map(|(m, n)| (Some(m), n)).unwrap_or((None, name));
        if self.prog.modules.iter().enumerate().any(|(mi, m)| {
            qualifier.is_none_or(|q| q.eq_ignore_ascii_case(&m.name)) && m.enums.iter().any(|(e, p, _)| e.eq_ignore_ascii_case(n) && (mi == module || *p))
        }) {
            return Ok(Ty::Long);
        }
        if self.prog.modules.iter().any(|m| {
            qualifier.is_none_or(|q| q.eq_ignore_ascii_case(&m.name))
                && (m.records.iter().any(|d| d.name.eq_ignore_ascii_case(n)) || m.enums.iter().any(|(e, _, _)| e.eq_ignore_ascii_case(n)))
        }) {
            return Err(self.fail(compile_err("Type is not visible from this module")));
        }
        Ok(ty_of(Some(name)))
    }
    pub(super) fn record_charge_bytes(&mut self, n: usize) -> X<()> {
        self.record_bytes = self.record_bytes.checked_sub(n).ok_or_else(|| self.fail(VbaError::with(7, "Type string allocation/copy budget exceeded")))?;
        Ok(())
    }
    pub(super) fn record_charge(&mut self, n: usize) -> X<()> {
        self.record_budget = self.record_budget.checked_sub(n).ok_or_else(|| self.fail(VbaError::with(7, "Type allocation/copy budget exceeded")))?;
        Ok(())
    }
    pub(super) fn new_record(&mut self, module: usize, name: &str, depth: usize) -> X<Value> {
        if depth > 32 {
            return Err(self.fail(compile_err("Recursive or excessively nested Type")));
        }
        let (mi, d) = self.record_def(module, name)?.ok_or_else(|| self.fail(compile_err("Type not defined")))?;
        self.record_charge(d.fields.len())?;
        let mut fields = HashMap::new();
        for f in &d.fields {
            let ty = self.declared_ty(mi, f.ty.as_deref())?;
            if ty == Ty::Object
                && let Some(name) = f.ty.as_deref()
                && !name.contains('.')
                && !self.prog.modules.iter().any(|m| m.name.eq_ignore_ascii_case(name))
                && !matches!(
                    name.to_ascii_lowercase().as_str(),
                    "object"
                        | "collection"
                        | "dictionary"
                        | "range"
                        | "worksheet"
                        | "workbook"
                        | "application"
                        | "worksheets"
                        | "font"
                        | "interior"
                        | "userform"
                )
            {
                return Err(self.fail(compile_err(format!("Unknown Type field type ({name})"))));
            }
            let value = if let Some(dims) = &f.dims {
                if dims.is_empty() {
                    Value::Empty
                } else {
                    let bounds = self.const_bounds(mi, dims)?;
                    if ty == Ty::Record {
                        self.record_array(mi, f.ty.as_deref().unwrap_or_default(), bounds, depth + 1)?
                    } else {
                        let count = self.record_count(&bounds)?;
                        self.record_charge(count)?;
                        self.new_array(bounds, ty)?
                    }
                }
            } else if ty == Ty::Record {
                self.new_record(mi, f.ty.as_deref().unwrap_or_default(), depth + 1)?
            } else {
                default_of(ty)
            };
            let s = if f.dims.is_some() { array_slot(value, ty) } else { slot(value, ty) };
            s.borrow_mut().dynamic_array = f.dims.as_ref().is_some_and(Vec::is_empty);
            s.borrow_mut().record_field = true;
            s.borrow_mut().declared = self.canonical_type(mi, f.ty.as_deref())?;
            self.configure_fixed(mi, f, &s)?;
            fields.insert(f.name.to_ascii_lowercase(), s);
        }
        Ok(Value::Record(Rc::new(Record { module: mi, name: d.name.as_str().into(), fields })))
    }
    pub(super) fn canonical_type(&self, module: usize, name: Option<&str>) -> X<Option<String>> {
        let name = name.map(|n| if n.eq_ignore_ascii_case("LongPtr") { if usize::BITS == 64 { "LongLong" } else { "Long" } } else { n });
        Ok(match name {
            Some(n) => Some(if let Some((mi, d)) = self.record_def(module, n)? {
                format!("{}.{}", self.prog.modules.get(mi).map(|m| m.name.as_str()).unwrap_or_default(), d.name)
            } else {
                n.into()
            }),
            None => None,
        })
    }
    fn record_count(&self, bounds: &[(i64, i64)]) -> X<usize> {
        let mut count = 1usize;
        for (lo, hi) in bounds {
            count = hi
                .checked_sub(*lo)
                .and_then(|n| n.checked_add(1))
                .and_then(|n| usize::try_from(n).ok())
                .and_then(|n| count.checked_mul(n))
                .filter(|n| *n <= 100_000)
                .ok_or_else(|| self.fail(VbaError::new(7)))?;
        }
        Ok(count)
    }
    pub(super) fn record_array(&mut self, module: usize, name: &str, bounds: Vec<(i64, i64)>, depth: usize) -> X<Value> {
        let count = self.record_count(&bounds)?;
        self.record_charge(count)?;
        let data = (0..count).map(|_| self.new_record(module, name, depth + 1)).collect::<X<Vec<_>>>()?;
        Ok(Value::Array(Rc::new(RefCell::new(Array { bounds, data, ..Array::default() }))))
    }
    pub(super) fn special_declaration(&mut self, module: usize, d: &VarDecl) -> X<Option<Slot>> {
        let ty = self.declared_ty(module, d.ty.as_deref())?;
        if d.fixed_len.is_some() && d.dims.as_ref().is_some_and(Vec::is_empty) {
            return Err(self.fail(compile_err("Dynamic arrays of fixed-length strings require further support")));
        }
        if d.fixed_len.is_none() && ty != Ty::Record && ty == ty_of(d.ty.as_deref()) {
            return Ok(None);
        }
        if d.new_object {
            return Err(self.fail(compile_err("As New requires an object type")));
        }
        let value = match &d.dims {
            Some(dims) if dims.is_empty() => Value::Empty,
            Some(dims) => {
                let bounds = self.const_bounds(module, dims)?;
                if ty == Ty::Record { self.record_array(module, d.ty.as_deref().unwrap_or_default(), bounds, 0)? } else { self.new_array(bounds, ty)? }
            }
            None if ty == Ty::Record => self.new_record(module, d.ty.as_deref().unwrap_or_default(), 0)?,
            None => default_of(ty),
        };
        let s = if d.dims.is_some() { array_slot(value, ty) } else { slot(value, ty) };
        s.borrow_mut().dynamic_array = d.dims.as_ref().is_some_and(Vec::is_empty);
        s.borrow_mut().declared = self.canonical_type(module, d.ty.as_deref())?;
        self.configure_fixed(module, d, &s)?;
        Ok(Some(s))
    }
    pub(super) fn initialize_records(&mut self) -> X<()> {
        let prog = self.prog;
        for (mi, m) in prog.modules.iter().enumerate() {
            for (d, _) in &m.vars {
                if let Some(s) = self.special_declaration(mi, d)?
                    && let Some(vars) = self.globals.get_mut(mi)
                {
                    vars.insert(d.name.to_ascii_lowercase(), s);
                }
            }
        }
        Ok(())
    }
    pub(super) fn validate_record_type(&self, module: usize, name: Option<&str>, value: &Value) -> X<()> {
        let Some(name) = name else { return Ok(()) };
        if let Some((mi, d)) = self.record_def(module, name)?
            && !matches!(value,Value::Record(r) if r.module==mi && r.name.eq_ignore_ascii_case(&d.name))
        {
            return Err(self.fail(VbaError::new(13)));
        }
        Ok(())
    }
    pub(super) fn validate_record_slot(&self, s: &Slot, v: &Value) -> X<()> {
        let s = s.borrow();
        if s.ty != Ty::Record {
            return Ok(());
        }
        let name = s.declared.as_deref().ok_or_else(|| self.fail(VbaError::new(13)))?;
        let module = self.frames.last().map(|f| f.module).unwrap_or(0);
        if s.array {
            let Value::Array(a) = v else { return Err(self.fail(VbaError::new(13))) };
            for v in &a.borrow().data {
                self.validate_record_type(module, Some(name), v)?;
            }
            Ok(())
        } else {
            self.validate_record_type(module, Some(name), v)
        }
    }
    pub(super) fn copy_record_value(&mut self, value: &Value, depth: usize) -> X<Value> {
        if depth > 32 {
            return Err(self.fail(VbaError::new(7)));
        }
        match value {
            Value::Str(text) => {
                self.record_charge_bytes(text.len())?;
                Ok(value.clone())
            }
            Value::Record(r) => {
                self.record_charge(r.fields.len())?;
                let mut fields = HashMap::new();
                for (name, s) in &r.fields {
                    let mut v = s.borrow().clone();
                    v.value = self.copy_record_value(&v.value, depth + 1)?;
                    fields.insert(name.clone(), Rc::new(RefCell::new(v)));
                }
                Ok(Value::Record(Rc::new(Record { module: r.module, name: r.name.clone(), fields })))
            }
            Value::Array(a) => {
                let a = a.borrow();
                self.record_charge(a.data.len())?;
                let data = a.data.iter().map(|v| self.copy_record_value(v, depth + 1)).collect::<X<Vec<_>>>()?;
                Ok(Value::Array(Rc::new(RefCell::new(Array { bounds: a.bounds.clone(), data, element: a.element.clone(), ..Array::default() }))))
            }
            other => Ok(other.clone()),
        }
    }
    pub(super) fn record_array_store(&mut self, s: &Slot, args: &[Value], v: Value, set: bool) -> X<()> {
        if s.borrow().record_field
            && let Value::Str(text) = &v
        {
            self.record_charge_bytes(text.len())?;
        }
        let value = self.read_slot(s)?;
        let Value::Array(a) = value else { return Err(self.fail(VbaError::new(13))) };
        let indices = args.iter().map(Value::to_i64).collect::<R<Vec<_>>>();
        let indices = self.x(indices)?;
        let at = self.x(a.borrow().index(&indices))?;
        let (ty, name) = {
            let s = s.borrow();
            (s.ty, s.declared.clone())
        };
        if set && !matches!(v, Value::Object(_) | Value::Nothing) {
            return Err(self.fail(VbaError::new(424)));
        }
        let v = if ty == Ty::Record {
            self.validate_record_type(self.frame()?.module, name.as_deref(), &v)?;
            self.copy_record_value(&v, 0)?
        } else {
            self.x(coerce(ty, v))?
        };
        let v = self.fixed_value(s.borrow().fixed_len, v, false)?;
        let v = self.cast_class(name.as_deref(), v)?;
        let old = a.borrow().data.get(at).cloned().ok_or_else(|| self.fail(VbaError::new(9)))?;
        if let (Value::Record(dst), Value::Record(src)) = (&old, &v) {
            return self.assign_record_fields(dst, src);
        }
        let result = a.borrow_mut().data.get_mut(at).map(|slot| *slot = v).ok_or_else(|| VbaError::new(9));
        self.x(result)
    }
}
