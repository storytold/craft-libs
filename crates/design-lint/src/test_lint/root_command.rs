//! `root/unchecked`: a place that runs a command as root and does not say what keeps its files from changing.

use proc_macro2::Span;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{
    Attribute, Expr, ExprField, ExprMethodCall, ExprPath, FieldPat, FieldValue, ImplItemConst, ImplItemFn, Item, ItemFn, LitStr, Macro, Member, Stmt,
    TraitItemConst, TraitItemFn,
};

use super::{Path, ROOT_UNCHECKED, evaluated_macro_args, finding, for_tests, peel};
use crate::report::Finding;
use crate::time_bounds::{expr_attrs, item_attrs, stmt_attrs};

/// The function of `craft-update` that starts a command as root, and the one that finds `pkexec`.
const RUNNER: &str = "run_as_root";
const FINDER: &str = "pkexec";
/// The programs that run a command as root.
const PROGRAMS: [&str; 4] = ["pkexec", "sudo", "doas", "run0"];

/// The findings of the shipped file with the text `src` at `path`, from the workspace root.
pub(super) fn check(src: &str, tree: &syn::File, path: &Path) -> Vec<Finding> {
    let updater = path.starts_with("crates/update/src");
    // This file names the programs and starts none.
    let own = path == Path::new("crates/design-lint/src/test_lint/root_command.rs");
    if own || for_tests(&tree.attrs) || !updater && !src.contains(RUNNER) && !PROGRAMS.iter().any(|program| src.contains(program)) {
        return Vec::new();
    }
    let mut scan = Scan {
        updater,
        helpers: path == Path::new("crates/update/src/install.rs"),
        collecting_aliases: true,
        aliases: Vec::new(),
        findings: Vec::new(),
    };
    scan.visit_file(tree);
    scan.collecting_aliases = false;
    scan.visit_file(tree);
    scan.findings
}

struct Scan {
    /// Whether the file is one of `craft-update`, where a field `run` is that of `install::linux::Root`.
    updater: bool,
    /// Whether the file defines [`RUNNER`] and [`FINDER`].
    helpers: bool,
    collecting_aliases: bool,
    aliases: Vec<(syn::Ident, &'static str)>,
    findings: Vec<Finding>,
}

impl Scan {
    /// Whether a path ends with `name` or one of its aliases.
    fn path_names(&self, path: &syn::Path, name: &str) -> bool {
        path.segments.last().is_some_and(|s| s.ident == name || self.aliases.iter().any(|(alias, original)| *original == name && alias == &s.ident))
    }

    fn names(&self, e: &Expr, name: &str) -> bool {
        matches!(peel(e), Expr::Path(p) if self.path_names(&p.path, name))
    }

    /// Whether `member` is the field `run` of `Root`.
    fn is_run(&self, member: &Member) -> bool {
        self.updater && matches!(member, Member::Named(name) if name == "run")
    }

    /// Whether the rule reads a function: it is neither test code nor one of the two helpers.
    fn reads(&self, attrs: &[Attribute], name: &syn::Ident) -> bool {
        !(for_tests(attrs) || self.helpers && (name == RUNNER || name == FINDER))
    }

    fn found(&mut self, what: &str, span: Span) {
        if self.collecting_aliases {
            return;
        }
        let message = format!(
            "`{what}` runs a command as root, and a download can change after its checksum was checked; build the command with \
             `root_step::with_checked_copies` when it takes a file, and say in a marker why the command is safe"
        );
        self.findings.push(finding(ROOT_UNCHECKED, span, message));
    }
}

impl<'ast> Visit<'ast> for Scan {
    fn visit_attribute(&mut self, _: &'ast Attribute) {}

    fn visit_item(&mut self, item: &'ast Item) {
        if !for_tests(item_attrs(item)) {
            visit::visit_item(self, item);
        }
    }

    fn visit_item_fn(&mut self, f: &'ast ItemFn) {
        if self.reads(&f.attrs, &f.sig.ident) {
            visit::visit_item_fn(self, f);
        }
    }

    fn visit_impl_item_fn(&mut self, f: &'ast ImplItemFn) {
        if !for_tests(&f.attrs) {
            visit::visit_impl_item_fn(self, f);
        }
    }

    fn visit_impl_item_const(&mut self, c: &'ast ImplItemConst) {
        if !for_tests(&c.attrs) {
            visit::visit_impl_item_const(self, c);
        }
    }

    fn visit_trait_item_fn(&mut self, f: &'ast TraitItemFn) {
        if !for_tests(&f.attrs) {
            visit::visit_trait_item_fn(self, f);
        }
    }

    fn visit_trait_item_const(&mut self, c: &'ast TraitItemConst) {
        if !for_tests(&c.attrs) {
            visit::visit_trait_item_const(self, c);
        }
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if !for_tests(stmt_attrs(stmt)) {
            visit::visit_stmt(self, stmt);
        }
    }

    fn visit_expr(&mut self, e: &'ast Expr) {
        if !for_tests(expr_attrs(e)) {
            visit::visit_expr(self, e);
        }
    }

    fn visit_use_rename(&mut self, rename: &'ast syn::UseRename) {
        if self.collecting_aliases
            && let Some(name) = [RUNNER, FINDER].into_iter().find(|name| rename.ident == *name)
        {
            self.aliases.push((rename.rename.clone(), name));
        }
    }

    fn visit_expr_call(&mut self, e: &'ast syn::ExprCall) {
        // Only a call of `pkexec` counts: a local with the path of the program often has the same name.
        if self.names(&e.func, FINDER) {
            self.found(FINDER, e.span());
        }
        visit::visit_expr_call(self, e);
    }

    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        // `pkexec().is_some()` only asks whether polkit is there.
        let asks = matches!(peel(&e.receiver), Expr::Call(call) if self.names(&call.func, FINDER));
        if self.collecting_aliases || !(asks && (e.method == "is_some" || e.method == "is_none")) {
            visit::visit_expr_method_call(self, e);
        }
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        if !for_tests(&arm.attrs) {
            visit::visit_arm(self, arm);
        }
    }

    // What the field `run` holds runs where the field is used.
    fn visit_field_value(&mut self, field: &'ast FieldValue) {
        if !(for_tests(&field.attrs) || self.is_run(&field.member) && self.names(&field.expr, RUNNER)) {
            visit::visit_field_value(self, field);
        }
    }

    fn visit_field_pat(&mut self, field: &'ast FieldPat) {
        if self.is_run(&field.member) {
            self.found("Root::run", field.span());
        }
        visit::visit_field_pat(self, field);
    }

    fn visit_expr_field(&mut self, e: &'ast ExprField) {
        if self.is_run(&e.member) {
            self.found("Root::run", e.span());
        }
        visit::visit_expr_field(self, e);
    }

    fn visit_expr_path(&mut self, e: &'ast ExprPath) {
        if self.path_names(&e.path, RUNNER) {
            self.found(RUNNER, e.span());
        }
    }

    fn visit_lit_str(&mut self, text: &'ast LitStr) {
        let value = text.value();
        let program = value.rsplit('/').next().unwrap_or_default();
        if PROGRAMS.contains(&program) {
            self.found(program, text.span());
        }
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        for arg in evaluated_macro_args(mac) {
            Scan::visit_expr(self, &arg);
        }
    }
}
