//! `contract/motion`: animation, timed repaints, clocks and reduced-motion reads in UI crates.

use std::collections::BTreeSet;
use std::rc::Rc;

use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{Expr, Pat, Type};

use crate::report::Finding;
use crate::test_lint::peel;
use crate::test_lint::thread_spawn::names::{Frame, Space, has_cfg, hides_local, plain, resolves_to_thread_item, segments};

use super::Cx;
use super::sites::Kind;

pub const ID: &str = "contract/motion";

/// Permission to read a clock: the runtime's motion module.
const CLOCK: &str = "contract/motion:clock";

/// The method of egui's `Context` that asks for a frame and leaves the memoized views as they are.
const REPAINT: &str = "request_repaint";

const THREAD_WAKER: &str = "thread::spawn";

/// The types other than egui's `Context` that have a `request_repaint` method: what a canvas tool is called with.
const OTHER_TYPES: [&str; 1] = ["ToolContext"];

const REPAINT_WHY: &str = "does not run the memoized view it is called in again; call `runtime::frame::request_repaint`";

pub(super) fn check(cx: &Cx<'_>, out: &mut Vec<Finding>) {
    let why = "drives egui animation or repaint timing; go through `runtime::egui`";
    cx.flag_methods(out, ID, ID, why, |name, _| {
        name.starts_with("animate_") || matches!(name, "request_repaint_after" | "animation_time" | "prefers_reduced_motion" | "reduced_motion")
    });
    repaints(cx, out);
    for site in &cx.sites {
        if let Kind::Path { path, in_use: false, .. } = &site.kind
            && path.len() >= 2
            && matches!(path[path.len() - 2].as_str(), "Instant" | "SystemTime")
            && path[path.len() - 1] == "now"
        {
            cx.flag(
                out,
                ID,
                CLOCK,
                site,
                format!("`{}` reads a clock, called or passed as a fn value; read the runtime's motion clock", path.join("::")),
            );
        }
    }
}

/// Reports the calls of `Context::request_repaint`, as a method or by path. The calls that [`OtherRepaints`] finds are left
/// out.
fn repaints(cx: &Cx<'_>, out: &mut Vec<Finding>) {
    let calls: Vec<_> = cx
        .sites
        .iter()
        .filter_map(|site| match &site.kind {
            Kind::Method { name, .. } if name == REPAINT => Some((site, super::call(name))),
            Kind::Path { path, in_use: false, .. } => match path.as_slice() {
                [.., owner, name] if owner == "Context" && name == REPAINT => Some((site, format!("`{}`", path.join("::")))),
                _ => None,
            },
            _ => None,
        })
        .collect();
    if calls.is_empty() {
        return;
    }
    let mut other = OtherRepaints {
        cx,
        names: Vec::new(),
        frames: vec![Rc::new(Frame::of_file(cx.file, cx.include_tests))],
        waker: false,
        found: BTreeSet::new(),
    };
    other.visit_file(cx.file);
    for (site, call) in calls {
        if !other.found.contains(&(site.line, site.column)) {
            cx.flag(out, ID, ID, site, format!("{call} {REPAINT_WHY}"));
        }
    }
}

/// Finds the `request_repaint` calls that are not a view's call on egui's `Context`:
/// - on a name declared with a type of [`OTHER_TYPES`] (a canvas tool's `cx: &mut ToolContext`), on a name bound to such
///   a name or to a borrow of it, or on the `self` of such a type;
/// - in a closure given to a function the scope lists as a waker (`contract/motion:Wake::new`), which runs when a job or
///   a watcher ends and not in a view's pass.
struct OtherRepaints<'c> {
    cx: &'c Cx<'c>,
    /// The names bound so far, the innermost last.
    names: Vec<Binding>,
    /// The modules, blocks and type parameters used to resolve thread APIs.
    frames: Vec<Rc<Frame>>,
    /// Whether the visited code is in a waker's closure.
    waker: bool,
    /// The line and the column of each call found, as in [`Site`](super::sites::Site).
    found: BTreeSet<(usize, usize)>,
}

struct Binding {
    name: String,
    kind: BoundType,
    /// How many frames were in scope when this name was bound.
    frames: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BoundType {
    OtherRepaint,
    ThreadBuilder,
    Unknown,
}

impl OtherRepaints<'_> {
    /// Runs `visit` and forgets the names it bound.
    fn scoped(&mut self, visit: impl FnOnce(&mut Self)) {
        let bound = self.names.len();
        visit(self);
        self.names.truncate(bound);
    }

    fn within(&mut self, frame: Frame, visit: impl FnOnce(&mut Self)) {
        self.frames.push(Rc::new(frame));
        visit(self);
        self.frames.pop();
    }

    fn bind(&mut self, name: String, kind: BoundType) {
        self.names.push(Binding { name, kind, frames: self.frames.len() });
    }

    fn binding(&self, name: &str) -> Option<&Binding> {
        self.names.iter().rev().find(|bound| bound.name == name)
    }

    /// The path that starts at `span`, resolved through the file's `use` items.
    fn resolved(&self, span: proc_macro2::Span) -> &[String] {
        let start = (span.start().line, span.start().column + 1);
        let sites = &self.cx.sites;
        let first = sites.partition_point(|site| (site.line, site.column) < start);
        sites[first..]
            .iter()
            .take_while(|site| (site.line, site.column) == start)
            .find_map(|site| match &site.kind {
                Kind::Path { path, .. } => Some(path.as_slice()),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// Whether `ty` is one of [`OTHER_TYPES`], behind any references.
    fn is_other_type(&self, ty: &Type) -> bool {
        match ty {
            Type::Reference(reference) => self.is_other_type(&reference.elem),
            Type::Paren(paren) => self.is_other_type(&paren.elem),
            Type::Path(path) => self.resolved(path.span()).last().is_some_and(|name| OTHER_TYPES.contains(&name.as_str())),
            _ => false,
        }
    }

    fn declared_type(&self, ty: &Type) -> BoundType {
        if self.is_other_type(ty) {
            BoundType::OtherRepaint
        } else if self.is_builder_type(ty) {
            BoundType::ThreadBuilder
        } else {
            BoundType::Unknown
        }
    }

    fn is_builder_type(&self, ty: &Type) -> bool {
        match ty {
            Type::Paren(paren) => self.is_builder_type(&paren.elem),
            Type::Group(group) => self.is_builder_type(&group.elem),
            Type::Path(path) if path.qself.is_none() => resolves_to_thread_item(&self.frames, 0, &segments(&path.path), Space::Types, "Builder"),
            _ => false,
        }
    }

    /// Whether `path` names an inherent method of the standard-library builder.
    fn is_builder_method(&self, path: &syn::ExprPath, method: &str) -> bool {
        let path_segments = segments(&path.path);
        let Some((name, owner)) = path_segments.split_last() else { return false };
        name == method
            && match &path.qself {
                Some(qself) => qself.as_token.is_none() && self.is_builder_type(&qself.ty),
                None => resolves_to_thread_item(&self.frames, 0, owner, Space::Types, "Builder"),
            }
    }

    fn value_type(&self, expr: &Expr) -> BoundType {
        match peel(expr) {
            Expr::Path(path) if path.qself.is_none() => path
                .path
                .get_ident()
                .map(plain)
                .and_then(|name| self.binding(&name))
                .filter(|bound| bound.kind != BoundType::ThreadBuilder || !hides_local(&self.frames, bound.frames, false, &bound.name))
                .map_or(BoundType::Unknown, |bound| bound.kind),
            Expr::Call(call) if matches!(peel(&call.func), Expr::Path(path) if self.is_builder_method(path, "new")) => BoundType::ThreadBuilder,
            Expr::MethodCall(call) if matches!(plain(&call.method).as_str(), "name" | "stack_size") => match self.value_type(&call.receiver) {
                BoundType::ThreadBuilder => BoundType::ThreadBuilder,
                _ => BoundType::Unknown,
            },
            _ => BoundType::Unknown,
        }
    }

    fn is_thread_spawn(&self, path: &syn::ExprPath) -> bool {
        if self.is_builder_method(path, "spawn") {
            return true;
        }
        let hidden = path.path.get_ident().and_then(|name| self.binding(&plain(name))).map_or(0, |bound| bound.frames);
        path.qself.is_none() && resolves_to_thread_item(&self.frames, hidden, &segments(&path.path), Space::Values, "spawn")
    }

    fn is_waker(&self, callee: &str) -> bool {
        self.cx.scope.allows(&format!("{ID}:{callee}"), self.cx.path)
    }

    fn is_waker_call(&self, path: &syn::ExprPath) -> bool {
        if self.is_thread_spawn(path) {
            return self.is_waker(THREAD_WAKER);
        }
        let mut names = path.path.segments.iter().rev();
        let (Some(name), Some(owner)) = (names.next(), names.next()) else { return false };
        let key = format!("{}::{}", owner.ident, name.ident);
        key != THREAD_WAKER && self.is_waker(&key)
    }

    /// Records the call whose name or path starts at `span`.
    fn leave_out(&mut self, span: proc_macro2::Span) {
        let start = span.start();
        self.found.insert((start.line, start.column + 1));
    }

    /// Visits the arguments of a waker, whose closures are the waker's.
    fn waker_args<'a>(&mut self, args: impl IntoIterator<Item = &'a Expr>) {
        for arg in args {
            let outer = self.waker;
            self.waker |= matches!(peel(arg), Expr::Closure(_));
            self.visit_expr(arg);
            self.waker = outer;
        }
    }
}

/// Whether one of `args` is a closure.
fn has_closure<'a>(args: impl IntoIterator<Item = &'a Expr>) -> bool {
    args.into_iter().any(|arg| matches!(peel(arg), Expr::Closure(_)))
}

impl<'ast> Visit<'ast> for OtherRepaints<'_> {
    fn visit_item(&mut self, i: &'ast syn::Item) {
        let outer = std::mem::take(&mut self.names);
        visit::visit_item(self, i);
        self.names = outer;
    }
    fn visit_item_mod(&mut self, i: &'ast syn::ItemMod) {
        self.within(Frame::of_module(i, self.cx.include_tests), |found| visit::visit_item_mod(found, i));
    }
    fn visit_item_impl(&mut self, i: &'ast syn::ItemImpl) {
        self.within(Frame::of_generics(&i.generics, self.cx.include_tests), |found| {
            let kind = found.declared_type(&i.self_ty);
            found.bind("self".to_owned(), kind);
            visit::visit_item_impl(found, i);
        });
    }
    fn visit_item_fn(&mut self, i: &'ast syn::ItemFn) {
        self.within(Frame::of_generics(&i.sig.generics, self.cx.include_tests), |found| visit::visit_item_fn(found, i));
    }
    fn visit_impl_item_fn(&mut self, i: &'ast syn::ImplItemFn) {
        self.within(Frame::of_generics(&i.sig.generics, self.cx.include_tests), |found| found.scoped(|found| visit::visit_impl_item_fn(found, i)));
    }
    fn visit_item_trait(&mut self, i: &'ast syn::ItemTrait) {
        self.within(Frame::of_generics(&i.generics, self.cx.include_tests), |found| visit::visit_item_trait(found, i));
    }
    fn visit_trait_item_fn(&mut self, i: &'ast syn::TraitItemFn) {
        self.within(Frame::of_generics(&i.sig.generics, self.cx.include_tests), |found| found.scoped(|found| visit::visit_trait_item_fn(found, i)));
    }
    fn visit_expr_closure(&mut self, e: &'ast syn::ExprClosure) {
        self.scoped(|found| visit::visit_expr_closure(found, e));
    }
    fn visit_block(&mut self, b: &'ast syn::Block) {
        self.within(Frame::of_block(b, self.cx.include_tests), |found| found.scoped(|found| visit::visit_block(found, b)));
    }
    fn visit_arm(&mut self, a: &'ast syn::Arm) {
        self.scoped(|found| visit::visit_arm(found, a));
    }
    fn visit_expr_if(&mut self, e: &'ast syn::ExprIf) {
        self.scoped(|found| {
            found.visit_expr(&e.cond);
            found.visit_block(&e.then_branch);
        });
        if let Some((_, otherwise)) = &e.else_branch {
            self.visit_expr(otherwise);
        }
    }
    fn visit_expr_while(&mut self, e: &'ast syn::ExprWhile) {
        self.scoped(|found| visit::visit_expr_while(found, e));
    }
    fn visit_expr_for_loop(&mut self, e: &'ast syn::ExprForLoop) {
        self.visit_expr(&e.expr);
        self.scoped(|found| {
            found.visit_pat(&e.pat);
            found.visit_block(&e.body);
        });
    }
    /// The value is read before the pattern binds its names.
    fn visit_expr_let(&mut self, e: &'ast syn::ExprLet) {
        self.visit_expr(&e.expr);
        self.visit_pat(&e.pat);
    }
    /// The value is read before the pattern binds its names.
    fn visit_local(&mut self, l: &'ast syn::Local) {
        let mut kind = BoundType::Unknown;
        if let Some(init) = &l.init {
            kind = self.value_type(&init.expr);
            self.visit_expr(&init.expr);
            if let Some((_, diverge)) = &init.diverge {
                self.visit_expr(diverge);
            }
        }
        let (pat, kind) = match &l.pat {
            Pat::Type(typed) => (&*typed.pat, self.declared_type(&typed.ty)),
            pat => (pat, kind),
        };
        match pat {
            Pat::Ident(name) => {
                let kind = if kind == BoundType::ThreadBuilder && has_cfg(&l.attrs) { BoundType::Unknown } else { kind };
                self.bind(plain(&name.ident), kind);
            }
            pat => self.visit_pat(pat),
        }
    }
    fn visit_pat_ident(&mut self, p: &'ast syn::PatIdent) {
        self.bind(plain(&p.ident), BoundType::Unknown);
        visit::visit_pat_ident(self, p);
    }
    fn visit_pat_type(&mut self, p: &'ast syn::PatType) {
        match &*p.pat {
            Pat::Ident(name) => {
                let kind = self.declared_type(&p.ty);
                self.bind(plain(&name.ident), kind);
            }
            _ => visit::visit_pat_type(self, p),
        }
    }
    fn visit_expr_call(&mut self, e: &'ast syn::ExprCall) {
        if has_closure(&e.args) && matches!(peel(&e.func), Expr::Path(path) if self.is_waker_call(path)) {
            self.waker_args(&e.args);
        } else {
            visit::visit_expr_call(self, e);
        }
    }
    fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
        if self.waker {
            self.leave_out(e.span());
        }
    }
    fn visit_expr_method_call(&mut self, e: &'ast syn::ExprMethodCall) {
        if e.method == REPAINT && (self.waker || self.value_type(&e.receiver) == BoundType::OtherRepaint) {
            self.leave_out(e.method.span());
        }
        if plain(&e.method) == "spawn"
            && has_closure(&e.args)
            && self.value_type(&e.receiver) == BoundType::ThreadBuilder
            && self.is_waker(THREAD_WAKER)
        {
            self.visit_expr(&e.receiver);
            self.waker_args(&e.args);
        } else {
            visit::visit_expr_method_call(self, e);
        }
    }
}
