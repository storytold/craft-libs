//! `atomic/unflushed`: atomic writes that report a file in place as a failed save.

use std::collections::HashSet;

use quote::ToTokens as _;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{Block, Expr, ExprCall, ExprMethodCall, Item, Macro, Pat};

use super::{UNFLUSHED, Words, finding, imports, is_test_code, macro_args};
use crate::report::Finding;

/// The functions of `craft_atomic`, and the methods of its `WriteOptions`, that write a file and flush its folder.
const WRITES: [&str; 11] = [
    "atomic_write",
    "atomic_write_with",
    "atomic_write_custom",
    "atomic_write_with_custom",
    "atomic_write_checked",
    "atomic_write_checked_locked",
    "write_new",
    "write_new_with",
    "write_new_custom",
    "write_new_with_custom",
    "write_new_checked",
];

/// Whether code that names `ident` considers a write whose folder flush failed: `written_but_not_flushed` or a helper
/// such as `accept_unflushed`.
fn considers_flush(ident: &str) -> bool {
    ident.contains("not_flushed") || ident.contains("unflushed")
}

/// What a file can call the writes of `craft_atomic` by.
#[derive(Default)]
pub(super) struct AtomicWrites {
    /// The names that the file's imports give them.
    imported: HashSet<String>,
    /// Whether the file names `craft_atomic::WriteOptions`, whose methods write too.
    options: bool,
}

impl AtomicWrites {
    pub(super) fn of(src: &str, tree: &syn::File) -> Self {
        let mut writes = Self { options: src.contains("craft_atomic::WriteOptions"), ..Self::default() };
        writes.visit_file(tree);
        writes
    }

    /// The findings of a function outside test code.
    pub(super) fn check(&self, block: &Block) -> Vec<Finding> {
        if Words::of(block.to_token_stream()).idents.iter().any(|ident| considers_flush(ident)) {
            return Vec::new();
        }
        let mut calls = Calls { writes: self, findings: Vec::new() };
        calls.visit_block(block);
        calls.findings
    }
}

impl<'ast> Visit<'ast> for AtomicWrites {
    // An import in test code is not visible outside it.
    fn visit_item(&mut self, item: &'ast Item) {
        let attrs = match item {
            Item::Const(i) => i.attrs.as_slice(),
            Item::Fn(i) => &i.attrs,
            Item::Impl(i) => &i.attrs,
            Item::Mod(i) => &i.attrs,
            Item::Static(i) => &i.attrs,
            Item::Trait(i) => &i.attrs,
            Item::Use(i) => &i.attrs,
            _ => &[],
        };
        if !is_test_code(attrs) {
            visit::visit_item(self, item);
        }
    }

    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        if !is_test_code(&f.attrs) {
            visit::visit_impl_item_fn(self, f);
        }
    }

    fn visit_trait_item_fn(&mut self, f: &'ast syn::TraitItemFn) {
        if !is_test_code(&f.attrs) {
            visit::visit_trait_item_fn(self, f);
        }
    }

    fn visit_item_use(&mut self, item: &'ast syn::ItemUse) {
        for (parent, name, local) in imports(&item.tree, "") {
            if parent != "craft_atomic" {
                continue;
            }
            self.options |= name == "*" || name == "WriteOptions";
            if name == "*" {
                self.imported.extend(WRITES.map(str::to_owned));
            } else if WRITES.contains(&name.as_str()) {
                self.imported.insert(local);
            }
        }
    }
}

/// Whether the pattern is `_`, including with a type or parentheses.
pub(super) fn is_wildcard(pat: &Pat) -> bool {
    match pat {
        Pat::Wild(_) => true,
        Pat::Type(typed) => is_wildcard(&typed.pat),
        Pat::Paren(paren) => is_wildcard(&paren.pat),
        _ => false,
    }
}

struct Calls<'a> {
    writes: &'a AtomicWrites,
    findings: Vec<Finding>,
}

impl Calls<'_> {
    /// Reads an expression whose value is dropped: a write there reports nothing, and one in its arguments can.
    fn visit_discarded(&mut self, e: &Expr) {
        match e {
            Expr::Paren(inner) => self.visit_discarded(&inner.expr),
            Expr::Group(inner) => self.visit_discarded(&inner.expr),
            Expr::Call(call) => {
                self.visit_expr(&call.func);
                call.args.iter().for_each(|arg| self.visit_expr(arg));
            }
            Expr::MethodCall(call) if call.method == "ok" => self.visit_discarded(&call.receiver),
            Expr::MethodCall(call) if WRITES.iter().any(|name| call.method == name) => {
                self.visit_expr(&call.receiver);
                call.args.iter().for_each(|arg| self.visit_expr(arg));
            }
            _ => self.visit_expr(e),
        }
    }

    fn found(&mut self, name: &str, span: proc_macro2::Span) {
        self.findings.push(finding(
            UNFLUSHED,
            span,
            format!(
                "`{name}` also fails when the file is in place and only its folder could not be flushed; take that as \
                 written with `craft_atomic::written_but_not_flushed`"
            ),
        ));
    }
}

impl<'ast> Visit<'ast> for Calls<'_> {
    // The walk over the file reads a nested function on its own.
    fn visit_item(&mut self, _: &'ast Item) {}

    // `let _ = atomic_write(..);` reports nothing; `let _ = atomic_write(..)?;` does.
    fn visit_local(&mut self, local: &'ast syn::Local) {
        match &local.init {
            Some(init) if is_wildcard(&local.pat) => self.visit_discarded(&init.expr),
            _ => visit::visit_local(self, local),
        }
    }

    // `_ = atomic_write(..);` drops the value as the `let` does.
    fn visit_expr_assign(&mut self, e: &'ast syn::ExprAssign) {
        if matches!(*e.left, Expr::Infer(_)) { self.visit_discarded(&e.right) } else { visit::visit_expr_assign(self, e) }
    }

    fn visit_expr_call(&mut self, e: &'ast ExprCall) {
        if let Expr::Path(p) = &*e.func {
            let names: Vec<String> = p.path.segments.iter().map(|s| s.ident.to_string()).collect();
            match names.as_slice() {
                [name] if self.writes.imported.contains(name) => self.found(name, e.span()),
                [.., owner, name]
                    if (owner == "craft_atomic" || self.writes.options && owner == "WriteOptions") && WRITES.contains(&name.as_str()) =>
                {
                    self.found(name, e.span());
                }
                _ => {}
            }
        }
        visit::visit_expr_call(self, e);
    }

    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        let method = e.method.to_string();
        // Other types have a `write_new` too, so that one counts only on options that the call itself makes.
        let common = method == "write_new" && !Words::of(e.receiver.to_token_stream()).idents.contains("WriteOptions");
        if self.writes.options && !common && WRITES.contains(&method.as_str()) {
            self.found(&method, e.span());
        }
        visit::visit_expr_method_call(self, e);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        for arg in macro_args(mac) {
            Calls::visit_expr(self, &arg);
        }
    }
}
