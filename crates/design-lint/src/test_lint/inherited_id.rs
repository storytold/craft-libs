//! `flatpak/inherited-id`: the variable `FLATPAK_ID` read in code that ships.

use proc_macro2::Span;
use syn::visit::{self, Visit};
use syn::{
    Arm, Expr, ExprCall, ExprLit, ExprMethodCall, FieldValue, ImplItemConst, ImplItemFn, Item, Lit, LitStr, Macro, Stmt, TraitItemConst, TraitItemFn,
};

use super::{INHERITED_ID, evaluated_macro_args, finding, for_tests, peel};
use crate::report::Finding;
use crate::time_bounds::{expr_attrs, item_attrs, stmt_attrs};

// flatpak/inherited-id: allow(the name that the rule looks for)
const VARIABLE: &str = "FLATPAK_ID";
/// The methods of `Command` that set a variable of a child process or take one away.
const SETTERS: [&str; 2] = ["env", "env_remove"];

/// Whether the rule reads the file.
pub(super) fn applies(src: &str) -> bool {
    src.contains(VARIABLE)
}

/// The findings of a file that ships.
pub(super) fn check(tree: &syn::File) -> Vec<Finding> {
    if for_tests(&tree.attrs) {
        return Vec::new();
    }
    let mut names = Names { findings: Vec::new() };
    names.visit_file(tree);
    names.findings
}

/// Whether `e` is the variable's name, also behind `&` or in parentheses.
fn is_variable(e: &Expr) -> bool {
    matches!(peel(e), Expr::Lit(ExprLit { lit: Lit::Str(text), .. }) if text.value() == VARIABLE)
}

/// Whether `func` is one of [`SETTERS`] by its path, as in `std::process::Command::env`.
fn is_setter(func: &Expr) -> bool {
    let Expr::Path(func) = func else { return false };
    let mut names = func.path.segments.iter().rev().map(|segment| &segment.ident);
    names.next().is_some_and(|name| SETTERS.iter().any(|setter| name == setter)) && names.next().is_some_and(|owner| owner == "Command")
}

struct Names {
    findings: Vec<Finding>,
}

impl Names {
    fn found(&mut self, span: Span) {
        let message = format!(
            "`{VARIABLE}` does not show that this process is in a Flatpak: a program on the host can inherit it. \
             Check `Path::new(\"/.flatpak-info\").exists()`, and read the app's id from that file."
        );
        self.findings.push(finding(INHERITED_ID, span, message));
    }
}

impl<'ast> Visit<'ast> for Names {
    // A doc comment is an attribute with a string.
    fn visit_attribute(&mut self, _: &'ast syn::Attribute) {}

    fn visit_item(&mut self, item: &'ast Item) {
        if !for_tests(item_attrs(item)) {
            visit::visit_item(self, item);
        }
    }

    fn visit_impl_item_fn(&mut self, f: &'ast ImplItemFn) {
        if !for_tests(&f.attrs) {
            visit::visit_impl_item_fn(self, f);
        }
    }

    fn visit_trait_item_fn(&mut self, f: &'ast TraitItemFn) {
        if !for_tests(&f.attrs) {
            visit::visit_trait_item_fn(self, f);
        }
    }

    fn visit_impl_item_const(&mut self, i: &'ast ImplItemConst) {
        if !for_tests(&i.attrs) {
            visit::visit_impl_item_const(self, i);
        }
    }

    fn visit_trait_item_const(&mut self, i: &'ast TraitItemConst) {
        if !for_tests(&i.attrs) {
            visit::visit_trait_item_const(self, i);
        }
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if !for_tests(stmt_attrs(stmt)) {
            visit::visit_stmt(self, stmt);
        }
    }

    fn visit_arm(&mut self, arm: &'ast Arm) {
        if !for_tests(&arm.attrs) {
            visit::visit_arm(self, arm);
        }
    }

    fn visit_field_value(&mut self, field: &'ast FieldValue) {
        if !for_tests(&field.attrs) {
            visit::visit_field_value(self, field);
        }
    }

    fn visit_expr(&mut self, e: &'ast Expr) {
        if !for_tests(expr_attrs(e)) {
            visit::visit_expr(self, e);
        }
    }

    // `command.env_remove("FLATPAK_ID")` reads nothing.
    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        let sets = SETTERS.iter().any(|name| e.method == name) && e.args.first().is_some_and(is_variable);
        self.visit_expr(&e.receiver);
        for arg in e.args.iter().skip(usize::from(sets)) {
            self.visit_expr(arg);
        }
    }

    // So does `Command::env_remove(&mut command, "FLATPAK_ID")`.
    fn visit_expr_call(&mut self, e: &'ast ExprCall) {
        let sets = is_setter(&e.func) && e.args.iter().nth(1).is_some_and(is_variable);
        self.visit_expr(&e.func);
        for (at, arg) in e.args.iter().enumerate() {
            if !(sets && at == 1) {
                self.visit_expr(arg);
            }
        }
    }

    fn visit_lit_str(&mut self, text: &'ast LitStr) {
        if text.value() == VARIABLE {
            self.found(text.span());
        }
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        for arg in evaluated_macro_args(mac) {
            Names::visit_expr(self, &arg);
        }
    }
}
