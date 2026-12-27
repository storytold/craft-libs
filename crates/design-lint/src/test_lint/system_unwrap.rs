//! `test/system-unwrap`: code for the tests of one system that clippy does not take for test code.
//!
//! Clippy's `allow-unwrap-in-tests`, `allow-expect-in-tests` and `allow-panic-in-tests` look for `#[test]` functions and
//! for an attribute that is `#[cfg(test)]` and nothing more. A `test` inside `all(..)` is not seen, so clippy refuses the
//! `unwrap` of a helper there, and only on the systems where the `cfg` holds. The rule does not look at whether the crate
//! denies the lint: two attributes are right in every crate.

use syn::parse::ParseStream;
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{Arm, Attribute, Expr, ExprMethodCall, ImplItemFn, Item, Macro, Meta, MetaList, Stmt, Token, TraitItemFn};

use super::{SYSTEM_UNWRAP, Words, finding, is_test_fn, macro_args};
use crate::report::Finding;
use crate::time_bounds::{item_attrs, stmt_attrs};

/// The findings of a file that is not test code as a whole.
pub(super) fn check(tree: &syn::File) -> Vec<Finding> {
    let mut calls = Calls::default();
    calls.under(&tree.attrs, |calls| visit::visit_file(calls, tree));
    calls.findings
}

#[derive(Default)]
struct Calls {
    /// Whether a `cfg` around the current node is for the tests of some systems.
    system_tests: bool,
    /// The names in the `allow` and `expect` attributes around the current node.
    allowed: Vec<String>,
    findings: Vec<Finding>,
}

impl Calls {
    /// Runs a walk over what has the attributes `attrs`, unless clippy takes it for test code.
    fn under(&mut self, attrs: &[Attribute], walk: impl FnOnce(&mut Self)) {
        if is_test_fn(attrs) || conditions(attrs).any(|condition| condition.path().is_ident("test")) {
            return;
        }
        let outer = (self.system_tests, self.allowed.len());
        self.system_tests |= conditions(attrs).any(|condition| needs_test(&condition) && names_a_system(&condition));
        let allows = attrs.iter().filter(|attr| attr.path().is_ident("allow") || attr.path().is_ident("expect"));
        self.allowed.extend(allows.filter_map(|attr| attr.meta.require_list().ok()).flat_map(|list| Words::of(list.tokens.clone()).idents));
        walk(self);
        self.system_tests = outer.0;
        self.allowed.truncate(outer.1);
    }

    /// Notes a call of `name`, which the clippy lint `lint` refuses outside test code.
    fn call(&mut self, name: &syn::Ident, lint: &str) {
        if self.system_tests && !self.allowed.iter().any(|allowed| allowed == lint) {
            let message = format!(
                "clippy does not see `test` inside `all(..)`, so a crate that denies clippy::{lint} fails on this `{name}`, on the systems of the `cfg` alone; \
                 write `#[cfg(test)]` and the `cfg` of the system as two attributes"
            );
            self.findings.push(finding(SYSTEM_UNWRAP, name.span(), message));
        }
    }
}

/// The conditions of the `cfg` attributes among `attrs`.
fn conditions(attrs: &[Attribute]) -> impl Iterator<Item = Meta> {
    attrs.iter().filter(|attr| attr.path().is_ident("cfg")).filter_map(|attr| attr.parse_args().ok())
}

fn parts(list: &MetaList) -> Punctuated<Meta, Token![,]> {
    list.parse_args_with(Punctuated::parse_terminated).unwrap_or_default()
}

/// Whether a condition is an `all(..)` with `test` in it.
fn needs_test(condition: &Meta) -> bool {
    match condition {
        Meta::List(list) if list.path.is_ident("all") => parts(list).iter().any(|part| part.path().is_ident("test") || needs_test(part)),
        _ => false,
    }
}

/// Whether a condition depends on the system. A `target_arch` does not: a desktop build has the same one on each system.
fn names_a_system(condition: &Meta) -> bool {
    let words = Words::of(quote::ToTokens::to_token_stream(condition));
    ["unix", "windows", "target_os", "target_family", "target_vendor", "target_env"].iter().any(|name| words.has(name))
}

impl<'ast> Visit<'ast> for Calls {
    fn visit_item(&mut self, item: &'ast Item) {
        self.under(item_attrs(item), |calls| visit::visit_item(calls, item));
    }

    fn visit_impl_item_fn(&mut self, f: &'ast ImplItemFn) {
        self.under(&f.attrs, |calls| visit::visit_impl_item_fn(calls, f));
    }

    fn visit_trait_item_fn(&mut self, f: &'ast TraitItemFn) {
        self.under(&f.attrs, |calls| visit::visit_trait_item_fn(calls, f));
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        self.under(stmt_attrs(stmt), |calls| visit::visit_stmt(calls, stmt));
    }

    fn visit_arm(&mut self, arm: &'ast Arm) {
        self.under(&arm.attrs, |calls| visit::visit_arm(calls, arm));
    }

    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        visit::visit_expr_method_call(self, e);
        // Another number of arguments is a method of another type than `Option` and `Result`.
        match (e.method.to_string().as_str(), e.args.len()) {
            ("unwrap" | "unwrap_err", 0) => self.call(&e.method, "unwrap_used"),
            ("expect" | "expect_err", 1) => self.call(&e.method, "expect_used"),
            _ => {}
        }
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        let Some(name) = mac.path.segments.last().map(|name| &name.ident) else { return };
        // These run nothing of what they get.
        if ["stringify", "quote", "quote_spanned"].iter().any(|tokens| name == tokens) {
            return;
        }
        if name == "panic" {
            self.call(name, "panic");
        }
        // `vec![value; count]`
        let repeated = mac.parse_body_with(|input: ParseStream| {
            let value: Expr = input.parse()?;
            input.parse::<Token![;]>()?;
            Ok(vec![value, input.parse()?])
        });
        for arg in repeated.unwrap_or_else(|_| macro_args(mac)) {
            Calls::visit_expr(self, &arg);
        }
    }
}
