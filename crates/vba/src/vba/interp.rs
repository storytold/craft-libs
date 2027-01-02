//! Runs VBA: procedures, variables (ByRef/ByVal), typed declarations, arrays, control flow, `With`,
//! `On Error`, the `Err` and `Debug` objects, `Collection`, built-in functions, and the host
//! application's objects (through its [`Model`] and the [`Host`]).
//!
//! Every statement costs a step: a macro stops after [`MAX_STEPS`] (an endless loop is an error,
//! never a hang), and calls nest at most [`MAX_DEPTH`] deep.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;

use serde_json::json;

use super::ast::{Arg, BinOp, CaseTest, ExitKind, Expr, Line, ModuleAst, NativeDecl, OnError, Param, Proc, ProcKind, RecordDecl, Stmt, UnOp, VarDecl};
use super::builtins;
use super::currency::Currency;
use super::ops;
use super::value::{Array, Obj, R, Value, VbaError};
use crate::host::Host;
use crate::model::{App, Model};

type EvaluatedArgs<T> = (Vec<T>, Vec<(String, T)>);

mod binary;
#[cfg(test)]
mod byte_tests;
#[cfg(test)]
mod contracts_tests;
#[cfg(test)]
mod currency_tests;
mod debug_eval;
mod debugger;
mod dynamic;
mod erase;
mod expression_types;
#[cfg(test)]
mod io_tests;
mod locks;
#[cfg(test)]
mod numeric_tests;
#[cfg(test)]
mod single_tests;
mod variant;
#[cfg(test)]
mod variant_context_tests;
use locks::{ArrayLease, ElementRef, slot_value, state_type_name};
#[cfg(test)]
mod erase_tests;
mod events;
mod fixed;
mod flow;
mod interfaces;
#[cfg(test)]
mod language_tests;
mod native;
mod records;
#[cfg(test)]
mod udt_array_tests;

pub const MAX_STEPS: u64 = 20_000_000;
pub const MAX_DEPTH: usize = 200;

/// A parsed project: its modules (and the ones that didn't compile, with why).
pub struct Program {
    pub modules: Vec<ModuleAst>,
    pub broken: Vec<(String, u32, String)>,
}

/// Where a macro stopped with an error.
#[derive(Clone, Debug, PartialEq)]
pub struct Failure {
    pub number: i32,
    pub message: String,
    pub module: String,
    pub line: u32,
    /// A compile error (or the step limit): not a run-time error a handler can catch.
    pub compile: bool,
}

impl Failure {
    pub fn text(&self) -> String {
        if self.compile {
            format!("Compile error: {}", self.message)
        } else if self.number == 0 {
            self.message.clone()
        } else {
            format!("Run-time error '{}': {}", self.number, self.message)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ty {
    Variant,
    Byte,
    Integer,
    Long,
    LongLong,
    Single,
    Double,
    Currency,
    String,
    Boolean,
    Date,
    Object,
    Record,
}

fn ty_of(name: Option<&str>) -> Ty {
    match name.map(str::to_ascii_lowercase).as_deref() {
        None | Some("variant") => Ty::Variant,
        Some("byte") => Ty::Byte,
        Some("integer") => Ty::Integer,
        Some("long" | "vbcalltype" | "vba.vbcalltype" | "xlcharttype" | "xlrowcol" | "xllegendposition" | "xlaxisgroup") => Ty::Long,
        Some("longptr") if usize::BITS == 32 => Ty::Long,
        Some("longlong" | "longptr") => Ty::LongLong,
        Some("single") => Ty::Single,
        Some("double") => Ty::Double,
        Some("currency") => Ty::Currency,
        Some("string") => Ty::String,
        Some("boolean") => Ty::Boolean,
        Some("date") => Ty::Date,
        Some(_) => Ty::Object,
    }
}

fn default_of(t: Ty) -> Value {
    match t {
        Ty::Variant => Value::Empty,
        Ty::Byte => Value::Byte(0),
        Ty::Integer => Value::Int(0),
        Ty::Long => Value::Long(0),
        Ty::LongLong => Value::LongLong(0),
        Ty::Single => Value::Single(0.0),
        Ty::Double => Value::Double(0.0),
        Ty::Currency => Value::Currency(Currency::default()),
        Ty::String => Value::str(""),
        Ty::Boolean => Value::Bool(false),
        Ty::Date => Value::Date(0.0),
        Ty::Object => Value::Nothing,
        Ty::Record => Value::Empty,
    }
}

fn coerce(t: Ty, v: Value) -> R<Value> {
    Ok(match (t, v) {
        (Ty::Variant, Value::Array(a)) => Value::Array(Rc::new(RefCell::new(a.borrow().clone()))),
        (Ty::Record, v @ Value::Record(_)) => v,
        (Ty::Record, _) | (Ty::Variant, Value::Record(_)) => return Err(VbaError::new(13)),
        (Ty::Variant, v) => v,
        (Ty::Object, v @ (Value::Object(_) | Value::Nothing)) => v,
        (Ty::Object, _) => return Err(VbaError::new(13)),
        (Ty::String, v @ Value::Str(_)) => v,
        (Ty::String, v @ Value::Array(_)) => Value::str(v.to_str()?),
        (_, Value::Array(_) | Value::Object(_) | Value::Record(_) | Value::Nothing) => return Err(VbaError::new(13)),
        (Ty::Byte, v) => Value::Byte(v.to_byte()?),
        (Ty::Integer, v) => Value::Int(v.to_i16()?),
        (Ty::Long, v) => Value::Long(v.to_i32()?),
        (Ty::LongLong, v) => Value::LongLong(v.to_wide()?),
        (Ty::Single, v) => Value::Single(v.to_single()?),
        (Ty::Double, v) => Value::Double(v.to_f64()?),
        (Ty::Currency, v) => Value::Currency(v.to_currency()?),
        (Ty::String, v) => Value::str(v.to_str()?),
        (Ty::Boolean, v) => Value::Bool(v.to_bool()?),
        (Ty::Date, v) => super::dates::convert(&v)?,
    })
}

/// A variable: its value and declared type (an array's element type).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Var {
    element: Option<ElementRef>,
    fixed_len: Option<usize>,
    event_order: Option<u64>,
    record_field: bool,
    value: Value,
    ty: Ty,
    /// Declared as an array (`Dim a()`, `Dim a(1 To 3)`): it takes arrays whatever `ty` is.
    array: bool,
    dynamic_array: bool,
    auto_new: Option<String>,
    declared: Option<String>,
}

pub(super) type Slot = Rc<RefCell<Var>>;

fn slot(value: Value, ty: Ty) -> Slot {
    Rc::new(RefCell::new(Var {
        fixed_len: None,
        event_order: None,
        record_field: false,
        element: None,
        value,
        ty,
        array: false,
        dynamic_array: false,
        auto_new: None,
        declared: None,
    }))
}

fn array_slot(value: Value, ty: Ty) -> Slot {
    Rc::new(RefCell::new(Var {
        fixed_len: None,
        event_order: None,
        record_field: false,
        element: None,
        value,
        ty,
        array: true,
        dynamic_array: false,
        auto_new: None,
        declared: None,
    }))
}

#[derive(Clone, Debug, PartialEq)]
enum OnErr {
    Off,
    ResumeNext,
    GoTo(String),
}

struct Frame {
    array_locks: Vec<ArrayLease>,
    module: usize,
    procedure: usize,
    is_static: bool,
    instance: Option<u64>,
    locals: HashMap<String, Slot>,
    consts: HashMap<String, Value>,
    with: Vec<(Value, expression_types::Shape)>,
    on_error: OnErr,
    /// Inside the error handler (a second error isn't caught by it).
    handling: bool,
    gosub_depth: usize,
    line: u32,
}

/// What a statement does to the flow.
enum Flow {
    Next,
    Exit(ExitKind),
    GoTo(String),
    ResumeNext,
    Resume,
    ResumeLabel(String),
    Return,
    End,
}

/// An error on its way out: the error, and whether a handler may catch it.
#[derive(Debug)]
struct Fail {
    err: VbaError,
    line: u32,
    module: usize,
    fatal: bool,
    debug_seen: bool,
}

type X<T> = Result<T, Fail>;

/// An argument as passed: a variable (ByRef) or a value.
#[derive(Clone)]
enum ArgVal {
    Ref(Slot),
    ArrayRef(Slot, Vec<ArrayLease>),
    Val(Value),
}

impl ArgVal {
    fn value(&self) -> Value {
        match self {
            ArgVal::Ref(s) | ArgVal::ArrayRef(s, _) => slot_value(s),
            ArgVal::Val(v) => v.clone(),
        }
    }
}

pub struct Interp<'a> {
    native_sleep: u32,
    next_event: u64,
    record_bytes: usize,
    record_budget: usize,
    control_depth: usize,
    debugger: Option<debugger::Debugger>,
    debug_limit: Option<u64>,
    prog: &'a Program,
    host: &'a mut dyn Host,
    /// The host application's objects (Excel's, PowerPoint's).
    pub model: Model,
    globals: Vec<HashMap<String, Slot>>,
    statics: HashMap<(Option<u64>, usize, usize, String), Slot>,
    forms: Vec<(String, Vec<String>)>,
    frames: Vec<Frame>,
    steps: u64,
    err: (i32, String, String),
    rnd: u64,
    const_depth: u32,
    pub modal_supported: bool,
    pub cooperative_events: bool,
    classes: BTreeSet<usize>,
    instances: BTreeMap<u64, classes::Instance>,
    next_instance: u64,
    eval_depth: usize,
    default_depth: usize,
    collecting_classes: bool,
    documents: BTreeMap<usize, documents::Document>,
    document_event_depth: usize,
    initialization_error: Option<VbaError>,
}

const COMPILE: i32 = -1;
/// `End`: the macro stops, without an error.
const END: i32 = -2;

fn compile_err(msg: impl Into<String>) -> VbaError {
    VbaError::with(COMPILE, msg)
}

impl<'a> Interp<'a> {
    /// An interpreter with Excel's objects.
    pub fn new(prog: &'a Program, host: &'a mut dyn Host) -> Interp<'a> {
        Interp::for_app(prog, host, App::Excel)
    }

    /// An interpreter with `app`'s objects.
    pub fn for_app(prog: &'a Program, host: &'a mut dyn Host, app: App) -> Interp<'a> {
        let mut globals = Vec::new();
        let mut remaining = 100_000usize;
        let mut initialization_error = None;
        for m in &prog.modules {
            let mut vars = HashMap::new();
            if m.vars.len() > remaining {
                initialization_error = Some(VbaError::with(7, "Too many module variables"));
            }
            for (d, _) in m.vars.iter().take(remaining) {
                let ty = ty_of(d.ty.as_deref());
                let value = match &d.dims {
                    Some(_) => Value::Empty,
                    None => default_of(ty),
                };
                let cell = if d.dims.is_some() { array_slot(value, ty) } else { slot(value, ty) };
                cell.borrow_mut().dynamic_array = d.dims.as_ref().is_some_and(Vec::is_empty);
                cell.borrow_mut().declared = d.ty.as_ref().map(|n| if n.eq_ignore_ascii_case("LongPtr") { state_type_name(ty).into() } else { n.clone() });
                cell.borrow_mut().event_order = d.with_events.then_some(0);
                if d.new_object {
                    cell.borrow_mut().auto_new = d.ty.clone();
                }
                vars.insert(d.name.to_ascii_lowercase(), cell);
            }
            remaining = remaining.saturating_sub(m.vars.len());
            globals.push(vars);
        }
        let mut it = Interp {
            native_sleep: 1000,
            next_event: 1,
            record_bytes: 8 << 20,
            record_budget: 100_000,
            control_depth: 0,
            debugger: None,
            debug_limit: None,
            prog,
            host,
            model: Model::new(app),
            globals,
            statics: HashMap::new(),
            forms: Vec::new(),
            frames: Vec::new(),
            steps: 0,
            err: (0, String::new(), String::new()),
            rnd: super::random::DEFAULT,
            const_depth: 0,
            modal_supported: false,
            cooperative_events: false,
            classes: BTreeSet::new(),
            instances: BTreeMap::new(),
            next_instance: 1,
            eval_depth: 0,
            default_depth: 0,
            collecting_classes: false,
            documents: BTreeMap::new(),
            document_event_depth: 0,
            initialization_error,
        };
        // Module arrays with bounds (Dim a(1 To 10) at module level).
        if it.initialization_error.is_some() {
            return it;
        }
        let mut elements = 0usize;
        'modules: for (mi, m) in prog.modules.iter().enumerate() {
            for (d, _) in &m.vars {
                if it.declared_ty(mi, d.ty.as_deref()).is_ok_and(|ty| ty == Ty::Record || ty != ty_of(d.ty.as_deref())) {
                    continue;
                }
                if let Some(dims) = &d.dims
                    && !dims.is_empty()
                    && let Ok(bounds) = it.const_bounds(mi, dims)
                {
                    let count = bounds.iter().try_fold(1usize, |n, (lo, hi)| {
                        hi.checked_sub(*lo).and_then(|n| n.checked_add(1)).and_then(|n| usize::try_from(n).ok()).and_then(|len| n.checked_mul(len))
                    });
                    let Some(total) = count.and_then(|n| elements.checked_add(n)).filter(|n| *n <= 1_000_000) else {
                        it.initialization_error = Some(VbaError::with(7, "Module arrays exceed one million elements"));
                        break 'modules;
                    };
                    elements = total;
                    let Ok(a) = Array::new(bounds) else {
                        it.initialization_error = Some(VbaError::new(9));
                        break 'modules;
                    };
                    let ty = ty_of(d.ty.as_deref());
                    let mut a = a;
                    a.data.iter_mut().for_each(|x| *x = default_of(ty));
                    if let Some(s) = it.globals.get(mi).and_then(|g| g.get(&d.name.to_ascii_lowercase())) {
                        s.borrow_mut().value = Value::Array(Rc::new(RefCell::new(a)));
                    }
                }
            }
        }
        if let Err(f) = it.initialize_records() {
            it.initialization_error = Some(f.err);
        }
        it
    }

    /// Finds a public parameterless Sub by `Module.Proc` or `Proc`.
    pub fn find(&self, name: &str) -> Result<(usize, usize), String> {
        let (module, proc) = match name.split_once('.') {
            Some((m, p)) => (Some(m), p),
            None => (None, name),
        };
        if let Some(m) = module
            && let Some((_, line, why)) = self.prog.broken.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(m))
        {
            return Err(format!("Compile error in {m}, line {line}: {why}"));
        }
        let mut found = Vec::new();
        for (mi, m) in self.prog.modules.iter().enumerate() {
            if module.is_some_and(|x| !x.eq_ignore_ascii_case(&m.name)) {
                continue;
            }
            for (pi, p) in m.procs.iter().enumerate() {
                if p.name.eq_ignore_ascii_case(proc) && p.kind == ProcKind::Sub {
                    found.push((mi, pi));
                }
            }
        }
        match found.as_slice() {
            [one] => Ok(*one),
            [] => Err(format!("Cannot run the macro '{name}'. The macro may not be available in this workbook.")),
            _ => Err(format!("Ambiguous name detected: {proc}")),
        }
    }

    /// Runs a macro to its end. The queued writes are sent at the end, also after an error.
    pub fn run(&mut self, module: usize, proc: usize) -> Result<(), Failure> {
        self.run_with(module, proc, Vec::new())
    }

    /// How many parameters the procedure declares.
    pub fn param_count(&self, module: usize, proc: usize) -> usize {
        self.prog.modules.get(module).and_then(|m| m.procs.get(proc)).map_or(0, |p| p.params.len())
    }

    /// Runs a procedure with arguments (a ribbon button's macro gets the button).
    pub fn run_with(&mut self, module: usize, proc: usize, args: Vec<Value>) -> Result<(), Failure> {
        let r = self.call_proc(module, proc, args.into_iter().map(ArgVal::Val).collect(), Vec::new()).and_then(|v| {
            self.collect_classes()?;
            Ok(v)
        });
        self.complete_run(r, module)
    }
    fn complete_run(&mut self, r: X<Value>, module: usize) -> Result<(), Failure> {
        let flushed = self.model.flush(self.host);
        let failure = |me: &Interp, f: Fail| Failure {
            number: if f.err.number == COMPILE { 0 } else { f.err.number },
            message: f.err.description,
            module: me.prog.modules.get(f.module).map(|m| m.name.clone()).unwrap_or_default(),
            line: f.line,
            compile: f.err.number == COMPILE,
        };
        match r {
            Ok(_) => flushed.map_err(|e| failure(self, Fail { err: e, line: 0, module, fatal: true, debug_seen: false })),
            Err(f) if f.err.number == END => {
                for (name, _) in &self.forms {
                    let _ = self.host.call("host/userform", json!({"form":name,"op":"call","member":"unload"}));
                }
                let fresh = Interp::for_app(self.prog, self.host, self.model.app());
                self.globals = fresh.globals;
                self.statics.clear();
                self.instances.clear();
                flushed.map_err(|e| failure(self, Fail { err: e, line: 0, module, fatal: true, debug_seen: false }))
            }
            Err(f) => Err(failure(self, f)),
        }
    }

    fn frame(&self) -> X<&Frame> {
        self.frames.last().ok_or_else(|| self.fail(VbaError::new(5)))
    }

    fn frame_mut(&mut self) -> Option<&mut Frame> {
        self.frames.last_mut()
    }

    fn fail(&self, err: VbaError) -> Fail {
        let (line, module) = self.frames.last().map(|f| (f.line, f.module)).unwrap_or((0, 0));
        let fatal = err.number == COMPILE;
        Fail { err, line, module, fatal, debug_seen: false }
    }

    fn x<T>(&self, r: R<T>) -> X<T> {
        r.map_err(|e| self.fail(e))
    }

    fn module(&self) -> Option<&'a ModuleAst> {
        let prog: &'a Program = self.prog;
        self.frames.last().and_then(|f| prog.modules.get(f.module))
    }

    fn compare_text(&self) -> bool {
        self.module().is_some_and(|m| m.compare_text)
    }

    // ------------------------------------------------------------ names

    fn lookup(&self, name: &str) -> Option<Slot> {
        self.lookup_at(name, self.frames.len().checked_sub(1)?)
    }
    pub(super) fn lookup_at(&self, name: &str, frame: usize) -> Option<Slot> {
        let key = name.to_ascii_lowercase();
        let f = self.frames.get(frame)?;
        if let Some(s) = f.locals.get(&key) {
            return Some(s.clone());
        }
        let members = if let Some(id) = f.instance { self.instances.get(&id).map(|i| &i.vars) } else { self.globals.get(f.module) };
        if let Some(s) = members.and_then(|g| g.get(&key)) {
            return Some(s.clone());
        }
        // Public variables of the other modules.
        for (mi, m) in self.prog.modules.iter().enumerate() {
            if mi != f.module && !self.classes.contains(&mi) && m.vars.iter().any(|(d, public)| *public && d.name.eq_ignore_ascii_case(name)) {
                return self.globals.get(mi).and_then(|g| g.get(&key)).cloned();
            }
        }
        None
    }

    fn constant(&mut self, name: &str) -> X<Option<Value>> {
        let key = name.to_ascii_lowercase();
        if let Some(v) = self.frames.last().and_then(|f| f.consts.get(&key)) {
            return Ok(Some(v.clone()));
        }
        let here = self.frames.last().map(|f| f.module).unwrap_or(0);
        let prog: &'a Program = self.prog;
        let found =
            prog.modules.get(here).and_then(|m| m.consts.iter().find(|(n, _, _)| n.eq_ignore_ascii_case(name)).map(|(_, e, _)| (here, e))).or_else(|| {
                prog.modules
                    .iter()
                    .enumerate()
                    .find_map(|(mi, m)| m.consts.iter().find(|(n, _, public)| *public && n.eq_ignore_ascii_case(name)).map(|(_, e, _)| (mi, e)))
            });
        if let Some((mi, e)) = found {
            return self.typed_const_value(mi, "", name, e).map(Some);
        }
        Ok(builtins::constant(name).or_else(|| self.model.constant(name)))
    }

    fn typed_const_value(&mut self, module: usize, scope: &str, name: &str, e: &Expr) -> X<Value> {
        let ty =
            self.prog.modules.get(module).and_then(|m| m.const_types.get(&format!("{}.{}", scope.to_ascii_lowercase(), name.to_ascii_lowercase()))).cloned();
        let v = self.const_value(module, e)?;
        if let Some(ty) = ty { self.x(coerce(ty_of(Some(&ty)), v)) } else { Ok(v) }
    }

    /// A module constant's value (constants are literals, other constants and operators).
    fn const_value(&mut self, module: usize, e: &Expr) -> X<Value> {
        self.const_depth += 1;
        if self.const_depth > 64 {
            self.const_depth = 0;
            return Err(self.fail(compile_err("Circular constant definition")));
        }
        let r = (|| -> X<Value> {
            Ok(match e {
                Expr::Num(n, int) => num_literal(*n, *int),
                Expr::Currency(c) => Value::Currency(*c),
                Expr::Single(n) => Value::Single(*n),
                Expr::Date(n) => Value::Date(*n),
                Expr::Wide(n) => Value::LongLong(*n),
                Expr::Str(s) => Value::str(s.as_str()),
                Expr::Bool(b) => Value::Bool(*b),
                Expr::Nothing => Value::Nothing,
                Expr::Empty => Value::Empty,
                Expr::Null => Value::Null,
                Expr::Name(n) => {
                    // Constants of the constant's own module come first.
                    let prog: &'a Program = self.prog;
                    let local = prog.modules.get(module).and_then(|m| m.consts.iter().find(|(c, _, _)| c.eq_ignore_ascii_case(n)).map(|(_, e, _)| e));
                    match local {
                        Some(e) => self.typed_const_value(module, "", n, e)?,
                        None => self.constant(n)?.ok_or_else(|| self.fail(compile_err(format!("Constant expression required ({n})"))))?,
                    }
                }
                Expr::Member(obj, member) => {
                    let Expr::Name(name) = &**obj else { return Err(self.fail(compile_err("Constant expression required"))) };
                    self.enum_member_in(module, name, member)?.ok_or_else(|| self.fail(compile_err("Unknown enum member")))?
                }
                Expr::Unary(op, a) => {
                    let declared = self.constant_shape(module, a, 0, self.frames.len().saturating_sub(1))?.context();
                    let a = self.const_value(module, a)?;
                    self.x(super::ops_context::unary(*op, &a, declared))?
                }
                Expr::Binary(op, a, b) => {
                    let at = self.constant_shape(module, a, 0, self.frames.len().saturating_sub(1))?.context();
                    let bt = self.constant_shape(module, b, 0, self.frames.len().saturating_sub(1))?.context();
                    let (a, b) = (self.const_value(module, a)?, self.const_value(module, b)?);
                    self.x(super::ops_context::binary(*op, &a, &b, at, bt, false))?
                }
                Expr::Call(f, args) => {
                    // A few functions are fine in constants in practice (Chr, RGB).
                    let Expr::Name(fname) = &**f else { return Err(self.fail(compile_err("Constant expression required"))) };
                    let mut vals = Vec::new();
                    for a in args {
                        match &a.value {
                            Some(e) => vals.push(self.const_value(module, e)?),
                            None => vals.push(Value::Missing),
                        }
                    }
                    let r = builtins::call(fname, &vals, 0, false, &mut self.rnd).ok_or_else(|| self.fail(compile_err("Constant expression required")))?;
                    self.x(r)?
                }
                _ => return Err(self.fail(compile_err("Constant expression required"))),
            })
        })();
        self.const_depth = self.const_depth.saturating_sub(1);
        r
    }

    /// Registers host-validated text designers. No workbook can invent a host object by name.
    pub fn register_forms(&mut self, inventory: &serde_json::Value) {
        self.forms = inventory
            .as_array()
            .into_iter()
            .flatten()
            .take(32)
            .filter_map(|f| {
                let name = f.get("name")?.as_str()?.to_string();
                let controls = f.get("controls")?.as_array()?.iter().take(256).filter_map(|c| c.as_str().map(str::to_string)).collect();
                Some((name, controls))
            })
            .collect();
    }

    fn form_value(&self, name: &str) -> Option<Value> {
        if let Some((form, _)) = self.forms.iter().find(|(f, _)| f.eq_ignore_ascii_case(name)) {
            return Some(crate::userforms::form(form));
        }
        let module = self.module()?;
        let (form, controls) = self.forms.iter().find(|(f, _)| f.eq_ignore_ascii_case(&module.name))?;
        if name.eq_ignore_ascii_case("Me") {
            return Some(crate::userforms::form(form));
        }
        if name.eq_ignore_ascii_case("Controls") {
            return Some(Value::Object(Obj::Form(crate::userforms::FormObject {
                name: form.as_str().into(),
                control: None,
                collection: Some("controls".into()),
            })));
        }
        controls.iter().find(|c| c.eq_ignore_ascii_case(name)).map(|c| crate::userforms::control(form, c))
    }

    /// The procedure called `name`: in this module, else a public one elsewhere.
    fn find_proc(&self, name: &str) -> Option<(usize, usize)> {
        self.find_proc_at(name, self.frames.len().checked_sub(1)?)
    }
    pub(super) fn find_proc_at(&self, name: &str, frame: usize) -> Option<(usize, usize)> {
        let here = self.frames.get(frame).map(|f| f.module)?;
        let in_module = |mi: usize, public_only: bool| {
            self.prog.modules.get(mi).and_then(|m| {
                m.procs.iter().position(|p| {
                    p.name.eq_ignore_ascii_case(name) && (!public_only || p.public) && p.kind != ProcKind::PropertyLet && p.kind != ProcKind::PropertySet
                })
            })
        };
        if let Some(p) = in_module(here, false) {
            return Some((here, p));
        }
        // `Module1.Proc` is reached through the member path; plain names look in the others.
        (0..self.prog.modules.len()).filter(|m| *m != here && !self.classes.contains(m)).find_map(|m| in_module(m, true).map(|p| (m, p)))
    }

    fn module_index(&self, name: &str) -> Option<usize> {
        self.prog.modules.iter().position(|m| m.name.eq_ignore_ascii_case(name))
    }

    /// A global object: the language's own (`Err`, `Debug`), or one the host's model answers
    /// for (`Application`, `ActiveSheet`, `Range`, `ActivePresentation`).
    fn global(&mut self, name: &str, args: &[Value]) -> X<Option<Value>> {
        if name.eq_ignore_ascii_case("DoEvents") {
            self.pump_document_events()?;
            let flushed = self.model.flush(self.host);
            self.x(flushed)?;
            if self.cooperative_events {
                self.host.call("host/doEvents", json!({})).map_err(|e| self.fail(VbaError::with(1004, e.message)))?;
            } else {
                std::thread::yield_now();
            }
            return Ok(Some(Value::Int(0)));
        }
        if args.is_empty() {
            let form_constant = match name.to_ascii_lowercase().as_str() {
                "fmmultiselectsingle" => Some(0),
                "fmmultiselectmulti" => Some(1),
                "fmmultiselectextended" => Some(2),
                _ => None,
            };
            if let Some(n) = form_constant {
                return Ok(Some(Value::Int(n)));
            }
        }
        if name.eq_ignore_ascii_case("vbModeless") {
            return Ok(Some(Value::Int(0)));
        }
        if name.eq_ignore_ascii_case("vbModal") {
            return Ok(Some(Value::Int(1)));
        }
        if args.is_empty()
            && let Some(mi) = self.module_index(name)
            && let Some(value) = self.document_value(mi)
        {
            return Ok(Some(value));
        }
        if let Some(form) = self.form_value(name) {
            return Ok(Some(form));
        }
        match name.to_ascii_lowercase().as_str() {
            "err" if args.is_empty() => Ok(Some(Value::Object(Obj::Err))),
            "debug" => Ok(Some(Value::Object(Obj::Debug))),
            _ => {
                if matches!(name.to_ascii_lowercase().as_str(), "range" | "cells" | "rows" | "columns" | "listobjects" | "chartobjects")
                    && let Some(mi) = self.frames.last().map(|f| f.module)
                    && matches!(self.documents.get(&mi), Some(documents::Document::Sheet(_)))
                    && let Some(Value::Object(object)) = self.document_value(mi)
                {
                    let value = self.model.member(self.host, &object, name, args, &[]);
                    return self.x(value).map(Some);
                }
                let v = self.model.global(self.host, name, args);
                self.x(v)
            }
        }
    }

    // ------------------------------------------------------------ evaluation

    fn tick(&mut self) -> X<()> {
        self.steps += 1;
        if self.debug_limit.is_some_and(|n| self.steps > n) {
            let mut f = self.fail(VbaError::with(0, "Immediate command exceeded 100,000 steps; canceling the debug run"));
            f.fatal = true;
            return Err(f);
        }
        if self.steps > MAX_STEPS {
            return Err(Fail {
                err: VbaError::with(0, "The macro ran too long (more than 20,000,000 steps) and was stopped"),
                line: self.frames.last().map(|f| f.line).unwrap_or(0),
                module: self.frames.last().map(|f| f.module).unwrap_or(0),
                fatal: true,
                debug_seen: false,
            });
        }
        self.debug_tick()?;
        Ok(())
    }

    fn eval(&mut self, e: &Expr) -> X<Value> {
        self.eval_depth += 1;
        let result = self.eval_inner(e);
        self.eval_depth = self.eval_depth.saturating_sub(1);
        result
    }
    fn eval_inner(&mut self, e: &Expr) -> X<Value> {
        match e {
            Expr::Num(n, int) => Ok(num_literal(*n, *int)),
            Expr::Currency(c) => Ok(Value::Currency(*c)),
            Expr::Single(n) => Ok(Value::Single(*n)),
            Expr::Date(n) => Ok(Value::Date(*n)),
            Expr::Wide(n) => Ok(Value::LongLong(*n)),
            Expr::Str(s) => Ok(Value::str(s.as_str())),
            Expr::Bool(b) => Ok(Value::Bool(*b)),
            Expr::Nothing => Ok(Value::Nothing),
            Expr::Empty => Ok(Value::Empty),
            Expr::Null => Ok(Value::Null),
            Expr::TypeOf(object, name) => {
                if !self.module_index(name).is_some_and(|mi| self.classes.contains(&mi)) {
                    return Err(self.fail(compile_err("TypeOf requires a project class or interface")));
                }
                match self.eval(object)? {
                    Value::Nothing => Ok(Value::Bool(false)),
                    Value::Object(Obj::Class(c)) => Ok(Value::Bool(self.class_supports(&c.name, name))),
                    Value::Object(_) => Ok(Value::Bool(false)),
                    _ => Err(self.fail(VbaError::new(424))),
                }
            }
            Expr::New(t) => self.new_object(t),
            Expr::Name(n) => self.name_value(n),
            Expr::Member(obj, m) => {
                if let Expr::Name(namespace) = &**obj
                    && self.lookup(namespace).is_none()
                    && let Some(value) = self.enum_member(namespace, m)?
                {
                    return Ok(value);
                }
                // `Module1.Proc` and `Module1.Variable`.
                if let Expr::Name(modname) = &**obj
                    && self.lookup(modname).is_none()
                    && let Some(mi) = self.module_index(modname)
                {
                    return self.module_member(mi, m, Vec::new());
                }
                let o = self.eval(obj)?;
                self.member(o, m, Vec::new(), Vec::new())
            }
            Expr::WithMember(m) => {
                let o = self.with_object()?;
                self.member(o, m, Vec::new(), Vec::new())
            }
            Expr::Call(callee, args) => self.call_expr(callee, args),
            Expr::Unary(op, a) => {
                let declared = self.expression_context(a, 0, self.frames.len().saturating_sub(1))?;
                let a = self.eval_value(a)?;
                self.x(super::ops_context::unary(*op, &a, declared))
            }
            Expr::Binary(op, a, b) => {
                if *op == BinOp::Is {
                    let (a, b) = (self.eval(a)?, self.eval(b)?);
                    return self.x(ops::binary(*op, &a, &b, false));
                }
                let at = self.expression_context(a, 0, self.frames.len().saturating_sub(1))?;
                let bt = self.expression_context(b, 0, self.frames.len().saturating_sub(1))?;
                let a = self.eval_value(a)?;
                let b = self.eval_value(b)?;
                let text = self.compare_text();
                self.x(super::ops_context::binary(*op, &a, &b, at, bt, text))
            }
        }
    }

    /// An expression's value with objects read through their default member (`Range` → `Value`).
    fn eval_value(&mut self, e: &Expr) -> X<Value> {
        let v = self.eval(e)?;
        self.deref(v)
    }

    fn deref(&mut self, v: Value) -> X<Value> {
        match v {
            Value::Object(Obj::Class(c)) => {
                if self.default_depth >= 32 {
                    return Err(self.fail(VbaError::new(28)));
                }
                self.default_depth += 1;
                let result = (|| {
                    let name = self.class_default(&c)?;
                    let value = self.class_member(&c, &name, Vec::new(), Vec::new())?;
                    self.deref(value)
                })();
                self.default_depth = self.default_depth.saturating_sub(1);
                result
            }
            Value::Object(o) if o.is_host() => {
                let r = self.model.default_value(self.host, &o);
                self.x(r)
            }
            Value::Object(Obj::Err) => Ok(Value::Long(self.err.0)),
            Value::Object(_) => Err(self.fail(VbaError::new(438))),
            Value::Nothing => Err(self.fail(VbaError::new(91))),
            other => Ok(other),
        }
    }

    fn with_object(&self) -> X<Value> {
        self.frames.last().and_then(|f| f.with.last().map(|(v, _)| v.clone())).ok_or_else(|| self.fail(compile_err("Invalid or unqualified reference")))
    }

    fn name_value(&mut self, n: &str) -> X<Value> {
        if n.eq_ignore_ascii_case("Me")
            && let Some(id) = self.frames.last().and_then(|f| f.instance)
        {
            return self.class_value(id);
        }
        if n.eq_ignore_ascii_case("Me")
            && let Some(mi) = self.frames.last().map(|f| f.module)
            && let Some(value) = self.document_value(mi)
        {
            return Ok(value);
        }
        if let Some(form) = self.form_value(n) {
            return Ok(form);
        }
        if let Some(s) = self.lookup(n) {
            return self.read_slot(&s);
        }
        if let Some(v) = self.constant(n)? {
            return Ok(v);
        }
        if let Some((m, p)) = self.find_proc(n) {
            return self.call_proc(m, p, Vec::new(), Vec::new());
        }
        if let Some((module, decl)) = self.find_native(n)? {
            return self.call_native(module, &decl, &[]);
        }
        if n.eq_ignore_ascii_case("FreeFile")
            && let Some(value) = self.file_intrinsic(n, &[])?
        {
            return Ok(value);
        }
        if let Some(v) = self.global(n, &[])? {
            return Ok(v);
        }
        if matches!(n.to_ascii_lowercase().as_str(), "error" | "error$") {
            return self.special(n, &[], &[])?.ok_or_else(|| self.fail(VbaError::new(35)));
        }
        if let Some(r) = builtins::call(n, &[], 0, false, &mut self.rnd) {
            return self.x(r);
        }
        if self.module().is_some_and(|m| m.option_explicit) {
            return Err(self.fail(compile_err(format!("Variable not defined ({n})"))));
        }
        let s = self.var(n)?;
        self.read_slot(&s)
    }

    fn module_member(&mut self, mi: usize, m: &str, args: Vec<ArgVal>) -> X<Value> {
        if self.classes.contains(&mi) {
            return Err(self.fail(VbaError::new(424)));
        }
        let prog: &'a Program = self.prog;
        let module = prog.modules.get(mi).ok_or_else(|| self.fail(VbaError::new(438)))?;
        if let Some(p) = module.procs.iter().position(|p| p.name.eq_ignore_ascii_case(m)) {
            return self.call_proc(mi, p, args, Vec::new());
        }
        if let Some(decl) = module.declares.iter().find(|d| d.public && d.name.eq_ignore_ascii_case(m)) {
            return self.call_native_values(mi, decl, args);
        }
        if let Some(s) = self.globals.get(mi).and_then(|g| g.get(&m.to_ascii_lowercase())).cloned() {
            return self.read_slot(&s);
        }
        if self.forms.iter().any(|(f, _)| f.eq_ignore_ascii_case(&module.name)) {
            let object = crate::userforms::form(&module.name);
            return self.member(object, m, args.iter().map(ArgVal::value).collect(), Vec::new());
        }
        // A document module is also the document (`ThisDocument.Content`, `ThisWorkbook.Sheets`).
        if let Some(o) = self.global(&module.name, &[])? {
            let vals = args.iter().map(ArgVal::value).collect();
            return self.member(o, m, vals, Vec::new());
        }
        Err(self.fail(compile_err(format!("Method or data member not found ({m})"))))
    }

    /// Arguments as values (left-out ones as `Missing`), and the named ones.
    fn eval_args(&mut self, args: &[Arg]) -> X<EvaluatedArgs<Value>> {
        let mut pos = Vec::new();
        let mut named = Vec::new();
        for a in args {
            let v = match &a.value {
                Some(e) => self.eval(e)?,
                None => Value::Missing,
            };
            match &a.name {
                Some(n) => named.push((n.clone(), v)),
                None => pos.push(v),
            }
        }
        Ok((pos, named))
    }

    /// Arguments for a procedure: variables by reference.
    fn proc_args(&mut self, args: &[Arg]) -> X<EvaluatedArgs<ArgVal>> {
        let mut pos = Vec::new();
        let mut named = Vec::new();
        for a in args {
            let reference = if let Some(e) = &a.value { self.array_reference(e)? } else { None };
            let v = if let Some((s, leases)) = reference {
                self.read_slot(&s)?;
                if leases.is_empty() { ArgVal::Ref(s) } else { ArgVal::ArrayRef(s, leases) }
            } else {
                match &a.value {
                    Some(Expr::Name(n)) => match self.lookup(n) {
                        Some(s) => {
                            self.read_slot(&s)?;
                            ArgVal::Ref(s)
                        }
                        None => ArgVal::Val(self.eval(&Expr::Name(n.clone()))?),
                    },
                    Some(Expr::Member(obj, name)) => {
                        let value = self.eval(obj)?;
                        if let Value::Record(r) = value {
                            ArgVal::Ref(r.fields.get(&name.to_ascii_lowercase()).ok_or_else(|| self.fail(compile_err("Unknown Type field")))?.clone())
                        } else {
                            ArgVal::Val(self.member(value, name, Vec::new(), Vec::new())?)
                        }
                    }
                    Some(e) => ArgVal::Val(self.eval(e)?),
                    None => ArgVal::Val(Value::Missing),
                }
            };
            match &a.name {
                Some(n) => named.push((n.clone(), v)),
                None => pos.push(v),
            }
        }
        Ok((pos, named))
    }

    fn index_array(&self, a: &Rc<RefCell<Array>>, args: &[Value]) -> X<Value> {
        let idx = args.iter().map(Value::to_i64).collect::<R<Vec<_>>>();
        let idx = self.x(idx)?;
        let r = a.borrow().get(&idx);
        self.x(r)
    }

    fn call_expr(&mut self, callee: &Expr, args: &[Arg]) -> X<Value> {
        match callee {
            Expr::Name(n) => {
                // A function's local result slot has its own name. An explicit
                // call to that name invokes the procedure, not the result slot.
                let recursive = self
                    .frames
                    .last()
                    .and_then(|f| self.prog.modules.get(f.module)?.procs.get(f.procedure))
                    .is_some_and(|p| matches!(p.kind, ProcKind::Function | ProcKind::PropertyGet) && p.name.eq_ignore_ascii_case(n));
                if let Some(s) = self.lookup(n).filter(|_| !recursive) {
                    let v = self.read_slot(&s)?;
                    let (vals, _) = self.eval_args(args)?;
                    return match v {
                        Value::Array(a) => self.index_array(&a, &vals),
                        Value::Object(o) => self.default_call(o, vals),
                        _ => Err(self.fail(VbaError::new(13))),
                    };
                }
                if let Some((m, p)) = self.find_proc(n) {
                    let (pos, named) = self.proc_args(args)?;
                    return self.call_proc(m, p, pos, named);
                }
                if let Some((module, decl)) = self.find_native(n)? {
                    return self.call_native(module, &decl, args);
                }
                if let Some(v) = self.file_intrinsic(n, args)? {
                    return Ok(v);
                }
                if let Some(v) = self.variant_intrinsic(n, args)? {
                    return Ok(v);
                }

                if n.eq_ignore_ascii_case("DoEvents") && !args.is_empty() {
                    return Err(self.fail(VbaError::new(450)));
                }
                let (vals, named) = self.eval_args(args)?;
                if let Some(v) = self.special(n, &vals, &named)? {
                    return Ok(v);
                }
                if !named.is_empty()
                    && matches!(n.to_ascii_lowercase().as_str(), "union" | "intersect" | "names" | "calculate")
                    && matches!(self.model, Model::Excel(_))
                {
                    let r = self.model.member(self.host, &Obj::Xl(crate::excel::XlObj::Application), n, &vals, &named);
                    return self.x(r);
                }
                if let Some(v) = self.global(n, &vals)? {
                    return Ok(v);
                }
                let vals = self.x(super::strings::bind(n, vals, named))?;
                let raw = matches!(n.to_ascii_lowercase().as_str(), "typename" | "isobject")
                    && vals.iter().any(|v| matches!(v, Value::Object(Obj::Class(_) | Obj::Ado(_) | Obj::Com(_) | Obj::Xl(_))));
                let derefd = if raw { vals } else { vals.into_iter().map(|v| self.deref_arg(v)).collect::<X<Vec<_>>>()? };
                if derefd.iter().any(|v| matches!(v, Value::Record(_))) && !matches!(n.to_ascii_lowercase().as_str(), "typename" | "isobject" | "isarray") {
                    return Err(self.fail(VbaError::with(13, "This built-in does not accept a user-defined type")));
                }
                let base = self.module().map(|m| m.option_base).unwrap_or(0);
                let text = self.compare_text();
                match builtins::call(n, &derefd, base, text, &mut self.rnd) {
                    Some(r) => self.x(r),
                    None => Err(self.fail(compile_err(format!("Sub or Function not defined ({n})")))),
                }
            }
            Expr::Member(obj, m) => {
                if let Expr::Name(namespace) = &**obj
                    && namespace.eq_ignore_ascii_case("VBA")
                    && self.lookup(namespace).is_none()
                    && self.module_index(namespace).is_none()
                    && matches!(m.to_ascii_lowercase().as_str(), "callbyname" | "getobject")
                {
                    let (values, named) = self.eval_args(args)?;
                    return if m.eq_ignore_ascii_case("callbyname") { self.call_by_name(&values, &named) } else { self.get_object(&values, &named) };
                }
                if let Expr::Name(modname) = &**obj
                    && self.lookup(modname).is_none()
                    && let Some(mi) = self.module_index(modname)
                {
                    if !self.classes.contains(&mi)
                        && let Some(module) = self.prog.modules.get(mi)
                        && !module.procs.iter().any(|p| p.name.eq_ignore_ascii_case(m))
                        && let Some(decl) = module.declares.iter().find(|d| d.public && d.name.eq_ignore_ascii_case(m))
                    {
                        return self.call_native(mi, decl, args);
                    }
                    let (pos, _) = self.proc_args(args)?;
                    return self.module_member(mi, m, pos);
                }
                let o = self.eval(obj)?;
                if let Value::Object(Obj::Ado(a)) = o {
                    let (pos, named) = self.proc_args(args)?;
                    return self.ado_member(&a, m, pos, named);
                }
                if let Value::Object(Obj::Class(c)) = o {
                    let (pos, named) = self.proc_args(args)?;
                    return self.class_member(&c, m, pos, named);
                }
                let (vals, named) = self.eval_args(args)?;
                self.member(o, m, vals, named)
            }
            Expr::WithMember(m) => {
                let o = self.with_object()?;
                if let Value::Object(Obj::Ado(a)) = o {
                    let (pos, named) = self.proc_args(args)?;
                    return self.ado_member(&a, m, pos, named);
                }
                if let Value::Object(Obj::Class(c)) = o {
                    let (pos, named) = self.proc_args(args)?;
                    return self.class_member(&c, m, pos, named);
                }
                let (vals, named) = self.eval_args(args)?;
                self.member(o, m, vals, named)
            }
            other => {
                let v = self.eval(other)?;
                let (vals, _) = self.eval_args(args)?;
                match v {
                    Value::Array(a) => self.index_array(&a, &vals),
                    Value::Object(o) => self.default_call(o, vals),
                    _ => Err(self.fail(VbaError::new(13))),
                }
            }
        }
    }

    /// Arguments to built-in functions are values: a range becomes its value, but arrays stay.
    fn deref_arg(&mut self, v: Value) -> X<Value> {
        match v {
            Value::Object(Obj::Class(_)) => self.deref(v),
            Value::Object(ref o) if Model::is_value(o) => self.deref(v),
            Value::Object(Obj::Err) => self.deref(v),
            other => Ok(other),
        }
    }

    /// Built-ins that need the host or the program: MsgBox, Application.Run-style calls.
    fn special(&mut self, n: &str, vals: &[Value], named: &[(String, Value)]) -> X<Option<Value>> {
        match n.to_ascii_lowercase().as_str() {
            "error" | "error$" => {
                let bound = self.x(super::strings::bind(n, vals.to_vec(), named.to_vec()))?;
                let Some(value) = bound.first().filter(|v| !matches!(v, Value::Missing)) else {
                    return Ok(Some(Value::str(if self.err.0 == 0 { String::new() } else { self.err.1.clone() })));
                };
                let value = self.deref_arg(value.clone())?;
                let number = self.x(value.to_i32())?;
                if !(0..=65535).contains(&number) {
                    return Err(self.fail(VbaError::new(5)));
                }
                Ok(Some(Value::str(if number == 0 { "" } else { super::value::describe(number) })))
            }
            "callbyname" => self.call_by_name(vals, named).map(Some),
            "getobject" => self.get_object(vals, named).map(Some),
            "createobject" => {
                let name = vals.first().ok_or_else(|| self.fail(VbaError::new(449)))?;
                let name = self.x(name.to_str())?;
                if vals.len() > 2 {
                    return Err(self.fail(VbaError::new(450)));
                }
                if vals.len() > 1 && !vals.get(1).is_some_and(|v| matches!(v, Value::Missing | Value::Empty) || v.to_str().is_ok_and(|s| s.is_empty())) {
                    return Err(self.fail(VbaError::with(429, "Remote automation is not supported")));
                }
                self.create_automation_object(&name).map(Some)
            }
            "load" | "unload" => {
                let Some(Value::Object(Obj::Form(form))) = vals.first() else {
                    return Err(self.fail(VbaError::new(424)));
                };
                if n.eq_ignore_ascii_case("load") {
                    self.load_form(form)?;
                } else {
                    self.close_form_inner(&form.name, 1)?;
                }
                Ok(Some(Value::Empty))
            }
            "msgbox" => {
                let get = |i: usize, key: &str| {
                    vals.get(i)
                        .filter(|v| !matches!(v, Value::Missing))
                        .cloned()
                        .or_else(|| named.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.clone()))
                };
                let prompt = match get(0, "prompt") {
                    Some(v) => {
                        let v = self.deref(v)?;
                        self.x(v.to_str())?
                    }
                    None => return Err(self.fail(VbaError::new(449))),
                };
                let mut params = json!({"text": prompt});
                if let Some(t) = get(2, "title") {
                    let t = self.deref(t)?;
                    let title = self.x(t.to_str())?;
                    if let Some(o) = params.as_object_mut() {
                        o.insert("title".into(), json!(title));
                    }
                }
                let flushed = self.model.flush(self.host);
                self.x(flushed)?;
                let out = self.host.call("host/message", params).map_err(|e| self.fail(VbaError::with(1004, e.message)))?;
                let result = out.get("result").and_then(serde_json::Value::as_i64).unwrap_or(1);
                Ok(Some(Value::Int(result as i16)))
            }
            _ => Ok(None),
        }
    }

    fn default_call(&mut self, o: Obj, vals: Vec<Value>) -> X<Value> {
        match o {
            x if x.is_host() => {
                let r = self.model.default_call(self.host, &x, &vals);
                self.x(r)
            }
            Obj::Class(c) => {
                let name = self.class_default(&c)?;
                self.class_member(&c, &name, vals.into_iter().map(ArgVal::Val).collect(), Vec::new())
            }
            Obj::Collection(c) => self.collection(&c, "item", vals),
            Obj::Dictionary(d) => {
                let result = d.borrow_mut().member("item", &vals);
                self.x(result)
            }
            _ => Err(self.fail(VbaError::new(438))),
        }
    }

    fn ado_member(&mut self, a: &crate::ado::AdoRef, name: &str, mut pos: Vec<ArgVal>, named: Vec<(String, ArgVal)>) -> X<Value> {
        let mut used = std::collections::HashSet::new();
        for (key, value) in named {
            let names = crate::ado::arguments(&a.kind, name).ok_or_else(|| self.fail(VbaError::new(448)))?;
            let index = names.iter().position(|n| n.eq_ignore_ascii_case(&key)).ok_or_else(|| self.fail(VbaError::new(448)))?;
            if !used.insert(index) || index < pos.len() && !matches!(pos.get(index), Some(ArgVal::Val(Value::Missing))) {
                return Err(self.fail(VbaError::new(450)));
            }
            while pos.len() <= index {
                pos.push(ArgVal::Val(Value::Missing));
            }
            if let Some(slot) = pos.get_mut(index) {
                *slot = value;
            }
        }
        let vals = pos.iter().map(ArgVal::value).collect::<Vec<_>>();
        let flushed = self.model.flush(self.host);
        self.x(flushed)?;
        let result = crate::ado::member(self.host, a, name, &vals);
        let result = self.x(result)?;
        for (i, value) in result.out {
            if let Some(ArgVal::Ref(slot) | ArgVal::ArrayRef(slot, _)) = pos.get(i) {
                self.store(slot, value, false)?;
            }
        }
        Ok(result.value)
    }

    fn form_event(&mut self, form: &str, name: &str, args: Vec<ArgVal>) -> X<Value> {
        if self.prog.broken.iter().any(|(n, _, _)| n.eq_ignore_ascii_case(form)) {
            return Err(self.fail(compile_err("UserForm module has a compile error")));
        }
        if let Some(mi) = self.module_index(form)
            && let Some(pi) = self.prog.modules.get(mi).and_then(|m| m.procs.iter().position(|p| p.name.eq_ignore_ascii_case(name)))
        {
            self.call_proc(mi, pi, args, Vec::new())
        } else {
            Ok(Value::Empty)
        }
    }
    fn load_form(&mut self, form: &crate::userforms::FormObject) -> X<()> {
        // Bound controls load workbook values before Initialize, including writes
        // queued by the caller while no worksheet event handlers are registered.
        let flushed = self.model.flush(self.host);
        self.x(flushed)?;
        let load = crate::userforms::load(self.host, form);
        if self.x(load)? {
            self.form_event(&form.name, "UserForm_Initialize", Vec::new())?;
        }
        Ok(())
    }
    fn close_form_inner(&mut self, name: &str, mode: i16) -> X<()> {
        let cancel = slot(Value::Int(0), Ty::Integer);
        self.form_event(name, "UserForm_QueryClose", vec![ArgVal::Ref(cancel.clone()), ArgVal::Val(Value::Int(mode))])?;
        if self.x(cancel.borrow().value.to_i16())? != 0 {
            return Ok(());
        }
        let Value::Object(Obj::Form(form)) = crate::userforms::form(name) else {
            return Err(self.fail(VbaError::new(424)));
        };
        self.form_event(name, "UserForm_Deactivate", Vec::new())?;
        let result = crate::userforms::member(self.host, &form, "unload", &[]);
        self.x(result)?;
        self.form_event(name, "UserForm_Terminate", Vec::new())?;
        self.reset_form_state(name);
        Ok(())
    }
    pub fn close_form(&mut self, name: &str, mode: i16) -> Result<(), Failure> {
        let result = self.close_form_inner(name, mode);
        let flushed = self.model.flush(self.host);
        result.and_then(|()| flushed.map_err(|e| self.fail(e))).map_err(|f| Failure {
            number: f.err.number,
            message: f.err.description,
            module: self.prog.modules.get(f.module).map(|m| m.name.clone()).unwrap_or_default(),
            line: f.line,
            compile: f.fatal,
        })
    }

    fn member(&mut self, o: Value, m: &str, vals: Vec<Value>, named: Vec<(String, Value)>) -> X<Value> {
        let lower = m.to_ascii_lowercase();
        if matches!(&o, Value::Object(Obj::Xl(crate::excel::XlObj::Workbook))) && matches!(lower.as_str(), "save" | "saveas" | "close") {
            let vals = vals.into_iter().map(|v| self.deref_arg(v)).collect::<X<Vec<_>>>()?;
            return self.workbook_operation(&lower, vals, named);
        }
        if let Value::Record(r) = &o {
            if !named.is_empty() {
                return Err(self.fail(VbaError::new(450)));
            }
            let s = r.fields.get(&lower).ok_or_else(|| self.fail(compile_err(format!("Unknown Type field ({m})"))))?;
            let v = s.borrow().value.clone();
            return if vals.is_empty() {
                Ok(v)
            } else if let Value::Array(a) = v {
                self.index_array(&a, &vals)
            } else {
                Err(self.fail(VbaError::new(450)))
            };
        }
        if let Value::Object(Obj::Form(form)) = &o
            && form.control.is_none()
        {
            if lower == "show" {
                let mode = if vals.is_empty() {
                    1
                } else if vals.len() == 1 {
                    self.x(vals.first().ok_or_else(|| self.fail(VbaError::new(449)))?.to_i32())?
                } else {
                    return Err(self.fail(VbaError::new(450)));
                };
                if mode != 0 && mode != 1 {
                    return Err(self.fail(VbaError::new(5)));
                }
                if mode == 1 && !self.modal_supported {
                    return Err(self.fail(VbaError::with(445, "Modal UserForms require cooperative host execution (vba.start)")));
                }
                self.load_form(form)?;
                let flushed = self.model.flush(self.host);
                self.x(flushed)?;
                let shown = crate::userforms::member(self.host, form, "show", &[Value::Int(mode as i16)]);
                self.x(shown)?;
                self.form_event(&form.name, "UserForm_Activate", Vec::new())?;
                if mode == 1 {
                    loop {
                        let flushed = self.model.flush(self.host);
                        self.x(flushed)?;
                        let visible = crate::userforms::member(self.host, form, "visible", &[]);
                        let visible = self.x(visible)?;
                        if !self.x(visible.to_bool())? {
                            break;
                        }
                        let event = self
                            .host
                            .call("host/userform", json!({"form":form.name.as_ref(),"op":"await"}))
                            .map_err(|e| self.fail(VbaError::with(438, e.message)))?;
                        if let Model::Excel(x) = &mut self.model {
                            x.after_form();
                        }
                        let Some(name) = event.get("name").and_then(serde_json::Value::as_str).filter(|n| n.len() <= 256) else {
                            return Err(self.fail(VbaError::new(5)));
                        };
                        if event.get("close").and_then(serde_json::Value::as_bool) == Some(true) {
                            self.close_form_inner(&form.name, 0)?;
                        } else {
                            if let Some(before) = event.get("before").and_then(serde_json::Value::as_str).filter(|n| n.len() <= 256) {
                                self.form_event(&form.name, before, Vec::new())?;
                            }
                            self.form_event(&form.name, name, Vec::new())?;
                        }
                        self.pump_document_events()?;
                    }
                }
                return Ok(Value::Empty);
            }
            if lower == "hide" {
                self.form_event(&form.name, "UserForm_Deactivate", Vec::new())?;
            }
            if lower == "unload" {
                self.close_form_inner(&form.name, 1)?;
                return Ok(Value::Empty);
            }
        }
        match o {
            Value::Object(Obj::Class(c)) => {
                self.class_member(&c, m, vals.into_iter().map(ArgVal::Val).collect(), named.into_iter().map(|(n, v)| (n, ArgVal::Val(v))).collect())
            }
            Value::Object(ref app) if lower == "run" && Model::is_application(app) => {
                let name = vals.first().cloned().ok_or_else(|| self.fail(VbaError::new(449)))?;
                let name = self.x(name.to_str())?;
                let target = match name.rsplit_once('!') {
                    Some((_, n)) => n.to_string(),
                    None => name,
                };
                let (mi, pi) = match target.split_once('.') {
                    Some((mo, p)) => {
                        let mi = self.module_index(mo).ok_or_else(|| self.fail(VbaError::with(1004, format!("Cannot run the macro '{target}'"))))?;
                        let pi = self
                            .prog
                            .modules
                            .get(mi)
                            .and_then(|x| x.procs.iter().position(|q| q.name.eq_ignore_ascii_case(p)))
                            .ok_or_else(|| self.fail(VbaError::with(1004, format!("Cannot run the macro '{target}'"))))?;
                        (mi, pi)
                    }
                    None => self.find_proc(&target).ok_or_else(|| self.fail(VbaError::with(1004, format!("Cannot run the macro '{target}'"))))?,
                };
                let args = vals.into_iter().skip(1).map(ArgVal::Val).collect();
                self.call_proc(mi, pi, args, Vec::new())
            }
            Value::Object(Obj::Com(c)) => {
                // IDispatch parameters may themselves be objects; retain their references.
                let r = self.model.member(self.host, &Obj::Com(c), m, &vals, &named);
                self.x(r)
            }
            Value::Object(x) if x.is_host() => {
                // Excel methods accepting Range/Worksheet arguments need the
                // object identity, including for positional arguments. Scalar
                // host parameters still use the default property as before.
                let references = (lower == "add" && matches!(&x,Obj::Xl(o) if o.type_name()=="Hyperlinks"))
                    || matches!(&x, Obj::Xl(crate::excel::XlObj::WorksheetFunction))
                    || matches!(
                        (&x, lower.as_str()),
                        (Obj::Xl(crate::excel::XlObj::ListObjects(_)), "add")
                            | (Obj::Xl(crate::excel::XlObj::Table(_)), "resize")
                            | (Obj::Xl(crate::excel::XlObj::PivotCaches), "create" | "add")
                    )
                    || matches!(&x, Obj::Xl(_))
                        && matches!(
                            lower.as_str(),
                            "modifyappliestorange"
                                | "setsourcedata"
                                | "createpivottable"
                                | "adddatafield"
                                | "find"
                                | "findnext"
                                | "findprevious"
                                | "sort"
                                | "copy"
                                | "cut"
                                | "move"
                                | "range"
                                | "union"
                                | "intersect"
                                | "address"
                                | "addresslocal"
                        );
                let vals = if references { vals } else { vals.into_iter().map(|v| self.deref_arg(v)).collect::<X<Vec<_>>>()? };
                let r = self.model.member(self.host, &x, m, &vals, &named);
                self.x(r)
            }
            Value::Object(Obj::Err) => match lower.as_str() {
                "number" => Ok(Value::Long(self.err.0)),
                "description" => Ok(Value::str(self.err.1.as_str())),
                "source" => Ok(Value::str(self.err.2.as_str())),
                "clear" => {
                    self.err = (0, String::new(), String::new());
                    Ok(Value::Empty)
                }
                "raise" => {
                    let get = |i: usize, key: &str| {
                        vals.get(i)
                            .filter(|v| !matches!(v, Value::Missing))
                            .cloned()
                            .or_else(|| named.iter().find(|(k, _)| k.eq_ignore_ascii_case(key)).map(|(_, v)| v.clone()))
                    };
                    let number = get(0, "number").ok_or_else(|| self.fail(VbaError::new(449)))?;
                    let number = self.x(number.to_i32())?;
                    let description = match get(2, "description") {
                        Some(d) => self.x(d.to_str())?,
                        None => super::value::describe(number).to_string(),
                    };
                    if let Some(src) = get(1, "source") {
                        self.err.2 = self.x(src.to_str())?;
                    }
                    Err(self.fail(VbaError::with(number, description)))
                }
                _ => Err(self.fail(VbaError::new(438))),
            },
            Value::Object(Obj::Debug) => match lower.as_str() {
                "print" => {
                    let parts = vals
                        .iter()
                        .map(|v| match v {
                            Value::Error(code) => Ok(format!("Error {code}")),
                            other => other.to_str(),
                        })
                        .collect::<R<Vec<_>>>();
                    let text = self.x(parts)?.join(" ");
                    self.log(&text)?;
                    Ok(Value::Empty)
                }
                "assert" => Ok(Value::Empty),
                _ => Err(self.fail(VbaError::new(438))),
            },
            Value::Object(Obj::Collection(c)) => self.collection(&c, &lower, vals),
            Value::Object(Obj::Dictionary(d)) => {
                let result = d.borrow_mut().member(m, &vals);
                self.x(result)
            }
            Value::Nothing => Err(self.fail(VbaError::new(91))),
            _ => Err(self.fail(VbaError::new(424))),
        }
    }

    fn collection(&mut self, c: &super::value::CollectionItems, m: &str, vals: Vec<Value>) -> X<Value> {
        let find = |c: &Vec<(Option<String>, Value)>, key: &Value| -> R<usize> {
            match key {
                Value::Str(k) => c.iter().position(|(n, _)| n.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(k))).ok_or(VbaError::new(5)),
                v => {
                    let i = v.to_i64()?;
                    usize::try_from(i - 1).ok().filter(|i| *i < c.len()).ok_or(VbaError::new(9))
                }
            }
        };
        match m {
            "add" => {
                let item = vals.first().cloned().ok_or_else(|| self.fail(VbaError::new(449)))?;
                let key = match vals.get(1) {
                    Some(Value::Missing) | None => None,
                    Some(k) => Some(self.x(k.to_str())?),
                };
                if let Some(k) = &key
                    && c.borrow().iter().any(|(n, _)| n.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(k)))
                {
                    return Err(self.fail(VbaError::with(457, "This key is already associated with an element of this collection")));
                }
                if c.borrow().len() >= super::value::MAX_ELEMENTS {
                    return Err(self.fail(VbaError::new(7)));
                }
                c.borrow_mut().push((key, item));
                Ok(Value::Empty)
            }
            "count" => Ok(Value::Long(c.borrow().len() as i32)),
            "item" => {
                let key = vals.first().ok_or_else(|| self.fail(VbaError::new(449)))?;
                let i = self.x(find(&c.borrow(), key))?;
                Ok(c.borrow().get(i).map(|(_, v)| v.clone()).unwrap_or(Value::Empty))
            }
            "remove" => {
                let key = vals.first().ok_or_else(|| self.fail(VbaError::new(449)))?;
                let i = self.x(find(&c.borrow(), key))?;
                c.borrow_mut().remove(i);
                Ok(Value::Empty)
            }
            _ => Err(self.fail(VbaError::new(438))),
        }
    }

    fn log(&mut self, text: &str) -> X<()> {
        self.host.call("host/log", json!({"text": text})).map(|_| ()).map_err(|e| self.fail(VbaError::with(1004, e.message)))
    }

    // ------------------------------------------------------------ assignment

    fn store(&mut self, s: &Slot, v: Value, set: bool) -> X<()> {
        self.ensure_array_unlocked(s)?;
        let (ty, array) = (s.borrow().ty, s.borrow().array);
        if s.borrow().record_field
            && let Value::Str(text) = &v
        {
            self.record_charge_bytes(text.len())?;
        }
        if set && !matches!(v, Value::Object(_) | Value::Nothing) {
            return Err(self.fail(VbaError::new(424)));
        }
        self.validate_record_slot(s, &v)?;
        let v = if ty == Ty::Record || ty == Ty::Variant { self.variant_copy(&v, ty == Ty::Variant)? } else { v };
        if ty == Ty::Record
            && !array
            && let (Value::Record(dst), Value::Record(src)) = (s.borrow().value.clone(), &v)
        {
            return self.assign_record_fields(&dst, src);
        }
        let v = if array {
            match v {
                Value::Str(text) if ty == Ty::Byte && s.borrow().dynamic_array => {
                    let count = text.byte_len();
                    self.record_charge(count)?;
                    let data = text.bytes().into_iter().map(Value::Byte).collect();
                    let mut a = Array::from_vec(data, 0);
                    a.element = Some("Byte".into());
                    Value::Array(Rc::new(RefCell::new(a)))
                }
                Value::Array(a) if ty == Ty::Byte && !a.borrow().is_byte_array() => return Err(self.fail(VbaError::new(13))),
                Value::Array(a) => Value::Array(Rc::new(RefCell::new(a.borrow().clone()))),
                _ => return Err(self.fail(VbaError::with(13, "Can't assign to array"))),
            }
        } else {
            if ty == Ty::Variant && matches!(v, Value::Record(_)) { v } else { self.x(coerce(ty, v))? }
        };
        let v = self.fixed_value(s.borrow().fixed_len, v, false)?;
        let v = self.cast_class(s.borrow().declared.as_deref(), v)?;
        self.bind_event(s, &v)?;
        self.write_slot(s, v)?;
        Ok(())
    }

    /// The variable `name`, declared on first use where Option Explicit allows it.
    fn var(&mut self, name: &str) -> X<Slot> {
        if let Some(s) = self.lookup(name) {
            return Ok(s);
        }
        if self.module().is_some_and(|m| m.option_explicit) {
            return Err(self.fail(compile_err(format!("Variable not defined ({name})"))));
        }
        let ty = self
            .module()
            .and_then(|m| name.chars().next().and_then(|c| m.default_types.get(&c.to_ascii_lowercase()).or_else(|| m.default_types.get(&'*'))))
            .map(|t| ty_of(Some(t)))
            .unwrap_or(Ty::Variant);
        let s = slot(default_of(ty), ty);
        if let Some(f) = self.frame_mut() {
            f.locals.insert(name.to_ascii_lowercase(), s.clone());
        }
        Ok(s)
    }

    fn assign(&mut self, target: &Expr, value: &Expr, set: bool) -> X<()> {
        if let Expr::Call(callee, args) = target
            && let Expr::Name(name) = &**callee
            && (name.eq_ignore_ascii_case("mid") || name.eq_ignore_ascii_case("mid$"))
        {
            return self.mid_assign(args, value, set);
        }
        if !set
            && let Expr::Member(receiver, name) = target
            && matches!(name.to_ascii_lowercase().as_str(), "values" | "xvalues" | "sourcedata")
        {
            // A chart series or pivot source keeps a live Range reference, not a snapshot of cell values.
            // Resolve the receiver once so functions returning the object have no duplicate effects.
            let receiver = self.eval(receiver)?;
            let keep_ref = match (&receiver, name.to_ascii_lowercase().as_str()) {
                (Value::Object(Obj::Xl(crate::excel::XlObj::Chart(c))), "values" | "xvalues") => c.kind == crate::excel::charts::ChartKindRef::Series,
                (Value::Object(Obj::Xl(crate::excel::XlObj::InWorkbook(_, inner))), "values" | "xvalues") => {
                    matches!(inner.as_ref(), crate::excel::XlObj::Chart(c) if c.kind == crate::excel::charts::ChartKindRef::Series)
                }
                (Value::Object(Obj::Xl(crate::excel::XlObj::PivotCache(_) | crate::excel::XlObj::Pivot(_))), "sourcedata") => true,
                (Value::Object(Obj::Xl(crate::excel::XlObj::InWorkbook(_, inner))), "sourcedata") => {
                    matches!(inner.as_ref(), crate::excel::XlObj::PivotCache(_) | crate::excel::XlObj::Pivot(_))
                }
                _ => false,
            };
            let v = if keep_ref { self.eval(value)? } else { self.eval_value(value)? };
            return self.member_assign(receiver, name, Vec::new(), v, false);
        }
        let v = if set { self.eval(value)? } else { self.eval_value(value)? };
        self.assign_value(target, v, set)
    }

    fn mid_assign(&mut self, args: &[Arg], replacement: &Expr, set: bool) -> X<()> {
        if set || !(2..=3).contains(&args.len()) || args.iter().any(|a| a.name.is_some() || a.value.is_none()) {
            return Err(self.fail(compile_err("Expected Mid(string variable, start[, length]) = string")));
        }
        let target = args.first().and_then(|a| a.value.as_ref()).ok_or_else(|| self.fail(VbaError::new(449)))?;
        // Resolve the address exactly once. Leases protect addressed array elements during RHS calls.
        let (slot, _leases) = self.array_reference(target)?.ok_or_else(|| self.fail(compile_err("Mid requires a stored String or Variant variable")))?;
        if !matches!(slot.borrow().ty, Ty::String | Ty::Variant) || slot.borrow().array {
            return Err(self.fail(compile_err("Mid requires a stored String or Variant variable")));
        }
        let start = args.get(1).and_then(|a| a.value.as_ref()).ok_or_else(|| self.fail(VbaError::new(449)))?;
        let start = self.eval_value(start)?;
        let start = self.x(start.to_i32())?;
        let length = if let Some(e) = args.get(2).and_then(|a| a.value.as_ref()) {
            let value = self.eval_value(e)?;
            Some(self.x(value.to_i32())?)
        } else {
            None
        };
        let replacement = self.eval_value(replacement)?;
        let replacement = self.x(super::strings::string(&replacement))?;
        let original = self.read_slot(&slot)?;
        let original = self.x(super::strings::string(&original))?;
        let text = self.x(super::strings::mid_replace(&original, start, length, &replacement))?;
        self.store(&slot, Value::str(text), false)
    }

    fn assign_value(&mut self, target: &Expr, v: Value, set: bool) -> X<()> {
        match target {
            Expr::Name(n) => {
                let s = self.var(n)?;
                // `rng = 5` with rng a Range sets its value (the default member).
                let current = if set { s.borrow().value.clone() } else { self.read_slot(&s)? };
                if !set && let Value::Object(Obj::Class(c)) = &current {
                    let name = self.class_default(c)?;
                    return self.class_assign(c, &name, Vec::new(), v, false);
                }
                if !set
                    && let Value::Object(o) = current
                    && o.is_host()
                {
                    let r = self.model.assign_default(self.host, &o, &v);
                    return self.x(r);
                }
                self.store(&s, v, set)
            }
            Expr::Call(callee, args) => {
                let (vals, _) = self.eval_args(args)?;
                match &**callee {
                    Expr::Name(n) => {
                        if let Some(s) = self.lookup(n) {
                            let current = s.borrow().value.clone();
                            return match current {
                                Value::Array(a) => {
                                    let _ = a;
                                    self.record_array_store(&s, &vals, v, set)
                                }
                                Value::Object(Obj::Class(c)) => {
                                    let name = self.class_default(&c)?;
                                    self.class_assign(&c, &name, vals, v, set)
                                }
                                Value::Object(Obj::Dictionary(d)) => {
                                    let result = d.borrow_mut().assign("item", &vals, v, self.compare_text());
                                    self.x(result)
                                }
                                Value::Object(o) if o.is_host() => {
                                    let r = self.model.assign(self.host, &o, "item", &vals, &v);
                                    self.x(r)
                                }
                                _ => Err(self.fail(VbaError::new(13))),
                            };
                        }
                        // `Range("A1") = 5`, `Cells(1, 1) = 5`.
                        let vals = vals.into_iter().map(|v| self.deref_arg(v)).collect::<X<Vec<_>>>()?;
                        let r = self.model.assign_global(self.host, n, &vals, &v);
                        self.x(r)
                    }
                    Expr::Member(obj, m) => {
                        let o = self.eval(obj)?;
                        self.member_assign(o, m, vals, v, set)
                    }
                    Expr::WithMember(m) => {
                        let o = self.with_object()?;
                        self.member_assign(o, m, vals, v, set)
                    }
                    other => {
                        let o = self.eval(other)?;
                        self.member_assign(o, "item", vals, v, set)
                    }
                }
            }
            Expr::Member(obj, m) => {
                if let Expr::Name(modname) = &**obj
                    && self.lookup(modname).is_none()
                    && let Some(mi) = self.module_index(modname)
                    && let Some(s) = self.globals.get(mi).and_then(|g| g.get(&m.to_ascii_lowercase())).cloned()
                {
                    return self.store(&s, v, set);
                }
                let o = self.eval(obj)?;
                self.member_assign(o, m, Vec::new(), v, set)
            }
            Expr::WithMember(m) => {
                let o = self.with_object()?;
                self.member_assign(o, m, Vec::new(), v, set)
            }
            _ => Err(self.fail(compile_err("Invalid assignment target"))),
        }
    }

    fn member_assign(&mut self, o: Value, m: &str, args: Vec<Value>, v: Value, set: bool) -> X<()> {
        match o {
            Value::Record(r) => {
                let s = r.fields.get(&m.to_ascii_lowercase()).ok_or_else(|| self.fail(compile_err(format!("Unknown Type field ({m})"))))?.clone();
                if args.is_empty() { self.store(&s, v, set) } else { self.record_array_store(&s, &args, v, set) }
            }
            Value::Object(Obj::Dictionary(d)) => {
                let result = d.borrow_mut().assign(m, &args, v, self.compare_text());
                self.x(result)
            }
            Value::Object(Obj::Class(c)) => self.class_assign(&c, m, args, v, set),
            Value::Object(Obj::Com(c)) => {
                let value = if set { v } else { self.deref_arg(v)? };
                let flushed = self.model.flush(self.host);
                self.x(flushed)?;
                let r = crate::com::assign_typed(self.host, &c, m, &args, &value, set);
                self.x(r)
            }
            Value::Object(x) if x.is_host() => {
                let args = args.into_iter().map(|a| self.deref_arg(a)).collect::<X<Vec<_>>>()?;
                // A value assigned to a range property is the other range's value (`a.Value = b`).
                let v = match v {
                    Value::Object(ref o)
                        if Model::is_value(o)
                            && !(matches!(
                                &x,
                                Obj::Xl(
                                    crate::excel::XlObj::Chart(_)
                                        | crate::excel::XlObj::PivotCache(_)
                                        | crate::excel::XlObj::Pivot(_)
                                        | crate::excel::XlObj::InWorkbook(..)
                                )
                            ) && matches!(m.to_ascii_lowercase().as_str(), "values" | "xvalues" | "sourcedata")) =>
                    {
                        self.deref(v)?
                    }
                    other => other,
                };
                let watched = match &x {
                    Obj::Form(form) if form.control.is_some() && matches!(m.to_ascii_lowercase().as_str(), "value" | "text" | "listindex") => {
                        Some(form.clone())
                    }
                    _ => None,
                };
                let before = if let Some(form) = &watched {
                    let r = crate::userforms::member(self.host, form, "value", &[]);
                    Some(self.x(r)?)
                } else {
                    None
                };
                let r = self.model.assign(self.host, &x, m, &args, &v);
                self.x(r)?;
                if let Some(form) = watched {
                    let after = crate::userforms::member(self.host, &form, "value", &[]);
                    let after = self.x(after)?;
                    if before.as_ref() != Some(&after)
                        && let Some(control) = &form.control
                    {
                        self.form_event(&form.name, &format!("{control}_Change"), Vec::new())?;
                    }
                }
                Ok(())
            }
            Value::Object(Obj::Err) => match m.to_ascii_lowercase().as_str() {
                "number" => {
                    self.err.0 = self.x(v.to_i32())?;
                    Ok(())
                }
                "description" => {
                    self.err.1 = self.x(v.to_str())?;
                    Ok(())
                }
                "source" => {
                    self.err.2 = self.x(v.to_str())?;
                    Ok(())
                }
                _ => Err(self.fail(VbaError::new(438))),
            },
            Value::Nothing => Err(self.fail(VbaError::new(91))),
            _ => Err(self.fail(VbaError::new(424))),
        }
    }

    // ------------------------------------------------------------ procedures

    fn call_proc(&mut self, module: usize, proc: usize, pos: Vec<ArgVal>, named: Vec<(String, ArgVal)>) -> X<Value> {
        let instance = self.frames.last().filter(|f| f.module == module).and_then(|f| f.instance);
        self.call_proc_in(module, proc, pos, named, instance)
    }
    fn call_proc_in(&mut self, module: usize, proc: usize, pos: Vec<ArgVal>, named: Vec<(String, ArgVal)>, instance: Option<u64>) -> X<Value> {
        if self.frames.is_empty() {
            self.validate_contracts()?;
        }
        if let Some(error) = &self.initialization_error {
            return Err(self.fail(error.clone()));
        }
        if self.classes.contains(&module) && instance.is_none() {
            return Err(self.fail(VbaError::new(424)));
        }
        let prog: &'a Program = self.prog;
        let p = prog.modules.get(module).and_then(|m| m.procs.get(proc)).ok_or_else(|| self.fail(VbaError::new(35)))?;
        if self.frames.len() >= MAX_DEPTH {
            return Err(self.fail(VbaError::new(28)));
        }
        let regular = p.params.iter().filter(|q| !q.param_array).count();
        if pos.len() > regular && !p.params.iter().any(|q| q.param_array) {
            return Err(self.fail(VbaError::new(450)));
        }
        let mut frame = Frame {
            array_locks: Vec::new(),
            module,
            procedure: proc,
            is_static: p.is_static,
            instance,
            locals: HashMap::new(),
            consts: HashMap::new(),
            with: Vec::new(),
            on_error: OnErr::Off,
            handling: false,
            gosub_depth: 0,
            line: p.line,
        };
        // Bind the parameters.
        let mut pos = pos.into_iter();
        let mut pending_defaults = Vec::new();
        for q in &p.params {
            let key = q.name.to_ascii_lowercase();
            let ty = self.declared_ty(module, q.ty.as_deref())?;
            if ty == Ty::Record && (q.by_val || q.optional || q.param_array) {
                return Err(self.fail(compile_err("User-defined types require a required ByRef parameter")));
            }
            if q.param_array {
                let rest: Vec<Value> = pos.by_ref().map(|a| a.value()).collect();
                frame.locals.insert(key, slot(Value::Array(Rc::new(RefCell::new(Array::from_vec(rest, 0)))), Ty::Variant));
                continue;
            }
            let given = pos.next().or_else(|| named.iter().find(|(n, _)| n.eq_ignore_ascii_case(&q.name)).map(|(_, a)| a.clone()));
            let given = given.filter(|a| !matches!(a, ArgVal::Val(Value::Missing)));
            let given = given.map(|a| match a {
                ArgVal::ArrayRef(s, leases) if !q.by_val => {
                    frame.array_locks.extend(leases);
                    ArgVal::Ref(s)
                }
                ArgVal::ArrayRef(s, _) => ArgVal::Val(slot_value(&s)),
                other => other,
            });
            if ty == Ty::Record && q.array {
                let s = match given {
                    Some(ArgVal::Ref(s)) => s,
                    None => return Err(self.fail(VbaError::with(449, format!("Argument not optional ({})", q.name)))),
                    Some(_) => return Err(self.fail(VbaError::with(13, "A record-array parameter requires a declared ByRef array"))),
                };
                let expected = self.canonical_type(module, q.ty.as_deref())?;
                let valid = {
                    let actual = s.borrow();
                    actual.array
                        && actual.ty == Ty::Record
                        && actual.declared.as_deref().zip(expected.as_deref()).is_some_and(|(a, b)| a.eq_ignore_ascii_case(b))
                };
                if !valid {
                    return Err(self.fail(VbaError::with(13, "ByRef record-array type mismatch")));
                }
                // Alias the array slot itself: ReDim in the callee must replace caller storage.
                frame.locals.insert(key, s);
                continue;
            }
            let s = match given {
                Some(ArgVal::Ref(s)) if !q.by_val => {
                    // Distinct numeric types must not alias incompatible slots and silently narrow stores.
                    let actual = s.borrow();
                    if (matches!(ty, Ty::Single | Ty::LongLong | Ty::Byte) || matches!(actual.ty, Ty::Single | Ty::LongLong | Ty::Byte))
                        && ty != Ty::Variant
                        && (actual.ty != ty || actual.array != q.array)
                    {
                        return Err(self.fail(VbaError::with(13, "ByRef numeric argument type mismatch")));
                    }
                    drop(actual);
                    self.validate_class_type(q.ty.as_deref(), &s.borrow().value)?;
                    if q.ty.as_deref().is_some_and(|n| self.module_index(n).is_some_and(|mi| self.classes.contains(&mi)))
                        && !s.borrow().declared.as_deref().is_some_and(|n| n.eq_ignore_ascii_case(q.ty.as_deref().unwrap_or_default()))
                    {
                        return Err(self.fail(VbaError::with(13, "ByRef class/interface argument type mismatch")));
                    }
                    self.validate_record_type(module, q.ty.as_deref(), &s.borrow().value)?;
                    s
                }
                Some(a) => {
                    let v = self.cast_class(q.ty.as_deref(), a.value())?;
                    self.validate_record_type(module, q.ty.as_deref(), &v)?;
                    let v = if ty == Ty::Variant {
                        self.variant_copy(&v, true)?
                    } else {
                        coerce(ty, v).map_err(|e| self.fail(VbaError::with(e.number, format!("{} (argument {})", e.description, q.name))))?
                    };
                    let cell = slot(v, ty);
                    cell.borrow_mut().declared = self.canonical_type(module, q.ty.as_deref())?;
                    cell
                }
                None if q.optional => {
                    if let Some(d) = &q.default {
                        pending_defaults.push((key.clone(), d, ty));
                    }
                    slot(if ty == Ty::Variant && q.default.is_none() { Value::Missing } else { default_of(ty) }, ty)
                }
                None => return Err(self.fail(VbaError::with(449, format!("Argument not optional ({})", q.name)))),
            };
            frame.locals.insert(key, s);
        }
        if matches!(p.kind, ProcKind::Function | ProcKind::PropertyGet) {
            let ty = self.declared_ty(module, p.ret_ty.as_deref())?;
            let value = if ty == Ty::Record { self.new_record(module, p.ret_ty.as_deref().unwrap_or_default(), 0)? } else { default_of(ty) };
            let cell = slot(value, ty);
            cell.borrow_mut().declared = self.canonical_type(module, p.ret_ty.as_deref())?;
            frame.locals.insert(p.name.to_ascii_lowercase(), cell);
        }
        self.frames.push(frame);
        let r = (|| -> X<Value> {
            for (key, e, ty) in pending_defaults {
                let v = self.const_value(module, e)?;
                let v = self.x(coerce(ty, v))?;
                if let Some(s) = self.frames.last().and_then(|f| f.locals.get(&key)) {
                    s.borrow_mut().value = v;
                }
            }
            self.run_body(&p.body)?;
            let ret = self.frames.last().and_then(|f| f.locals.get(&p.name.to_ascii_lowercase())).map(|s| s.borrow().value.clone());
            Ok(if matches!(p.kind, ProcKind::Function | ProcKind::PropertyGet) { ret.unwrap_or(Value::Empty) } else { Value::Empty })
        })();
        self.frames.pop();
        r
    }

    fn cond(&mut self, e: &Expr) -> X<bool> {
        let v = self.eval_value(e)?;
        if matches!(v, Value::Null) {
            return Ok(false);
        }
        self.x(v.to_bool())
    }

    fn bounds(&mut self, dims: &[(Option<Expr>, Expr)]) -> X<Vec<(i64, i64)>> {
        let base = self.module().map(|m| m.option_base).unwrap_or(0);
        let mut out = Vec::new();
        for (lo, hi) in dims {
            let lo = match lo {
                Some(e) => {
                    let v = self.eval_value(e)?;
                    self.x(v.to_i64())?
                }
                None => base,
            };
            let hi = self.eval_value(hi)?;
            out.push((lo, self.x(hi.to_i64())?));
        }
        Ok(out)
    }

    fn const_bounds(&mut self, module: usize, dims: &[(Option<Expr>, Expr)]) -> X<Vec<(i64, i64)>> {
        let base = self.prog.modules.get(module).map(|m| m.option_base).unwrap_or(0);
        let mut out = Vec::new();
        for (lo, hi) in dims {
            let lo = match lo {
                Some(e) => {
                    let v = self.const_value(module, e)?;
                    self.x(v.to_i64())?
                }
                None => base,
            };
            let hi = self.const_value(module, hi)?;
            out.push((lo, self.x(hi.to_i64())?));
        }
        Ok(out)
    }

    fn new_array(&self, bounds: Vec<(i64, i64)>, ty: Ty) -> X<Value> {
        let mut a = self.x(Array::new(bounds))?;
        let d = default_of(ty);
        a.data.iter_mut().for_each(|x| *x = d.clone());
        Ok(Value::Array(Rc::new(RefCell::new(a))))
    }

    fn exec_declarations(&mut self, line: &Line, vars: &[VarDecl]) -> X<Flow> {
        for d in vars {
            let key = d.name.to_ascii_lowercase();
            // Declarations aren't executable: a Dim inside a loop doesn't reset the variable.
            if self.frames.last().is_some_and(|f| f.locals.contains_key(&key)) {
                continue;
            }
            let frame = self.frame()?;
            let persistent = frame.is_static || matches!(line.stmt, Stmt::Static(_));
            let static_key = (frame.instance, frame.module, frame.procedure, key.clone());
            if persistent && let Some(s) = self.statics.get(&static_key).cloned() {
                if let Some(f) = self.frame_mut() {
                    f.locals.insert(key, s);
                }
                continue;
            }
            if d.with_events {
                return Err(self.fail(compile_err("WithEvents is only valid at class module level")));
            }
            if let Some(s) = self.special_declaration(frame.module, d)? {
                if persistent {
                    self.statics.insert(static_key, s.clone());
                }
                if let Some(f) = self.frame_mut() {
                    f.locals.insert(key, s);
                }
                continue;
            }
            let ty = ty_of(d.ty.as_deref());
            let value = match &d.dims {
                Some(dims) if !dims.is_empty() => {
                    let b = self.bounds(dims)?;
                    self.new_array(b, ty)?
                }
                Some(_) => Value::Empty,
                None if d.new_object && d.ty.as_deref().is_some_and(|t| t.eq_ignore_ascii_case("collection")) => {
                    Value::Object(Obj::Collection(Rc::new(RefCell::new(Vec::new()))))
                }
                None => default_of(ty),
            };
            let s = if d.dims.is_some() { array_slot(value, ty) } else { slot(value, ty) };
            s.borrow_mut().dynamic_array = d.dims.as_ref().is_some_and(Vec::is_empty);
            s.borrow_mut().declared = d.ty.clone();
            if d.new_object {
                s.borrow_mut().auto_new = d.ty.clone();
            }
            if persistent {
                self.statics.insert(static_key, s.clone());
            }
            if let Some(f) = self.frame_mut() {
                f.locals.insert(key, s);
            }
        }
        Ok(Flow::Next)
    }

    fn exec_redim(&mut self, preserve: &bool, vars: &[super::ast::ArrayRedim]) -> X<Flow> {
        for (name, dims) in vars {
            let s = self.var(name)?;
            self.ensure_array_unlocked(&s)?;
            if s.borrow().array && !s.borrow().dynamic_array {
                return Err(self.fail(VbaError::new(10)));
            }
            let b = self.bounds(dims)?;
            let ty = s.borrow().ty;
            let fresh = if ty == Ty::Record {
                let name = s.borrow().declared.clone().ok_or_else(|| self.fail(VbaError::new(13)))?;
                self.record_array(self.frame()?.module, &name, b, 0)?
            } else {
                self.new_array(b, ty)?
            };
            let fresh = self.fixed_value(s.borrow().fixed_len, fresh, true)?;
            if *preserve && let (Value::Array(old), Value::Array(new)) = (s.borrow().value.clone(), &fresh) {
                let old = old.borrow();
                let mut new = new.borrow_mut();
                // Every index the old and new bounds share keeps its element.
                if old.bounds.len() == new.bounds.len() {
                    let total = old.data.len();
                    for flat in 0..total {
                        let mut rest = flat;
                        let mut idx = vec![0i64; old.bounds.len()];
                        for (k, (lo, hi)) in old.bounds.iter().enumerate().rev() {
                            let len = (hi - lo + 1).max(1) as usize;
                            if let Some(slot) = idx.get_mut(k) {
                                *slot = lo + (rest % len) as i64;
                            }
                            rest /= len;
                        }
                        if let (Ok(v), true) = (old.get(&idx), new.index(&idx).is_ok()) {
                            let _ = new.set(&idx, v);
                        }
                    }
                }
            }
            let mut v = s.borrow_mut();
            v.value = fresh;
            v.array = true;
            v.dynamic_array = true;
        }
        Ok(Flow::Next)
    }

    fn exec_select(&mut self, expr: &Expr, cases: &[(Vec<CaseTest>, Vec<Line>)], otherwise: &Option<Vec<Line>>) -> X<Flow> {
        let declared = self.expression_context(expr, 0, self.frames.len().saturating_sub(1))?;
        let v = self.eval_value(expr)?;
        let text = self.compare_text();
        for (tests, body) in cases {
            let mut hit = false;
            for t in tests {
                hit = match t {
                    CaseTest::Value(e) => {
                        let xt = self.expression_context(e, 0, self.frames.len().saturating_sub(1))?;
                        let x = self.eval_value(e)?;
                        self.x(super::ops_context::binary(BinOp::Eq, &v, &x, declared, xt, text))? == Value::Bool(true)
                    }
                    CaseTest::Range(a, b) => {
                        let at = self.expression_context(a, 0, self.frames.len().saturating_sub(1))?;
                        let bt = self.expression_context(b, 0, self.frames.len().saturating_sub(1))?;
                        let (a, b) = (self.eval_value(a)?, self.eval_value(b)?);
                        self.x(super::ops_context::binary(BinOp::Ge, &v, &a, declared, at, text))? == Value::Bool(true)
                            && self.x(super::ops_context::binary(BinOp::Le, &v, &b, declared, bt, text))? == Value::Bool(true)
                    }
                    CaseTest::Is(op, e) => {
                        let xt = self.expression_context(e, 0, self.frames.len().saturating_sub(1))?;
                        let x = self.eval_value(e)?;
                        matches!(self.x(super::ops_context::binary(*op, &v, &x, declared, xt, text))?, Value::Bool(true))
                    }
                };
                if hit {
                    break;
                }
            }
            if hit {
                return self.block(body);
            }
        }
        match otherwise {
            Some(body) => self.block(body),
            None => Ok(Flow::Next),
        }
    }

    fn exec_for(&mut self, var: &Expr, from: &Expr, to: &Expr, step: &Option<Expr>, body: &[Line]) -> X<Flow> {
        let counter_type = self.expression_context(var, 0, self.frames.len().saturating_sub(1))?;
        let step_type = step
            .as_ref()
            .map(|e| self.expression_context(e, 0, self.frames.len().saturating_sub(1)))
            .transpose()?
            .unwrap_or(super::ops_context::Declared::Numeric);
        let start = self.eval_value(from)?;
        let mut end = self.eval_value(to)?;
        let mut step = match step {
            Some(s) => self.eval_value(s)?,
            None => Value::Int(1),
        };
        if self.reference_shape(var, 0)?.is_some_and(|(ty, array, _)| ty == Ty::Single && !array) {
            end = Value::Single(self.x(end.to_single())?);
            step = Value::Single(self.x(step.to_single())?);
        }
        let (endf, stepf) = (self.x(end.to_f64())?, self.x(step.to_f64())?);
        self.assign_value(var, start, false)?;
        loop {
            let cur = self.eval_value(var)?;
            let past = if matches!(cur, Value::Currency(_) | Value::Decimal(_) | Value::LongLong(_)) {
                let order = self.x(ops::compare(&cur, &end, false))?;
                if stepf >= 0.0 { order.is_gt() } else { order.is_lt() }
            } else {
                let c = self.x(cur.to_f64())?;
                (stepf >= 0.0 && c > endf) || (stepf < 0.0 && c < endf)
            };
            if past {
                break;
            }
            match self.block(body)? {
                Flow::Next => {}
                Flow::Exit(ExitKind::For) => break,
                other => return Ok(other),
            }
            self.tick()?;
            let cur = self.eval_value(var)?;
            let next = self.x(super::ops_context::binary(BinOp::Add, &cur, &step, counter_type, step_type, false))?;
            self.assign_value(var, next, false)?;
        }
        Ok(Flow::Next)
    }

    fn exec(&mut self, line: &Line) -> X<Flow> {
        match &line.stmt {
            Stmt::FileOpen { path, number, mode, access, lock, length } => {
                let path = self.eval_value(path)?;
                let path = self.x(path.to_str())?;
                let n = self.eval_value(number)?;
                let n = self.x(n.to_i64())?;
                let length = if let Some(e) = length {
                    let v = self.eval_value(e)?;
                    Some(self.x(v.to_i64())?)
                } else {
                    None
                };
                self.file_call(json!({"op":"open","path":path,"number":n,"mode":mode,"access":access,"lock":lock,"length":length}))?;
                Ok(Flow::Next)
            }
            Stmt::FilePrint { number, items } => {
                self.file_print(number, items)?;
                Ok(Flow::Next)
            }
            Stmt::FileWrite { number, items } => {
                self.file_write(number, items)?;
                Ok(Flow::Next)
            }
            Stmt::FileInput { number, targets } => {
                self.file_input(number, targets)?;
                Ok(Flow::Next)
            }
            Stmt::FileWidth(number, width) => {
                self.file_width(number, width)?;
                Ok(Flow::Next)
            }
            Stmt::FileLineInput { number, target } => {
                self.file_line_input(number, target)?;
                Ok(Flow::Next)
            }
            Stmt::FileClose(numbers) => {
                if numbers.is_empty() {
                    self.file_call(json!({"op":"close","all":true}))?;
                }
                for e in numbers {
                    let v = self.eval_value(e)?;
                    let n = self.x(v.to_i64())?;
                    self.file_call(json!({"op":"close","number":n}))?;
                }
                Ok(Flow::Next)
            }
            Stmt::FileSeek(n, p) => {
                let n = self.eval_value(n)?;
                let n = self.x(n.to_i64())?;
                let p = self.eval_value(p)?;
                let p = self.x(p.to_i64())?;
                self.file_call(json!({"op":"seek","number":n,"position":p}))?;
                Ok(Flow::Next)
            }
            Stmt::FileLock { unlock, number, range } => {
                self.file_lock(*unlock, number, range.as_ref())?;
                Ok(Flow::Next)
            }
            Stmt::FileTransfer { write, number, position, target } => {
                self.file_transfer(*write, number, position.as_ref(), target)?;
                Ok(Flow::Next)
            }
            Stmt::Dim(vars) | Stmt::Static(vars) => self.exec_declarations(line, vars),
            Stmt::RaiseEvent(name, args) => {
                self.raise_event(name, args)?;
                Ok(Flow::Next)
            }
            Stmt::ReDim { preserve, vars } => self.exec_redim(preserve, vars),
            Stmt::Const(list) => {
                let module = self.frame()?.module;
                for (name, e) in list {
                    let scope = self
                        .frames
                        .last()
                        .and_then(|f| self.prog.modules.get(f.module).and_then(|m| m.procs.get(f.procedure)))
                        .map(|p| p.name.clone())
                        .unwrap_or_default();
                    let v = self.typed_const_value(module, &scope, name, e)?;
                    if let Some(f) = self.frame_mut() {
                        f.consts.insert(name.to_ascii_lowercase(), v);
                    }
                }
                Ok(Flow::Next)
            }
            Stmt::AlignSet { right, target, value } => {
                self.align_set(*right, target, value)?;
                Ok(Flow::Next)
            }
            Stmt::Assign { target, value, set } => {
                self.assign(target, value, *set)?;
                Ok(Flow::Next)
            }
            Stmt::Call(callee, args) => {
                match callee {
                    Expr::Name(n) => {
                        if let Some((m, p)) = self.find_proc(n) {
                            let (pos, named) = self.proc_args(args)?;
                            self.call_proc(m, p, pos, named)?;
                        } else if args.is_empty() && self.lookup(n).is_some() {
                            return Err(self.fail(compile_err(format!("Expected Sub, Function, or Property ({n})"))));
                        } else {
                            self.call_expr(callee, args)?;
                        }
                    }
                    other => {
                        if args.is_empty() {
                            self.eval(other)?;
                        } else {
                            self.call_expr(other, args)?;
                        }
                    }
                }
                Ok(Flow::Next)
            }
            Stmt::If { branches, otherwise } => {
                for (c, body) in branches {
                    if self.cond(c)? {
                        return self.block(body);
                    }
                }
                match otherwise {
                    Some(body) => self.block(body),
                    None => Ok(Flow::Next),
                }
            }
            Stmt::Select { expr, cases, otherwise } => self.exec_select(expr, cases, otherwise),
            Stmt::For { var, from, to, step, body } => self.exec_for(var, from, to, step, body),
            Stmt::ForEach { var, collection, body } => {
                let c = self.eval(collection)?;
                let _lease = match &c {
                    Value::Array(a) => Some(ArrayLease::new(a)),
                    _ => None,
                };
                let items: Vec<Value> = match c {
                    Value::Array(a) => a.borrow().data.clone(),
                    Value::Object(o) if o.is_host() => {
                        let r = self.model.items(self.host, &o);
                        self.x(r)?
                    }
                    Value::Object(Obj::Collection(c)) => c.borrow().iter().map(|(_, v)| v.clone()).collect(),
                    Value::Object(Obj::Dictionary(d)) => d.borrow().entries.iter().map(|(k, _)| k.clone()).collect(),
                    Value::Nothing => return Err(self.fail(VbaError::new(91))),
                    _ => return Err(self.fail(VbaError::new(424))),
                };
                for item in items {
                    let set = matches!(item, Value::Object(_));
                    self.assign_value(var, item, set)?;
                    match self.block(body)? {
                        Flow::Next => {}
                        Flow::Exit(ExitKind::For) => break,
                        other => return Ok(other),
                    }
                    self.tick()?;
                }
                Ok(Flow::Next)
            }
            Stmt::Do { pre, post, body } => {
                loop {
                    if let Some((until, c)) = pre
                        && self.cond(c)? == *until
                    {
                        break;
                    }
                    match self.block(body)? {
                        Flow::Next => {}
                        Flow::Exit(ExitKind::Do) => break,
                        other => return Ok(other),
                    }
                    if let Some((until, c)) = post
                        && self.cond(c)? == *until
                    {
                        break;
                    }
                    self.tick()?;
                }
                Ok(Flow::Next)
            }
            Stmt::While { cond, body } => {
                while self.cond(cond)? {
                    match self.block(body)? {
                        Flow::Next => {}
                        other => return Ok(other),
                    }
                    self.tick()?;
                }
                Ok(Flow::Next)
            }
            Stmt::Exit(k) => {
                if matches!(k, ExitKind::Sub | ExitKind::Function | ExitKind::Property) {
                    self.err = (0, String::new(), String::new());
                }
                Ok(Flow::Exit(*k))
            }
            Stmt::With { object, body } => {
                let shape = self.expression_shape(object, 0)?;
                let o = self.eval(object)?;
                if let Some(f) = self.frame_mut() {
                    f.with.push((o, shape));
                }
                let r = self.block(body);
                if let Some(f) = self.frame_mut() {
                    f.with.pop();
                }
                r
            }
            Stmt::OnError(on) => {
                self.err = (0, String::new(), String::new());
                if let Some(f) = self.frame_mut() {
                    f.on_error = match on {
                        OnError::ResumeNext => OnErr::ResumeNext,
                        OnError::GoTo(l) => OnErr::GoTo(l.clone()),
                        OnError::GoToZero => OnErr::Off,
                    };
                }
                Ok(Flow::Next)
            }
            Stmt::OnBranch { selector, labels, gosub } => {
                let value = self.eval_value(selector)?;
                let n = self.x(value.to_i16())?;
                if !(0..=255).contains(&n) {
                    return Err(self.fail(VbaError::new(5)));
                }
                if n == 0 {
                    return Ok(Flow::Next);
                }
                let Some(label) = labels.get(n as usize - 1) else { return Ok(Flow::Next) };
                if *gosub { self.gosub(label) } else { Ok(Flow::GoTo(label.clone())) }
            }
            Stmt::GoTo(l) => Ok(Flow::GoTo(l.clone())),
            Stmt::GoSub(l) => self.gosub(l),
            Stmt::Return => {
                if self.frame()?.gosub_depth > 0 {
                    Ok(Flow::Return)
                } else {
                    Err(self.fail(VbaError::new(3)))
                }
            }
            Stmt::Label(_) => Ok(Flow::Next),
            Stmt::Resume | Stmt::ResumeNext => {
                if !self.frames.last().is_some_and(|f| f.handling) {
                    return Err(self.fail(VbaError::new(20)));
                }
                Ok(if matches!(line.stmt, Stmt::Resume) { Flow::Resume } else { Flow::ResumeNext })
            }
            Stmt::ResumeLabel(l) => {
                if !self.frames.last().is_some_and(|f| f.handling) {
                    return Err(self.fail(VbaError::new(20)));
                }
                Ok(Flow::ResumeLabel(l.clone()))
            }
            Stmt::Erase(names) => {
                for n in names {
                    let s = self.var(n)?;
                    self.erase_array(&s)?;
                }
                Ok(Flow::Next)
            }
            Stmt::Print(items) => {
                let mut parts = Vec::new();
                for e in items {
                    let v = self.eval_value(e)?;
                    parts.push(self.x(v.to_str())?);
                }
                self.log(&parts.join(" "))?;
                Ok(Flow::Next)
            }
            Stmt::Stop if self.debugger.is_some() => Ok(Flow::Next),
            Stmt::Stop | Stmt::End => Ok(Flow::End),
        }
    }
}

fn num_literal(n: f64, int: bool) -> Value {
    if int { super::value::int_value(n) } else { Value::Double(n) }
}

impl Program {
    /// Parses the modules; one that doesn't compile is left out and remembered.
    pub fn new(modules: &[(String, String)]) -> Program {
        let mut p = Program { modules: Vec::new(), broken: Vec::new() };
        for (name, src) in modules {
            match super::parser::parse_module(name, src) {
                Ok(m) => p.modules.push(m),
                Err((line, why)) => p.broken.push((name.clone(), line, why)),
            }
        }
        // Resolve public module names before checking use-site type characters.
        let mut external = std::collections::BTreeMap::new();
        for m in &p.modules {
            for (d, public) in &m.vars {
                if *public {
                    let ty = d.ty.clone().unwrap_or_else(|| "Variant".into());
                    external.insert(format!("{}.{}", m.name.to_ascii_lowercase(), d.name.to_ascii_lowercase()), ty.clone());
                    external.entry(d.name.to_ascii_lowercase()).and_modify(|v| *v = "ambiguous".into()).or_insert(ty);
                }
            }
            for proc in &m.procs {
                if proc.public {
                    let ty = proc.ret_ty.clone().unwrap_or_else(|| "Variant".into());
                    external.insert(format!("{}.{}", m.name.to_ascii_lowercase(), proc.name.to_ascii_lowercase()), ty.clone());
                    external.entry(proc.name.to_ascii_lowercase()).and_modify(|v| *v = "ambiguous".into()).or_insert(ty);
                }
            }
            for (name, _, public) in &m.consts {
                if *public {
                    let ty = m.const_types.get(&format!(".{}", name.to_ascii_lowercase())).cloned().unwrap_or_else(|| "Variant".into());
                    external.insert(format!("{}.{}", m.name.to_ascii_lowercase(), name.to_ascii_lowercase()), ty.clone());
                    external.entry(name.to_ascii_lowercase()).and_modify(|v| *v = "ambiguous".into()).or_insert(ty);
                }
            }
        }
        for m in &mut p.modules {
            if let Some((_, source)) = modules.iter().find(|(name, _)| name == &m.name)
                && let Err((line, why)) = super::parser::audit_project_module(m, source, &external)
            {
                p.broken.push((m.name.clone(), line, why));
            }
        }
        p
    }
}

mod state;

mod classes;

mod documents;

#[cfg(test)]
mod date_random_tests;

#[cfg(test)]
mod trio_tests;

mod align;

mod record_image;

#[cfg(test)]
mod file_lock_tests;
mod text_io;

#[cfg(test)]
mod text_io_tests;
