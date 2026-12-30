//! `style/text-role`: a text takes its whole look. An app sets a text's case, weight and size on the style's `TextLook`
//! (`Adjust`), so a component that measures or draws the text with the look's role alone shows none of it. Component code
//! passes the look on (`TextRun::look`), and a style holds a `TextLook`, not a `TypeRole` beside a colour.
//!
//! The rule reads layers 3 to 8. It knows a look by how the file names it: a path through `style` (any `role` under one
//! counts), a parameter of type `TextLook`, the result of a function of the file that returns one, and a `let`, a
//! `match` arm or the closure of an `Option` method bound to any of these. A look that reaches the code another way (an
//! iterator's item, a field of another struct, a macro's argument) is not seen.

use std::collections::BTreeSet;

use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{Expr, FnArg, Item, ItemStruct, Member, Pat, Signature};

use crate::report::Finding;
use crate::rules::is_test_attr;
use crate::time_bounds::item_attrs;

use super::Cx;
use super::style::{is_style_fn, names_type};
use super::types::{derives, flat_items};

/// A text look's role read on its own, or a style that keeps a bare role.
pub const ID: &str = "style/text-role";

/// Methods that give a look back.
const SAME_LOOK: [&str; 7] = ["clone", "as_ref", "in_role", "in_role_of", "set_in", "as_written", "unwrap_or"];

/// Methods of an optional look that give it to their closure.
const GIVES_LOOK: [&str; 8] = ["map", "map_or", "map_or_else", "is_some_and", "is_none_or", "and_then", "filter", "inspect"];

pub(super) fn check(cx: &Cx<'_>, out: &mut Vec<Finding>) {
    if !matches!(cx.scope.layer(cx.path), Some(3..=8)) || cx.file.attrs.iter().any(is_test_attr) {
        return;
    }
    for item in flat_items(&cx.file.items) {
        if let Item::Struct(s) = item
            && derives(&s.attrs).iter().any(|d| d == "ComponentStyle")
        {
            bare_roles(cx, s, out);
        }
    }
    let mut makers = Makers(BTreeSet::new());
    makers.visit_file(cx.file);
    Walk { cx, out, makers: makers.0, looks: BTreeSet::new(), in_style: false }.visit_file(cx.file);
}

fn bare_roles(cx: &Cx<'_>, s: &ItemStruct, out: &mut Vec<Finding>) {
    for field in s.fields.iter().filter(|field| names_type(&field.ty, "TypeRole")) {
        let name = field.ident.as_ref().map(ToString::to_string).unwrap_or_default();
        let message = format!("`{}::{name}` is a bare `TypeRole`; hold the text's `TextLook`, so an app can set its case, weight and size", s.ident);
        // At the name, not the doc comment above it, so a marker covers it.
        cx.flag_span(out, ID, ID, field.ident.span(), message);
    }
}

/// The names of the file's functions that return a `TextLook`.
struct Makers(BTreeSet<String>);

impl Makers {
    fn note(&mut self, sig: &Signature) {
        if matches!(&sig.output, syn::ReturnType::Type(_, ty) if names_type(ty, "TextLook")) {
            self.0.insert(sig.ident.to_string());
        }
    }
}

impl<'ast> Visit<'ast> for Makers {
    fn visit_signature(&mut self, sig: &'ast Signature) {
        self.note(sig);
    }
}

struct Walk<'c, 'a> {
    cx: &'c Cx<'a>,
    out: &'c mut Vec<Finding>,
    makers: BTreeSet<String>,
    /// The names bound to a look where the walk is.
    looks: BTreeSet<String>,
    in_style: bool,
}

impl Walk<'_, '_> {
    fn in_fn(&mut self, sig: &Signature, walk: impl FnOnce(&mut Self)) {
        let outer = (std::mem::take(&mut self.looks), std::mem::replace(&mut self.in_style, is_style_fn(sig)));
        for arg in &sig.inputs {
            if let FnArg::Typed(arg) = arg
                && names_type(&arg.ty, "TextLook")
            {
                self.bind(&arg.pat, true);
            }
        }
        walk(self);
        (self.looks, self.in_style) = outer;
    }

    /// Walks the closure `c`, whose untyped inputs are looks when `given`.
    fn in_closure(&mut self, c: &syn::ExprClosure, given: bool) {
        let outer = self.looks.clone();
        for input in &c.inputs {
            let look = match input {
                Pat::Type(typed) => names_type(&typed.ty, "TextLook"),
                _ => given,
            };
            self.bind(input, look);
        }
        visit::visit_expr_closure(self, c);
        self.looks = outer;
    }

    /// Notes that the names of `pat` are looks, or are no longer.
    fn bind(&mut self, pat: &Pat, look: bool) {
        struct Names<'n>(&'n mut BTreeSet<String>, bool);
        impl<'ast> Visit<'ast> for Names<'_> {
            fn visit_pat_ident(&mut self, i: &'ast syn::PatIdent) {
                if self.1 {
                    self.0.insert(i.ident.to_string());
                } else {
                    self.0.remove(&i.ident.to_string());
                }
            }
        }
        Names(&mut self.looks, look).visit_pat(pat);
    }

    /// Whether `e` is a look, or a part of a style.
    fn is_look(&self, e: &Expr) -> bool {
        match e {
            Expr::Reference(r) => self.is_look(&r.expr),
            Expr::Paren(p) => self.is_look(&p.expr),
            Expr::Unary(u) => self.is_look(&u.expr),
            Expr::Field(f) => matches!(&f.member, Member::Named(name) if name == "style") || self.is_look(&f.base),
            Expr::Path(p) => p.path.get_ident().is_some_and(|name| name == "style" || self.looks.contains(&name.to_string())),
            Expr::MethodCall(m) => {
                let name = m.method.to_string();
                self.makers.contains(&name) || (SAME_LOOK.contains(&name.as_str()) && self.is_look(&m.receiver))
            }
            Expr::Call(c) => {
                matches!(&*c.func, Expr::Path(p) if p.path.segments.last().is_some_and(|s| self.makers.contains(&s.ident.to_string())))
            }
            Expr::If(i) => {
                let last = |block: &syn::Block| matches!(block.stmts.last(), Some(syn::Stmt::Expr(e, None)) if self.is_look(e));
                last(&i.then_branch) || i.else_branch.as_ref().is_some_and(|(_, other)| self.is_look(other))
            }
            Expr::Block(b) => matches!(b.block.stmts.last(), Some(syn::Stmt::Expr(e, None)) if self.is_look(e)),
            _ => false,
        }
    }

    fn flag(&mut self, span: proc_macro2::Span) {
        if !self.in_style {
            let message = "a text look's role read on its own; pass the look (`TextRun::look`), so an app's case, weight and size show";
            self.cx.flag_span(self.out, ID, ID, span, message.to_owned());
        }
    }
}

impl<'ast> Visit<'ast> for Walk<'_, '_> {
    /// Test code is left out.
    fn visit_item(&mut self, item: &'ast Item) {
        if !item_attrs(item).iter().any(is_test_attr) {
            visit::visit_item(self, item);
        }
    }
    fn visit_item_fn(&mut self, i: &'ast syn::ItemFn) {
        self.in_fn(&i.sig, |w| visit::visit_item_fn(w, i));
    }
    fn visit_impl_item_fn(&mut self, i: &'ast syn::ImplItemFn) {
        if !i.attrs.iter().any(is_test_attr) {
            self.in_fn(&i.sig, |w| visit::visit_impl_item_fn(w, i));
        }
    }
    fn visit_trait_item_fn(&mut self, i: &'ast syn::TraitItemFn) {
        if !i.attrs.iter().any(is_test_attr) {
            self.in_fn(&i.sig, |w| visit::visit_trait_item_fn(w, i));
        }
    }
    /// A `let` binds its names to the end of its block.
    fn visit_block(&mut self, block: &'ast syn::Block) {
        let outer = self.looks.clone();
        visit::visit_block(self, block);
        self.looks = outer;
    }
    fn visit_expr_closure(&mut self, c: &'ast syn::ExprClosure) {
        self.in_closure(c, false);
    }
    fn visit_expr_method_call(&mut self, m: &'ast syn::ExprMethodCall) {
        self.visit_expr(&m.receiver);
        let given = GIVES_LOOK.contains(&m.method.to_string().as_str()) && self.is_look(&m.receiver);
        for arg in &m.args {
            match arg {
                Expr::Closure(c) => self.in_closure(c, given),
                arg => self.visit_expr(arg),
            }
        }
    }
    /// An `if let` binds its names in its own blocks.
    fn visit_expr_if(&mut self, i: &'ast syn::ExprIf) {
        let outer = self.looks.clone();
        visit::visit_expr_if(self, i);
        self.looks = outer;
    }
    fn visit_expr_match(&mut self, m: &'ast syn::ExprMatch) {
        self.visit_expr(&m.expr);
        let look = self.is_look(&m.expr);
        for arm in &m.arms {
            let outer = self.looks.clone();
            self.bind(&arm.pat, look);
            self.visit_arm(arm);
            self.looks = outer;
        }
    }
    fn visit_local(&mut self, local: &'ast syn::Local) {
        visit::visit_local(self, local);
        if let Some(init) = &local.init {
            // A tuple binds each name to its own value.
            match (&local.pat, &*init.expr) {
                (Pat::Tuple(names), Expr::Tuple(values)) if names.elems.len() == values.elems.len() => {
                    for (name, value) in names.elems.iter().zip(&values.elems) {
                        self.bind(name, self.is_look(value));
                    }
                }
                (pat, value) => self.bind(pat, self.is_look(value)),
            }
        }
    }
    fn visit_expr_let(&mut self, e: &'ast syn::ExprLet) {
        visit::visit_expr_let(self, e);
        self.bind(&e.pat, self.is_look(&e.expr));
    }
    fn visit_expr_field(&mut self, f: &'ast syn::ExprField) {
        if matches!(&f.member, Member::Named(name) if name == "role") && self.is_look(&f.base) {
            self.flag(f.member.span());
        }
        visit::visit_expr_field(self, f);
    }
    fn visit_pat_struct(&mut self, p: &'ast syn::PatStruct) {
        let look = p.path.segments.last().is_some_and(|s| s.ident == "TextLook");
        if look && p.fields.iter().any(|f| matches!(&f.member, Member::Named(name) if name == "role")) {
            self.flag(p.span());
        }
        visit::visit_pat_struct(self, p);
    }
}
