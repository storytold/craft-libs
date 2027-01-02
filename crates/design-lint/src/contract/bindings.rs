//! The names that patterns bind and the code in which each of them is known, shared by the rules that follow a local.

use syn::parse::ParseStream;
use syn::visit::Visit;
use syn::{Block, Expr, ExprMatch, Macro, Pat, Token};

use crate::test_lint::evaluated_macro_args;

/// What a pattern is matched with.
#[derive(Clone, Copy)]
pub(super) enum Source<'e> {
    /// The value of the expression.
    Value(&'e Expr),
    /// Each item that a loop takes from the expression.
    Item(&'e Expr),
    /// A value that the code does not show, such as the argument of a closure.
    Unknown,
}

/// A visitor that keeps a list of the names that are bound around the code being read. [`visit_scopes`] gives it the visits
/// that bind names and drop them again.
pub(super) trait Scopes {
    /// The length of the list.
    fn bound(&self) -> usize;

    /// Cuts the list to its first `len` entries.
    fn release(&mut self, len: usize);

    /// Adds every name that `pat` binds, so that each one hides an earlier entry of the same name.
    fn enter(&mut self, pat: &Pat, source: Source<'_>);

    /// Comes before the code of `block`, for a visitor that looks up the items declared in it.
    fn open_block(&mut self, _block: &Block) {}

    /// Comes after the code of the last block that was opened.
    fn close_block(&mut self) {}
}

/// The visits of a [`Scopes`] visitor to the code that binds names, except a `match`, which [`visit_match`] reads.
macro_rules! visit_scopes {
    ($ast:lifetime) => {
        fn visit_block(&mut self, block: &$ast syn::Block) {
            let around = self.bound();
            self.open_block(block);
            syn::visit::visit_block(self, block);
            self.close_block();
            self.release(around);
        }

        fn visit_local(&mut self, local: &$ast syn::Local) {
            syn::visit::visit_local(self, local);
            let source = local.init.as_ref().map_or(Source::Unknown, |init| Source::Value(&init.expr));
            self.enter(&local.pat, source);
        }

        fn visit_expr_let(&mut self, e: &$ast syn::ExprLet) {
            syn::visit::visit_expr_let(self, e);
            self.enter(&e.pat, Source::Value(&e.expr));
        }

        fn visit_expr_if(&mut self, e: &$ast syn::ExprIf) {
            let around = self.bound();
            self.visit_expr(&e.cond);
            self.visit_block(&e.then_branch);
            self.release(around);
            if let Some((_, other)) = &e.else_branch {
                self.visit_expr(other);
            }
        }

        fn visit_expr_while(&mut self, e: &$ast syn::ExprWhile) {
            let around = self.bound();
            syn::visit::visit_expr_while(self, e);
            self.release(around);
        }

        fn visit_expr_for_loop(&mut self, e: &$ast syn::ExprForLoop) {
            self.visit_expr(&e.expr);
            let around = self.bound();
            self.enter(&e.pat, Source::Item(&e.expr));
            self.visit_block(&e.body);
            self.release(around);
        }

        fn visit_expr_closure(&mut self, closure: &$ast syn::ExprClosure) {
            let around = self.bound();
            closure.inputs.iter().for_each(|input| self.enter(input, Source::Unknown));
            syn::visit::visit_expr_closure(self, closure);
            self.release(around);
        }
    };
}
pub(super) use visit_scopes;

/// Reads a `match`, each arm with the names of its own pattern.
pub(super) fn visit_match<'ast, V: Visit<'ast> + Scopes>(visitor: &mut V, e: &'ast ExprMatch) {
    visitor.visit_expr(&e.expr);
    for arm in &e.arms {
        let around = visitor.bound();
        visitor.enter(&arm.pat, Source::Value(&e.expr));
        visitor.visit_arm(arm);
        visitor.release(around);
    }
}

/// Reads the expressions that a macro evaluates, the guard of a `matches!` with the names of its pattern.
pub(super) fn visit_evaluated<V: for<'x> Visit<'x> + Scopes>(visitor: &mut V, mac: &Macro) {
    if mac.path.is_ident("matches")
        && let Ok((value, pat, guard)) = mac.parse_body_with(matched)
    {
        visitor.visit_expr(&value);
        let around = visitor.bound();
        visitor.enter(&pat, Source::Value(&value));
        if let Some(guard) = &guard {
            visitor.visit_expr(guard);
        }
        visitor.release(around);
        return;
    }
    for arg in evaluated_macro_args(mac) {
        visitor.visit_expr(&arg);
    }
}

/// The value, the pattern and the guard of `matches!(value, pattern if guard)`.
pub(super) fn matched(input: ParseStream<'_>) -> syn::Result<(Expr, Pat, Option<Expr>)> {
    let value = input.parse()?;
    input.parse::<Token![,]>()?;
    let pat = Pat::parse_multi_with_leading_vert(input)?;
    let guard = if input.parse::<Option<Token![if]>>()?.is_some() { Some(input.parse()?) } else { None };
    input.parse::<Option<Token![,]>>()?;
    Ok((value, pat, guard))
}
