//! `contract/double-press`: a double click is read together with what both presses went down on.
//!
//! The click count of a press goes by time and distance alone. Its first press can have been a click on a control beside the
//! target, or on one that the click took away. `Cx::double_pressed`, `Cx::part_double_pressed`,
//! `Cx::part_double_pressed_as`, `Cx::press_count`, `Cx::part_presses` and `runtime::pointer::double_pressed_on` count only
//! the presses on the target.
//!
//! The rule reports `PressState::double_pressed`, called or passed on as a value, and a comparison that tells a first press
//! from a second one by the field `clicks` of a local or a field named `start` or `press`: `start.clicks >= 2`,
//! `press.clicks == 2`, `start.clicks < 2`. A comparison with 1 by `==` or `!=` asks for the first press and passes. So does
//! the `clicks` of a canvas tool's `pointer`, whose presses are all on the canvas. A count that is kept in another local
//! first is not followed.
//!
//! `double_pressed` on a parameter of the type `Cx` is the one that counts the presses on the target. The type is known by
//! its own name, so `Cx` and `PressState` are not followed through an import that renames them. A name without a written type
//! is taken for a `Cx` when it is `cx`, and so is a field.
//!
//! The functions that may read the count are a list in the scope, under the key `contract/double-press:` and the function's
//! name, with its type in front (`Rulers::update`).

use syn::visit::{self, Visit};
use syn::{
    Attribute, BinOp, Expr, ExprBinary, ExprLit, ExprMatch, ExprMethodCall, ExprPath, Ident, ImplItem, Item, Lit, Macro, Member, Pat, PatType,
    Signature, TraitItem, Type,
};

use crate::report::Finding;
use crate::rules::{is_test_attr, last_two};
use crate::test_lint::bound_names;
use crate::time_bounds::{impl_item_attrs, item_attrs, trait_item_attrs};

use super::Cx;
use super::bindings::{Scopes, Source, visit_evaluated, visit_match, visit_scopes};
use super::types::self_name;

/// A double click is read by the click count alone.
pub const ID: &str = "contract/double-press";

pub(super) fn check(cx: &Cx<'_>, out: &mut Vec<Finding>) {
    let mut reads = Reads { cx, out, owner: None, function: String::new(), typed: Vec::new() };
    if !reads.skipped(&cx.file.attrs) {
        reads.visit_file(cx.file);
    }
}

struct Reads<'a, 'c> {
    cx: &'a Cx<'c>,
    out: &'a mut Vec<Finding>,
    /// The type or the trait whose functions are read.
    owner: Option<String>,
    /// The function around the code being read, with its type in front. Empty outside functions.
    function: String,
    /// The parameters and locals around the code being read, and whether their type is `Cx`, where it is known.
    typed: Vec<(String, Option<bool>)>,
}

impl Reads<'_, '_> {
    /// Whether `receiver` is a `Cx`. The name of the local or the field decides where the type is not known.
    fn is_cx(&self, receiver: &Expr) -> bool {
        self.known_cx(receiver).unwrap_or_else(|| match bare(receiver) {
            Expr::Path(local) => local.path.is_ident("cx"),
            Expr::Field(field) => matches!(&field.member, Member::Named(name) if name == "cx"),
            _ => false,
        })
    }

    /// Whether the type of `expr` is `Cx`; `None` when it is not known.
    fn known_cx(&self, expr: &Expr) -> Option<bool> {
        let Expr::Path(local) = bare(expr) else { return None };
        let name = local.path.get_ident()?;
        if name == "self" {
            return Some(self.owner.as_deref() == Some("Cx"));
        }
        self.typed.iter().rev().find(|(typed, _)| name == typed)?.1
    }

    fn note_type(&mut self, typed: &PatType) {
        if let Pat::Ident(name) = &*typed.pat {
            self.typed.push((name.ident.to_string(), Some(is_cx_type(&typed.ty))));
        } else {
            self.note_unknown(&typed.pat);
        }
    }

    /// Notes the names of `pat`, which hide the parameters and locals of these names.
    fn note_unknown(&mut self, pat: &Pat) {
        self.typed.extend(bound_names(pat).into_iter().map(|name| (name.to_string(), None)));
    }

    fn skipped(&self, attrs: &[Attribute]) -> bool {
        !self.cx.include_tests && attrs.iter().any(is_test_attr)
    }

    fn in_function(&mut self, sig: &Signature, walk: impl FnOnce(&mut Self)) {
        let name = &sig.ident;
        let function = self.owner.as_ref().map_or_else(|| name.to_string(), |owner| format!("{owner}::{name}"));
        let around = (std::mem::replace(&mut self.function, function), std::mem::take(&mut self.typed));
        for input in &sig.inputs {
            if let syn::FnArg::Typed(typed) = input {
                self.note_type(typed);
            }
        }
        walk(self);
        (self.function, self.typed) = around;
    }

    fn flag(&mut self, span: proc_macro2::Span) {
        let message = format!(
            "`{}` takes two quick presses for a double click, also when the first one was on something else; ask \
             `Cx::part_double_pressed`, `Cx::part_presses` or `pointer::double_pressed_on`, which count the presses on the target",
            self.function
        );
        self.cx.flag_span(self.out, ID, &format!("{ID}:{}", self.function), span, message);
    }
}

impl Scopes for Reads<'_, '_> {
    fn bound(&self) -> usize {
        self.typed.len()
    }

    fn release(&mut self, len: usize) {
        self.typed.truncate(len);
    }

    fn enter(&mut self, pat: &Pat, source: Source<'_>) {
        match (pat, source) {
            (Pat::Type(typed), _) => self.note_type(typed),
            (Pat::Ident(name), Source::Value(value)) => {
                let known = self.known_cx(value);
                self.typed.push((name.ident.to_string(), known));
            }
            _ => self.note_unknown(pat),
        }
    }
}

impl<'ast> Visit<'ast> for Reads<'_, '_> {
    visit_scopes!('ast);

    fn visit_expr_match(&mut self, e: &'ast ExprMatch) {
        visit_match(self, e);
    }

    fn visit_item(&mut self, item: &'ast Item) {
        if self.skipped(item_attrs(item)) {
            return;
        }
        let owner = match item {
            Item::Impl(block) => self_name(block),
            Item::Trait(item) => Some(item.ident.to_string()),
            _ => None,
        };
        let around = std::mem::replace(&mut self.owner, owner);
        visit::visit_item(self, item);
        self.owner = around;
    }

    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        self.in_function(&function.sig, |walk| visit::visit_item_fn(walk, function));
    }

    fn visit_impl_item(&mut self, item: &'ast ImplItem) {
        if !self.skipped(impl_item_attrs(item)) {
            visit::visit_impl_item(self, item);
        }
    }

    fn visit_trait_item(&mut self, item: &'ast TraitItem) {
        if !self.skipped(trait_item_attrs(item)) {
            visit::visit_trait_item(self, item);
        }
    }

    fn visit_impl_item_fn(&mut self, method: &'ast syn::ImplItemFn) {
        self.in_function(&method.sig, |walk| visit::visit_impl_item_fn(walk, method));
    }

    fn visit_trait_item_fn(&mut self, method: &'ast syn::TraitItemFn) {
        self.in_function(&method.sig, |walk| visit::visit_trait_item_fn(walk, method));
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if call.method == "double_pressed" && call.args.is_empty() && !self.is_cx(&call.receiver) {
            self.flag(call.method.span());
        }
        visit::visit_expr_method_call(self, call);
    }

    fn visit_expr_path(&mut self, e: &'ast ExprPath) {
        if last_two(&e.path).is_some_and(|(of, name)| of == "PressState" && name == "double_pressed")
            && let Some(name) = e.path.segments.last()
        {
            self.flag(name.ident.span());
        }
        visit::visit_expr_path(self, e);
    }

    fn visit_expr_binary(&mut self, e: &'ast ExprBinary) {
        let clicks = match (clicks_of_press(&e.left), number(&e.right), clicks_of_press(&e.right), number(&e.left)) {
            (Some(clicks), Some(limit), ..) => tells_second(&e.op, |count| (count, limit)).then_some(clicks),
            (.., Some(clicks), Some(limit)) => tells_second(&e.op, |count| (limit, count)).then_some(clicks),
            _ => None,
        };
        if let Some(clicks) = clicks {
            self.flag(clicks.span());
        }
        visit::visit_expr_binary(self, e);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        visit_evaluated(self, mac);
    }
}

/// Whether `ty` is `Cx`, also behind references.
fn is_cx_type(ty: &Type) -> bool {
    match ty {
        Type::Reference(inner) => is_cx_type(&inner.elem),
        Type::Path(ty) => ty.path.segments.last().is_some_and(|last| last.ident == "Cx"),
        _ => false,
    }
}

/// `expr` without the parentheses, references and dereferences around it.
pub(super) fn bare(mut expr: &Expr) -> &Expr {
    loop {
        expr = match expr {
            Expr::Paren(inner) => &inner.expr,
            Expr::Group(inner) => &inner.expr,
            Expr::Reference(inner) => &inner.expr,
            Expr::Unary(inner) if matches!(inner.op, syn::UnOp::Deref(_)) => &inner.expr,
            _ => return expr,
        };
    }
}

/// The word `clicks` in `start.clicks` or `press.clicks`, also where `start` or `press` is a field itself.
fn clicks_of_press(expr: &Expr) -> Option<&Ident> {
    let Expr::Field(field) = bare(expr) else { return None };
    let Member::Named(clicks) = &field.member else { return None };
    let of = match bare(&field.base) {
        Expr::Path(local) => local.path.get_ident()?,
        Expr::Field(syn::ExprField { member: Member::Named(name), .. }) => name,
        _ => return None,
    };
    (clicks == "clicks" && (of == "start" || of == "press")).then_some(clicks)
}

fn number(expr: &Expr) -> Option<u64> {
    match bare(expr) {
        Expr::Lit(ExprLit { lit: Lit::Int(number), .. }) => number.base10_parse().ok(),
        _ => None,
    }
}

/// Whether a comparison has one answer for a first press and another one for a second press. `sides` gives its left and its
/// right side for a click count. A comparison with 1 by `==` or `!=` asks for the first press.
fn tells_second(op: &BinOp, sides: impl Fn(u64) -> (u64, u64)) -> bool {
    let holds = |clicks: u64| {
        let (left, right) = sides(clicks);
        match op {
            BinOp::Eq(_) => Some(left == right),
            BinOp::Ne(_) => Some(left != right),
            BinOp::Lt(_) => Some(left < right),
            BinOp::Le(_) => Some(left <= right),
            BinOp::Gt(_) => Some(left > right),
            BinOp::Ge(_) => Some(left >= right),
            _ => None,
        }
    };
    let asks_for_first = matches!(op, BinOp::Eq(_) | BinOp::Ne(_)) && sides(1) == (1, 1);
    !asks_for_first && holds(1) != holds(2)
}
