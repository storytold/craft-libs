//! `test/socket-wait`: a test that ends a read of a socket on another thread the way only some systems do.
//!
//! On Unix, `TcpStream::shutdown` ends a read that waits on another thread. On Windows it does not: the read goes on up to
//! its time limit, or for ever. `craft_win32::socket::cancel_io` ends it there, and then the read fails on some versions of
//! Windows and returns no bytes on others. A test can wait for a system, or accept one of the two endings alone.
//!
//! The rule reads one test at a time. It follows a socket through references, clones, `Arc::new` and `BufReader::new`.

use std::collections::{HashMap, HashSet};

use proc_macro2::Span;
use quote::ToTokens as _;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{Arm, Attribute, Block, Expr, ExprCall, ExprMethodCall, Item, ItemFn, Local, Macro, PatIdent, Stmt, Token};

use super::short_limit::Names;
use super::{SOCKET_WAIT, Words, evaluated_macro_args, finding, is_test_fn, peel};
use crate::report::Finding;
use crate::systems::{System, Systems};
use crate::time_bounds::{bound_name, expr_attrs, item_attrs, stmt_attrs};

/// The calls that wait for bytes.
const READS: [&str; 9] = ["fill_buf", "lines", "peek", "read", "read_exact", "read_line", "read_to_end", "read_to_string", "read_until"];
/// The calls that end a wait on Windows.
const CANCELS: [&str; 3] = ["cancel_io", "CancelIoEx", "CancelSynchronousIo"];
/// The methods and functions whose result is the same socket as their receiver or their argument.
const SAME: [&str; 9] = ["as_ref", "by_ref", "clone", "expect", "new", "take", "try_clone", "unwrap", "with_capacity"];

/// Whether a file can have a finding, by its text.
pub(super) fn applies(src: &str) -> bool {
    src.contains("spawn") && (src.contains("shutdown") || CANCELS.iter().any(|cancel| src.contains(cancel)))
}

/// The findings of a file that the test builds of `systems` compile.
pub(super) fn check(tree: &syn::File, systems: Systems) -> Vec<Finding> {
    let mut tests = Tests { here: systems.under_tests(&tree.attrs), findings: Vec::new() };
    tests.visit_file(tree);
    tests.findings
}

/// The tests that Windows compiles.
struct Tests {
    /// The systems that compile the current item.
    here: Systems,
    findings: Vec<Finding>,
}

impl<'ast> Visit<'ast> for Tests {
    fn visit_item(&mut self, item: &'ast Item) {
        let outer = self.here;
        self.here = outer.under_tests(item_attrs(item));
        visit::visit_item(self, item);
        self.here = outer;
    }

    fn visit_item_fn(&mut self, f: &'ast ItemFn) {
        if is_test_fn(&f.attrs) && self.here.has(System::Windows) {
            self.findings.extend(findings(&f.block));
        }
        visit::visit_item_fn(self, f);
    }
}

/// The findings of a test's body.
fn findings(block: &Block) -> Vec<Finding> {
    let words = Words::of(block.to_token_stream());
    let mut test = Test::default();
    test.visit_block(block);
    let mut findings = std::mem::take(&mut test.one_ending);
    // The test does something else on Windows, or cancels in a way that this rule does not follow.
    let cancels = CANCELS.iter().any(|cancel| words.has(cancel));
    if words.has("windows") || words.has("unix") || cancels && !test.cancels {
        return findings;
    }
    findings.extend(test.shutdowns.into_iter().map(|span| finding(SOCKET_WAIT, span, UNENDED.to_owned())));
    findings
}

const UNENDED: &str = "on Windows, `shutdown` does not end a read that waits on another thread, so this test waits up to the read's time limit, or \
     for ever; close the other end of the connection, or cancel the read there after the shutdown with `craft_win32::socket::cancel_io`";
const ONE_ENDING: &str = "a canceled read returns no bytes on some versions of Windows and fails on others, and this `unwrap` accepts one of the two; \
     match on the result, and refuse only `TimedOut` and `WouldBlock`";

/// A call of `std::thread::scope`, which waits for its own threads where it ends.
struct Scope {
    /// The names of the scopes around it, which the name of this one can hide.
    names: HashMap<String, usize>,
    /// The threads that started in it: the local for each one, if it has one, and the sockets that it reads.
    threads: Vec<(Option<String>, HashSet<String>)>,
    /// The sockets with a reader when it began, without those that only threads with a local read.
    before: HashSet<String>,
    /// The threads with a local when it began, whose names its own threads can hide.
    outer: HashMap<String, HashSet<String>>,
}

#[derive(Default)]
struct Test {
    /// The name that each local of a socket had first.
    sockets: HashMap<String, String>,
    /// The sockets that a thread reads.
    read: HashSet<String>,
    /// The sockets whose reads the test has canceled.
    canceled: HashSet<String>,
    /// Whether a call cancels a read.
    cancels: bool,
    /// Whether a thread does, which can be before or after a shutdown.
    canceled_on_thread: bool,
    /// The locals of the test so far.
    locals: HashSet<String>,
    /// The locals for a socket that a call without another local of the test made, as in `let socket = connect();`.
    apart: HashSet<String>,
    /// The locals for threads that read sockets, with those sockets.
    threads: HashMap<String, HashSet<String>>,
    /// Those of them that the test has waited for.
    joined: HashSet<String>,
    /// The locals for threads that read no socket and whose closure names no local of the test.
    idle: HashSet<String>,
    /// Whether the last thread started was one of those.
    idle_spawned: bool,
    /// What each thread reads that the test has started.
    started: Vec<HashSet<String>>,
    /// The scopes around the current node, from the outside in.
    scopes: Vec<Scope>,
    /// Which of them each name stands for: the parameter of its closure, or a local such as `let workers = s;`.
    scope_names: HashMap<String, usize>,
    /// Which of them the last thread started in, if one did.
    scope: Option<usize>,
    /// The locals for the guard of a lock, whose drop closes no connection.
    guards: HashSet<String>,
    /// The sockets that a thread of the current statement reads.
    spawned: HashSet<String>,
    /// Whether the current node runs on another thread.
    on_thread: bool,
    /// The places that shut a socket down which a thread reads, while nothing has waited for a thread since.
    pending: Vec<(String, Span)>,
    /// The same places with a wait for a thread after them.
    shutdowns: Vec<Span>,
    /// The places that take one ending of a canceled read alone.
    one_ending: Vec<Finding>,
}

impl Test {
    /// The first name of the socket that an expression stands for.
    fn socket(&self, expr: &Expr) -> Option<String> {
        match peel(expr) {
            Expr::Path(path) => {
                let name = path.path.get_ident()?.to_string();
                Some(self.sockets.get(&name).cloned().unwrap_or(name))
            }
            Expr::MethodCall(call) if SAME.iter().any(|same| call.method == same) => self.socket(&call.receiver),
            Expr::Call(call) => {
                let Expr::Path(path) = &*call.func else { return None };
                let same = path.path.segments.last().is_some_and(|name| SAME.iter().any(|same| name.ident == same));
                same.then(|| self.socket(call.args.last()?)).flatten()
            }
            Expr::Try(e) => self.socket(&e.expr),
            _ => None,
        }
    }

    /// Which scope starts the thread of `scope.spawn(..)`, `Scope::spawn(scope, ..)` or `builder.spawn_scoped(scope, ..)`.
    /// Another thread can outlive the scopes around it.
    fn scope_of(&self, receiver: Option<&Expr>, args: &Punctuated<Expr, Token![,]>) -> Option<usize> {
        [receiver, args.first()].into_iter().flatten().find_map(|expr| self.scope_in(expr))
    }

    /// The scope that an expression is the name of, or a copy of the reference to it: `s.clone()`, `Clone::clone(&s)`.
    fn scope_in(&self, expr: &Expr) -> Option<usize> {
        match peel(expr) {
            Expr::Path(path) => self.scope_names.get(&path.path.get_ident()?.to_string()).copied(),
            Expr::MethodCall(call) if call.method == "clone" && call.args.is_empty() => self.scope_in(&call.receiver),
            Expr::Call(call) => {
                let clones = matches!(&*call.func, Expr::Path(path) if path.path.segments.last().is_some_and(|name| name.ident == "clone"));
                clones.then(|| self.scope_in(call.args.first()?)).flatten()
            }
            _ => None,
        }
    }

    /// Reads the closures that a call runs on a thread of the scope `scope`, or on one of no scope.
    fn spawn(&mut self, scope: Option<usize>, args: &Punctuated<Expr, Token![,]>) {
        let outer = std::mem::replace(&mut self.on_thread, true);
        if !outer {
            self.spawned.clear();
        }
        // A closure that names no local of the test holds no end of a connection of it.
        let words = Words::of(args.to_token_stream());
        let apart = args.iter().all(|arg| matches!(arg, Expr::Closure(_))) && self.locals.is_disjoint(&words.idents);
        args.iter().for_each(|arg| self.visit_expr(arg));
        self.on_thread = outer;
        if !outer {
            // Such a closure can still read a static.
            self.idle_spawned = apart && self.spawned.is_empty();
            self.scope = scope;
            if let Some(scope) = scope.and_then(|at| self.scopes.get_mut(at)) {
                scope.threads.push((None, self.spawned.clone()));
            }
            if !apart {
                self.started.push(self.spawned.clone());
            }
        }
    }

    /// Notes that a call cancels the reads of the sockets that it names. When it names none of them, it can cancel any,
    /// unless it names another socket that the test made apart from them.
    fn cancel(&mut self, args: &Punctuated<Expr, Token![,]>) {
        self.cancels = true;
        let words = Words::of(args.to_token_stream());
        let first = |name: &String| self.sockets.get(name).unwrap_or(name).clone();
        let named: HashSet<String> = words.idents.iter().map(first).filter(|socket| self.read.contains(socket)).collect();
        let another = args.iter().filter_map(|arg| self.socket(arg)).any(|socket| self.apart.contains(&socket));
        if named.is_empty() && another && !self.read.is_empty() && self.read.is_subset(&self.apart) {
            return;
        }
        self.canceled_on_thread |= self.on_thread;
        let canceled = if named.is_empty() { self.read.clone() } else { named };
        self.pending.retain(|(socket, _)| !canceled.contains(socket));
        self.canceled.extend(canceled);
    }

    /// Whether a value comes from a call that names no other local of the test and no static, so that it is no part of what
    /// another local holds.
    fn made_apart(&self, value: &Expr) -> bool {
        let words = Words::of(value.to_token_stream());
        let alone = self.locals.is_disjoint(&words.idents) && words.idents.iter().all(|word| word.chars().any(char::is_lowercase));
        alone && matches!(peel(value), Expr::Call(_) | Expr::MethodCall(_))
    }

    /// Whether the drop of a value can close the other end of a connection. The guard of a lock cannot, and neither can
    /// this test's own handle of a socket that a thread still reads.
    fn drop_can_close(&self, value: &Expr) -> bool {
        let guard = matches!(peel(value), Expr::Path(p) if p.path.get_ident().is_some_and(|name| self.guards.contains(&name.to_string())));
        !guard && !self.socket(value).is_some_and(|socket| self.read.contains(&socket))
    }

    /// Notes that the test waits for a thread.
    fn wait(&mut self) {
        self.shutdowns.extend(self.pending.drain(..).map(|(_, span)| span));
    }

    /// Notes that the test waits for the end of `thread`.
    fn join(&mut self, thread: &Expr) {
        let name = match peel(thread) {
            Expr::Path(path) => path.path.get_ident().map(ToString::to_string),
            _ => None,
        };
        // The end of a thread that has nothing of the test says nothing about its sockets.
        if name.as_ref().is_some_and(|name| self.idle.contains(name)) {
            return;
        }
        self.wait();
        // A thread that has ended reads nothing more, and another one can still read the same socket.
        let Some((name, reads)) = name.and_then(|name| self.threads.get(&name).cloned().map(|reads| (name, reads))) else {
            self.read.clear();
            return;
        };
        self.joined.insert(name);
        let others = self.active();
        self.read.retain(|socket| !reads.contains(socket) || others.contains(socket));
    }

    /// The sockets of the threads with a local that the test has not waited for.
    fn active(&self) -> HashSet<String> {
        self.threads.iter().filter(|(name, _)| !self.joined.contains(*name)).flat_map(|(_, reads)| reads).cloned().collect()
    }

    fn enter_scope(&mut self, call: &ExprCall) {
        let name = match call.args.last() {
            Some(Expr::Closure(closure)) => closure.inputs.first().and_then(bound_name),
            _ => None,
        };
        let active = self.active();
        let before = self.read.iter().filter(|socket| !active.contains(*socket)).cloned().collect();
        let outer = self.threads.iter().filter(|(name, _)| !self.joined.contains(*name)).map(|(name, reads)| (name.clone(), reads.clone())).collect();
        let names = self.scope_names.clone();
        if let Some(name) = name {
            self.scope_names.insert(name, self.scopes.len());
        }
        self.scopes.push(Scope { names, threads: Vec::new(), before, outer });
    }

    /// Notes the end of the innermost scope, which waits for the threads that started in it.
    fn leave_scope(&mut self) {
        let Some(Scope { names, threads, before, mut outer }) = self.scopes.pop() else { return };
        self.scope_names = names;
        let waited = |name: &Option<String>| name.as_ref().is_some_and(|name| self.joined.contains(name));
        let reads: HashSet<String> = threads.iter().filter(|(name, _)| !waited(name)).flat_map(|(_, reads)| reads).cloned().collect();
        let (ended, pending): (Vec<_>, Vec<_>) = std::mem::take(&mut self.pending).into_iter().partition(|(socket, _)| reads.contains(socket));
        self.shutdowns.extend(ended.into_iter().map(|(_, span)| span));
        self.pending = pending;
        for name in threads.into_iter().filter_map(|(name, _)| name) {
            // The name is that of a thread around the scope again, which still runs, or of one that has ended.
            if let Some(reads) = outer.remove(&name) {
                self.joined.remove(&name);
                self.threads.insert(name, reads);
            } else {
                self.joined.insert(name);
            }
        }
        let others = self.active();
        self.read.retain(|socket| !reads.contains(socket) || others.contains(socket) || before.contains(socket));
        if self.scope.is_some_and(|scope| scope >= self.scopes.len()) {
            // What the scope gives is none of its threads.
            self.scope = None;
            self.spawned.clear();
        }
    }

    /// Gives the last thread that started the local `name`.
    fn name_thread(&mut self, name: String) {
        if let Some(scope) = self.scope.and_then(|at| self.scopes.get_mut(at)) {
            // Nothing can wait for the thread that had the name before.
            scope.threads.iter_mut().filter(|(local, _)| local.as_ref() == Some(&name)).for_each(|(local, _)| *local = None);
            if let Some((local, _)) = scope.threads.last_mut() {
                *local = Some(name.clone());
            }
        }
        self.threads.insert(name, std::mem::take(&mut self.spawned));
    }

    /// Notes the shutdown of a socket.
    fn shut_down(&mut self, call: &ExprMethodCall) {
        let how = Words::of(call.args.to_token_stream());
        let Some(socket) = self.socket(&call.receiver).filter(|socket| self.read.contains(socket)) else {
            // The end of its reads alone sends nothing to the other side.
            if !how.has("Read") || how.has("Both") || how.has("Write") {
                self.closed();
            }
            return;
        };
        // A thread that reads something else, or nothing that this rule knows, can hold the other end and close it now.
        let alone = self.started.iter().all(|reads| reads.contains(&socket));
        if (how.has("Both") || how.has("Read")) && call.args.len() == 1 && alone && !self.canceled_on_thread {
            self.pending.push((socket, call.span()));
        }
    }

    /// Notes that something may have closed the other end of the connection, which ends a read on every system.
    fn closed(&mut self) {
        self.read.clear();
        self.pending.clear();
    }
}

/// Whether the `cfg` attributes leave code in on Windows, in a test that Windows compiles.
fn on_windows(attrs: &[Attribute]) -> bool {
    Systems::ALL.under_tests(attrs).has(System::Windows)
}

/// Whether a function cancels a read, by its name.
fn is_cancel(name: &syn::Ident) -> bool {
    CANCELS.iter().any(|cancel| name == cancel)
}

/// Whether an expression gives the thread that a call in it starts: `spawn(..)`, `Builder::new().spawn(..).unwrap()`.
fn is_spawn(expr: &Expr) -> bool {
    match peel(expr) {
        Expr::Call(call) => matches!(&*call.func, Expr::Path(path) if path.path.segments.last().is_some_and(|name| name.ident == "spawn")),
        Expr::MethodCall(call) if call.method == "expect" || call.method == "unwrap" => is_spawn(&call.receiver),
        Expr::MethodCall(call) => call.method == "spawn" || call.method == "spawn_scoped",
        _ => false,
    }
}

/// Whether an expression unwraps, once more, what `join` gave: `read.join().unwrap().unwrap()`. Gives the thread.
fn unwraps_a_thread(call: &ExprMethodCall) -> Option<&Expr> {
    let unwraps = |call: &ExprMethodCall| ["expect", "expect_err", "unwrap", "unwrap_err"].iter().any(|name| call.method == name);
    let Expr::MethodCall(first) = &*call.receiver else { return None };
    let Expr::MethodCall(join) = &*first.receiver else { return None };
    (unwraps(call) && unwraps(first) && join.method == "join" && join.args.is_empty()).then_some(&*join.receiver)
}

impl<'ast> Visit<'ast> for Test {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if on_windows(stmt_attrs(stmt)) {
            visit::visit_stmt(self, stmt);
        }
    }

    fn visit_expr(&mut self, e: &'ast Expr) {
        if on_windows(expr_attrs(e)) {
            visit::visit_expr(self, e);
        }
    }

    fn visit_arm(&mut self, arm: &'ast Arm) {
        if on_windows(&arm.attrs) {
            visit::visit_arm(self, arm);
        }
    }

    /// A local of a block hides one outside of it only there.
    fn visit_block(&mut self, block: &'ast Block) {
        let outer = (self.apart.clone(), self.idle.clone(), self.scope_names.clone());
        visit::visit_block(self, block);
        (self.apart, self.idle, self.scope_names) = outer;
    }

    fn visit_pat_ident(&mut self, pat: &'ast PatIdent) {
        if !self.on_thread {
            let name = pat.ident.to_string();
            self.apart.remove(&name);
            self.idle.remove(&name);
            self.joined.remove(&name);
            self.locals.insert(name);
        }
        visit::visit_pat_ident(self, pat);
    }

    fn visit_local(&mut self, local: &'ast Local) {
        if !self.on_thread {
            self.spawned.clear();
        }
        visit::visit_local(self, local);
        let scope = local.init.as_ref().and_then(|init| self.scope_in(&init.expr));
        // A name that a pattern binds stands for no scope any more. The name of a field in it binds nothing.
        let mut bound = Names::default();
        bound.visit_pat(&local.pat);
        self.scope_names.retain(|name, _| !bound.0.contains(name));
        let (Some(name), Some(init)) = (bound_name(&local.pat), &local.init) else { return };
        if let Some(scope) = scope {
            self.scope_names.insert(name, scope);
            return;
        }
        if !self.on_thread && is_spawn(&init.expr) {
            if self.idle_spawned {
                self.idle.insert(name.clone());
            }
        } else if !self.on_thread && self.made_apart(&init.expr) {
            self.apart.insert(name.clone());
        }
        if !self.spawned.is_empty() && !self.on_thread {
            self.name_thread(name);
        } else if Words::of(init.expr.to_token_stream()).has("lock") {
            self.guards.insert(name);
        } else if let Some(socket) = self.socket(&init.expr) {
            self.sockets.insert(name, socket);
        }
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        let spawns = matches!(&*call.func, Expr::Path(path) if path.path.segments.last().is_some_and(|name| name.ident == "spawn"));
        if spawns {
            self.spawn(self.scope_of(None, &call.args), &call.args);
            return;
        }
        if matches!(&*call.func, Expr::Path(path) if path.path.segments.last().is_some_and(|name| is_cancel(&name.ident))) {
            self.cancel(&call.args);
        }
        let drops = matches!(&*call.func, Expr::Path(path) if path.path.segments.last().is_some_and(|name| name.ident == "drop"));
        if drops && !self.on_thread && call.args.first().is_none_or(|value| self.drop_can_close(value)) {
            self.closed();
        }
        let scope = matches!(&*call.func, Expr::Path(path) if path.path.segments.last().is_some_and(|name| name.ident == "scope"));
        let waits = scope && !self.on_thread;
        if waits {
            self.enter_scope(call);
        }
        visit::visit_expr_call(self, call);
        if waits {
            self.leave_scope();
        }
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if call.method == "spawn" || call.method == "spawn_scoped" {
            self.visit_expr(&call.receiver);
            self.spawn(self.scope_of(Some(&call.receiver), &call.args), &call.args);
            return;
        }
        visit::visit_expr_method_call(self, call);
        if self.on_thread {
            if READS.iter().any(|read| call.method == read)
                && let Some(socket) = self.socket(&call.receiver)
            {
                self.read.insert(socket.clone());
                self.spawned.insert(socket);
            }
            return;
        }
        if call.method == "shutdown" {
            self.shut_down(call);
        } else if call.method == "join" {
            self.join(&call.receiver);
        } else if call.method == "recv" || call.method == "recv_timeout" {
            self.wait();
        }
        let of_a_canceled_read = |thread: &Expr| {
            let Expr::Path(path) = peel(thread) else { return false };
            let reads = path.path.get_ident().and_then(|name| self.threads.get(&name.to_string()));
            reads.is_some_and(|reads| !reads.is_disjoint(&self.canceled))
        };
        if unwraps_a_thread(call).is_some_and(of_a_canceled_read) {
            self.one_ending.push(finding(SOCKET_WAIT, call.method.span(), ONE_ENDING.to_owned()));
        }
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        for arg in evaluated_macro_args(mac) {
            Test::visit_expr(self, &arg);
        }
    }
}
