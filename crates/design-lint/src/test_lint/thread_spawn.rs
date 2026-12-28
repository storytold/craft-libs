//! `thread/spawn`: threads whose start panics when the system has none to give.

mod macros;
mod names;

use std::rc::Rc;

use proc_macro2::TokenStream;
use syn::parse::ParseStream;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{Attribute, Block, Expr, ExprCall, ExprClosure, ExprMethodCall, Item, Macro, Pat, Signature, Stmt, Token, Type};

use self::macros::Redefined;
use self::names::{Frame, Space, has_cfg, hides_local, is_thread_item, plain, segments};
use super::{THREAD_SPAWN, finding, is_test_fn, peel};
use crate::report::Finding;
use crate::rules::is_test_support_attr;
use crate::time_bounds::{bound_name, item_attrs, stmt_attrs};

/// The findings of a file that ships. `crate_root` tells whether `crate::` names the items of this file.
pub(super) fn check(tree: &syn::File, crate_root: bool) -> Vec<Finding> {
    if for_tests(&tree.attrs) {
        return Vec::new();
    }
    let file = Rc::new(Frame::of_file(tree));
    let mut calls = Calls { frames: vec![file], crate_root, redefined: Redefined::of_file(tree), locals: Vec::new(), findings: Vec::new() };
    calls.visit_file(tree);
    calls.findings
}

/// Whether the attributes make code test code or test support.
pub(super) fn for_tests(attrs: &[Attribute]) -> bool {
    is_test_fn(attrs) || attrs.iter().any(is_test_support_attr)
}

struct Calls {
    /// The names of the modules, blocks and type parameters around the walk, the innermost last.
    frames: Vec<Rc<Frame>>,
    /// Whether `crate::` names the items of this file.
    crate_root: bool,
    redefined: Redefined,
    /// The locals in reach, the innermost last.
    locals: Vec<Local>,
    findings: Vec<Finding>,
}

struct Local {
    name: String,
    /// How many frames were around the walk when it was bound. It hides their names, and a frame opened later can hide it.
    frames: usize,
    /// Whether it is a scope of `std::thread::scope`.
    scope: bool,
    /// Whether a `cfg` decides if it is there. Without it the name can stand for one from further out.
    conditional: bool,
}

/// The locals that a pattern binds.
struct Bound {
    locals: Vec<Local>,
    /// How many frames are around the pattern.
    frames: usize,
    /// Whether a `cfg` decides if the part of the pattern being read is there.
    conditional: bool,
}

impl<'ast> Visit<'ast> for Bound {
    fn visit_field_pat(&mut self, field: &'ast syn::FieldPat) {
        if !for_tests(&field.attrs) {
            let around = self.conditional;
            self.conditional |= has_cfg(&field.attrs);
            visit::visit_field_pat(self, field);
            self.conditional = around;
        }
    }

    fn visit_pat_ident(&mut self, p: &'ast syn::PatIdent) {
        self.locals.push(Local { name: plain(&p.ident), frames: self.frames, scope: false, conditional: self.conditional });
        visit::visit_pat_ident(self, p);
    }
}

impl Calls {
    /// Whether a path names the item `name` of `std::thread`.
    fn is(&self, path: &[String], space: Space, name: &str) -> bool {
        let hidden = match path {
            [only] if space == Space::Values => self.locals_named(only).find(|local| !local.conditional).map_or(0, |local| local.frames),
            _ => 0,
        };
        is_thread_item(&self.frames, hidden, self.crate_root, path, space, name)
    }

    /// Runs a walk inside a module, a block or a list of type parameters.
    fn within(&mut self, frame: Frame, walk: impl FnOnce(&mut Self)) {
        self.frames.push(Rc::new(frame));
        walk(self);
        self.frames.pop();
    }

    fn is_scope_type(&self, ty: &Type) -> bool {
        match ty {
            Type::Reference(r) => self.is_scope_type(&r.elem),
            Type::Paren(p) => self.is_scope_type(&p.elem),
            Type::Group(g) => self.is_scope_type(&g.elem),
            Type::Path(p) => p.qself.is_none() && self.is(&segments(&p.path), Space::Types, "Scope"),
            _ => false,
        }
    }

    /// Runs a walk whose locals end with it.
    fn nested(&mut self, walk: impl FnOnce(&mut Self)) {
        let outer = self.locals.len();
        walk(self);
        self.locals.truncate(outer);
    }

    /// Adds the names that a pattern binds, under the attributes of the statement or the parameter that holds it. A single
    /// name is a scope when `scope` or the pattern's type says so.
    fn bind(&mut self, pat: &Pat, attrs: &[Attribute], scope: bool) {
        if for_tests(attrs) {
            return;
        }
        let conditional = has_cfg(attrs);
        let frames = self.frames.len();
        let scope = scope || matches!(pat, Pat::Type(typed) if self.is_scope_type(&typed.ty));
        if let Some(name) = bound_name(pat) {
            self.locals.push(Local { name: plain(&name), frames, scope, conditional });
            return;
        }
        let mut bound = Bound { locals: Vec::new(), frames, conditional };
        bound.visit_pat(pat);
        self.locals.append(&mut bound.locals);
    }

    /// What a name can stand for among the locals, the innermost first: each that a `cfg` can leave out, up to one that is
    /// always there.
    fn locals_named(&self, name: &str) -> impl Iterator<Item = &Local> {
        let mut hidden = false;
        let named = self.locals.iter().rev().filter(move |local| local.name == name);
        named.take_while(move |local| !std::mem::replace(&mut hidden, !local.conditional))
    }

    fn is_scope(&self, e: &Expr) -> bool {
        let Expr::Path(path) = peel(e) else { return false };
        let Some(name) = path.path.get_ident().map(plain) else { return false };
        self.locals_named(&name).any(|local| local.scope && !hides_local(&self.frames, local.frames, self.crate_root, &name))
    }

    fn function(&mut self, sig: &Signature, block: &Block) {
        self.nested(|calls| {
            calls.within(Frame::of_generics(&sig.generics), |calls| {
                for input in &sig.inputs {
                    if let syn::FnArg::Typed(input) = input {
                        let scope = calls.is_scope_type(&input.ty);
                        calls.bind(&input.pat, &input.attrs, scope);
                    }
                }
                calls.visit_block(block);
            });
        });
    }

    /// Reads a closure whose parameter is a scope when `scope` or its type says so.
    fn closure(&mut self, closure: &ExprClosure, scope: bool) {
        self.nested(|calls| {
            closure.inputs.iter().for_each(|input| calls.bind(input, pat_attrs(input), scope));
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
            // An item does not see the locals of the function around it.
            let outer = std::mem::take(&mut self.locals);
            visit::visit_item(self, item);
            self.locals = outer;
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
        self.within(Frame::of_module(m), |calls| visit::visit_item_mod(calls, m));
    }

    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
        self.within(Frame::of_generics(&i.generics), |calls| visit::visit_item_impl(calls, i));
    }

    fn visit_item_trait(&mut self, i: &'ast syn::ItemTrait) {
        self.within(Frame::of_generics(&i.generics), |calls| visit::visit_item_trait(calls, i));
    }

    fn visit_block(&mut self, block: &'ast Block) {
        let items = block.stmts.iter().filter_map(|stmt| if let Stmt::Item(item) = stmt { Some(item) } else { None });
        self.within(Frame::of_block(items), |calls| calls.nested(|calls| visit::visit_block(calls, block)));
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if !for_tests(stmt_attrs(stmt)) {
            visit::visit_stmt(self, stmt);
        }
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        visit::visit_local(self, local);
        let scope = local.init.as_ref().is_some_and(|init| self.is_scope(&init.expr));
        self.bind(&local.pat, &local.attrs, scope);
    }

    // The names of `if let` and `while let` reach the rest of the condition and the block, not the `else`.
    fn visit_expr_let(&mut self, e: &'ast syn::ExprLet) {
        self.visit_expr(&e.expr);
        self.bind(&e.pat, &[], false);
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
            calls.bind(&e.pat, &[], false);
            calls.visit_block(&e.body);
        });
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        if !for_tests(&arm.attrs) {
            self.nested(|calls| {
                calls.bind(&arm.pat, &[], false);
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
        let scoped = matches!(peel(&e.func), Expr::Path(p) if p.qself.is_none() && self.is(&segments(&p.path), Space::Values, "scope"));
        match e.args.first().map(peel) {
            Some(Expr::Closure(closure)) if scoped => self.closure(closure, true),
            _ => visit::visit_expr_call(self, e),
        }
    }

    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        if plain(&e.method) == "spawn" && self.is_scope(&e.receiver) {
            self.found("Scope::spawn", "spawn_scoped(scope, ..)", e.span());
        }
        visit::visit_expr_method_call(self, e);
    }

    // Also a function passed on as a value, as in `jobs.map(thread::spawn)`.
    fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
        let path = segments(&e.path);
        if e.qself.is_none() && self.is(&path, Space::Values, "spawn") {
            self.found("std::thread::spawn", "spawn(..)", e.span());
        }
        let of_scope = match (&e.qself, path.as_slice()) {
            // `<Scope<'_, '_>>::spawn`. The path after the type starts with `::`.
            (Some(owner), [root, name]) => root.is_empty() && name == "spawn" && self.is_scope_type(&owner.ty),
            (None, [owner @ .., name]) => name == "spawn" && self.is(owner, Space::Types, "Scope"),
            _ => false,
        };
        if of_scope {
            self.found("Scope::spawn", "spawn_scoped(scope, ..)", e.span());
        }
        visit::visit_expr_path(self, e);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        if self.redefined.quotes(&self.frames, self.crate_root, &mac.path) {
            return;
        }
        let name = mac.path.segments.last().map(|segment| plain(&segment.ident)).unwrap_or_default();
        if matches!(name.as_str(), "matches" | "assert_matches" | "debug_assert_matches")
            && let Ok((value, pattern, guard, message)) = mac.parse_body_with(matching)
        {
            Calls::visit_expr(self, &value);
            self.nested(|calls| {
                calls.bind(&pattern, &[], false);
                guard.iter().for_each(|guard| Calls::visit_expr(calls, guard));
            });
            message.iter().for_each(|arg| Calls::visit_expr(self, arg));
            return;
        }
        for arg in mac.parse_body_with(leading_exprs).unwrap_or_default() {
            Calls::visit_expr(self, &arg);
        }
    }
}

/// The attributes of a closure's parameter.
fn pat_attrs(pat: &Pat) -> &[Attribute] {
    match pat {
        Pat::Ident(p) => &p.attrs,
        Pat::Paren(p) => &p.attrs,
        Pat::Reference(p) => &p.attrs,
        Pat::Slice(p) => &p.attrs,
        Pat::Struct(p) => &p.attrs,
        Pat::Tuple(p) => &p.attrs,
        Pat::TupleStruct(p) => &p.attrs,
        Pat::Type(p) => &p.attrs,
        _ => &[],
    }
}

/// The value, the pattern, the guard and the message of `matches!(value, pattern if guard)` or of an assertion of that
/// form.
fn matching(input: ParseStream<'_>) -> syn::Result<(Expr, Pat, Option<Expr>, Vec<Expr>)> {
    let value = input.parse()?;
    input.parse::<Token![,]>()?;
    let pattern = Pat::parse_multi_with_leading_vert(input)?;
    let guard = if input.parse::<Option<Token![if]>>()?.is_some() { Some(input.parse()?) } else { None };
    let message = if input.parse::<Option<Token![,]>>()?.is_some() { leading_exprs(input)? } else { Vec::new() };
    Ok((value, pattern, guard, message))
}

/// The expressions at the start of a macro's arguments, separated by commas or semicolons.
pub(super) fn leading_exprs(input: ParseStream<'_>) -> syn::Result<Vec<Expr>> {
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
