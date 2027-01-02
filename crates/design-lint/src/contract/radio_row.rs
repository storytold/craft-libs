//! `layout/radio-row`: a `Row` that holds two or more `Radio` buttons wraps.
//!
//! A row with wrapping off can squeeze its last label. The last `.wrap(..)` decides. A missing call or
//! `.wrap(false)` is reported, and an argument such as `.wrap(narrow)` is accepted.

use syn::visit::{self, Visit};
use syn::{Attribute, Block, Expr, ExprCall, ExprClosure, ExprForLoop, ExprIf, ExprLoop, ExprMatch, ExprMethodCall, ExprWhile, Item, Lit, Pat};

use crate::report::Finding;
use crate::rules::is_test_attr;

use super::Cx;

/// A row with two or more radio buttons needs wrapping.
pub const ID: &str = "layout/radio-row";

pub(super) fn check(cx: &Cx<'_>, out: &mut Vec<Finding>) {
    let mut rows = Rows { cx, out };
    if cx.scope.layer(cx.path).is_some() && !rows.skipped(&cx.file.attrs) {
        rows.visit_file(cx.file);
    }
}

/// Finds the rows that are shown where they are built: `Row::new()…show(ui, |ui, cx| { … })`. A row kept in a local
/// first is not followed.
struct Rows<'a, 'c> {
    cx: &'a Cx<'c>,
    out: &'a mut Vec<Finding>,
}

impl Rows<'_, '_> {
    fn skipped(&self, attrs: &[Attribute]) -> bool {
        !self.cx.include_tests && attrs.iter().any(is_test_attr)
    }
}

impl<'ast> Visit<'ast> for Rows<'_, '_> {
    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        if !self.skipped(&module.attrs) {
            visit::visit_item_mod(self, module);
        }
    }

    fn visit_item_fn(&mut self, function: &'ast syn::ItemFn) {
        if !self.skipped(&function.attrs) {
            visit::visit_item_fn(self, function);
        }
    }

    fn visit_item_impl(&mut self, block: &'ast syn::ItemImpl) {
        if !self.skipped(&block.attrs) {
            visit::visit_item_impl(self, block);
        }
    }

    fn visit_impl_item_fn(&mut self, method: &'ast syn::ImplItemFn) {
        if !self.skipped(&method.attrs) {
            visit::visit_impl_item_fn(self, method);
        }
    }

    fn visit_item_trait(&mut self, item: &'ast syn::ItemTrait) {
        if !self.skipped(&item.attrs) {
            visit::visit_item_trait(self, item);
        }
    }

    fn visit_trait_item_fn(&mut self, method: &'ast syn::TraitItemFn) {
        if !self.skipped(&method.attrs) {
            visit::visit_trait_item_fn(self, method);
        }
    }

    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        if !self.skipped(&item.attrs) {
            visit::visit_item_const(self, item);
        }
    }

    fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
        if !self.skipped(&item.attrs) {
            visit::visit_item_static(self, item);
        }
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if let Some(body) = shown_body(call)
            && let Some(span) = unwrapped_row(&call.receiver)
            && radios(|count| count.visit_expr(&body.body)) > 1
        {
            let message = "a `Row` of `Radio` buttons without `.wrap(true)` squeezes the last label in a narrow window; wrap the row".to_owned();
            self.cx.flag_span(self.out, ID, ID, span, message);
        }
        visit::visit_expr_method_call(self, call);
    }
}

/// The body closure in a container's show call.
fn shown_body(call: &ExprMethodCall) -> Option<&ExprClosure> {
    let index = if call.method == "show" || (call.method == "show_with_tip" && call.args.len() == 3) {
        1
    } else if call.method == "show_at" || call.method == "show_at_taking_room" || (call.method == "show_at_with_tip" && call.args.len() == 4) {
        2
    } else {
        return None;
    };
    match call.args.get(index)? {
        Expr::Closure(body) => Some(body),
        _ => None,
    }
}

/// The span of the `Row::new` that the builder chain `expr` starts from, when it has no `.wrap(..)` or its last one is
/// `.wrap(false)`.
fn unwrapped_row(mut expr: &Expr) -> Option<proc_macro2::Span> {
    let mut off = false;
    loop {
        match expr {
            Expr::MethodCall(call) => {
                if call.method == "wrap" && !off {
                    off = call.args.first().is_some_and(is_false);
                    if !off {
                        return None;
                    }
                }
                expr = &call.receiver;
            }
            Expr::Call(call) if makes(call, "Row") => return Some(syn::spanned::Spanned::span(&call.func)),
            _ => return None,
        }
    }
}

fn is_false(expr: &Expr) -> bool {
    matches!(expr, Expr::Lit(lit) if matches!(&lit.lit, Lit::Bool(on) if !on.value))
}

/// Whether `call` is `<name>::new(..)`, by any path that ends so.
fn makes(call: &ExprCall, name: &str) -> bool {
    let Expr::Path(path) = &*call.func else { return false };
    let mut ends = path.path.segments.iter().rev();
    ends.next().is_some_and(|last| last.ident == "new") && ends.next().is_some_and(|owner| owner.ident == name)
}

/// How many `Radio::new` the code `visit` walks makes side by side, at least: a loop counts as two rounds of its body
/// and one of the list or condition it runs over, and of the branches of an `if` or a `match` only the one with the most
/// counts, a `match` arm with its guard and the guards on `_` before it. The body of a container inside is that
/// container's to lay out. A function declared inside shows nothing where it is declared, and its calls are not
/// followed, as those of any other function are not.
fn radios(visit: impl FnOnce(&mut Radios)) -> usize {
    let mut count = Radios(0);
    visit(&mut count);
    count.0
}

struct Radios(usize);

impl Radios {
    fn rounds(&mut self, body: &Block) {
        self.0 += 2 * radios(|count| count.visit_block(body));
    }
}

impl<'ast> Visit<'ast> for Radios {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        self.0 += usize::from(makes(call, "Radio"));
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if shown_body(call).is_none() {
            visit::visit_expr_method_call(self, call);
        }
    }

    fn visit_expr_for_loop(&mut self, looped: &'ast ExprForLoop) {
        self.visit_expr(&looped.expr);
        self.rounds(&looped.body);
    }

    fn visit_expr_while(&mut self, looped: &'ast ExprWhile) {
        self.visit_expr(&looped.cond);
        self.rounds(&looped.body);
    }

    fn visit_expr_loop(&mut self, looped: &'ast ExprLoop) {
        self.rounds(&looped.body);
    }

    fn visit_expr_if(&mut self, branch: &'ast ExprIf) {
        self.visit_expr(&branch.cond);
        let then = radios(|count| count.visit_block(&branch.then_branch));
        let other = branch.else_branch.as_ref().map_or(0, |(_, other)| radios(|count| count.visit_expr(other)));
        self.0 += then.max(other);
    }

    fn visit_expr_match(&mut self, matched: &'ast ExprMatch) {
        self.visit_expr(&matched.expr);
        let (mut most, mut refused) = (0, 0);
        for arm in &matched.arms {
            // Each guard is read once: a second time would double the work at every level of matches in guards.
            let guard = arm.guard.as_ref().map_or(0, |(_, guard)| radios(|count| count.visit_expr(guard)));
            most = most.max(refused + guard + radios(|count| count.visit_expr(&arm.body)));
            // A guard on `_` that refuses has run before a later arm does.
            if let Pat::Wild(_) = &arm.pat {
                refused += guard;
            }
        }
        self.0 += most;
    }
}
