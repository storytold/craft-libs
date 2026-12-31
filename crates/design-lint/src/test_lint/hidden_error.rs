//! `test/hidden-error`: an assertion that a result is `Ok`, which fails without its error.
//!
//! `assert!(store.open(&path).is_ok())` fails with `assertion failed: store.open(&path).is_ok()`. The error says why the
//! call failed, and nothing shows it. `assert!(opened.is_ok(), "{opened:?}")` shows it, and so does `unwrap`.
//!
//! The rule reads each part of a condition that has to hold: the operands of its outer `&&`s. A `!result.is_ok()`, a
//! condition with an outer `||` and a comparison do not need the result to be `Ok`. What `catch_unwind(..)` or the `join()`
//! of a thread returns, also through a local, holds the value of a panic, whose message is in the log already.

use std::collections::HashMap;

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use quote::ToTokens as _;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{Arm, BinOp, Block, Expr, ExprClosure, ExprForLoop, ExprIf, ExprLit, ExprMethodCall, ExprWhile, Item, Lit, Local, Macro, PatIdent};

use super::{HIDDEN_ERROR, evaluated_macro_args, finding, peel};
use crate::report::Finding;
use crate::time_bounds::bound_name;

/// The macros that take a condition and an optional message.
const ASSERTS: [&str; 3] = ["assert", "debug_assert", "prop_assert"];
/// The methods that give the same result by reference or as a copy.
const SAME: [&str; 4] = ["as_ref", "as_mut", "as_deref", "clone"];

/// The findings in the body of a function of test code, without the items declared in it.
pub(super) fn check(block: &Block) -> Vec<Finding> {
    let mut asserts = Asserts::default();
    asserts.visit_block(block);
    asserts.findings
}

/// The findings in the functions of a `proptest!`, whose parameters `v in 0..9` are no Rust signature. A function with
/// `#[should_panic]` can want the assertion to fail.
pub(super) fn properties(body: TokenStream) -> Vec<Finding> {
    let mut findings = Vec::new();
    let (mut in_function, mut panics) = (false, false);
    for token in body {
        match token {
            TokenTree::Ident(word) if word == "fn" => in_function = true,
            TokenTree::Group(group) if !in_function && group.delimiter() == Delimiter::Bracket => {
                panics |= matches!(group.stream().into_iter().next(), Some(TokenTree::Ident(name)) if name == "should_panic");
            }
            TokenTree::Group(group) if in_function && group.delimiter() == Delimiter::Brace => {
                let wants_panic = std::mem::take(&mut panics);
                in_function = false;
                if let Ok(block) = syn::parse2::<Block>(TokenTree::Group(group).into())
                    && !wants_panic
                {
                    findings.extend(check(&block));
                }
            }
            _ => {}
        }
    }
    findings
}

#[derive(Default)]
struct Asserts {
    /// The locals of each scope around the current node, and whether each holds what a caught panic left.
    scopes: Vec<HashMap<String, bool>>,
    findings: Vec<Finding>,
}

impl Asserts {
    fn scoped(&mut self, walk: impl FnOnce(&mut Self)) {
        self.scopes.push(HashMap::new());
        walk(self);
        self.scopes.pop();
    }

    fn bind(&mut self, name: String, panic: bool) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name, panic);
        }
    }

    /// Whether the error of `result` is the value of a panic.
    fn is_panic(&self, result: &Expr) -> bool {
        if let Expr::Path(path) = result
            && let Some(name) = path.path.get_ident()
        {
            let name = name.to_string();
            return self.scopes.iter().rev().find_map(|scope| scope.get(&name)).copied().unwrap_or_default();
        }
        catches_panic(result)
    }

    fn assertion(&mut self, mac: &Macro, condition: &Expr, message: &[Expr]) {
        let mut parts = Vec::new();
        operands(condition, &mut parts);
        let hidden = parts.into_iter().filter_map(needs_ok).find(|result| !self.is_panic(result) && !shown(message, result));
        let Some(result) = hidden else { return };
        let (what, fix) = if is_place(result) {
            let name = result.to_token_stream().to_string().replace(' ', "");
            (format!("`{name}`"), format!("show it in the message, as in `\"{{:?}}\", {name}.as_ref().err()`, or call `unwrap()`"))
        } else {
            ("this call".to_owned(), "call `unwrap()`, or put the result into a local and name that in the message".to_owned())
        };
        self.findings.push(finding(HIDDEN_ERROR, mac.span(), format!("the assertion fails without the error of {what}; {fix}")));
    }
}

impl<'ast> Visit<'ast> for Asserts {
    /// An item in a function is read on its own.
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_block(&mut self, block: &'ast Block) {
        self.scoped(|asserts| visit::visit_block(asserts, block));
    }

    fn visit_local(&mut self, local: &'ast Local) {
        if let Some(init) = &local.init {
            self.visit_expr(&init.expr);
            if let Some((_, otherwise)) = &init.diverge {
                self.visit_expr(otherwise);
            }
        }
        // The value can name the local that this one hides.
        let panic = local.init.as_ref().is_some_and(|init| self.is_panic(peel(&init.expr)));
        self.visit_pat(&local.pat);
        if let Some(name) = bound_name(&local.pat) {
            self.bind(name, panic);
        }
    }

    fn visit_pat_ident(&mut self, pat: &'ast PatIdent) {
        self.bind(pat.ident.to_string(), false);
        visit::visit_pat_ident(self, pat);
    }

    fn visit_arm(&mut self, arm: &'ast Arm) {
        self.scoped(|asserts| visit::visit_arm(asserts, arm));
    }

    fn visit_expr_closure(&mut self, closure: &'ast ExprClosure) {
        self.scoped(|asserts| visit::visit_expr_closure(asserts, closure));
    }

    fn visit_expr_for_loop(&mut self, e: &'ast ExprForLoop) {
        self.scoped(|asserts| visit::visit_expr_for_loop(asserts, e));
    }

    fn visit_expr_if(&mut self, e: &'ast ExprIf) {
        self.scoped(|asserts| visit::visit_expr_if(asserts, e));
    }

    fn visit_expr_while(&mut self, e: &'ast ExprWhile) {
        self.scoped(|asserts| visit::visit_expr_while(asserts, e));
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        let args = evaluated_macro_args(mac);
        for arg in &args {
            Asserts::visit_expr(self, arg);
        }
        let asserts = mac.path.segments.last().is_some_and(|name| ASSERTS.iter().any(|assert| name.ident == assert));
        if let Some((condition, message)) = args.split_first().filter(|_| asserts) {
            self.assertion(mac, condition, message);
        }
    }
}

/// The operands of the outer `&&`s of a condition. One with an outer `||` is a single part.
fn operands<'a>(condition: &'a Expr, parts: &mut Vec<&'a Expr>) {
    match condition {
        Expr::Binary(both) if matches!(both.op, BinOp::And(_)) => {
            operands(&both.left, parts);
            operands(&both.right, parts);
        }
        Expr::Paren(e) => operands(&e.expr, parts),
        Expr::Group(e) => operands(&e.expr, parts),
        _ => parts.push(condition),
    }
}

/// The result that `part` needs to be `Ok`.
fn needs_ok(part: &Expr) -> Option<&Expr> {
    let Expr::MethodCall(ok) = part else { return None };
    if ok.method != "is_ok" || !ok.args.is_empty() {
        return None;
    }
    Some(original(&ok.receiver))
}

/// `result` without references and the methods of [`SAME`].
fn original(result: &Expr) -> &Expr {
    let mut result = peel(result);
    while let Expr::MethodCall(same) = result {
        if !same.args.is_empty() || !SAME.iter().any(|name| same.method == name) {
            break;
        }
        result = peel(&same.receiver);
    }
    result
}

/// Whether `value` is the result of `catch_unwind(..)` or of the `join()` of a thread.
fn catches_panic(value: &Expr) -> bool {
    match value {
        Expr::Call(call) => matches!(&*call.func, Expr::Path(f) if f.path.segments.last().is_some_and(|name| name.ident == "catch_unwind")),
        Expr::MethodCall(call) => call.method == "join" && call.args.is_empty(),
        _ => false,
    }
}

/// Whether `result` is a name, a field or an entry (`done.results[0]`, `results[&id]`), not what a call returns.
fn is_place(result: &Expr) -> bool {
    match result {
        Expr::Path(path) => path.qself.is_none(),
        Expr::Field(field) => is_place(peel(&field.base)),
        Expr::Index(entry) => is_place(peel(&entry.expr)) && (matches!(peel(&entry.index), Expr::Lit(_)) || is_place(peel(&entry.index))),
        _ => false,
    }
}

/// Whether the message shows `result`, as an argument or by its name in the format string. A call in the message runs again
/// and can return another result, so only one with a name can be shown.
fn shown(message: &[Expr], result: &Expr) -> bool {
    if !is_place(result) {
        return false;
    }
    let mut shows = Shows { result: result.to_token_stream().to_string(), found: false };
    shows.format(message);
    shows.found
}

/// Looks for a result in the arguments of a message.
struct Shows {
    result: String,
    found: bool,
}

impl Shows {
    fn is_result(&self, e: &Expr) -> bool {
        e.to_token_stream().to_string() == self.result
    }

    /// Reads the first string literal as the format string and checks the other arguments for the result.
    fn format(&mut self, args: &[Expr]) {
        // `"{r:?}", r = other` shows the other value.
        let renamed = args.iter().any(|arg| matches!(arg, Expr::Assign(named) if self.is_result(&named.left)));
        let mut first_string = true;
        for arg in args {
            match arg {
                Expr::Lit(ExprLit { lit: Lit::Str(text), .. }) => {
                    self.found |= first_string && !renamed && captures(&text.value(), &self.result);
                    first_string = false;
                }
                Expr::Assign(named) => Shows::visit_expr(self, &named.right),
                _ => Shows::visit_expr(self, arg),
            }
        }
    }

    /// Whether `call` leaves out the error: `is_ok()`, `is_err()` and `ok()` give the same for each error.
    fn only_asks(&self, call: &ExprMethodCall) -> bool {
        ["is_ok", "is_err", "ok"].iter().any(|name| call.method == name) && self.is_result(original(&call.receiver))
    }
}

impl<'ast> Visit<'ast> for Shows {
    fn visit_expr(&mut self, e: &'ast Expr) {
        if self.is_result(e) {
            self.found = true;
        } else if !matches!(e, Expr::MethodCall(call) if self.only_asks(call)) {
            visit::visit_expr(self, e);
        }
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        // `matches!(r, ..)` is only `true` or `false`.
        if !mac.path.is_ident("matches") {
            self.format(&evaluated_macro_args(mac));
        }
    }
}

/// Whether the format string `text` has an argument `name`, as in `{name:?}`. Two braces are a brace of the text.
fn captures(text: &str, name: &str) -> bool {
    let mut rest = text;
    while let Some(at) = rest.find('{') {
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix('{') {
            rest = after;
            continue;
        }
        let argument = rest.split('}').next().unwrap_or_default();
        if argument.split(':').next().unwrap_or_default().trim() == name {
            return true;
        }
    }
    false
}
