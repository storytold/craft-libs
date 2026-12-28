//! `server/waiting-places`: servers that do not count the connections that have not signed in apart.

use syn::visit::{self, Visit};
use syn::{Arm, Block, Expr, ExprAssign, ExprCall, ExprForLoop, ExprMethodCall, Ident, ImplItemFn, Item, Local, Pat, PatIdent, Stmt, TraitItemFn};

use super::thread_spawn::for_tests;
use super::{WAITING_PLACES, finding, peel};
use crate::report::Finding;
use crate::time_bounds::{item_attrs, stmt_attrs};

/// The findings of a file that ships.
pub(super) fn check(tree: &syn::File) -> Vec<Finding> {
    let mut loops = Loops { findings: Vec::new() };
    if !for_tests(&tree.attrs) {
        loops.visit_file(tree);
    }
    loops.findings
}

struct Loops {
    findings: Vec<Finding>,
}

impl<'ast> Visit<'ast> for Loops {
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

    fn visit_impl_item_const(&mut self, i: &'ast syn::ImplItemConst) {
        if !for_tests(&i.attrs) {
            visit::visit_impl_item_const(self, i);
        }
    }

    fn visit_trait_item_const(&mut self, i: &'ast syn::TraitItemConst) {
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

    fn visit_field_value(&mut self, field: &'ast syn::FieldValue) {
        if !for_tests(&field.attrs) {
            visit::visit_field_value(self, field);
        }
    }

    fn visit_expr_for_loop(&mut self, e: &'ast ExprForLoop) {
        let mut accepted = Incoming(false);
        accepted.visit_expr(&e.expr);
        if accepted.0 && !admits(&e.body) {
            self.findings.push(finding(
                WAITING_PLACES,
                e.for_token.span,
                "this loop accepts connections without a waiting place for each, so connections that never sign in can keep a \
                 client with the token out; give each one a place of `craft_control_protocol::connections::Connections`, with \
                 `admit_tcp` for a `TcpStream` or `admit` for another stream"
                    .to_owned(),
            ));
        }
        visit::visit_expr_for_loop(self, e);
    }
}

/// Whether an expression holds `listener.incoming()`. `self.incoming()` is a method of the file's own type.
struct Incoming(bool);

impl<'ast> Visit<'ast> for Incoming {
    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        let own = matches!(peel(&call.receiver), Expr::Path(path) if path.path.is_ident("self"));
        self.0 |= call.method == "incoming" && call.args.is_empty() && !own;
        visit::visit_expr_method_call(self, call);
    }
}

/// Whether a pattern gives anything a name. `let Ok(_) = connections.admit_tcp(&stream) else { .. }` keeps no place.
fn binds(pat: &Pat) -> bool {
    struct Binds(bool);
    impl<'ast> Visit<'ast> for Binds {
        fn visit_pat_ident(&mut self, _: &'ast PatIdent) {
            self.0 = true;
        }
    }
    let mut binds = Binds(false);
    binds.visit_pat(pat);
    binds.0
}

/// Whether a loop's body gives a connection a place of `Connections`, in code that ships.
fn admits(body: &Block) -> bool {
    struct Admits(bool);
    impl Admits {
        fn visit_discarded(&mut self, expr: &Expr) {
            match peel(expr) {
                Expr::Call(call) if is_admit_call(call) => visit::visit_expr_call(self, call),
                Expr::MethodCall(call)
                    if (call.args.is_empty() && (call.method == "ok" || call.method == "unwrap"))
                        || (call.method == "expect" && call.args.len() == 1) =>
                {
                    self.visit_discarded(&call.receiver);
                    for arg in &call.args {
                        self.visit_expr(arg);
                    }
                }
                Expr::MethodCall(call) if is_admit(&call.method) => visit::visit_expr_method_call(self, call),
                Expr::Try(tried) => self.visit_discarded(&tried.expr),
                Expr::Block(block) => match block.block.stmts.as_slice() {
                    [stmts @ .., tail @ Stmt::Expr(expr, None)] => {
                        for stmt in stmts {
                            self.visit_stmt(stmt);
                        }
                        if !for_tests(stmt_attrs(tail)) {
                            self.visit_discarded(expr);
                        }
                    }
                    _ => self.visit_block(&block.block),
                },
                expr => self.visit_expr(expr),
            }
        }
    }

    impl<'ast> Visit<'ast> for Admits {
        fn visit_stmt(&mut self, stmt: &'ast Stmt) {
            if !for_tests(stmt_attrs(stmt)) {
                match stmt {
                    Stmt::Expr(expr, Some(_)) => self.visit_discarded(expr),
                    _ => visit::visit_stmt(self, stmt),
                }
            }
        }

        fn visit_arm(&mut self, arm: &'ast Arm) {
            if !for_tests(&arm.attrs) {
                visit::visit_arm(self, arm);
            }
        }

        fn visit_field_value(&mut self, field: &'ast syn::FieldValue) {
            if !for_tests(&field.attrs) {
                visit::visit_field_value(self, field);
            }
        }

        // An item in the body runs only when something calls it.
        fn visit_item(&mut self, _: &'ast Item) {}

        fn visit_local(&mut self, local: &'ast Local) {
            match &local.init {
                Some(init) if !binds(&local.pat) => {
                    self.visit_discarded(&init.expr);
                    if let Some((_, other)) = &init.diverge {
                        self.visit_expr(other);
                    }
                }
                _ => visit::visit_local(self, local),
            }
        }

        fn visit_expr_assign(&mut self, expr: &'ast ExprAssign) {
            if matches!(peel(&expr.left), Expr::Infer(_)) {
                self.visit_discarded(&expr.right);
            } else {
                visit::visit_expr_assign(self, expr);
            }
        }

        fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
            // `admit_tcp(&stream).is_err()` drops the place, also when something reads the answer.
            if call.args.is_empty() && ["err", "is_err", "is_none", "is_ok", "is_some"].iter().any(|name| call.method == name) {
                self.visit_discarded(&call.receiver);
                return;
            }
            self.0 |= is_admit(&call.method);
            visit::visit_expr_method_call(self, call);
        }

        fn visit_expr_call(&mut self, call: &'ast ExprCall) {
            if let Expr::Path(function) = peel(&call.func)
                && function.path.segments.last().is_some_and(|name| name.ident == "drop")
                && call.args.len() == 1
                && let Some(arg) = call.args.first()
            {
                self.visit_discarded(arg);
                return;
            }
            self.0 |= is_admit_call(call);
            visit::visit_expr_call(self, call);
        }
    }
    let mut admits = Admits(false);
    admits.visit_block(body);
    admits.0
}

fn is_admit(method: &Ident) -> bool {
    method == "admit" || method == "admit_tcp"
}

// `Connections::admit_tcp(&connections, &stream)`.
fn is_admit_call(call: &ExprCall) -> bool {
    let Expr::Path(function) = peel(&call.func) else { return false };
    let mut names = function.path.segments.iter().rev();
    names.next().is_some_and(|name| is_admit(&name.ident)) && names.next().is_some_and(|of| of.ident == "Connections")
}
