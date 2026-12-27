//! `thread/spawn`: threads whose start panics when the system has none to give.

use std::collections::HashMap;
use std::path::Path;

use proc_macro2::TokenStream;
use syn::parse::ParseStream;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{Attribute, Block, Expr, ExprCall, ExprClosure, ExprMethodCall, Item, Macro, Pat, Signature, Stmt, Token, Type};

use super::ui_rules::bound_names;
use super::{THREAD_SPAWN, finding, is_test_fn, peel};
use crate::report::Finding;
use crate::rules::{flatten_use, is_test_support_attr};
use crate::time_bounds::{bound_name, item_attrs, stmt_attrs};

/// Whether the rule reads the file at `path`. A crate's build script and examples run on a developer's system only;
/// a `build.rs` below `src` is a module like any other.
pub(super) fn applies(path: &Path) -> bool {
    let below = |folder: &str| path.components().any(|part| part.as_os_str() == folder);
    below("src") || !below("examples") && path.file_name().is_none_or(|name| name != "build.rs")
}

/// The findings of a file that is not test code itself.
pub(super) fn check(tree: &syn::File) -> Vec<Finding> {
    if for_tests(&tree.attrs) {
        return Vec::new();
    }
    let mut calls = Calls { names: vec![names(tree.items.iter())], locals: Vec::new(), findings: Vec::new() };
    calls.visit_file(tree);
    calls.findings
}

/// Whether the attributes make code test code or test support.
fn for_tests(attrs: &[Attribute]) -> bool {
    is_test_fn(attrs) || attrs.iter().any(is_test_support_attr)
}

/// The paths that the names of one module or block stand for.
type Names = HashMap<String, Vec<String>>;

/// The imports, functions and modules declared directly in a module or block, excluding test code.
fn names<'i>(items: impl Iterator<Item = &'i Item>) -> Names {
    let mut names = Names::new();
    let mut thread_glob = false;
    // A `cfg` can choose between `std::thread` and a stand-in under one name. Keep the thread import.
    let mut add = |name: String, path: Vec<String>| {
        if names.get(&name).and_then(|known| known.get(..2)).is_none_or(|prefix| prefix != ["std", "thread"]) {
            names.insert(name, path);
        }
    };
    for item in items {
        match item {
            Item::Fn(f) if !for_tests(&f.attrs) => add(f.sig.ident.to_string(), vec!["self".to_owned(), f.sig.ident.to_string()]),
            Item::Mod(m) if !for_tests(&m.attrs) => add(m.ident.to_string(), vec!["self".to_owned(), m.ident.to_string()]),
            Item::Use(i) if !for_tests(&i.attrs) => {
                let mut found = Vec::new();
                flatten_use(&mut Vec::new(), &i.tree, &mut found);
                for (local, path) in found {
                    match local {
                        Some(local) => add(local, path),
                        None if path == ["std", "thread"] => thread_glob = true,
                        None => {}
                    }
                }
            }
            _ => {}
        }
    }
    if thread_glob {
        for name in ["spawn", "scope", "Scope"] {
            names.entry(name.to_owned()).or_insert_with(|| vec!["std".to_owned(), "thread".to_owned(), name.to_owned()]);
        }
    }
    names
}

fn segments(path: &syn::Path) -> Vec<String> {
    path.segments.iter().map(|s| s.ident.to_string()).collect()
}

struct Calls {
    /// The names of the modules and blocks around the walk, the innermost last.
    names: Vec<Names>,
    /// The locals in reach, the innermost last, and whether each is a scope of `std::thread::scope`.
    locals: Vec<(String, bool)>,
    findings: Vec<Finding>,
}

impl Calls {
    /// Whether a path names the item `name` of `std::thread`.
    fn is(&self, path: &[String], name: &str) -> bool {
        if matches!(path, [only] if self.local(only).is_some()) {
            return false;
        }
        let mut path = path.to_vec();
        let mut frames = self.names.as_slice();
        // An import can start from another one that is in reach where it stands: `use std::thread; use thread::spawn;`.
        for _ in 0..4 {
            let Some(first) = path.first() else { return false };
            let Some(at) = frames.iter().rposition(|names| names.contains_key(first)) else { break };
            let full = &frames[at][first];
            if full.first() == Some(first) {
                break;
            }
            path = [full.as_slice(), &path[1..]].concat();
            frames = &frames[..=at];
        }
        path == ["std", "thread", name]
    }

    fn is_scope_type(&self, ty: &Type) -> bool {
        match ty {
            Type::Reference(r) => self.is_scope_type(&r.elem),
            Type::Paren(p) => self.is_scope_type(&p.elem),
            Type::Group(g) => self.is_scope_type(&g.elem),
            Type::Path(p) => self.is(&segments(&p.path), "Scope"),
            _ => false,
        }
    }

    /// Runs a walk whose locals end with it.
    fn nested(&mut self, walk: impl FnOnce(&mut Self)) {
        let outer = self.locals.len();
        walk(self);
        self.locals.truncate(outer);
    }

    /// Adds the names that a pattern binds. A single name is a scope when `scope` or the pattern's type says so.
    fn bind(&mut self, pat: &Pat, scope: bool) {
        let scope = scope || matches!(pat, Pat::Type(typed) if self.is_scope_type(&typed.ty));
        match bound_name(pat) {
            Some(name) => self.locals.push((name, scope)),
            None => self.locals.extend(bound_names(pat).into_iter().map(|name| (name, false))),
        }
    }

    fn local(&self, name: &str) -> Option<bool> {
        self.locals.iter().rev().find(|(local, _)| local == name).map(|(_, scope)| *scope)
    }

    fn is_scope(&self, e: &Expr) -> bool {
        matches!(peel(e), Expr::Path(p) if p.path.get_ident().is_some_and(|name| self.local(&name.to_string()) == Some(true)))
    }

    fn function(&mut self, sig: &Signature, block: &Block) {
        // A function does not see the locals of the one around it.
        let outer = std::mem::take(&mut self.locals);
        for input in &sig.inputs {
            if let syn::FnArg::Typed(input) = input {
                let scope = self.is_scope_type(&input.ty);
                self.bind(&input.pat, scope);
            }
        }
        self.visit_block(block);
        self.locals = outer;
    }

    /// Reads a closure whose parameter is a scope when `scope` or its type says so.
    fn closure(&mut self, closure: &ExprClosure, scope: bool) {
        self.nested(|calls| {
            closure.inputs.iter().for_each(|input| calls.bind(input, scope));
            calls.visit_expr(&closure.body);
        });
    }

    fn found(&mut self, call: &str, instead: &str, span: proc_macro2::Span) {
        self.findings.push(finding(
            THREAD_SPAWN,
            span,
            format!(
                "`{call}` panics when the system can start no more threads; start the thread with \
                 `std::thread::Builder::new().{instead}` and handle the error: do the work on this thread, or return it"
            ),
        ));
    }
}

impl<'ast> Visit<'ast> for Calls {
    fn visit_item(&mut self, item: &'ast Item) {
        if !for_tests(item_attrs(item)) {
            visit::visit_item(self, item);
        }
    }

    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        self.function(&f.sig, &f.block);
    }

    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        if !for_tests(&f.attrs) {
            self.function(&f.sig, &f.block);
        }
    }

    fn visit_trait_item_fn(&mut self, f: &'ast syn::TraitItemFn) {
        if let Some(block) = f.default.as_ref().filter(|_| !for_tests(&f.attrs)) {
            self.function(&f.sig, block);
        }
    }

    fn visit_impl_item_const(&mut self, i: &'ast syn::ImplItemConst) {
        if !for_tests(&i.attrs) {
            visit::visit_impl_item_const(self, i);
        }
    }

    fn visit_trait_item_const(&mut self, i: &'ast syn::TraitItemConst) {
        if !for_tests(&i.attrs) {
            visit::visit_trait_item_const(self, i);
        }
    }

    fn visit_item_mod(&mut self, m: &'ast syn::ItemMod) {
        self.names.push(names(m.content.iter().flat_map(|(_, items)| items)));
        visit::visit_item_mod(self, m);
        self.names.pop();
    }

    fn visit_block(&mut self, block: &'ast Block) {
        self.names.push(names(block.stmts.iter().filter_map(|stmt| if let Stmt::Item(item) = stmt { Some(item) } else { None })));
        self.nested(|calls| visit::visit_block(calls, block));
        self.names.pop();
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if !for_tests(stmt_attrs(stmt)) {
            visit::visit_stmt(self, stmt);
        }
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        visit::visit_local(self, local);
        let scope = local.init.as_ref().is_some_and(|init| self.is_scope(&init.expr));
        self.bind(&local.pat, scope);
    }

    // The names of `if let` and `while let` reach the rest of the condition and the block, not the `else`.
    fn visit_expr_let(&mut self, e: &'ast syn::ExprLet) {
        self.visit_expr(&e.expr);
        self.bind(&e.pat, false);
    }

    fn visit_expr_if(&mut self, e: &'ast syn::ExprIf) {
        self.nested(|calls| {
            calls.visit_expr(&e.cond);
            calls.visit_block(&e.then_branch);
        });
        if let Some((_, other)) = &e.else_branch {
            self.visit_expr(other);
        }
    }

    fn visit_expr_while(&mut self, e: &'ast syn::ExprWhile) {
        self.nested(|calls| visit::visit_expr_while(calls, e));
    }

    fn visit_expr_for_loop(&mut self, e: &'ast syn::ExprForLoop) {
        self.visit_expr(&e.expr);
        self.nested(|calls| {
            calls.bind(&e.pat, false);
            calls.visit_block(&e.body);
        });
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        if !for_tests(&arm.attrs) {
            self.nested(|calls| {
                calls.bind(&arm.pat, false);
                visit::visit_arm(calls, arm);
            });
        }
    }

    fn visit_field_value(&mut self, field: &'ast syn::FieldValue) {
        if !for_tests(&field.attrs) {
            visit::visit_field_value(self, field);
        }
    }

    fn visit_expr_closure(&mut self, e: &'ast ExprClosure) {
        self.closure(e, false);
    }

    fn visit_expr_call(&mut self, e: &'ast ExprCall) {
        let scoped = matches!(peel(&e.func), Expr::Path(p) if p.qself.is_none() && self.is(&segments(&p.path), "scope"));
        match e.args.first().map(peel) {
            Some(Expr::Closure(closure)) if scoped => self.closure(closure, true),
            _ => visit::visit_expr_call(self, e),
        }
    }

    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        if e.method == "spawn" && self.is_scope(&e.receiver) {
            self.found("Scope::spawn", "spawn_scoped(scope, ..)", e.span());
        }
        visit::visit_expr_method_call(self, e);
    }

    // Also a function passed on as a value, as in `jobs.map(thread::spawn)`.
    fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
        let path = segments(&e.path);
        if e.qself.is_none() && self.is(&path, "spawn") {
            self.found("std::thread::spawn", "spawn(..)", e.span());
        }
        let of_scope = match (&e.qself, path.as_slice()) {
            // `<Scope<'_, '_>>::spawn`
            (Some(owner), [name]) => name == "spawn" && self.is_scope_type(&owner.ty),
            (None, [owner @ .., name]) => name == "spawn" && self.is(owner, "Scope"),
            _ => false,
        };
        if of_scope {
            self.found("Scope::spawn", "spawn_scoped(scope, ..)", e.span());
        }
        visit::visit_expr_path(self, e);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        // These give their arguments as text or tokens and run nothing.
        if mac.path.segments.last().is_some_and(|segment| ["stringify", "quote", "quote_spanned"].iter().any(|name| segment.ident == name)) {
            return;
        }
        for arg in mac.parse_body_with(leading_exprs).unwrap_or_default() {
            Calls::visit_expr(self, &arg);
        }
    }
}

/// The expressions at the start of a macro's arguments, separated by commas or semicolons.
fn leading_exprs(input: ParseStream<'_>) -> syn::Result<Vec<Expr>> {
    let mut exprs = Vec::new();
    while let Ok(expr) = input.parse::<Expr>() {
        exprs.push(expr);
        if input.peek(Token![;]) {
            input.parse::<Token![;]>()?;
        } else if input.parse::<Token![,]>().is_err() {
            break;
        }
    }
    input.parse::<TokenStream>()?;
    Ok(exprs)
}
