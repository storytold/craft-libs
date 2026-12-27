//! Automatic inspection reads stored values. Explicit Immediate commands use normal VBA.
use super::{BinOp, Expr, Interp, Line, Obj, R, Slot, Stmt, Value, VbaError, X, builtins, num_literal};
use serde_json::{Value as Json, json};
type D<T> = Result<T, String>;
fn message(e: VbaError) -> String {
    format!("{}: {}", e.number, e.description)
}
fn scalar(v: &Value) -> D<()> {
    if matches!(v,Value::Str(s) if s.len()>4096) {
        return Err("Inspection operations accept strings up to 4096 bytes".into());
    }
    if matches!(v, Value::Object(_) | Value::Array(_) | Value::Record(_)) {
        return Err("Inspection does not evaluate default properties".into());
    }
    Ok(())
}
pub(super) fn stored(slot: &Slot) -> D<Value> {
    let v = slot.try_borrow().map_err(|_| "Variable is currently borrowed")?;
    match &v.element {
        Some(e) => {
            e.array.try_borrow().map_err(|_| "Array is currently borrowed")?.data.get(e.at).cloned().ok_or_else(|| "Array element is unavailable".into())
        }
        None => Ok(v.value.clone()),
    }
}
impl Interp<'_> {
    fn debug_slot(&self, frame: usize, name: &str) -> Option<Slot> {
        let f = self.frames.get(frame)?;
        let key = name.to_ascii_lowercase();
        if let Some(s) = f.locals.get(&key) {
            return Some(s.clone());
        }
        let vars = if let Some(id) = f.instance { self.instances.get(&id).map(|i| &i.vars) } else { self.globals.get(f.module) };
        if let Some(s) = vars.and_then(|v| v.get(&key)) {
            return Some(s.clone());
        }
        self.prog
            .modules
            .iter()
            .enumerate()
            .filter(|(mi, _)| *mi != f.module && !self.classes.contains(mi))
            .find_map(|(mi, m)| m.vars.iter().any(|(d, p)| *p && d.name.eq_ignore_ascii_case(name)).then(|| self.globals.get(mi)?.get(&key).cloned()).flatten())
    }
    pub(super) fn debug_value(&self, frame: usize, expr: &Expr) -> D<Value> {
        self.debug_expr(frame, expr, None, 0, &mut 256)
    }
    fn debug_expr(&self, frame: usize, expr: &Expr, constants: Option<usize>, depth: usize, budget: &mut usize) -> D<Value> {
        if depth > 32 || *budget == 0 {
            return Err("Inspection expression exceeds its nesting/operation budget".into());
        }
        *budget -= 1;
        let f = self.frames.get(frame).ok_or("Selected stack frame is unavailable")?;
        let read = |e: &Expr, b: &mut usize| self.debug_expr(frame, e, constants, depth + 1, b);
        match expr {
            Expr::Num(n, int) => Ok(num_literal(*n, *int)),
            Expr::Currency(c) => Ok(Value::Currency(*c)),
            Expr::Single(n) => Ok(Value::Single(*n)),
            Expr::Date(n) => Ok(Value::Date(*n)),
            Expr::Wide(n) => Ok(Value::LongLong(*n)),
            Expr::Str(s) => Ok(Value::str(s.as_str())),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Empty => Ok(Value::Empty),
            Expr::Null => Ok(Value::Null),
            Expr::Nothing => Ok(Value::Nothing),
            Expr::Name(name) => {
                if constants.is_none() {
                    if let Some(s) = self.debug_slot(frame, name) {
                        return stored(&s);
                    }
                    if let Some(v) = f.consts.get(&name.to_ascii_lowercase()) {
                        return Ok(v.clone());
                    }
                    if name.eq_ignore_ascii_case("Me")
                        && let Some(id) = f.instance
                    {
                        return self.class_value(id).map_err(|e| message(e.err));
                    }
                }
                let module = constants.unwrap_or(f.module);
                let c = self
                    .prog
                    .modules
                    .get(module)
                    .and_then(|m| m.consts.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(name)))
                    .map(|(_, e, _)| (module, e))
                    .or_else(|| {
                        self.prog
                            .modules
                            .iter()
                            .enumerate()
                            .find_map(|(mi, m)| m.consts.iter().find(|(n, _, public)| *public && n.eq_ignore_ascii_case(name)).map(|(_, e, _)| (mi, e)))
                    });
                if let Some((module, e)) = c {
                    return self.debug_expr(frame, e, Some(module), depth + 1, budget);
                }
                builtins::constant(name)
                    .or_else(|| self.model.constant(name))
                    .ok_or_else(|| format!("Unavailable variable or constant: {name}; inspection does not call functions"))
            }
            Expr::Unary(op, a) => {
                let declared = if let Some(module) = constants {
                    self.constant_shape(module, a, depth, frame).map_err(|e| e.err.description)?.context()
                } else {
                    self.expression_context(a, depth, frame).map_err(|e| e.err.description)?
                };
                let a = read(a, budget)?;
                scalar(&a)?;
                super::super::ops_context::unary(*op, &a, declared).map_err(message)
            }
            Expr::Binary(op, a, b) => {
                let context = |e| {
                    if let Some(module) = constants {
                        self.constant_shape(module, e, depth, frame).map(|s| s.context())
                    } else {
                        self.expression_context(e, depth, frame)
                    }
                    .map_err(|e| e.err.description)
                };
                let at = context(a)?;
                let bt = context(b)?;
                let a = read(a, budget)?;
                let b = read(b, budget)?;
                if *op != BinOp::Is {
                    scalar(&a)?;
                    scalar(&b)?;
                }
                super::super::ops_context::binary(*op, &a, &b, at, bt, self.prog.modules.get(f.module).is_some_and(|m| m.compare_text)).map_err(message)
            }
            Expr::Member(object, name) => {
                if let Expr::Name(module) = &**object
                    && self.debug_slot(frame, module).is_none()
                    && let Some(mi) = self.module_index(module)
                {
                    if let Some((_, e, _)) = self.prog.modules.get(mi).and_then(|m| m.consts.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(name))) {
                        return self.debug_expr(frame, e, Some(mi), depth + 1, budget);
                    }
                    if constants.is_some() {
                        return Err("Constant expression refers to a variable".into());
                    }
                    return self
                        .globals
                        .get(mi)
                        .and_then(|g| g.get(&name.to_ascii_lowercase()))
                        .ok_or("Module member is not a stored variable")
                        .and_then(|s| stored(s).map_err(|_| "Variable is unavailable"))
                        .map_err(str::to_owned);
                }
                let o = read(object, budget)?;
                let field = match &o {
                    Value::Record(r) => r.fields.get(&name.to_ascii_lowercase()),
                    Value::Object(Obj::Class(c)) => self.instances.get(&c.id).and_then(|i| i.vars.get(&name.to_ascii_lowercase())),
                    _ => None,
                };
                field.ok_or_else(|| "Inspection reads stored fields only; properties and host objects are not invoked".to_string()).and_then(stored)
            }
            Expr::Call(target, args) => {
                if args.len() > 16 || args.iter().any(|a| a.name.is_some() || a.value.is_none()) {
                    return Err("Inspection requires at most sixteen positional arguments".into());
                }
                let vals = args.iter().filter_map(|a| a.value.as_ref()).map(|e| read(e, budget)).collect::<D<Vec<_>>>()?;
                if let Expr::Name(name) = &**target
                    && self.debug_slot(frame, name).is_none()
                {
                    if self
                        .prog
                        .modules
                        .iter()
                        .any(|m| m.procs.iter().any(|p| p.name.eq_ignore_ascii_case(name)) || m.declares.iter().any(|d| d.name.eq_ignore_ascii_case(name)))
                    {
                        return Err("Inspection does not call user-defined or native functions".into());
                    }
                    let lower = name.to_ascii_lowercase();
                    if !matches!(
                        lower.as_str(),
                        "abs"
                            | "sgn"
                            | "int"
                            | "fix"
                            | "len"
                            | "lenb"
                            | "left"
                            | "left$"
                            | "right"
                            | "right$"
                            | "mid"
                            | "mid$"
                            | "trim"
                            | "trim$"
                            | "ltrim"
                            | "rtrim"
                            | "lcase"
                            | "ucase"
                            | "asc"
                            | "ascw"
                            | "chr"
                            | "chrw"
                            | "cstr"
                            | "cint"
                            | "clng"
                            | "clnglng"
                            | "clngptr"
                            | "cdec"
                            | "ccur"
                            | "round"
                            | "csng"
                            | "cdbl"
                            | "cbool"
                            | "isnull"
                            | "isempty"
                            | "strconv"
                            | "dateadd"
                            | "datediff"
                            | "datepart"
                            | "isnumeric"
                            | "isarray"
                            | "vartype"
                            | "typename"
                            | "lbound"
                            | "ubound"
                    ) {
                        return Err("Inspection does not call user functions or external services".into());
                    }
                    for v in &vals {
                        if let Value::Array(a) = v {
                            let _guard = a.try_borrow().map_err(|_| "Array is currently borrowed")?;
                        }
                        if !matches!(lower.as_str(), "isarray" | "vartype" | "typename" | "lbound" | "ubound") {
                            scalar(v)?;
                        }
                    }
                    return builtins::call(name, &vals, 0, false, &mut 0).ok_or("Unknown inspection intrinsic")?.map_err(message);
                }
                let Value::Array(a) = read(target, budget)? else {
                    return Err("Inspection indexing requires an array".into());
                };
                let indexes = vals.iter().map(Value::to_i64).collect::<R<Vec<_>>>().map_err(message)?;
                let a = a.try_borrow().map_err(|_| "Array is currently borrowed")?;
                if a.bounds.len() != indexes.len() {
                    return Err("Array dimension mismatch".into());
                }
                let mut at = 0usize;
                for (index, (lo, hi)) in indexes.iter().zip(&a.bounds) {
                    if index < lo || index > hi {
                        return Err("Array index out of bounds".into());
                    }
                    let len = hi.checked_sub(*lo).and_then(|n| n.checked_add(1)).and_then(|n| usize::try_from(n).ok()).ok_or("Invalid array bounds")?;
                    let offset = index.checked_sub(*lo).and_then(|n| usize::try_from(n).ok()).ok_or("Invalid array index")?;
                    at = at.checked_mul(len).and_then(|n| n.checked_add(offset)).ok_or("Array index overflow")?;
                }
                a.data.get(at).cloned().ok_or_else(|| "Array element is unavailable".into())
            }
            _ => Err("This expression is unavailable in side-effect-free inspection".into()),
        }
    }
    pub(super) fn debug_immediate(&mut self, frame: usize, source: &str) -> X<Json> {
        if frame >= self.frames.len() {
            return Ok(json!({"ok":false,"error":"Selected frame is unavailable"}));
        }
        let parsed = if let Some(query) = source.trim().strip_prefix('?') {
            super::super::parser::parse_debug_expression(query.trim()).map(Either::Expression)
        } else {
            super::super::parser::parse_immediate(source.trim()).map(Either::Statement)
        };
        let parsed = match parsed {
            Ok(p) => p,
            Err((_, e)) => return Ok(json!({"ok":false,"error":e})),
        };
        let tail = self.frames.split_off(frame + 1);
        let line = self.frames.last().map(|f| f.line).unwrap_or(0);
        let err = self.err.clone();
        self.debug_limit = Some(self.steps.saturating_add(100_000));
        let result = match parsed {
            Either::Expression(e) => self.eval_value(&e),
            Either::Statement(stmt) => self.exec(&Line { line, stmt }).map(|_| Value::Empty),
        };
        self.debug_limit = None;
        self.err = err;
        if let Some(f) = self.frames.last_mut() {
            f.line = line;
        }
        self.frames.extend(tail);
        match result {
            Ok(v) => Ok(json!({"ok":true,"result":super::debugger::inspect("",&v)})),
            Err(f) if f.fatal => Err(f),
            Err(f) => Ok(json!({"ok":false,"error":super::debugger::clipped(&message(f.err))})),
        }
    }
}
enum Either {
    Expression(Expr),
    Statement(Stmt),
}
