//! `root/unchecked`: a place that runs a command as root and does not say what keeps its files from changing.

use std::collections::HashSet;

use proc_macro2::Span;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{
    Attribute, Block, Expr, ExprField, ExprMethodCall, ExprPath, FieldPat, FieldValue, ImplItemConst, ImplItemFn, Item, ItemFn, ItemMod, LitStr,
    Macro, Member, Stmt, TraitItemConst, TraitItemFn,
};

use super::{Path, ROOT_UNCHECKED, evaluated_macro_args, finding, for_tests, peel};
use crate::report::Finding;
use crate::rules::flatten_use;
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
    let helpers = path == Path::new("crates/update/src/install.rs");
    let mut scan = Scan { updater, helpers, imports: Vec::new(), modules: Vec::new(), findings: Vec::new() };
    scan.module(&tree.items, |scan| visit::visit_file(scan, tree));
    scan.findings
}

/// Each imported name in the code, and the last name of the path it stands for.
type Imports = Vec<(String, String)>;

/// An import of the module or the block at hand.
struct OwnImport {
    local: String,
    /// The last name of its path, or what that stands for in a module around this one.
    original: String,
    /// Whether the path names something in the same module or block, which can be an import too.
    near: bool,
}

impl OwnImport {
    /// The last name of the path that the import stands for, through the other imports of its scope and the `outer` ones.
    fn follow(&self, own: &[Self], outer: &Imports) -> String {
        let mut import = self;
        // No more steps than imports: code that does not compile can go in a circle.
        for _ in own {
            if !import.near {
                break;
            }
            let Some(next) = own.iter().find(|other| other.local == import.original) else {
                let known = outer.iter().find(|(local, _)| *local == import.original);
                return known.map_or(&import.original, |(_, original)| original).clone();
            };
            import = next;
        }
        import.original.clone()
    }
}

struct Scan {
    /// Whether the file is one of `craft-update`, where a field `run` is that of `install::linux::Root`.
    updater: bool,
    /// Whether the file defines [`RUNNER`] and [`FINDER`].
    helpers: bool,
    /// The imports in reach.
    imports: Imports,
    /// The imports of the module around the walk and of those around it, the innermost last.
    modules: Vec<Imports>,
    findings: Vec<Finding>,
}

impl Scan {
    /// Runs a walk of a module or a block with the imports among its `items` and the `outer` ones, which they hide.
    /// In a module (`of_module`), `self` names the imports among the `items`.
    fn scope<'e>(&mut self, items: impl Iterator<Item = &'e Item>, mut outer: Imports, of_module: bool, walk: impl FnOnce(&mut Self)) {
        let mut paths = Vec::new();
        for item in items.filter(|item| !for_tests(item_attrs(item))) {
            if let Item::Use(item) = item {
                flatten_use(&mut Vec::new(), &item.tree, &mut paths);
            }
        }
        let mut own = Vec::new();
        for (local, mut path) in paths {
            let Some(local) = local else {
                // `use super::*`
                outer.extend(self.imports_of(&path).into_iter().flatten().cloned());
                continue;
            };
            let Some(last) = path.pop() else { continue };
            // `use super::start` stands for what the outer module's `start` stands for.
            let import = self.imports_of(&path).and_then(|imports| imports.iter().find(|(name, _)| *name == last));
            let original = import.map(|(_, original)| original.clone()).unwrap_or(last);
            // `use self::elevated as start` and `use elevated as start` stand for what another import here stands for.
            let near = path.is_empty() || of_module && path == ["self"];
            own.push(OwnImport { local, original, near });
        }
        let mut inner: Imports = own.iter().map(|import| (import.local.clone(), import.follow(&own, &outer))).collect();
        let hidden: HashSet<_> = inner.iter().map(|(local, _)| local.clone()).collect();
        inner.extend(outer.into_iter().filter(|(local, _)| !hidden.contains(local)));
        let before = std::mem::replace(&mut self.imports, inner);
        walk(self);
        self.imports = before;
    }

    /// Runs a walk of a file or a module, which sees the imports around it only through a path or `use super::*`.
    fn module(&mut self, items: &[Item], walk: impl FnOnce(&mut Self)) {
        self.modules.push(Imports::new());
        self.scope(items.iter(), Imports::new(), true, |scan| {
            if let Some(own) = scan.modules.last_mut() {
                own.clone_from(&scan.imports);
            }
            walk(scan);
        });
        self.modules.pop();
    }

    /// The imports of the module that `self`, `super` or `super::super` names.
    fn imports_of(&self, module: &[String]) -> Option<&Imports> {
        let supers = match module {
            [first, rest @ ..] if first == "self" => rest,
            [] => return None,
            supers => supers,
        };
        if supers.iter().any(|name| name != "super") {
            return None;
        }
        self.modules.iter().rev().nth(supers.len())
    }

    /// Whether a path ends with `name` or is an import of it.
    fn path_names(&self, path: &syn::Path, name: &str) -> bool {
        let mut module: Vec<_> = path.segments.iter().map(|s| s.ident.to_string()).collect();
        let Some(last) = module.pop() else { return false };
        // `other::start` is not the `start` that this module imports.
        let imports = if module.is_empty() { Some(&self.imports) } else { self.imports_of(&module) };
        last == name || imports.is_some_and(|imports| imports.iter().any(|(local, original)| original == name && *local == last))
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
        let message = format!(
            "`{what}` runs a command as root, and a download can change after its checksum was checked; when the command takes a \
             file, build it with `root_step::with_checked_copies` in `craft-update`, or let it copy the file as root and check \
             the copy in another crate, and say in a marker why the command is safe"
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

    fn visit_item_mod(&mut self, module: &'ast ItemMod) {
        let items = module.content.as_ref().map_or(&[][..], |(_, items)| items);
        self.module(items, |scan| visit::visit_item_mod(scan, module));
    }

    fn visit_block(&mut self, block: &'ast Block) {
        let items = block.stmts.iter().filter_map(|stmt| if let Stmt::Item(item) = stmt { Some(item) } else { None });
        self.scope(items, self.imports.clone(), false, |scan| visit::visit_block(scan, block));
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
        if !(asks && (e.method == "is_some" || e.method == "is_none")) {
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
        if for_tests(&field.attrs) {
            return;
        }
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
