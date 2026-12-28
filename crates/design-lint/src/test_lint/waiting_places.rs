//! `server/waiting-places`: servers that do not count the connections that have not signed in apart.

use std::collections::HashSet;

use syn::visit::{self, Visit};
use syn::{
    Arm, BinOp, Block, Expr, ExprAssign, ExprCall, ExprForLoop, ExprIf, ExprLet, ExprMatch, ExprMethodCall, Ident, ImplItemFn, Item, Local, Pat,
    PatIdent, PatTupleStruct, Stmt, TraitItemFn,
};

use super::{WAITING_PLACES, finding, for_tests, peel};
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

/// Whether a pattern gives a place a name. `Ok(_)`, `Err(why)` and `None` keep no place.
fn keeps(pat: &Pat) -> bool {
    struct Keeps(bool);
    impl<'ast> Visit<'ast> for Keeps {
        fn visit_pat_ident(&mut self, name: &'ast PatIdent) {
            // `None` looks like a name too.
            self.0 |= !name.ident.to_string().starts_with(char::is_uppercase);
        }

        fn visit_pat_tuple_struct(&mut self, pat: &'ast PatTupleStruct) {
            if pat.path.segments.last().is_none_or(|variant| variant.ident != "Err") {
                visit::visit_pat_tuple_struct(self, pat);
            }
        }
    }
    let mut keeps = Keeps(false);
    keeps.visit_pat(pat);
    keeps.0
}

/// Whether a pattern matches only when there is no place.
fn refuses(pat: &Pat) -> bool {
    match pat {
        Pat::TupleStruct(variant) => variant.path.segments.last().is_some_and(|name| name.ident == "Err"),
        Pat::Path(variant) => variant.path.segments.last().is_some_and(|name| name.ident == "None"),
        Pat::Ident(name) => name.ident == "None",
        Pat::Or(either) => either.cases.iter().all(refuses),
        Pat::Paren(inner) => refuses(&inner.pat),
        _ => false,
    }
}

/// The names of the values that code uses while it runs. A `move` closure and an `async` block can run later.
#[derive(Clone, Default)]
struct Names(HashSet<String>);

impl Names {
    fn of_block(block: &Block) -> Self {
        let mut names = Self::default();
        names.visit_block(block);
        names
    }
}

impl<'ast> Visit<'ast> for Names {
    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if !for_tests(stmt_attrs(stmt)) {
            visit::visit_stmt(self, stmt);
        }
    }

    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_expr_async(&mut self, _: &'ast syn::ExprAsync) {}

    fn visit_expr_closure(&mut self, closure: &'ast syn::ExprClosure) {
        if closure.capture.is_none() {
            visit::visit_expr_closure(self, closure);
        }
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        // The name of the function is not a value.
        if !matches!(peel(&call.func), Expr::Path(_)) {
            self.visit_expr(&call.func);
        }
        for arg in &call.args {
            self.visit_expr(arg);
        }
    }

    fn visit_expr_path(&mut self, path: &'ast syn::ExprPath) {
        if let Some(name) = path.path.get_ident() {
            self.0.insert(name.to_string());
        }
    }
}

/// The names of the connections that an expression asks a place for.
fn admitted(expr: &Expr) -> HashSet<String> {
    struct Admitted(Names);
    impl<'ast> Visit<'ast> for Admitted {
        fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
            if is_admit(&call.method) {
                for arg in &call.args {
                    self.0.visit_expr(arg);
                }
            }
            visit::visit_expr_method_call(self, call);
        }

        fn visit_expr_call(&mut self, call: &'ast ExprCall) {
            if is_admit_call(call) {
                // The first argument is the `Connections`.
                for arg in call.args.iter().skip(1) {
                    self.0.visit_expr(arg);
                }
            }
            visit::visit_expr_call(self, call);
        }
    }
    let mut admitted = Admitted(Names::default());
    admitted.visit_expr(expr);
    admitted.0.0
}

/// Whether a place without a name is there while the code of its pattern uses the connection. The value that a `match`
/// or an `if let` takes apart lives until that code ends.
fn lives(pat: &Pat, value: &Expr, code: &Names) -> bool {
    !refuses(pat) && !admitted(value).is_disjoint(&code.0)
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
                        || (call.args.len() == 1 && ["expect", "inspect_err", "map_err"].iter().any(|name| call.method == name)) =>
                {
                    self.visit_discarded(&call.receiver);
                    for arg in &call.args {
                        self.visit_expr(arg);
                    }
                }
                Expr::MethodCall(call) if is_admit(&call.method) => visit::visit_expr_method_call(self, call),
                Expr::Try(tried) => self.visit_discarded(&tried.expr),
                Expr::Block(block) => self.visit_discarded_block(&block.block),
                Expr::If(e) => {
                    self.visit_condition(&e.cond, Names::of_block(&e.then_branch));
                    self.visit_discarded_block(&e.then_branch);
                    if let Some((_, other)) = &e.else_branch {
                        self.visit_discarded(other);
                    }
                }
                Expr::Match(e) => {
                    self.visit_matched(e);
                    for arm in e.arms.iter().filter(|arm| !for_tests(&arm.attrs)) {
                        if let Some((_, guard)) = &arm.guard {
                            self.visit_expr(guard);
                        }
                        self.visit_discarded(&arm.body);
                    }
                }
                expr => self.visit_expr(expr),
            }
        }

        /// Visits a block whose value is dropped.
        fn visit_discarded_block(&mut self, block: &Block) {
            match block.stmts.as_slice() {
                [stmts @ .., tail @ Stmt::Expr(expr, None)] => {
                    for stmt in stmts {
                        self.visit_stmt(stmt);
                    }
                    if !for_tests(stmt_attrs(tail)) {
                        self.visit_discarded(expr);
                    }
                }
                _ => self.visit_block(block),
            }
        }

        /// Visits the condition of an `if`. `later` has the names in the code that runs after it: the later conditions
        /// and the block.
        fn visit_condition(&mut self, cond: &Expr, later: Names) {
            match peel(cond) {
                Expr::Binary(both) if matches!(both.op, BinOp::And(_)) => {
                    let mut after_left = later.clone();
                    after_left.visit_expr(&both.right);
                    self.visit_condition(&both.left, after_left);
                    self.visit_condition(&both.right, later);
                }
                Expr::Let(e) => {
                    if lives(&e.pat, &e.expr, &later) {
                        self.visit_expr(&e.expr);
                    } else {
                        self.visit_expr_let(e);
                    }
                }
                cond => self.visit_expr(cond),
            }
        }

        /// Visits the value that a `match` takes apart. It is dropped when no arm keeps a place of it or serves its
        /// connection.
        fn visit_matched(&mut self, e: &ExprMatch) {
            let used = |arm: &Arm| {
                let mut names = Names::default();
                if let Some((_, guard)) = &arm.guard {
                    names.visit_expr(guard);
                }
                names.visit_expr(&arm.body);
                lives(&arm.pat, &e.expr, &names)
            };
            if e.arms.iter().any(|arm| !for_tests(&arm.attrs) && (keeps(&arm.pat) || used(arm))) {
                self.visit_expr(&e.expr);
            } else {
                self.visit_discarded(&e.expr);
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
                Some(init) if !keeps(&local.pat) => {
                    self.visit_discarded(&init.expr);
                    if let Some((_, other)) = &init.diverge {
                        self.visit_expr(other);
                    }
                }
                _ => visit::visit_local(self, local),
            }
        }

        fn visit_expr_let(&mut self, e: &'ast ExprLet) {
            if keeps(&e.pat) {
                visit::visit_expr_let(self, e);
            } else {
                self.visit_discarded(&e.expr);
            }
        }

        fn visit_expr_if(&mut self, e: &'ast ExprIf) {
            self.visit_condition(&e.cond, Names::of_block(&e.then_branch));
            self.visit_block(&e.then_branch);
            if let Some((_, other)) = &e.else_branch {
                self.visit_expr(other);
            }
        }

        fn visit_expr_match(&mut self, e: &'ast ExprMatch) {
            self.visit_matched(e);
            for arm in &e.arms {
                self.visit_arm(arm);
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
