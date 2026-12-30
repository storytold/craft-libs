//! `test/replay-count`: a test that says a memoized view did not run again, and fails under the replay audit.
//!
//! CI runs the tests of the interface crates a second time with `CRAFT_UI_AUDIT_REPLAY=1`. A memoized view that would
//! replay then runs for real as well, so that its run can be compared with the replay, and a counter in the view counts
//! that run. A test that expects the same count after more frames holds without the audit alone.
//!
//! The rule follows a counter in the body of the function or closure that `MemoView::new(..)` gets, when it is a static, a
//! `thread_local!` or a local of the test. It reports `assert_eq!` of the count with a local that holds an earlier count,
//! when the test surely runs a frame between the two: with a method of the test kit's `Fixture` or `Frames`, with
//! `Context::run_ui`, or with a function or a closure of the file that does so. A frame that a method of another type or a
//! function of another file runs is not seen.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use proc_macro2::{TokenStream, TokenTree};
use quote::ToTokens as _;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{Block, Expr, ExprBinary, ExprCall, ExprClosure, ExprMethodCall, Item, ItemFn, Local, Macro, Pat, PatIdent, PatType, Signature, Type};

use super::{
    CLOSURES_DEEP, LocalClosure, LocalId, REPLAY_COUNT, Scope, Words, evaluated_macro_args, finding, has_std_mem, is_drop, is_test_fn, macro_args,
    peel,
};
use crate::report::Finding;
use crate::time_bounds::bound_name;

/// The types of `craft_ui::testing` that run frames.
const KIT: [&str; 2] = ["Fixture", "Frames"];
/// The methods of [`KIT`] that run at least one frame.
const FRAMES: &[&str] = &[
    "access",
    "chord",
    "click",
    "click_at",
    "drag",
    "drag_at",
    "drag_at_pausing",
    "drag_hold_at",
    "frame",
    "frame_clipped_shapes",
    "frame_closing",
    "frame_held",
    "frame_in_viewport",
    "frame_shapes",
    "frame_shapes_with",
    "frame_through",
    "frame_without_input",
    "idle",
    "key",
    "press",
    "release",
    "release_at",
    "settle",
    "type_key",
    "type_text",
];
/// The methods of [`KIT`] without an argument that return the same value and may run no frame.
const SETUP: [&str; 3] = ["probe_purity", "record_paint", "run_injected"];

/// The findings of a file with test code.
pub(super) fn check(tree: &syn::File) -> Vec<Finding> {
    let mut file = Functions::default();
    file.visit_file(tree);
    let counters: HashMap<&str, HashSet<Counter>> = file.found.iter().map(|f| (f.name.as_str(), file.counters_of(f))).collect();
    if counters.values().all(HashSet::is_empty) {
        return Vec::new();
    }
    let kit = file.kit(has_std_mem(tree));
    let mut findings = Vec::new();
    for test in file.found.iter().filter(|function| function.test) {
        let reached = file.reached(test);
        if reached.iter().any(|function| function.asks_audit()) {
            continue;
        }
        let counters: HashSet<Counter> = reached.iter().filter_map(|function| counters.get(function.name.as_str())).flatten().cloned().collect();
        if counters.is_empty() {
            continue;
        }
        let mut counts = Counts::new(counters, &kit, test.depth);
        counts.visit_block(test.block);
        findings.append(&mut counts.findings);
    }
    findings
}

struct Function<'a> {
    name: String,
    test: bool,
    /// How many modules of the file are around it.
    depth: usize,
    sig: &'a Signature,
    block: &'a Block,
    words: Words,
}

impl Function<'_> {
    fn asks_audit(&self) -> bool {
        self.words.has("in_audit_run") || self.words.has("audit_replays") && may_turn_off(self.block.to_token_stream())
    }
}

/// Whether tokens name `audit_replays` other than in a call that turns the audit on, `audit_replays(&ctx, true)`.
fn may_turn_off(tokens: TokenStream) -> bool {
    let mut tokens = tokens.into_iter().peekable();
    while let Some(token) = tokens.next() {
        match token {
            TokenTree::Ident(name) if name == "audit_replays" => {
                let Some(TokenTree::Group(args)) = tokens.peek() else { return true };
                let mut args: Vec<TokenTree> = args.stream().into_iter().collect();
                args.pop_if(|last| matches!(last, TokenTree::Punct(_)));
                if !matches!(args.last(), Some(TokenTree::Ident(on)) if on == "true") {
                    return true;
                }
            }
            TokenTree::Group(group) if may_turn_off(group.stream()) => return true,
            _ => {}
        }
    }
    false
}

/// A counter: the name of the cell or atomic, and the field of its value that counts, if the value has fields.
type Counter = (String, Option<String>);

/// The functions of a file.
#[derive(Default)]
struct Functions<'a> {
    found: Vec<Function<'a>>,
    /// The structs that the file declares itself.
    structs: HashSet<String>,
    /// The modules whose code is in the file.
    modules: HashSet<String>,
    /// How many of them are around the current item.
    depth: usize,
}

impl<'ast> Visit<'ast> for Functions<'ast> {
    fn visit_item_fn(&mut self, f: &'ast ItemFn) {
        self.found.push(Function {
            name: f.sig.ident.to_string(),
            test: is_test_fn(&f.attrs),
            depth: self.depth,
            sig: &f.sig,
            block: &f.block,
            words: Words::of(f.block.to_token_stream()),
        });
        visit::visit_item_fn(self, f);
    }

    fn visit_item_struct(&mut self, item: &'ast syn::ItemStruct) {
        self.structs.insert(item.ident.to_string());
    }

    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        if module.content.is_some() {
            self.modules.insert(module.ident.to_string());
        }
        self.depth += 1;
        visit::visit_item_mod(self, module);
        self.depth -= 1;
    }
}

/// What runs frames in a file.
struct Kit {
    /// Those of [`KIT`] that are not a struct of the file.
    types: Vec<&'static str>,
    /// The modules whose code is in the file.
    modules: HashSet<String>,
    /// The functions of the file that return one of them.
    makers: HashSet<String>,
    /// The functions of the file that run a frame.
    runners: HashSet<String>,
    /// What [`has_std_mem`] says of the file.
    std_mem: bool,
}

impl Kit {
    /// Whether a type is one of the test kit, or a reference to one.
    fn has(&self, ty: &Type) -> bool {
        match ty {
            Type::Reference(ty) => self.has(&ty.elem),
            Type::Path(ty) => ty.path.segments.last().is_some_and(|name| self.types.iter().any(|kit| name.ident == kit)),
            _ => false,
        }
    }
}

impl<'a> Functions<'a> {
    /// The names of the functions for which `holds`. Of two functions with one name, both have to.
    fn names(&self, holds: impl Fn(&Function<'a>) -> bool) -> HashSet<String> {
        let (is, is_not): (Vec<_>, Vec<_>) = self.found.iter().partition(|function| holds(function));
        let is_not: HashSet<&str> = is_not.iter().map(|function| function.name.as_str()).collect();
        is.iter().filter(|function| !is_not.contains(function.name.as_str())).map(|function| function.name.clone()).collect()
    }

    /// What runs frames in the file.
    fn kit(&self, std_mem: bool) -> Kit {
        let types = KIT.into_iter().filter(|name| !self.structs.contains(*name)).collect();
        let mut kit = Kit { types, modules: self.modules.clone(), makers: HashSet::new(), runners: HashSet::new(), std_mem };
        kit.makers = self.names(|function| matches!(&function.sig.output, syn::ReturnType::Type(_, ty) if kit.has(ty)));
        loop {
            let runners = self.names(|function| {
                let mut counts = Counts::new(HashSet::new(), &kit, function.depth);
                counts.visit_signature(function.sig);
                counts.visit_block(function.block);
                counts.frames > 0
            });
            if runners.len() == kit.runners.len() {
                return kit;
            }
            kit.runners = runners;
        }
    }

    /// The function and those of the file that it names, also through one another.
    fn reached<'s>(&'s self, from: &'s Function<'a>) -> Vec<&'s Function<'a>> {
        let mut names = HashSet::from([from.name.as_str()]);
        let mut reached = vec![from];
        let mut at = 0;
        while let Some(function) = reached.get(at).copied() {
            let named = self.found.iter().filter(|other| function.words.has(&other.name));
            reached.extend(named.filter(|other| names.insert(other.name.as_str())));
            at += 1;
        }
        reached
    }

    /// The counters in the views that a function shows by itself.
    fn counters_of(&self, function: &Function<'a>) -> HashSet<Counter> {
        let mut views = Views::default();
        views.visit_block(function.block);
        let mut counters = Counters::default();
        for view in &views.closures {
            counters.visit_expr(view);
        }
        for view in self.found.iter().filter(|other| views.named.contains(&other.name)) {
            counters.visit_block(view.block);
        }
        counters.found
    }
}

/// The functions and closures that `MemoView::new(..)` gets.
#[derive(Default)]
struct Views {
    named: HashSet<String>,
    closures: Vec<Expr>,
}

impl<'ast> Visit<'ast> for Views {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        visit::visit_expr_call(self, call);
        let Expr::Path(path) = &*call.func else { return };
        let names: Vec<String> = path.path.segments.iter().map(|segment| segment.ident.to_string()).collect();
        if !matches!(names.as_slice(), [.., view, new] if view == "MemoView" && new == "new") {
            return;
        }
        match call.args.iter().nth(2) {
            Some(Expr::Path(view)) => self.named.extend(view.path.segments.last().map(|name| name.ident.to_string())),
            Some(Expr::Closure(view)) => self.closures.push((*view.body).clone()),
            _ => {}
        }
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        for arg in evaluated_macro_args(mac) {
            Views::visit_expr(self, &arg);
        }
    }
}

/// What a view adds one to in each run, outside a condition.
#[derive(Default)]
struct Counters {
    found: HashSet<Counter>,
    /// The locals of the view, with the locals and statics that each one comes from.
    from: HashMap<String, HashSet<String>>,
}

/// The counter that an expression changes: `RUNS`, `*runs`, `panel.1`.
fn counter(expr: &Expr) -> Option<Counter> {
    match peel(expr) {
        Expr::Path(path) => Some((path.path.segments.last()?.ident.to_string(), None)),
        Expr::MethodCall(call) => counter(&call.receiver),
        Expr::Field(field) => {
            let (name, outer) = counter(&field.base)?;
            Some((name, outer.or_else(|| Some(field.member.to_token_stream().to_string()))))
        }
        _ => None,
    }
}

/// The locals and statics that an expression names.
#[derive(Default)]
struct Variables(HashSet<String>);

impl Variables {
    fn of(expr: &Expr) -> HashSet<String> {
        let mut variables = Self::default();
        variables.visit_expr(expr);
        variables.0
    }
}

impl<'ast> Visit<'ast> for Variables {
    fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
        let Some(name) = e.path.segments.last().map(|name| name.ident.to_string()) else { return };
        let fixed = !name.contains(char::is_lowercase);
        // `Some` and `Cell::get` are none.
        if fixed || e.path.segments.len() == 1 && !name.starts_with(char::is_uppercase) {
            self.0.insert(name);
        }
    }
}

impl Counters {
    /// Notes what the locals of a pattern come from.
    fn bind(&mut self, pat: &Pat, value: &Expr) {
        if let (Pat::Tuple(names), Expr::Tuple(values)) = (pat, value) {
            names.elems.iter().zip(&values.elems).for_each(|(name, value)| self.bind(name, value));
            return;
        }
        let mut from = Variables::of(value);
        let further: Vec<String> = from.iter().filter_map(|name| self.from.get(name)).flatten().cloned().collect();
        from.extend(further);
        for name in Words::of(pat.to_token_stream()).idents {
            self.from.insert(name, from.clone());
        }
    }

    /// Whether a value is one more than what `cell` held: `RUNS.get() + 1`, or `runs + 1` with `runs` from that cell.
    fn adds_one(&self, value: &Expr, cell: &str) -> bool {
        let Expr::Binary(sum) = peel(value) else { return false };
        let one = matches!(sum.op, syn::BinOp::Add(_)) && is_one(&sum.right.to_token_stream().to_string());
        let is_cell = |name: &String| name == cell || self.from.get(cell).is_some_and(|from| from.contains(name));
        one && Variables::of(&sum.left).iter().any(|name| is_cell(name) || self.from.get(name).is_some_and(|from| from.iter().any(is_cell)))
    }

    /// The parts of the new value of `cell` that are one more than before: the fields of a tuple or a struct, or all of it.
    fn one_more(&self, value: &Expr, cell: &str) -> Vec<Option<String>> {
        match peel(value) {
            Expr::Tuple(tuple) => {
                let more = tuple.elems.iter().enumerate().filter(|(_, elem)| self.adds_one(elem, cell));
                more.map(|(at, _)| Some(at.to_string())).collect()
            }
            Expr::Struct(value) => {
                let more = value.fields.iter().filter(|field| self.adds_one(&field.expr, cell));
                more.map(|field| Some(field.member.to_token_stream().to_string())).collect()
            }
            value if self.adds_one(value, cell) => vec![None],
            _ => Vec::new(),
        }
    }
}

/// Whether a literal is the integer 1, also with a type, as in `1_usize`.
fn is_one(literal: &str) -> bool {
    !literal.contains('.') && literal.split(|c: char| !c.is_ascii_digit()).next() == Some("1")
}

impl<'ast> Visit<'ast> for Counters {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_local(&mut self, local: &'ast Local) {
        visit::visit_local(self, local);
        if let Some(init) = &local.init {
            self.bind(&local.pat, &init.expr);
        }
    }

    // A run in a branch, a loop or a closure is not one for each run of the view.
    fn visit_expr_if(&mut self, _: &'ast syn::ExprIf) {}
    fn visit_expr_match(&mut self, _: &'ast syn::ExprMatch) {}
    fn visit_expr_for_loop(&mut self, _: &'ast syn::ExprForLoop) {}
    fn visit_expr_while(&mut self, _: &'ast syn::ExprWhile) {}
    fn visit_expr_loop(&mut self, _: &'ast syn::ExprLoop) {}
    fn visit_expr_closure(&mut self, _: &'ast ExprClosure) {}

    fn visit_expr_binary(&mut self, e: &'ast ExprBinary) {
        if matches!(e.op, syn::BinOp::AddAssign(_)) && is_one(&e.right.to_token_stream().to_string()) {
            self.found.extend(counter(&e.left));
        }
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        let Some(first) = call.args.first() else { return visit::visit_expr_method_call(self, call) };
        let counts: Vec<Option<String>> = match call.method.to_string().as_str() {
            "set" => counter(&call.receiver).map(|(cell, _)| self.one_more(first, &cell)).unwrap_or_default(),
            "fetch_add" if is_one(&first.to_token_stream().to_string()) => vec![None],
            // `RUNS.with(|runs| runs.set(runs.get() + 1))`
            "with" | "with_borrow_mut" => {
                let mut inner = Self { found: HashSet::new(), from: self.from.clone() };
                if let Expr::Closure(closure) = first {
                    closure.inputs.iter().for_each(|cell| inner.bind(cell, &call.receiver));
                    inner.visit_expr(&closure.body);
                }
                inner.found.into_iter().map(|(_, field)| field).collect()
            }
            _ => Vec::new(),
        };
        if counts.is_empty() {
            visit::visit_expr_method_call(self, call);
        } else if let Some((name, outer)) = counter(&call.receiver) {
            self.found.extend(counts.into_iter().map(|field| (name.clone(), outer.clone().or(field))));
        }
    }
}

/// Which field an expression reads when it is the plain value of a cell or an atomic, or a field of it: none for
/// `RUNS.get()` and `RUNS.with(|runs| runs.get())`, `1` for `PANEL.with(Cell::get).1`. `RUNS.get() + 1` is another number.
fn read_field(expr: &Expr) -> Option<Option<String>> {
    match peel(expr) {
        Expr::Field(field) => {
            let outer = read_field(&field.base)?;
            Some(outer.or_else(|| Some(field.member.to_token_stream().to_string())))
        }
        Expr::MethodCall(call) => match call.method.to_string().as_str() {
            "get" | "load" | "borrow" => Some(None),
            "with" | "with_borrow" => match call.args.first()? {
                Expr::Path(_) => Some(None),
                Expr::Closure(closure) => read_field(&closure.body).or_else(|| counter(&closure.body).map(|(_, field)| field)),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

/// What a local holds.
#[derive(Clone, Copy, PartialEq)]
enum Held {
    /// A `Fixture` or `Frames`.
    Kit,
    /// A closure that runs a frame.
    Runner,
    Other,
}

/// The locals that hold an earlier count, with what each one read and the frames before it.
type Before = HashMap<LocalId, (Counter, usize)>;

/// Follows a test's counts from a `let` to an assertion.
struct Counts<'a> {
    counters: HashSet<Counter>,
    kit: &'a Kit,
    /// How many modules of the file are around the function.
    depth: usize,
    scope: Scope,
    locals: HashMap<LocalId, Held>,
    /// The closures that a `let` gave a local, which run where the test calls them.
    closures: HashMap<LocalId, Rc<LocalClosure<Before>>>,
    /// How many of them are read where the function names them, one in another.
    running: usize,
    before: Before,
    /// The calls so far that ran a frame.
    frames: usize,
    /// Whether the body of the last closure runs a frame.
    closure_runs: bool,
    findings: Vec<Finding>,
}

impl<'a> Counts<'a> {
    /// For the body of a function inside `depth` modules of the file.
    fn new(counters: HashSet<Counter>, kit: &'a Kit, depth: usize) -> Self {
        Self {
            counters,
            kit,
            depth,
            scope: Scope::default(),
            locals: HashMap::new(),
            closures: HashMap::new(),
            running: 0,
            before: HashMap::new(),
            frames: 0,
            closure_runs: false,
            findings: Vec::new(),
        }
    }

    /// Whether a path names one of `functions` of the file: by its name, unless a local has that name too, or through the
    /// modules in the file. A `super` in the outermost module is in another file.
    fn names_one_of(&self, path: &syn::Path, functions: &HashSet<String>) -> bool {
        let mut names: Vec<String> = path.segments.iter().map(|segment| segment.ident.to_string()).collect();
        let Some(name) = names.pop().filter(|name| functions.contains(name)) else { return false };
        if names.is_empty() {
            return !self.scope.has(&name);
        }
        let above = names.iter().filter(|module| *module == "super").count();
        above <= self.depth && names.iter().all(|module| module == "self" || module == "super" || self.kit.modules.contains(module))
    }

    /// The local that a path names, if it is a name alone.
    fn named(&self, path: &syn::Path) -> Option<LocalId> {
        Some(self.scope.local(&path.get_ident()?.to_string()))
    }

    /// What an expression gives a local.
    fn held(&self, value: &Expr) -> Held {
        match peel(value) {
            Expr::Path(path) => self.named(&path.path).and_then(|local| self.locals.get(&local)).copied().unwrap_or(Held::Other),
            Expr::Closure(_) if self.closure_runs => Held::Runner,
            Expr::Call(call) => {
                let Expr::Path(path) = &*call.func else { return Held::Other };
                let of_kit = path.path.segments.iter().nth_back(1).is_some_and(|ty| self.kit.types.iter().any(|kit| ty.ident == kit));
                if of_kit || self.names_one_of(&path.path, &self.kit.makers) { Held::Kit } else { Held::Other }
            }
            value @ Expr::MethodCall(_) if self.is_kit(value) => Held::Kit,
            _ => Held::Other,
        }
    }

    /// Whether an expression is a `Fixture` or `Frames`, also through the methods that set it up: `fixture.room(size)`. A
    /// method without an argument, such as `fixture.data()`, gives something else unless it is one of [`FRAMES`] or [`SETUP`].
    fn is_kit(&self, expr: &Expr) -> bool {
        match peel(expr) {
            Expr::MethodCall(call) => {
                self.is_kit(&call.receiver) && (!call.args.is_empty() || FRAMES.iter().chain(&SETUP).any(|same| call.method == same))
            }
            expr => self.held(expr) == Held::Kit,
        }
    }

    /// Whether a method call runs a frame.
    fn runs(&self, call: &ExprMethodCall) -> bool {
        if call.method == "run_ui" {
            return call.args.len() == 2;
        }
        let none = call.method == "idle" && call.args.first().is_some_and(|frames| frames.to_token_stream().to_string() == "0");
        !none && FRAMES.iter().any(|frame| call.method == frame) && self.is_kit(&call.receiver)
    }

    /// What an expression reads when that is a counter, or a whole value with a counter in it.
    fn read(&self, expr: &Expr) -> Option<Counter> {
        let read = read_field(expr)?;
        let words = Words::of(expr.to_token_stream());
        let (name, _) = self.counters.iter().find(|(name, field)| words.has(name) && (read.is_none() || read == *field))?;
        Some((name.clone(), read))
    }

    fn bind(&mut self, pat: &Pat, value: &Expr) {
        if let (Pat::Tuple(names), Expr::Tuple(values)) = (pat, value) {
            // Which of the closures in a tuple runs a frame is not known.
            self.closure_runs = false;
            names.elems.iter().zip(&values.elems).for_each(|(name, value)| self.bind(name, value));
        } else if let Some(name) = bound_name(pat) {
            // The value names what was there before the new local.
            let closure = match peel(value) {
                Expr::Closure(closure) => Some(LocalClosure::new(closure, &self.scope, &self.before)),
                _ => None,
            };
            let (count, held) = (self.read(value), self.held(value));
            let of_kit = matches!(pat, Pat::Type(pat) if self.kit.has(&pat.ty));
            let local = self.scope.declare(&name);
            self.give(local.clone(), count, if of_kit { Held::Kit } else { held });
            if let Some(closure) = closure {
                self.closures.insert(local, closure);
            }
        } else {
            Counts::visit_pat(self, pat);
        }
    }

    /// Notes that a local has a new value, with the counter that the value is of.
    fn give(&mut self, local: LocalId, count: Option<Counter>, held: Held) {
        match count {
            Some(counter) => _ = self.before.insert(local.clone(), (counter, self.frames)),
            None => _ = self.before.remove(&local),
        }
        self.closures.remove(&local);
        self.locals.insert(local, held);
    }

    /// Reads the closure in the local `name` once more, with the counts where the test names it. `calls`: the test calls it
    /// there, so its frames run. Another function that gets it may not call it.
    fn run(&mut self, name: &str, calls: bool) {
        let Some(local) = self.closures.get(&self.scope.local(name)).cloned() else { return };
        if self.running == CLOSURES_DEEP {
            return;
        }
        let LocalClosure { closure, names, copies } = &*local;
        let outer = std::mem::replace(&mut self.scope.names, names.clone());
        let around = copies.clone().map(|copies| std::mem::replace(&mut self.before, copies));
        let (locals, frames, closure_runs) = (self.locals.clone(), self.frames, self.closure_runs);
        self.running += 1;
        visit::visit_expr_closure(self, closure);
        self.running -= 1;
        if let Some(before) = around {
            self.before = before;
        }
        self.scope.names = outer;
        self.locals = locals;
        if !calls {
            self.frames = frames;
        }
        self.closure_runs = closure_runs;
    }

    /// Reads code whose patterns bind names for that code alone.
    fn scoped(&mut self, read: impl FnOnce(&mut Self)) {
        let outer = self.scope.names.clone();
        read(self);
        self.scope.names = outer;
    }

    /// Notes that a local can have another value now, which this rule does not follow.
    fn change(&mut self, local: &Expr) {
        if let Expr::Path(path) = peel(local)
            && let Some(local) = self.named(&path.path)
        {
            self.before.remove(&local);
        }
    }
}

impl<'ast> Visit<'ast> for Counts<'_> {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_block(&mut self, block: &'ast Block) {
        let (outer, locals, closures) = (self.scope.names.clone(), self.locals.clone(), self.closures.clone());
        let declared = self.scope.declared;
        visit::visit_block(self, block);
        self.scope.names = outer;
        // The locals of the block end with it.
        self.locals.retain(|local, _| local.1 <= declared);
        self.before.retain(|local, _| local.1 <= declared);
        // `{ fixture = mount(); }` gives a local from outside the block its type for good. The block of a branch may not run,
        // so what takes the type or a closure away does not count after it.
        self.closures = closures;
        for (local, held) in locals {
            if self.locals.get(&local) != Some(&Held::Kit) {
                self.locals.insert(local, held);
            }
        }
    }

    /// The names of `if let` are those of the condition and the first branch.
    fn visit_expr_if(&mut self, e: &'ast syn::ExprIf) {
        self.scoped(|counts| {
            counts.visit_expr(&e.cond);
            counts.visit_block(&e.then_branch);
        });
        if let Some((_, other)) = &e.else_branch {
            self.visit_expr(other);
        }
    }

    fn visit_expr_while(&mut self, e: &'ast syn::ExprWhile) {
        self.scoped(|counts| visit::visit_expr_while(counts, e));
    }

    fn visit_expr_for_loop(&mut self, e: &'ast syn::ExprForLoop) {
        self.visit_expr(&e.expr);
        self.scoped(|counts| {
            counts.visit_pat(&e.pat);
            counts.visit_block(&e.body);
        });
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        self.scoped(|counts| visit::visit_arm(counts, arm));
    }

    /// The frames of a closure run where the test calls it, if it does.
    fn visit_expr_closure(&mut self, closure: &'ast ExprClosure) {
        let (outer, locals, frames) = (self.scope.names.clone(), self.locals.clone(), self.frames);
        visit::visit_expr_closure(self, closure);
        self.closure_runs = self.frames > frames;
        self.scope.names = outer;
        self.locals = locals;
        self.frames = frames;
    }

    fn visit_pat_ident(&mut self, pat: &'ast PatIdent) {
        let local = self.scope.declare(&pat.ident.to_string());
        self.locals.insert(local, Held::Other);
        visit::visit_pat_ident(self, pat);
    }

    fn visit_pat_type(&mut self, pat: &'ast PatType) {
        visit::visit_pat_type(self, pat);
        if let Some(name) = bound_name(&pat.pat).filter(|_| self.kit.has(&pat.ty)) {
            self.locals.insert(self.scope.local(&name), Held::Kit);
        }
    }

    fn visit_local(&mut self, local: &'ast Local) {
        let Some(init) = &local.init else { return self.visit_pat(&local.pat) };
        if let Expr::Closure(_) = peel(&init.expr) {
            // It changes a count where the test calls it, if it does.
            let before = self.before.clone();
            self.visit_expr(&init.expr);
            self.before = before;
        } else {
            self.visit_expr(&init.expr);
        }
        if let Some((_, otherwise)) = &init.diverge {
            self.visit_expr(otherwise);
        }
        self.bind(&local.pat, &init.expr);
    }

    fn visit_expr_assign(&mut self, assign: &'ast syn::ExprAssign) {
        visit::visit_expr_assign(self, assign);
        match &*assign.left {
            Expr::Path(path) => {
                if let Some(local) = self.named(&path.path) {
                    let (count, held) = (self.read(&assign.right), self.held(&assign.right));
                    self.give(local, count, held);
                }
            }
            // `(before, width) = ..`
            Expr::Tuple(tuple) => tuple.elems.iter().for_each(|local| self.change(local)),
            local => self.change(local),
        }
    }

    fn visit_expr_binary(&mut self, e: &'ast ExprBinary) {
        visit::visit_expr_binary(self, e);
        // `before += 1`
        let compares = matches!(e.op, syn::BinOp::Eq(_) | syn::BinOp::Le(_) | syn::BinOp::Ge(_) | syn::BinOp::Ne(_));
        if !compares && e.op.to_token_stream().to_string().ends_with('=') {
            self.change(&e.left);
        }
    }

    fn visit_expr_reference(&mut self, e: &'ast syn::ExprReference) {
        visit::visit_expr_reference(self, e);
        if e.mutability.is_some() {
            self.change(&e.expr);
        }
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        let Expr::Path(path) = &*call.func else { return visit::visit_expr_call(self, call) };
        // `drop(refresh)` calls nothing.
        if is_drop(&path.path, self.kit.std_mem) && matches!(call.args.first().map(peel), Some(Expr::Path(_))) {
            return;
        }
        call.args.iter().for_each(|arg| self.visit_expr(arg));
        let name = path.path.get_ident().map(ToString::to_string).unwrap_or_default();
        let local = self.scope.local(&name);
        if self.running < CLOSURES_DEEP && self.closures.contains_key(&local) {
            self.run(&name, true);
        } else {
            let runner = self.locals.get(&local) == Some(&Held::Runner);
            self.frames += usize::from(runner || self.names_one_of(&path.path, &self.kit.runners));
        }
    }

    fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
        if let Some(name) = e.path.get_ident() {
            self.run(&name.to_string(), false);
        }
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if read_field(&Expr::MethodCall(call.clone())).is_none() {
            visit::visit_expr_method_call(self, call);
            self.frames += usize::from(self.runs(call));
        }
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        if !mac.path.segments.last().is_some_and(|name| name.ident == "assert_eq" || name.ident == "debug_assert_eq") {
            for arg in evaluated_macro_args(mac) {
                Counts::visit_expr(self, &arg);
            }
            return;
        }
        let args = macro_args(mac);
        let [left, right, ..] = args.as_slice() else { return };
        let same = |count: &Expr, before: &Expr| {
            let Expr::Path(path) = peel(before) else { return false };
            let before = self.named(&path.path).and_then(|local| self.before.get(&local));
            before.is_some_and(|(before, frames)| *frames < self.frames && self.read(count).as_ref() == Some(before))
        };
        if same(left, right) || same(right, left) {
            let message = "this expects no run of a memoized view, and the replay audit (`CRAFT_UI_AUDIT_REPLAY=1` in CI) runs each view that would \
                           replay; do not count a run while `craft_ui::testing::in_audit_run(ui.ctx())`, or turn the audit off in the test with \
                           `craft_ui::testing::audit_replays(&ctx, false)`";
            self.findings.push(finding(REPLAY_COUNT, mac.span(), message.to_owned()));
        }
        // `assert_eq!(fixture.settle().passes(), 1)` runs frames too.
        for arg in &args {
            Counts::visit_expr(self, arg);
        }
    }
}
