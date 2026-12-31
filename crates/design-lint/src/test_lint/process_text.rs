//! `file/process-text`: a file of `/proc` with a process's name read as UTF-8.

use proc_macro2::{Span, TokenStream};
use quote::ToTokens as _;
use syn::visit::{self, Visit};
use syn::{Arm, Expr, ExprCall, ExprMethodCall, FieldValue, ImplItemConst, ImplItemFn, Item, Macro, Stmt, TraitItemConst, TraitItemFn};

use super::{PROCESS_TEXT, Words, evaluated_macro_args, finding, for_tests};
use crate::report::Finding;
use crate::time_bounds::{expr_attrs, item_attrs, stmt_attrs};

/// The function of `std::fs` and `std::io`, and the method of `Read`, that fail on bytes that are not UTF-8.
const READER: &str = "read_to_string";
/// The files of a process in `/proc` with bytes that the process or its user chooses.
const FILES: [&str; 5] = ["status", "stat", "comm", "cmdline", "environ"];

/// Whether the rule reads the file.
pub(super) fn applies(src: &str) -> bool {
    src.contains(READER) && src.contains("/proc")
}

/// The findings of a file that ships.
pub(super) fn check(tree: &syn::File) -> Vec<Finding> {
    if for_tests(&tree.attrs) {
        return Vec::new();
    }
    let mut reads = Reads { findings: Vec::new() };
    reads.visit_file(tree);
    reads.findings
}

/// The entry of [`FILES`] that a string in `tokens` is the path of: `"/proc/self/stat"`, or the one in
/// `format!("/proc/{pid}/stat")`, also below the `task` folder of a process. The whole path must be in one string, so
/// `format!("/proc/{pid}/{}", "status")` is missed. `/proc/stat` and `/proc/cmdline` belong to no
/// process, and neither does a file further down, such as `/proc/sys/fs/binfmt_misc/status`.
fn process_file(tokens: TokenStream) -> Option<&'static str> {
    Words::of(tokens).strings.iter().find_map(|text| {
        let parts: Vec<&str> = text.strip_prefix("/proc/")?.split('/').collect();
        let ([_, file] | [_, "task", _, file]) = parts.as_slice() else { return None };
        FILES.into_iter().find(|name| name == file)
    })
}

struct Reads {
    findings: Vec<Finding>,
}

impl Reads {
    fn read(&mut self, tokens: TokenStream, span: Span) {
        if let Some(file) = process_file(tokens) {
            let advice = match file {
                "cmdline" | "environ" => "Split the bytes at NUL and keep them as bytes or `OsStr`.",
                _ => "Read the bytes and use `String::from_utf8_lossy`.",
            };
            self.findings.push(finding(PROCESS_TEXT, span, format!("`{READER}` fails on non-UTF-8 bytes in `{file}`. {advice}")));
        }
    }
}

impl<'ast> Visit<'ast> for Reads {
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

    // `std::fs::read_to_string(path)` and `std::io::read_to_string(File::open(path)?)`
    fn visit_expr_call(&mut self, e: &'ast ExprCall) {
        if let Expr::Path(function) = &*e.func
            && let Some(name) = function.path.segments.last()
            && name.ident == READER
        {
            self.read(e.args.to_token_stream(), name.ident.span());
        }
        visit::visit_expr_call(self, e);
    }

    // `File::open(path)?.read_to_string(&mut text)`
    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        if e.method == READER {
            self.read(e.receiver.to_token_stream(), e.method.span());
        }
        visit::visit_expr_method_call(self, e);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        for arg in evaluated_macro_args(mac) {
            Reads::visit_expr(self, &arg);
        }
    }
}
