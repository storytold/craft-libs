//! `test/replay-count`: a test that says a memoized view did not run again, and fails under the replay audit.
//!
//! CI runs the tests of the interface crates a second time with `CRAFT_UI_AUDIT_REPLAY=1`. A memoized view that would
//! replay then runs for real as well, so that its run can be compared with the replay, and a counter in the view counts
//! that run. A test that expects the same count after more frames holds without the audit alone.
//!
//! The rule follows a counter in the body of the function or closure that `MemoView::new(..)` gets, when it is a static, a
//! `thread_local!` or a local of the test. It reports `assert_eq!` of the count with a local that holds an earlier count.

use std::collections::{HashMap, HashSet};

use proc_macro2::{TokenStream, TokenTree};
use quote::ToTokens as _;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{Block, Expr, ExprBinary, ExprCall, ExprClosure, ExprMethodCall, Item, ItemFn, Local, Macro, Pat};

use super::{REPLAY_COUNT, Words, evaluated_macro_args, finding, is_test_fn, macro_args, peel};
use crate::report::Finding;
use crate::time_bounds::bound_name;

/// The findings of a file with test code.
pub(super) fn check(tree: &syn::File) -> Vec<Finding> {
    let mut file = Functions::default();
    file.visit_file(tree);
    let counters: HashMap<&str, HashSet<Counter>> = file.found.iter().map(|f| (f.name.as_str(), file.counters_of(f))).collect();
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
        let mut counts = Counts { counters, before: HashMap::new(), calls: 0, findings: Vec::new() };
        counts.visit_block(test.block);
        findings.append(&mut counts.findings);
    }
    findings
}

struct Function<'a> {
    name: String,
    test: bool,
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
}

impl<'ast> Visit<'ast> for Functions<'ast> {
    fn visit_item_fn(&mut self, f: &'ast ItemFn) {
        self.found.push(Function {
            name: f.sig.ident.to_string(),
            test: is_test_fn(&f.attrs),
            block: &f.block,
            words: Words::of(f.block.to_token_stream()),
        });
        visit::visit_item_fn(self, f);
    }
}

impl<'a> Functions<'a> {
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

/// The parts of a cell's new value that are one more than before: the fields of a tuple or a struct, or all of it.
fn one_more(value: &Expr) -> Vec<Option<String>> {
    match peel(value) {
        Expr::Tuple(tuple) => {
            let more = tuple.elems.iter().enumerate().filter(|(_, elem)| adds_one(elem.to_token_stream()));
            more.map(|(at, _)| Some(at.to_string())).collect()
        }
        Expr::Struct(value) => {
            let more = value.fields.iter().filter(|field| adds_one(field.expr.to_token_stream()));
            more.map(|field| Some(field.member.to_token_stream().to_string())).collect()
        }
        value if adds_one(value.to_token_stream()) => vec![None],
        _ => Vec::new(),
    }
}

/// Whether a literal is the integer 1, also with a type, as in `1_usize`.
fn is_one(literal: &str) -> bool {
    !literal.contains('.') && literal.split(|c: char| !c.is_ascii_digit()).next() == Some("1")
}

/// Whether tokens have `+ 1`, also in a tuple.
fn adds_one(tokens: TokenStream) -> bool {
    let mut plus = false;
    tokens.into_iter().any(|token| {
        let after_plus = std::mem::replace(&mut plus, matches!(&token, TokenTree::Punct(mark) if mark.as_char() == '+'));
        match token {
            TokenTree::Literal(literal) => after_plus && is_one(&literal.to_string()),
            TokenTree::Group(group) => adds_one(group.stream()),
            _ => false,
        }
    })
}

impl<'ast> Visit<'ast> for Counters {
    fn visit_item(&mut self, _: &'ast Item) {}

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
            "set" => one_more(first),
            "fetch_add" if is_one(&first.to_token_stream().to_string()) => vec![None],
            // `RUNS.with(|runs| runs.set(runs.get() + 1))`
            "with" | "with_borrow_mut" => {
                let mut inner = Self::default();
                if let Expr::Closure(closure) = first {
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

/// Follows a test's counts from a `let` to an assertion.
struct Counts {
    counters: HashSet<Counter>,
    /// The locals that hold an earlier count, with what each one read and the calls before it.
    before: HashMap<String, (Counter, usize)>,
    /// The calls so far, each of which can show a frame. A read of a counter is none.
    calls: usize,
    findings: Vec<Finding>,
}

impl Counts {
    /// What an expression reads when that is a counter, or a whole value with a counter in it.
    fn read(&self, expr: &Expr) -> Option<Counter> {
        let read = read_field(expr)?;
        let words = Words::of(expr.to_token_stream());
        let (name, _) = self.counters.iter().find(|(name, field)| words.has(name) && (read.is_none() || read == *field))?;
        Some((name.clone(), read))
    }

    fn bind(&mut self, pat: &Pat, value: &Expr) {
        if let (Pat::Tuple(names), Expr::Tuple(values)) = (pat, value) {
            names.elems.iter().zip(&values.elems).for_each(|(name, value)| self.bind(name, value));
        } else if let Some(name) = bound_name(pat) {
            match self.read(value) {
                Some(counter) => _ = self.before.insert(name, (counter, self.calls)),
                None => _ = self.before.remove(&name),
            }
        }
    }
}

impl<'ast> Visit<'ast> for Counts {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_local(&mut self, local: &'ast Local) {
        visit::visit_local(self, local);
        if let Some(init) = &local.init {
            self.bind(&local.pat, &init.expr);
        }
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        self.calls += 1;
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if read_field(&Expr::MethodCall(call.clone())).is_none() {
            self.calls += 1;
            visit::visit_expr_method_call(self, call);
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
            let before = path.path.get_ident().and_then(|name| self.before.get(&name.to_string()));
            before.is_some_and(|(before, calls)| *calls < self.calls && self.read(count).as_ref() == Some(before))
        };
        if same(left, right) || same(right, left) {
            let message = "this expects no run of a memoized view, and the replay audit (`CRAFT_UI_AUDIT_REPLAY=1` in CI) runs each view that would \
                           replay; do not count a run while `craft_ui::testing::in_audit_run(ui.ctx())`, or turn the audit off in the test with \
                           `craft_ui::testing::audit_replays(&ctx, false)`";
            self.findings.push(finding(REPLAY_COUNT, mac.span(), message.to_owned()));
        }
        // `assert_eq!(fixture.settle(), 2)` shows frames too.
        for arg in &args {
            Counts::visit_expr(self, arg);
        }
    }
}
