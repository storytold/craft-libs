//! `socket/unbounded-connect`: a connection to a Unix socket that can wait with no limit.

use std::rc::Rc;

use quote::ToTokens as _;
use syn::visit::{self, Visit};
use syn::{Block, Expr, ExprAssign, ExprForLoop, ExprIf, ExprMatch, ExprMethodCall, ExprPath, ExprWhile, Item, Local, Macro, Stmt};

use super::shipped::{Imports, bare, bodies, bound_names, full_path, imported_in};
use super::{UNBOUNDED_CONNECT, Words, evaluated_macro_args, finding, for_tests};
use crate::report::Finding;
use crate::time_bounds::stmt_attrs;

/// Whether the file can hold a finding.
pub(super) fn applies(src: &str) -> bool {
    src.contains("UnixStream") || src.contains("connect_sync")
}

/// The findings of a file that ships.
pub(super) fn check(tree: &syn::File) -> Vec<Finding> {
    let mut findings = Vec::new();
    for body in bodies(tree) {
        let mut connects = Connects { imports: body.imports, locals: Vec::new(), findings: Vec::new() };
        connects.visit_block(body.block);
        findings.append(&mut connects.findings);
    }
    findings
}

/// A local of the code read so far.
#[derive(Clone)]
struct Held {
    name: String,
    /// Whether it holds options of `interprocess` with a limit.
    limited: bool,
    /// Whether it holds the wait mode without a limit.
    unbounded: bool,
}

struct Connects {
    imports: Rc<Imports>,
    /// The locals around the current code, the innermost last.
    locals: Vec<Held>,
    findings: Vec<Finding>,
}

impl Connects {
    /// Whether `mode` names the wait mode of `interprocess` without a limit.
    fn is_unbounded(&self, mode: &Expr) -> bool {
        let Expr::Path(e) = bare(mode) else { return false };
        if let Some(held) = e.path.get_ident().and_then(|name| self.locals.iter().rfind(|held| *name == held.name)) {
            return held.unbounded;
        }
        full_path(&e.path, &self.imports).rsplit("::").next() == Some("Unbounded")
    }

    fn report(&mut self, name: &syn::Ident) {
        self.findings.push(finding(
            UNBOUNDED_CONNECT,
            name.span(),
            format!(
                "`{name}` waits with no limit on Linux while the server's queue is full; connect with `craft_unix_connect::connect_unix`, which \
                 has a time limit"
            ),
        ));
    }

    /// Whether the options that a chain of calls gives have a limit: the last `wait_mode` in it decides.
    fn is_limited(&self, mut options: &Expr) -> bool {
        loop {
            options = match bare(options) {
                Expr::MethodCall(e) if e.method == "wait_mode" => {
                    return !e.args.iter().any(|arg| match bare(arg) {
                        Expr::Path(_) => self.is_unbounded(arg),
                        _ => Words::of(arg.to_token_stream()).has("Unbounded"),
                    });
                }
                Expr::MethodCall(e) => &e.receiver,
                Expr::Path(e) => {
                    let Some(name) = e.path.get_ident() else { return false };
                    return self.locals.iter().rev().find(|held| *name == held.name).is_some_and(|held| held.limited);
                }
                _ => return false,
            };
        }
    }

    /// Reads the body of a loop, which may not run.
    fn body(&mut self, body: &Block) {
        let before = self.locals.clone();
        self.visit_block(body);
        self.join(&before);
    }

    /// Joins the locals of another way to the current code, which has the same ones at its start. A limit counts when both
    /// ways leave one.
    fn join(&mut self, other: &[Held]) {
        self.locals.truncate(other.len());
        for (held, other) in self.locals.iter_mut().zip(other) {
            held.limited &= other.limited;
            held.unbounded |= other.unbounded;
        }
    }
}

impl<'ast> Visit<'ast> for Connects {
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
        self.imports = outer;
        self.locals.truncate(locals);
    }

    fn visit_local(&mut self, local: &'ast Local) {
        visit::visit_local(self, local);
        let limited = local.init.as_ref().is_some_and(|init| self.is_limited(&init.expr));
        let unbounded = local.init.as_ref().is_some_and(|init| self.is_unbounded(&init.expr));
        self.locals.extend(bound_names(&local.pat).into_iter().map(|name| Held { name: name.to_string(), limited, unbounded }));
    }

    fn visit_expr_assign(&mut self, e: &'ast ExprAssign) {
        visit::visit_expr_assign(self, e);
        let limited = self.is_limited(&e.right);
        let unbounded = self.is_unbounded(&e.right);
        if let Expr::Path(local) = &*e.left
            && let Some(name) = local.path.get_ident()
            && let Some(held) = self.locals.iter_mut().rev().find(|held| *name == held.name)
        {
            held.limited = limited;
            held.unbounded = unbounded;
        }
    }

    fn visit_expr_if(&mut self, e: &'ast ExprIf) {
        self.visit_expr(&e.cond);
        let before = self.locals.clone();
        self.visit_block(&e.then_branch);
        let then = std::mem::replace(&mut self.locals, before);
        if let Some((_, branch)) = &e.else_branch {
            self.visit_expr(branch);
        }
        self.join(&then);
    }

    fn visit_expr_match(&mut self, e: &'ast ExprMatch) {
        self.visit_expr(&e.expr);
        let before = self.locals.clone();
        let mut after: Option<Vec<Held>> = None;
        for arm in &e.arms {
            self.locals.clone_from(&before);
            self.visit_arm(arm);
            if let Some(after) = &after {
                self.join(after);
            }
            after = Some(self.locals.clone());
        }
    }

    fn visit_expr_while(&mut self, e: &'ast ExprWhile) {
        self.visit_expr(&e.cond);
        self.body(&e.body);
    }

    fn visit_expr_for_loop(&mut self, e: &'ast ExprForLoop) {
        self.visit_expr(&e.expr);
        self.body(&e.body);
    }

    // A call names the function by a path, and so does code that passes it on as a value.
    fn visit_expr_path(&mut self, e: &'ast ExprPath) {
        let path = full_path(&e.path, &self.imports);
        let connects = ["std::os::unix::net::UnixStream::connect", "std::os::unix::net::UnixStream::connect_addr"];
        if let Some(name) = e.path.segments.last()
            && connects.contains(&path.as_str())
        {
            self.report(&name.ident);
        }
        visit::visit_expr_path(self, e);
    }

    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        if e.method == "connect_sync" && e.args.is_empty() && !self.is_limited(&e.receiver) {
            self.report(&e.method);
        }
        visit::visit_expr_method_call(self, e);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        for arg in evaluated_macro_args(mac) {
            Connects::visit_expr(self, &arg);
        }
    }
}
