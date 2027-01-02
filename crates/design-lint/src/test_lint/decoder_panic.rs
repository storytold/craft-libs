//! `image/uncaught-panic`: a call into an image decoder that panics on some files, where nothing catches the panic.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use syn::visit::{self, Visit};
use syn::{
    Block, Expr, ExprAssign, ExprCall, ExprClosure, ExprForLoop, ExprIf, ExprLet, ExprMatch, ExprMethodCall, ExprPath, ExprWhile, FnArg, Ident, Item,
    Local, Macro, Pat, Stmt, Type,
};

use super::shipped::{Imports, bare, bodies, bound_names, full_path, imported_in};
use super::vendored_patch::files_below;
use super::{UNCAUGHT_PANIC, crate_of, evaluated_macro_args, finding, for_tests};
use crate::Error;
use crate::report::{Finding, Report};
use crate::time_bounds::{read_source, stmt_attrs};

/// Whether the file can hold a finding.
pub(super) fn applies(src: &str) -> bool {
    ["hayro_jpeg2000", "zune_jpeg"].iter().any(|name| src.contains(name))
}

/// The Rust files of the copies in `<root>/vendor` with a file that can hold a finding, by their path from `root`. They
/// are all files of such a copy outside `fixtures` folders, since the module declarations in one file tell which other
/// files are test code. Links to folders are not followed, and a link to no file is a finding of `vendor/stale-hash`. A
/// file above the size limit is a finding in `report`.
pub(super) fn vendored_sources(root: &Path, report: &mut Report) -> Result<Vec<(PathBuf, String)>, Error> {
    let vendor = root.join("vendor");
    let files = if vendor.is_dir() { files_below(&vendor)? } else { Vec::new() };
    let mut copies: BTreeMap<PathBuf, Vec<(PathBuf, String)>> = BTreeMap::new();
    for name in files {
        let (file, path) = (vendor.join(&name), Path::new("vendor").join(&name));
        let source = name.extension().is_some_and(|e| e == "rs") && name.components().all(|part| part.as_os_str() != "fixtures");
        if !source || !file.is_file() {
            continue;
        }
        match read_source(&file, "Rust source").map_err(|source| Error::Io { path: file, source })? {
            Ok(src) => copies.entry(crate_of(&path)).or_default().push((path, src)),
            Err(finding) => report.findings.push(Finding { path, ..finding }),
        }
    }
    Ok(copies.into_values().filter(|files| files.iter().any(|(_, src)| applies(src))).flatten().collect())
}

/// The findings of a file that ships.
pub(super) fn check(tree: &syn::File) -> Vec<Finding> {
    let mut findings = Vec::new();
    for body in bodies(tree) {
        let mut calls = Calls { imports: body.imports, place: Place::Open, locals: Vec::new(), findings: Vec::new() };
        for input in &body.sig.inputs {
            if let FnArg::Typed(input) = input {
                let decoder = calls.names_decoder(|names| names.visit_type(&input.ty));
                calls.bind(&input.pat, decoder);
            }
        }
        calls.visit_block(body.block);
        findings.append(&mut calls.findings);
    }
    findings
}

/// What becomes of a panic in the current code.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    /// It leaves the function.
    Open,
    /// The code is an argument of a guard. A panic leaves the function, unless it is one of a closure written here.
    Argument,
    /// A guard catches it.
    Caught,
}

/// A local of the code read so far.
struct Held {
    name: String,
    /// Whether it can be a decoder, or a closure that makes one.
    decoder: bool,
    /// The findings in the closure that it holds.
    closure: Vec<Finding>,
    /// Whether the code gives it to a guard or uses it in a closure given to one.
    guarded: bool,
    /// Whether the code uses it elsewhere.
    open: bool,
}

struct Calls {
    imports: Rc<Imports>,
    place: Place,
    /// The locals around the current code, the innermost last.
    locals: Vec<Held>,
    findings: Vec<Finding>,
}

impl Calls {
    fn local(&self, path: &syn::Path) -> Option<usize> {
        let name = path.get_ident()?;
        self.locals.iter().rposition(|held| *name == held.name)
    }

    /// Whether the code that `visit` visits names a decoder, or a local that can be one.
    fn names_decoder(&self, visit: impl FnOnce(&mut Names<'_>)) -> bool {
        let mut names = Names { calls: self, decoder: false };
        visit(&mut names);
        names.decoder
    }

    /// Adds the names of `pat` to the locals. `decoder` tells whether the value that they come from can be a decoder.
    fn bind(&mut self, pat: &Pat, decoder: bool) {
        let decoder = decoder || self.names_decoder(|names| names.visit_pat(pat));
        let held = |name: &Ident| Held { name: name.to_string(), decoder, closure: Vec::new(), guarded: false, open: false };
        self.locals.extend(bound_names(pat).into_iter().map(held));
    }

    /// Ends the scope of all locals but the first `outer`. The findings in a closure that only guards use are dropped.
    fn leave(&mut self, outer: usize) {
        for held in self.locals.drain(outer..) {
            if held.open || !held.guarded {
                self.findings.extend(held.closure);
            }
        }
    }

    /// Visits code that runs before a guard does when it is in the arguments of one.
    fn before_guard(&mut self, visit: impl FnOnce(&mut Self)) {
        let place = self.place;
        if place == Place::Argument {
            self.place = Place::Open;
        }
        visit(self);
        self.place = place;
    }

    /// Whether `function`, which a call names, has the name `name` where it is declared.
    fn is_function(&self, function: &Expr, name: &str) -> bool {
        matches!(bare(function), Expr::Path(function) if full_path(&function.path, &self.imports).rsplit("::").next() == Some(name))
    }

    /// Whether `expr` is a closure, or one in `AssertUnwindSafe`.
    fn is_closure(&self, expr: &Expr) -> bool {
        match bare(expr) {
            Expr::Closure(_) => true,
            Expr::Call(call) => self.is_function(&call.func, "AssertUnwindSafe") && call.args.iter().any(|arg| self.is_closure(arg)),
            _ => false,
        }
    }

    fn report(&mut self, call: &Ident) {
        if self.place != Place::Caught {
            let message = format!(
                "`{call}` of this decoder panics on some files; call it in a closure given to `catch_unwind`, or to a helper named `guarded` that catches the panic"
            );
            self.findings.push(finding(UNCAUGHT_PANIC, call.span(), message));
        }
    }
}

impl<'ast> Visit<'ast> for Calls {
    // A function inside this one is read on its own.
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if !for_tests(stmt_attrs(stmt)) {
            visit::visit_stmt(self, stmt);
        }
    }

    fn visit_block(&mut self, block: &'ast Block) {
        let (outer, locals) = (Rc::clone(&self.imports), self.locals.len());
        if let Some(imports) = imported_in(block, &outer) {
            self.imports = imports;
        }
        visit::visit_block(self, block);
        self.leave(locals);
        self.imports = outer;
    }

    fn visit_local(&mut self, local: &'ast Local) {
        let outer = std::mem::take(&mut self.findings);
        self.before_guard(|calls| visit::visit_local(calls, local));
        let mut found = std::mem::replace(&mut self.findings, outer);
        let value = local.init.as_ref().map(|init| &*init.expr);
        let decoder = value.is_some_and(|value| self.names_decoder(|names| names.visit_expr(value)));
        let closure = value.is_some_and(|value| self.is_closure(value));
        let first = self.locals.len();
        self.bind(&local.pat, decoder);
        // How the code uses a closure tells whether a panic in it is caught.
        match self.locals.get_mut(first) {
            Some(held) if closure => held.closure = found,
            _ => self.findings.append(&mut found),
        }
    }

    fn visit_expr_assign(&mut self, e: &'ast ExprAssign) {
        let target = match bare(&e.left) {
            Expr::Path(target) if target.qself.is_none() => self.local(&target.path),
            _ => None,
        };
        let Some(target) = target else {
            visit::visit_expr_assign(self, e);
            return;
        };
        let outer = std::mem::take(&mut self.findings);
        self.before_guard(|calls| calls.visit_expr(&e.right));
        let mut found = std::mem::replace(&mut self.findings, outer);
        let decoder = self.names_decoder(|names| names.visit_expr(&e.right));
        let closure = self.is_closure(&e.right);
        let held = &mut self.locals[target];
        held.decoder |= decoder;
        // As in a `let`, how the code uses a closure tells whether a panic in it is caught.
        if closure {
            held.closure.append(&mut found);
        } else {
            self.findings.append(&mut found);
        }
    }

    fn visit_expr_closure(&mut self, e: &'ast ExprClosure) {
        let (place, locals) = (self.place, self.locals.len());
        if place == Place::Argument {
            self.place = Place::Caught;
        }
        for pat in &e.inputs {
            self.bind(pat, false);
        }
        self.visit_expr(&e.body);
        self.leave(locals);
        self.place = place;
    }

    fn visit_expr_call(&mut self, e: &'ast ExprCall) {
        self.before_guard(|calls| calls.visit_expr(&e.func));
        let place = self.place;
        self.place = match place {
            Place::Caught => Place::Caught,
            Place::Argument if self.is_function(&e.func, "AssertUnwindSafe") => Place::Argument,
            _ if self.is_function(&e.func, "catch_unwind") || self.is_function(&e.func, "guarded") => Place::Argument,
            _ => Place::Open,
        };
        for arg in &e.args {
            self.visit_expr(arg);
        }
        self.place = place;
    }

    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        self.before_guard(|calls| visit::visit_expr_method_call(calls, e));
        if reads_samples(&e.method.to_string()) && self.names_decoder(|names| names.visit_expr(&e.receiver)) {
            self.report(&e.method);
        }
    }

    // Code also passes a function on as a value.
    fn visit_expr_path(&mut self, e: &'ast ExprPath) {
        if e.qself.is_none()
            && let Some(local) = self.local(&e.path)
        {
            let held = &mut self.locals[local];
            if self.place == Place::Open {
                held.open = true;
            } else {
                held.guarded = true;
            }
            return;
        }
        let owner = match e.qself.as_ref().map(|qualified| &*qualified.ty) {
            // The type in `<JpegDecoder<_>>::decode`.
            Some(Type::Path(owner)) => full_path(&owner.path, &self.imports),
            Some(_) => return,
            None => match full_path(&e.path, &self.imports).rsplit_once("::") {
                Some((owner, _)) => owner.to_owned(),
                None => return,
            },
        };
        if let Some(name) = e.path.segments.last()
            && is_decoder(&owner)
            && (reads_samples(&name.ident.to_string()) || (owner == JPEG_2000 && (name.ident == "new" || name.ident == "from_codestream")))
        {
            self.report(&name.ident);
        }
    }

    fn visit_expr_let(&mut self, e: &'ast ExprLet) {
        visit::visit_expr_let(self, e);
        let decoder = self.names_decoder(|names| names.visit_expr(&e.expr));
        self.bind(&e.pat, decoder);
    }

    fn visit_expr_if(&mut self, e: &'ast ExprIf) {
        let locals = self.locals.len();
        self.visit_expr(&e.cond);
        self.visit_block(&e.then_branch);
        self.leave(locals);
        if let Some((_, branch)) = &e.else_branch {
            self.visit_expr(branch);
        }
    }

    fn visit_expr_while(&mut self, e: &'ast ExprWhile) {
        let locals = self.locals.len();
        visit::visit_expr_while(self, e);
        self.leave(locals);
    }

    fn visit_expr_for_loop(&mut self, e: &'ast ExprForLoop) {
        self.visit_expr(&e.expr);
        let locals = self.locals.len();
        let decoder = self.names_decoder(|names| names.visit_expr(&e.expr));
        self.bind(&e.pat, decoder);
        self.visit_block(&e.body);
        self.leave(locals);
    }

    fn visit_expr_match(&mut self, e: &'ast ExprMatch) {
        self.visit_expr(&e.expr);
        let decoder = self.names_decoder(|names| names.visit_expr(&e.expr));
        for arm in e.arms.iter().filter(|arm| !for_tests(&arm.attrs)) {
            let locals = self.locals.len();
            self.bind(&arm.pat, decoder);
            visit::visit_arm(self, arm);
            self.leave(locals);
        }
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        for arg in evaluated_macro_args(mac) {
            Calls::visit_expr(self, &arg);
        }
    }
}

/// Looks for the name of a decoder.
struct Names<'a> {
    calls: &'a Calls,
    decoder: bool,
}

impl<'ast> Visit<'ast> for Names<'_> {
    fn visit_path(&mut self, path: &'ast syn::Path) {
        self.decoder |= if let Some(local) = self.calls.local(path) {
            self.calls.locals[local].decoder
        } else {
            let path = full_path(path, &self.calls.imports);
            is_decoder(&path) || path.rsplit_once("::").is_some_and(|(owner, _)| is_decoder(owner))
        };
        visit::visit_path(self, path);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        for arg in evaluated_macro_args(mac) {
            Names::visit_expr(self, &arg);
        }
    }
}

/// The type of a JPEG 2000 image, which can panic when it is made too.
const JPEG_2000: &str = "hayro_jpeg2000::Image";

/// Whether `path` is the type of a decoder that panics on some files.
fn is_decoder(path: &str) -> bool {
    path == JPEG_2000 || (path.starts_with("zune_jpeg::") && path.ends_with("::JpegDecoder"))
}

/// Whether the function of a decoder with this name reads more than the headers.
fn reads_samples(function: &str) -> bool {
    function == "decode" || (function.starts_with("decode_") && function != "decode_headers")
}
