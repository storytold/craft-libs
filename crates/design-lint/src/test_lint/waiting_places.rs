//! `server/waiting-places`: servers that do not count the connections that have not signed in apart.

use std::collections::HashSet;

use syn::visit::{self, Visit};
use syn::{
    Arm, BinOp, Block, Expr, ExprAssign, ExprBinary, ExprBlock, ExprCall, ExprForLoop, ExprIf, ExprLet, ExprMatch, ExprMethodCall, ExprWhile, Ident,
    ImplItemFn, Item, Local, Pat, PatIdent, PatTupleStruct, Stmt, TraitItemFn,
};

use super::{WAITING_PLACES, evaluated_macro_args, finding, for_tests, peel};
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

/// Whether a pattern gives a place a name. `Ok(_)`, `Err(why)` and `None` keep no place. `always` tells that the pattern
/// matches every value, as in a `let` without an `else`.
fn keeps(pat: &Pat, always: bool) -> bool {
    struct Keeps {
        found: bool,
        /// Whether an uppercase name stands for a value here. It can be an empty variant otherwise.
        binds: bool,
    }
    impl<'ast> Visit<'ast> for Keeps {
        fn visit_pat_ident(&mut self, name: &'ast PatIdent) {
            // `None` looks like a name too.
            self.found |= name.ident != "None" && (self.binds || !name.ident.to_string().starts_with(char::is_uppercase));
        }

        fn visit_pat_tuple_struct(&mut self, pat: &'ast PatTupleStruct) {
            if pat.path.segments.last().is_none_or(|variant| variant.ident != "Err") {
                // A place is no variant, so `SEAT` in `Ok(SEAT)` is a name.
                let outer = std::mem::replace(&mut self.binds, true);
                visit::visit_pat_tuple_struct(self, pat);
                self.binds = outer;
            }
        }
    }
    let mut keeps = Keeps { found: false, binds: always };
    keeps.visit_pat(pat);
    keeps.found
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

/// Whether a value with a place that comes to `arms` can go on to the code after their `match`.
fn place_goes_on(arms: &[Arm], inner: &InnerLoops) -> bool {
    for arm in arms.iter().filter(|arm| !for_tests(&arm.attrs) && !refuses(&arm.pat)) {
        if !leaves(&arm.body, inner) {
            return true;
        }
        if arm.guard.is_none() && takes_each_place(&arm.pat) {
            break;
        }
    }
    false
}

/// Whether a pattern matches every value with a place, as `Ok(_)` and `_` do.
fn takes_each_place(pat: &Pat) -> bool {
    match pat {
        Pat::Wild(_) | Pat::Rest(_) => true,
        Pat::Ident(name) => name.subpat.is_none() && !name.ident.to_string().starts_with(char::is_uppercase),
        Pat::TupleStruct(variant) => !refuses(pat) && variant.elems.iter().all(takes_each_place),
        Pat::Paren(inner) => takes_each_place(&inner.pat),
        _ => false,
    }
}

/// Methods of a stream that ask about it, change its settings or close it. None of them serves the client.
const NOT_SERVING: &[&str] = &[
    "local_addr",
    "nodelay",
    "peer_addr",
    "peer_cred",
    "read_timeout",
    "set_nodelay",
    "set_nonblocking",
    "set_read_timeout",
    "set_ttl",
    "set_write_timeout",
    "shutdown",
    "take_error",
    "ttl",
    "write_timeout",
];

/// The names of the values that code uses while it runs. A `move` closure and an `async` block can run later, unless the
/// code calls or awaits them on the spot.
#[derive(Clone, Default)]
struct Names {
    used: HashSet<String>,
    /// Those of `used` that no later code can use: the code gives the value away, or leaves the loop's body.
    last: HashSet<String>,
    /// Whether code that can run later counts too.
    later: bool,
    /// Whether the methods of [`NOT_SERVING`] count too.
    settings: bool,
    /// The loops and the labeled blocks in the body of the loop that accepts around the code.
    inner: Vec<Option<Ident>>,
}

impl Names {
    fn of_block(block: &Block, inner: &InnerLoops) -> Self {
        let mut names = Self { inner: inner.to_vec(), ..Self::default() };
        names.visit_block(block);
        if block_leaves(block, inner) {
            names.leave();
        }
        names
    }

    /// The names of an arm before the arms `later`. When its guard is false, one of those runs for the same place.
    fn of_arm(arm: &Arm, later: &[Arm], inner: &InnerLoops) -> Self {
        let mut names = Self { inner: inner.to_vec(), ..Self::default() };
        names.visit_guarded(arm);
        let guard = arm.guard.as_ref().map(|(_, guard)| guard);
        let falls_through = guard.is_some() && place_goes_on(later, inner);
        if guard.is_some_and(|guard| leaves(guard, inner)) || (!falls_through && leaves(&arm.body, inner)) {
            names.leave();
        } else if falls_through {
            names.last.clear();
        }
        names
    }

    /// The names of some code alone.
    fn apart(&self, visit: impl FnOnce(&mut Self)) -> Self {
        let mut names = Self { used: HashSet::new(), last: HashSet::new(), inner: self.inner.clone(), ..*self };
        visit(&mut names);
        names
    }

    /// Visits the body of a loop or a labeled block.
    fn visit_inner(&mut self, label: Option<&syn::Label>, visit: impl FnOnce(&mut Self)) {
        self.inner.push(label.map(|label| label.name.ident.clone()));
        visit(self);
        self.inner.pop();
    }

    /// Visits code that may not run. When it does not, later code can still use the values that it gives away.
    fn visit_maybe(&mut self, visit: impl FnOnce(&mut Self)) {
        let names = self.apart(visit);
        self.used.extend(names.used);
    }

    /// Adds the names of branches of which one runs, each with whether it leaves the loop's body. A value is gone after them
    /// when each branch that stays gives it away.
    fn join(&mut self, branches: impl IntoIterator<Item = (Self, bool)>) {
        let mut used = HashSet::new();
        let mut gone: Option<HashSet<String>> = None;
        for (names, leaves) in branches {
            used.extend(names.used);
            if !leaves {
                gone = Some(gone.map_or_else(|| names.last.clone(), |gone| &gone & &names.last));
            }
        }
        self.last.extend(gone.unwrap_or_else(|| used.clone()));
        self.used.extend(used);
    }

    /// Visits code in which the names of `shadowed` stand for other values.
    fn visit_within(&mut self, shadowed: &HashSet<String>, visit: impl FnOnce(&mut Self)) {
        let names = self.apart(visit);
        self.used.extend(names.used.into_iter().filter(|name| !shadowed.contains(name)));
        self.last.extend(names.last.into_iter().filter(|name| !shadowed.contains(name)));
    }

    /// Visits the guard and the body of an arm. The guard can give names to values too.
    fn visit_guarded(&mut self, arm: &Arm) {
        let mut given = HashSet::new();
        if let Some((_, guard)) = &arm.guard {
            self.visit_expr(guard);
            given = bound_by(guard);
        }
        self.visit_within(&given, |names| names.visit_expr(&arm.body));
    }

    fn visit_closure_body(&mut self, closure: &syn::ExprClosure) {
        let parameters = closure.inputs.iter().flat_map(bound).collect();
        self.visit_within(&parameters, |names| names.visit_expr(&closure.body));
    }

    /// Visits the statements of a block. A name that a `let` gives to another value stands for that one from there on.
    fn visit_stmts<'a>(&mut self, stmts: impl IntoIterator<Item = &'a Stmt>) {
        let mut shadowed = HashSet::new();
        for stmt in stmts {
            self.visit_within(&shadowed, |names| names.visit_stmt(stmt));
            if let Stmt::Local(local) = stmt
                && !for_tests(&local.attrs)
            {
                shadowed.extend(bound(&local.pat));
            }
        }
    }

    /// Notes that nothing after this code runs for the same connection.
    fn leave(&mut self) {
        self.last.clone_from(&self.used);
    }

    /// Notes a value that the code only looks at or borrows.
    fn borrow(&mut self, expr: &Expr) {
        match peel(expr) {
            Expr::Path(path) => self.used.extend(path.path.get_ident().map(Ident::to_string)),
            expr => Names::visit_expr(self, expr),
        }
    }
}

/// The names in a pattern.
fn bound(pat: &Pat) -> HashSet<String> {
    struct Bound(HashSet<String>);
    impl<'ast> Visit<'ast> for Bound {
        fn visit_pat_ident(&mut self, name: &'ast PatIdent) {
            self.0.insert(name.ident.to_string());
            visit::visit_pat_ident(self, name);
        }
    }
    let mut bound = Bound(HashSet::new());
    bound.visit_pat(pat);
    bound.0
}

/// The names that the condition of an `if`, a `while` or an arm gives to values.
fn bound_by(cond: &Expr) -> HashSet<String> {
    match peel(cond) {
        Expr::Binary(both) if matches!(both.op, BinOp::And(_)) => &bound_by(&both.left) | &bound_by(&both.right),
        Expr::Let(e) => bound(&e.pat),
        _ => HashSet::new(),
    }
}

/// The loops and the labeled blocks around some code inside the body of the loop that accepts, each with its label. Rust
/// refuses a `break` and a `continue` without a label in a labeled block, so one without a label always means a loop.
type InnerLoops = [Option<Ident>];

/// Whether a `break` or a `continue` with `label` leaves the body of the loop that accepts, and not only a loop or a block
/// of `inner`.
fn jumps_out(label: Option<&syn::Lifetime>, inner: &InnerLoops) -> bool {
    label.map_or(inner.is_empty(), |label| !inner.iter().flatten().any(|name| *name == label.ident))
}

/// Whether an expression always leaves the loop's body: a `continue`, a `break` or a `return`, a block with one, or an
/// `if` or a `match` that leaves in each branch. A `break` with the label of a block goes on after that block. `inner` has the
/// loops and the labeled blocks in the body that the expression is in.
fn leaves(expr: &Expr, inner: &InnerLoops) -> bool {
    match peel(expr) {
        Expr::Break(e) => jumps_out(e.label.as_ref(), inner),
        Expr::Continue(e) => jumps_out(e.label.as_ref(), inner),
        Expr::Return(_) => true,
        Expr::Block(block) => {
            block_leaves(&block.block, inner) && block.label.as_ref().is_none_or(|label| !breaks_to(&label.name.ident, &block.block))
        }
        Expr::If(e) => block_leaves(&e.then_branch, inner) && e.else_branch.as_ref().is_some_and(|(_, other)| leaves(other, inner)),
        Expr::Match(e) => !e.arms.is_empty() && e.arms.iter().all(|arm| for_tests(&arm.attrs) || leaves(&arm.body, inner)),
        _ => false,
    }
}

/// Whether a block has a `break` with `label` in code that ships.
fn breaks_to(label: &Ident, block: &Block) -> bool {
    struct Breaks<'l> {
        label: &'l Ident,
        found: bool,
    }
    impl<'ast> Visit<'ast> for Breaks<'_> {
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

        fn visit_expr_break(&mut self, e: &'ast syn::ExprBreak) {
            self.found |= e.label.as_ref().is_some_and(|label| label.ident == *self.label);
            visit::visit_expr_break(self, e);
        }
    }
    let mut breaks = Breaks { label, found: false };
    breaks.visit_block(block);
    breaks.found
}

fn block_leaves(block: &Block, inner: &InnerLoops) -> bool {
    block.stmts.iter().any(|stmt| stmt_leaves(stmt, inner))
}

fn stmt_leaves(stmt: &Stmt, inner: &InnerLoops) -> bool {
    matches!(stmt, Stmt::Expr(expr, _) if !for_tests(stmt_attrs(stmt)) && leaves(expr, inner))
}

impl<'ast> Visit<'ast> for Names {
    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if !for_tests(stmt_attrs(stmt)) {
            visit::visit_stmt(self, stmt);
        }
    }

    fn visit_block(&mut self, block: &'ast Block) {
        self.visit_stmts(&block.stmts);
    }

    fn visit_arm(&mut self, arm: &'ast Arm) {
        if !for_tests(&arm.attrs) {
            self.visit_within(&bound(&arm.pat), |names| names.visit_guarded(arm));
        }
    }

    fn visit_expr_binary(&mut self, e: &'ast ExprBinary) {
        self.visit_expr(&e.left);
        // In `let Some(stream) = next() && ready(&stream)`, the later condition has the new value.
        let given = if matches!(e.op, BinOp::And(_)) { bound_by(&e.left) } else { HashSet::new() };
        let right = |names: &mut Self| names.visit_within(&given, |names| names.visit_expr(&e.right));
        if matches!(e.op, BinOp::And(_) | BinOp::Or(_)) {
            self.visit_maybe(right);
        } else {
            right(self);
        }
    }

    fn visit_expr_if(&mut self, e: &'ast ExprIf) {
        self.visit_expr(&e.cond);
        let then = self.apart(|names| names.visit_within(&bound_by(&e.cond), |names| names.visit_block(&e.then_branch)));
        let other = self.apart(|names| {
            if let Some((_, other)) = &e.else_branch {
                names.visit_expr(other);
            }
        });
        let other_leaves = e.else_branch.as_ref().is_some_and(|(_, other)| leaves(other, &self.inner));
        self.join([(then, block_leaves(&e.then_branch, &self.inner)), (other, other_leaves)]);
    }

    fn visit_expr_match(&mut self, e: &'ast ExprMatch) {
        self.visit_expr(&e.expr);
        let arms = e.arms.iter().filter(|arm| !for_tests(&arm.attrs));
        // When a guard is false, another arm runs, so a guarded body counts as a branch like the others.
        let arms: Vec<_> = arms.map(|arm| (self.apart(|names| names.visit_arm(arm)), leaves(&arm.body, &self.inner))).collect();
        self.join(arms);
    }

    fn visit_local(&mut self, local: &'ast Local) {
        if let Some(init) = &local.init {
            self.visit_expr(&init.expr);
            if let Some((_, other)) = &init.diverge {
                self.visit_maybe(|names| names.visit_expr(other));
            }
        }
    }

    fn visit_expr_for_loop(&mut self, e: &'ast ExprForLoop) {
        self.visit_expr(&e.expr);
        self.visit_inner(e.label.as_ref(), |names| {
            names.visit_maybe(|names| names.visit_within(&bound(&e.pat), |names| names.visit_block(&e.body)));
        });
    }

    fn visit_expr_while(&mut self, e: &'ast ExprWhile) {
        self.visit_expr(&e.cond);
        self.visit_inner(e.label.as_ref(), |names| {
            names.visit_maybe(|names| names.visit_within(&bound_by(&e.cond), |names| names.visit_block(&e.body)));
        });
    }

    fn visit_expr_loop(&mut self, e: &'ast syn::ExprLoop) {
        self.visit_inner(e.label.as_ref(), |names| names.visit_block(&e.body));
    }

    fn visit_expr_block(&mut self, e: &'ast ExprBlock) {
        if e.label.is_some() {
            self.visit_inner(e.label.as_ref(), |names| names.visit_block(&e.block));
        } else {
            self.visit_block(&e.block);
        }
    }

    fn visit_field_value(&mut self, field: &'ast syn::FieldValue) {
        if !for_tests(&field.attrs) {
            visit::visit_field_value(self, field);
        }
    }

    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_expr_async(&mut self, block: &'ast syn::ExprAsync) {
        if self.later {
            self.visit_block(&block.block);
        }
    }

    fn visit_expr_await(&mut self, awaited: &'ast syn::ExprAwait) {
        match peel(&awaited.base) {
            Expr::Async(block) => self.visit_block(&block.block),
            base => self.visit_expr(base),
        }
    }

    fn visit_expr_closure(&mut self, closure: &'ast syn::ExprClosure) {
        if self.later || closure.capture.is_none() {
            self.visit_closure_body(closure);
        }
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        // `drop(stream)` only closes the connection.
        if !self.settings && dropped(call).is_some_and(|arg| matches!(peel(arg), Expr::Path(_))) {
            return;
        }
        match peel(&call.func) {
            // The name of the function is not a value.
            Expr::Path(_) => {}
            Expr::Closure(closure) if closure.asyncness.is_none() => self.visit_closure_body(closure),
            func => self.visit_expr(func),
        }
        let stream = usize::from(!self.settings && not_serving_call(call));
        for arg in call.args.iter().skip(stream) {
            self.visit_expr(arg);
        }
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        let of_a_name = matches!(peel(&call.receiver), Expr::Path(_));
        if !of_a_name || self.settings || !NOT_SERVING.iter().any(|name| call.method == name) {
            self.borrow(&call.receiver);
        }
        for arg in &call.args {
            self.visit_expr(arg);
        }
    }

    fn visit_expr_reference(&mut self, reference: &'ast syn::ExprReference) {
        self.borrow(&reference.expr);
    }

    fn visit_expr_field(&mut self, field: &'ast syn::ExprField) {
        self.borrow(&field.base);
    }

    fn visit_macro(&mut self, mac: &'ast syn::Macro) {
        for arg in evaluated_macro_args(mac) {
            // A macro can borrow its argument, as `println!` does.
            self.borrow(&arg);
        }
    }

    fn visit_expr_path(&mut self, path: &'ast syn::ExprPath) {
        if let Some(name) = path.path.get_ident() {
            self.used.insert(name.to_string());
            self.last.insert(name.to_string());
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
    // `admit` takes a function that closes the connection later.
    let mut admitted = Admitted(Names { later: true, settings: true, ..Names::default() });
    admitted.visit_expr(expr);
    admitted.0.used
}

/// Whether a place without a name is there while the connection is served. The value that a `match` or an `if let` takes
/// apart lives until the code of its pattern ends, so that code has to use the connection, and `after`, the code that
/// runs later, must not.
fn lives(pat: &Pat, value: &Expr, code: &Names, after: &Names) -> bool {
    let served = |name: &String| code.last.contains(name) || (code.used.contains(name) && !after.used.contains(name));
    !refuses(pat) && admitted(value).iter().any(served)
}

/// Whether a loop's body gives a connection a place of `Connections`, in code that ships.
fn admits(body: &Block) -> bool {
    struct Admits {
        found: bool,
        /// The names in the statements that run after the one that is visited.
        after: Names,
        /// The loops and the labeled blocks in the body around the code that is visited.
        inner: Vec<Option<Ident>>,
    }
    impl Admits {
        /// Visits a loop or a labeled block in the body.
        fn visit_inner(&mut self, label: Option<&syn::Label>, visit: impl FnOnce(&mut Self)) {
            self.inner.push(label.map(|label| label.name.ident.clone()));
            visit(self);
            self.inner.pop();
        }

        /// Visits statements in their order. `dropped` tells that the value of the last one is dropped.
        fn visit_stmts(&mut self, mut stmts: &[Stmt], dropped: bool) {
            while let [stmt, rest @ ..] = stmts {
                let mut after = Names { later: true, ..Names::default() };
                let end = rest.iter().position(|stmt| stmt_leaves(stmt, &self.inner));
                after.visit_stmts(rest.iter().take(end.map_or(rest.len(), |at| at + 1)));
                if end.is_none() {
                    after.used.extend(self.after.used.iter().cloned());
                }
                let outer = std::mem::replace(&mut self.after, after);
                match stmt {
                    Stmt::Expr(expr, None) if dropped && rest.is_empty() && !for_tests(stmt_attrs(stmt)) => self.visit_discarded(expr),
                    _ => self.visit_stmt(stmt),
                }
                self.after = outer;
                stmts = rest;
            }
        }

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
                Expr::Block(ExprBlock { label: label @ Some(_), block, .. }) => {
                    self.visit_inner(label.as_ref(), |admits| admits.visit_discarded_block(block));
                }
                Expr::Block(block) => self.visit_discarded_block(&block.block),
                Expr::If(e) => {
                    self.visit_condition(&e.cond, Names::of_block(&e.then_branch, &self.inner));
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
            self.visit_stmts(&block.stmts, true);
        }

        /// Visits the condition of an `if`. `later` has the names in the code that runs after it: the later conditions
        /// and the block.
        fn visit_condition(&mut self, cond: &Expr, later: Names) {
            match peel(cond) {
                Expr::Binary(both) if matches!(both.op, BinOp::And(_)) => {
                    let given = bound_by(&both.right);
                    // The code after the right condition runs only when that one holds too.
                    let mut after_left = Names { last: HashSet::new(), ..later.clone() };
                    after_left.used.retain(|name| !given.contains(name));
                    after_left.visit_expr(&both.right);
                    self.visit_condition(&both.left, after_left);
                    self.visit_condition(&both.right, later);
                }
                Expr::Let(e) => {
                    if lives(&e.pat, &e.expr, &later, &self.after) {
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
            let used = |arm: &Arm, later: &[Arm]| lives(&arm.pat, &e.expr, &Names::of_arm(arm, later, &self.inner), &self.after);
            let mut arms = e.arms.iter().zip(1..);
            let later = |from: usize| e.arms.get(from..).unwrap_or_default();
            if arms.any(|(arm, next)| !for_tests(&arm.attrs) && (keeps(&arm.pat, false) || used(arm, later(next)))) {
                self.visit_expr(&e.expr);
            } else {
                self.visit_discarded(&e.expr);
            }
        }
    }

    impl<'ast> Visit<'ast> for Admits {
        fn visit_block(&mut self, block: &'ast Block) {
            self.visit_stmts(&block.stmts, false);
        }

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

        fn visit_expr_loop(&mut self, e: &'ast syn::ExprLoop) {
            self.visit_inner(e.label.as_ref(), |admits| visit::visit_expr_loop(admits, e));
        }

        fn visit_expr_while(&mut self, e: &'ast ExprWhile) {
            self.visit_inner(e.label.as_ref(), |admits| visit::visit_expr_while(admits, e));
        }

        fn visit_expr_for_loop(&mut self, e: &'ast ExprForLoop) {
            // A `break` in what it loops over leaves the loop around it.
            self.visit_expr(&e.expr);
            self.visit_inner(e.label.as_ref(), |admits| admits.visit_block(&e.body));
        }

        fn visit_expr_block(&mut self, e: &'ast ExprBlock) {
            if e.label.is_some() {
                self.visit_inner(e.label.as_ref(), |admits| admits.visit_block(&e.block));
            } else {
                self.visit_block(&e.block);
            }
        }

        // An item in the body runs only when something calls it.
        fn visit_item(&mut self, _: &'ast Item) {}

        fn visit_local(&mut self, local: &'ast Local) {
            match &local.init {
                Some(init) if !keeps(&local.pat, init.diverge.is_none()) => {
                    self.visit_discarded(&init.expr);
                    if let Some((_, other)) = &init.diverge {
                        self.visit_expr(other);
                    }
                }
                _ => visit::visit_local(self, local),
            }
        }

        fn visit_expr_let(&mut self, e: &'ast ExprLet) {
            if keeps(&e.pat, false) {
                visit::visit_expr_let(self, e);
            } else {
                self.visit_discarded(&e.expr);
            }
        }

        fn visit_expr_if(&mut self, e: &'ast ExprIf) {
            self.visit_condition(&e.cond, Names::of_block(&e.then_branch, &self.inner));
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
            self.found |= is_admit(&call.method);
            visit::visit_expr_method_call(self, call);
        }

        fn visit_expr_call(&mut self, call: &'ast ExprCall) {
            if let Some(arg) = dropped(call) {
                self.visit_discarded(arg);
                return;
            }
            self.found |= is_admit_call(call);
            visit::visit_expr_call(self, call);
        }
    }
    let mut admits = Admits { found: false, after: Names::default(), inner: Vec::new() };
    admits.visit_block(body);
    admits.found
}

/// The value that a call of `drop` drops.
fn dropped(call: &ExprCall) -> Option<&Expr> {
    let Expr::Path(function) = peel(&call.func) else { return None };
    let drops = function.path.segments.last().is_some_and(|name| name.ident == "drop") && call.args.len() == 1;
    call.args.first().filter(|_| drops)
}

/// Whether a call names a method of [`NOT_SERVING`] with the stream's type, as in `TcpStream::shutdown(&stream, how)`.
fn not_serving_call(call: &ExprCall) -> bool {
    let Expr::Path(function) = peel(&call.func) else { return false };
    let mut names = function.path.segments.iter().rev();
    names.next().is_some_and(|name| NOT_SERVING.iter().any(|method| name.ident == method))
        && names.next().is_some_and(|of| of.ident.to_string().ends_with("Stream"))
        && call.args.first().is_some_and(|arg| matches!(peel(arg), Expr::Path(_)))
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
