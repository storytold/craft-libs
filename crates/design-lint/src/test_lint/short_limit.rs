//! `test/short-limit`: a test that gives the code under test a short real time limit, and then needs it to succeed.
//!
//! `scanner.receive_with_limits(&job, TransferLimits { retry: Duration::from_millis(650), ..limits }).unwrap()` over a
//! real socket compares no time itself, so `time-bound` says nothing. The code under test gives up after 650 ms, and a
//! busy runner needs longer than that for a few requests. A test that expects the limit to end the work is right to use a
//! short one.
//!
//! The rule reads one function of test code at a time, from its first statement to its last. It follows a limit from
//! where the source gives it into the call that takes it, and the result of that call to where the test needs it. It does
//! not follow a client or a server that is made with a limit: most tests make one to see the limit end something.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;

use proc_macro2::{Span, TokenStream};
use quote::ToTokens as _;
use syn::parse::ParseStream;
use syn::punctuated::Punctuated;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{
    Attribute, BinOp, Block, Expr, ExprCall, ExprClosure, ExprMethodCall, FnArg, Item, Lit, Local, Macro, Member, Pat, Signature, Stmt, Token, UnOp,
};

use super::{
    Body, CLOSURES_DEEP, LocalClosure, LocalId, SHORT_LIMIT, Scope, Words, evaluated_macro_args, finding, has_std_mem, is_drop, is_test_fn, peel,
};
use crate::report::Finding;
use crate::time_bounds::bound_name;

/// A limit from here on is one that a busy runner hardly reaches. Runners have stopped for more than a second.
const ENOUGH: Duration = Duration::from_secs(5);
/// The words in the name of a field, a parameter or a function that say that a duration is a limit.
const LIMITS: [&str; 18] = [
    "budget", "deadline", "expiry", "grace", "headers", "idle", "lease", "limit", "limits", "patience", "retry", "timeout", "timeouts", "ttl",
    "wait", "waits", "window", "within",
];
/// The words that say that a duration is a pace or a pause. A runner that is late does no harm to one.
const PACES: [&str; 11] = ["after", "backoff", "debounce", "delay", "every", "interval", "pause", "poll", "sleep", "step", "tick"];
/// How the name of a type of limits ends.
const LIMIT_TYPES: [&str; 5] = ["Budget", "Deadlines", "Limits", "Timeouts", "Waits"];
/// Methods that keep the outcome of the call before them.
const SAME: [&str; 12] =
    ["and_then", "as_deref", "as_mut", "as_ref", "clone", "flatten", "inspect", "inspect_err", "map", "map_err", "ok", "ok_or_else"];
/// Methods whose result still tells how the call before them ended.
const TELLS: [&str; 7] = ["err", "expect_err", "is_err", "is_ok", "is_some", "kind", "unwrap_err"];
/// The first word of functions that only make or start something. What it does with its limit comes later.
const STARTS: [&str; 9] = ["bind", "boot", "build", "connect", "listen", "open", "serve", "spawn", "start"];
/// The first word of functions that do not wait for the other side. A limit counts only where one takes it itself.
const SENDS: [&str; 3] = ["flush", "send", "write"];
/// Methods of a socket or a thread that no limit ends.
const INSTANT: [&str; 4] = ["join", "set", "shutdown", "try_clone"];
/// The first word of the methods that the read limit of a socket is for.
const READS: [&str; 7] = ["bytes", "fill", "lines", "peek", "read", "recv", "split"];
/// The first word of the methods that look at a value and wait for nothing.
const LOOKS: [&str; 4] = ["contains", "ends", "is", "starts"];
/// The types whose use is real I/O.
const IO_TYPES: [&str; 6] = ["TcpListener", "TcpStream", "UdpSocket", "UnixDatagram", "UnixListener", "UnixStream"];
/// The calls that start a thread or a program, or lock a file, as [`Body`] writes them.
const IO_CALLS: [&str; 9] =
    [".lock_exclusive", ".lock_shared", ".spawn", ".spawn_scoped", ".try_lock_exclusive", ".try_lock_shared", "::spawn", "Command::new", "spawn"];
/// What the name of an error or its kind says when the time ran out, or when the test stopped the work.
const ENDED: [&str; 7] = ["Cancel", "Deadline", "Expired", "Hung", "TimedOut", "Timeout", "WouldBlock"];

/// How the message of an `unwrap` that fails begins.
const UNWRAPS: [&str; 2] = ["called `Option::unwrap()` on a `None` value", "called `Result::unwrap()` on an `Err` value"];

/// Whether a call is real I/O, a real thread, a program or a file lock.
pub(super) fn is_real_work(call: &str) -> bool {
    IO_CALLS.contains(&call) || IO_TYPES.contains(&call.split("::").next().unwrap_or_default())
}

/// What a file declares that the rule needs.
#[derive(Default)]
pub(super) struct Declared {
    /// The constants outside functions that are a duration. [`Flow`] reads those of a function.
    durations: HashMap<String, Duration>,
    /// The other constants whose type names a duration, which can come from a constant below them.
    open: Vec<(String, Expr)>,
    /// How many functions are around the current node.
    depth: usize,
    /// For each function with a parameter named for a limit, which of its parameters are, without `self`.
    parameters: HashMap<String, Vec<bool>>,
    /// The free functions.
    functions: HashSet<String>,
    /// What [`has_std_mem`] says of the file.
    std_mem: bool,
}

impl Declared {
    pub(super) fn of(tree: &syn::File) -> Self {
        let mut declared = Self { std_mem: has_std_mem(tree), ..Self::default() };
        declared.visit_file(tree);
        for (name, length) in settle(std::mem::take(&mut declared.open), &|name| declared.durations.get(name).copied()) {
            declared.durations.entry(name).or_insert(length);
        }
        declared
    }

    /// Whether this file declares a free function of a name.
    pub(super) fn declares(&self, name: &str) -> bool {
        self.functions.contains(name)
    }

    fn signature(&mut self, sig: &Signature) {
        let typed = sig.inputs.iter().filter_map(|input| match input {
            FnArg::Typed(typed) => Some(bound_name(&typed.pat).is_some_and(|name| names_a_limit(&name))),
            FnArg::Receiver(_) => None,
        });
        let limits: Vec<bool> = typed.collect();
        if limits.contains(&true) {
            self.parameters.insert(sig.ident.to_string(), limits);
        }
    }
}

impl<'ast> Visit<'ast> for Declared {
    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        if self.depth > 0 {
            return;
        }
        if let Some(duration) = duration(&item.expr, &|name| self.durations.get(name).copied()) {
            self.durations.insert(item.ident.to_string(), duration);
        } else if Words::of(item.ty.to_token_stream()).has("Duration") {
            self.open.push((item.ident.to_string(), (*item.expr).clone()));
        }
    }

    fn visit_block(&mut self, block: &'ast Block) {
        self.depth += 1;
        visit::visit_block(self, block);
        self.depth -= 1;
    }

    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        self.functions.insert(f.sig.ident.to_string());
        self.signature(&f.sig);
        visit::visit_item_fn(self, f);
    }

    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        self.signature(&f.sig);
        visit::visit_impl_item_fn(self, f);
    }
}

/// The constants in `open` that are a duration, whatever their order. `known` gives the other ones, which come first.
fn settle(mut open: Vec<(String, Expr)>, known: &dyn Fn(&str) -> Option<Duration>) -> HashMap<String, Duration> {
    let mut found: HashMap<String, Duration> = HashMap::new();
    // Each round knows one more constant or is the last one.
    loop {
        let left = open.len();
        open.retain(|(name, value)| {
            let Some(length) = duration(value, &|name| known(name).or_else(|| found.get(name).copied())) else { return true };
            found.entry(name.clone()).or_insert(length);
            false
        });
        if open.len() == left {
            return found;
        }
    }
}

/// The calls of a function that can tell whether it does real work: the real work in `body`, which has every name of the
/// function, the types of I/O that it takes, and the free and associated functions that it calls. A method is left out,
/// since many types have one of the same name.
pub(super) fn calls(sig: &Signature, block: &Block, body: &Body, owner: Option<&str>) -> HashSet<String> {
    struct Called(Body);
    impl<'ast> Visit<'ast> for Called {
        fn visit_item(&mut self, _: &'ast Item) {}
        fn visit_expr_call(&mut self, call: &'ast ExprCall) {
            if let Expr::Path(path) = peel(&call.func) {
                self.0.visit_path(&path.path);
            }
            visit::visit_expr_call(self, call);
        }
        fn visit_macro(&mut self, mac: &'ast Macro) {
            for arg in evaluated_macro_args(mac) {
                Called::visit_expr(self, &arg);
            }
        }
    }
    let mut called = Called(Body::default());
    called.visit_block(block);
    if let Some(owner) = owner {
        called.0.resolve_self(owner);
    }
    let taken = Words::of(sig.inputs.to_token_stream()).idents;
    let mut calls = called.0.calls;
    calls.extend(body.calls.iter().chain(&taken).filter(|call| is_real_work(call)).cloned());
    calls
}

/// Whether `#[should_panic]` can take the panic of an `unwrap` or an `expect` after a limit that ran out: it names no
/// message, the words of such an `unwrap`, or a text of the test itself, such as `"a reply"` in `.expect("a reply")`. The
/// text of a `panic!` that the test reaches in any case is not that of a limit. One in a branch can be, as in
/// `let Ok(reply) = peer.reply_within(limit) else { panic!("a reply") };`.
fn expects_the_panic(attrs: &[Attribute], block: &Block) -> bool {
    let Some(attr) = attrs.iter().find(|attr| attr.path().is_ident("should_panic")) else { return false };
    let named = Words::of(attr.meta.to_token_stream()).strings;
    let Some(message) = named.first() else { return true };
    let lower = message.to_lowercase();
    lower.split(|c: char| !c.is_alphanumeric()).any(|word| word == "time" || word == "timed")
        || ENDED.iter().any(|ended| lower.contains(&ended.to_lowercase()))
        || UNWRAPS.iter().any(|own| own.contains(message.as_str()))
        || has_text(block, message)
}

/// Whether a statement of a block, or of a plain block in it, has a text with `message` in it, other than a `panic!`.
fn has_text(block: &Block, message: &str) -> bool {
    block.stmts.iter().any(|stmt| match stmt {
        Stmt::Macro(stmt) if is_panic(&stmt.mac) => false,
        Stmt::Expr(Expr::Macro(e), _) if is_panic(&e.mac) => false,
        Stmt::Expr(Expr::Block(e), _) => has_text(&e.block, message),
        stmt => Words::of(stmt.to_token_stream()).strings.iter().any(|text| text.contains(message)),
    })
}

/// The findings of a function of test code. The caller knows whether it does real work.
pub(super) fn check(attrs: &[Attribute], sig: &Signature, block: &Block, declared: &Declared) -> Vec<Finding> {
    let mut words = Words::of(block.to_token_stream());
    words.add(sig.inputs.to_token_stream());
    // The test decides how much time passes.
    if words.idents.iter().any(|ident| ident.to_ascii_lowercase().contains("clock")) || expects_the_panic(attrs, block) {
        return Vec::new();
    }
    let mut flow = Flow {
        declared,
        scope: Scope::default(),
        // The function has not declared them itself.
        durations: declared.durations.iter().map(|(name, length)| ((name.clone(), 0), *length)).collect(),
        held: HashMap::new(),
        outcomes: HashMap::new(),
        reads: HashSet::new(),
        fields: HashMap::new(),
        closures: HashMap::new(),
        test: is_test_fn(attrs),
        inside: 0,
        running: 0,
        assigned: Vec::new(),
        needed: Limits::new(),
        ended: Limits::new(),
    };
    flow.visit_block(block);
    let Flow { needed, ended, .. } = flow;
    // Several calls can work under one limit.
    let limits: BTreeMap<Place, Span> =
        needed.into_iter().filter(|(key, _)| !ended.contains_key(key)).map(|((limit, _), span)| (limit, span)).collect();
    limits.into_values().map(|span| finding(SHORT_LIMIT, span, MESSAGE.to_owned())).collect()
}

const MESSAGE: &str = "the code under test gets this short time limit and has to finish within it, which it does not on a busy runner; drive a \
     clock that the test controls, or give a limit that no runner reaches (10 seconds or more) and let a handshake end the wait";

/// The line and the column where an expression starts.
type Place = (usize, usize);

/// Short limits, by their place and the place of the call that works under them. For a limit that no call has yet, the
/// second place is its own too.
type Limits = BTreeMap<(Place, Place), Span>;

/// The constants and locals that are a duration.
type Durations = HashMap<LocalId, Duration>;

/// What an assertion or a pattern expects of a result.
#[derive(Clone, Copy, PartialEq)]
enum Expected {
    /// The work ends before its limit: `Ok(..)`, `Some(..)`, `Err(ReadError::Closed)`.
    Done,
    /// The limit ends the work: `Err(RecvTimeoutError::Timeout)`, `Ok(None)`.
    Ended,
    /// Neither, such as `Err(_)`.
    Any,
}

impl Expected {
    fn of(tokens: TokenStream) -> Self {
        let words = Words::of(tokens);
        // `Ok`, `Some`, another variant such as `Fetched::Frame(_)`, or the name of an error beside `Err` itself.
        let mut names: Vec<&String> = words.idents.iter().filter(|ident| *ident != "Err" && ident.starts_with(char::is_uppercase)).collect();
        // `RecvTimeoutError::Disconnected` is no timeout.
        if names.len() > 1 {
            names.retain(|name| !name.ends_with("Error"));
        }
        // `Err(SignInError::Failed(message)) if message.contains("in time")`
        let says_time = words.strings.iter().any(|text| text.contains("time"));
        if says_time || names.iter().any(|name| *name == "None" || ENDED.iter().any(|ended| name.contains(ended))) {
            return Self::Ended;
        }
        // The time that ran out on a socket is an `Err(LinkError::Io(_))` too.
        if names.iter().all(|name| *name == "Io") { Self::Any } else { Self::Done }
    }
}

/// The result of work under a limit, or a part of it, that a local holds.
#[derive(Clone, Default)]
struct Outcome {
    limits: Limits,
    /// Whether the local holds the error, as after `unwrap_err()` or `err()`.
    error: bool,
}

/// What the locals hold at one place of a function.
#[derive(Clone)]
struct State {
    durations: Durations,
    held: HashMap<LocalId, Limits>,
    outcomes: HashMap<LocalId, Outcome>,
}

/// The locals that the branches of an `if` assign.
struct Branches {
    then: HashSet<LocalId>,
    other: HashSet<LocalId>,
    /// Whether there is an `else`.
    has_other: bool,
}

impl Branches {
    fn both_set(&self, local: &LocalId) -> bool {
        self.then.contains(local) && self.other.contains(local)
    }
}

struct Flow<'a> {
    declared: &'a Declared,
    scope: Scope,
    durations: Durations,
    /// The locals that hold a limit: a struct with one, or a socket that got one.
    held: HashMap<LocalId, Limits>,
    /// The locals that hold the result of work under a limit.
    outcomes: HashMap<LocalId, Outcome>,
    /// The limits that are set for the reads of a socket.
    reads: HashSet<Place>,
    /// Where the values of each field are, in struct expressions and assignments: from the first place up to the second.
    fields: HashMap<String, Vec<(Place, Place)>>,
    /// The closures that a `let` gave a local, which run where the function calls them.
    closures: HashMap<LocalId, Rc<LocalClosure<Durations>>>,
    /// Whether the function is a test, which an error that it returns fails.
    test: bool,
    /// How many closures and `async` blocks are around the current node. A `return` in one is not that of the function.
    inside: usize,
    /// How many closures in locals are read where the function names them, one in another.
    running: usize,
    /// The local of each assignment so far, in order.
    assigned: Vec<LocalId>,
    /// The limits that something has to finish within.
    needed: Limits,
    /// The limits that the test expects to end the work.
    ended: Limits,
}

impl Flow<'_> {
    /// The length of a duration, with what the names in it stand for here.
    fn length(&self, expr: &Expr) -> Option<Duration> {
        duration(expr, &|name| self.durations.get(&self.scope.local(name)).copied())
    }

    fn is_short(&self, expr: &Expr) -> bool {
        is_short(self.length(expr))
    }

    /// The local or constant that an expression is, or is a part of.
    fn owner(&self, expr: &Expr) -> Option<LocalId> {
        root(expr).map(|name| self.scope.local(&name))
    }

    fn state(&self) -> State {
        State { durations: self.durations.clone(), held: self.held.clone(), outcomes: self.outcomes.clone() }
    }

    /// Goes on from `state`, and gives the state until now.
    fn go_on_from(&mut self, state: State) -> State {
        State {
            durations: std::mem::replace(&mut self.durations, state.durations),
            held: std::mem::replace(&mut self.held, state.held),
            outcomes: std::mem::replace(&mut self.outcomes, state.outcomes),
        }
    }

    /// Goes on after the branches of an `if`: `then` is the state after the first one, and the current state is that after
    /// the other, or the one `before` both when there is no other. A short limit of either one can hold. The test can also
    /// look at a value in the condition and replace it, as in `if result.is_err() { result = again(); }`. Such a value is
    /// the one that a branch set, unless both did, and so is each result when there is no other branch.
    fn join(&mut self, then: State, condition: &Words, branches: &Branches) {
        for (local, limits) in then.held {
            self.held.entry(local).or_default().extend(limits);
        }
        let locals: HashSet<LocalId> = then.durations.keys().chain(self.durations.keys()).cloned().collect();
        for local in locals {
            let (first, second) = (then.durations.get(&local).copied(), self.durations.get(&local).copied());
            let keeps = if condition.has(&local.0) && !branches.both_set(&local) {
                branches.other.contains(&local)
            } else {
                !is_short(first) || is_short(second) && second < first
            };
            set_or_remove(&mut self.durations, local, if keeps { second } else { first });
        }
        for (local, first) in then.outcomes {
            let second = self.outcomes.entry(local.clone()).or_default();
            if branches.has_other && !condition.has(&local.0) || branches.both_set(&local) {
                // Only the limits of a result matter: one branch can have the error of its work, which no limit fails.
                if first.error == second.error {
                    second.limits.extend(first.limits);
                } else if second.error {
                    *second = first;
                }
            } else if !branches.other.contains(&local) {
                *second = first;
            }
        }
    }

    /// Reads the closure in the local `name` where the function names it, with the state there. `args`: what a call gives it.
    fn run(&mut self, name: &str, args: &Punctuated<Expr, Token![,]>) {
        let Some(local) = self.closures.get(&self.scope.local(name)).cloned() else { return };
        if self.running == CLOSURES_DEEP {
            return;
        }
        let LocalClosure { closure, names, copies } = &*local;
        let given: Vec<LocalId> = args.iter().filter_map(|arg| self.owner(arg)).collect();
        let outer = std::mem::replace(&mut self.scope.names, names.clone());
        let around = copies.clone().map(|copies| (std::mem::replace(&mut self.durations, copies), self.assigned.len()));
        let mut parameters = Names::default();
        closure.inputs.iter().for_each(|input| parameters.visit_pat(input));
        for name in parameters.0 {
            // A parameter is another value than the local of its name, unless the call gives it that one.
            if let Some(local) = given.iter().find(|(local, _)| *local == name) {
                if let Some((durations, _)) = &around {
                    // The call gives it the length of now, not the copy that the closure took.
                    set_or_remove(&mut self.durations, local.clone(), durations.get(local).copied());
                }
                self.scope.names.insert(name, local.1);
            } else {
                self.declare(&name, None, Limits::new(), Outcome::default());
            }
        }
        self.inside += 1;
        self.running += 1;
        self.visit_expr(&closure.body);
        self.running -= 1;
        self.inside -= 1;
        self.scope.names = outer;
        if let Some((durations, assigned)) = around {
            // It has set its own copies.
            self.durations = durations;
            self.assigned.truncate(assigned);
        }
    }

    /// Whether code fails the function: it panics, or it returns an error from a test.
    fn fails(&self, expr: &Expr) -> bool {
        panics(expr) || self.test && self.inside == 0 && returns_an_error(expr)
    }

    /// The limits that an expression names or holds.
    fn limits(&self, expr: &Expr) -> Limits {
        let mut mentions = Mentions { flow: self, found: Limits::new() };
        mentions.visit_expr(expr);
        mentions.found
    }

    /// The limits that a call takes itself, without those that a value in its arguments holds.
    fn taken(&self, name: &str, args: &Punctuated<Expr, Token![,]>) -> Limits {
        let mut mentions = Mentions { flow: self, found: Limits::new() };
        mentions.arguments(name, args);
        mentions.found
    }

    /// Declares a local or a constant in the current block.
    fn declare(&mut self, name: &str, length: Option<Duration>, held: Limits, outcome: Outcome) -> LocalId {
        let local = self.scope.declare(name);
        set_or_remove(&mut self.durations, local.clone(), length);
        self.held.insert(local.clone(), held);
        self.outcomes.insert(local.clone(), outcome);
        local
    }

    /// The local that a path names, if it is a name alone.
    fn named(&self, path: &syn::ExprPath) -> Option<LocalId> {
        Some(self.scope.local(&path.path.get_ident()?.to_string()))
    }

    /// What a local holds of the result of work under a limit.
    fn told_by(&self, path: &syn::ExprPath) -> Option<&Outcome> {
        self.outcomes.get(&self.named(path)?)
    }

    /// Whether an expression is the error of a result, or a part of the error.
    fn is_error(&self, expr: &Expr) -> bool {
        match peel(expr) {
            Expr::MethodCall(call) => ["err", "expect_err", "unwrap_err"].iter().any(|name| call.method == name) || self.is_error(&call.receiver),
            Expr::Path(path) => self.told_by(path).is_some_and(|outcome| outcome.error),
            _ => false,
        }
    }

    /// Notes where the value of a field is.
    fn field(&mut self, name: &Member, value: &Expr) {
        if let Member::Named(name) = name {
            let end = value.span().end();
            self.fields.entry(name.to_string()).or_default().push((place(value), (end.line, end.column)));
        }
    }

    /// Notes a value that is set through the fields of `target`: that of `options.limits.retry` is in the field `limits` too.
    fn fields_of(&mut self, mut target: &Expr, value: &Expr) {
        while let Expr::Field(field) = peel(target) {
            self.field(&field.member, value);
            target = &field.base;
        }
    }

    /// Gives a socket its one limit for reads. The sockets in the fields of a struct have one each.
    fn limit_reads(&mut self, target: &Expr, limits: Limits, args: &Punctuated<Expr, Token![,]>) {
        let Some(owner) = self.owner(target) else { return };
        self.reads.extend(limits.keys().map(|(limit, _)| *limit));
        let mut held = self.held.remove(&owner).unwrap_or_default();
        match peel(target) {
            Expr::Field(syn::ExprField { member: Member::Named(name), .. }) => {
                let name = name.to_string();
                held.retain(|(limit, _), _| !self.is_in_field(*limit, &name) && self.fields.keys().any(|other| self.is_in_field(*limit, other)));
                args.iter().for_each(|limit| self.fields_of(target, limit));
            }
            _ => held.clear(),
        }
        held.extend(limits);
        self.held.insert(owner, held);
    }

    /// Whether a limit is in a value of a field.
    fn is_in_field(&self, limit: Place, name: &str) -> bool {
        self.fields.get(name).is_some_and(|values| values.iter().any(|&(start, end)| (start..end).contains(&limit)))
    }

    /// The limits that the work of an expression has to finish within to succeed.
    fn work(&self, expr: &Expr) -> Limits {
        match peel(expr) {
            // `result.err().unwrap()` needs an error, and a limit that ends the work gives one.
            _ if self.is_error(expr) => Limits::new(),
            Expr::Await(e) => self.work(&e.base),
            Expr::Try(e) => self.work(&e.expr),
            Expr::Path(path) => self.told_by(path).map(|outcome| outcome.limits.clone()).unwrap_or_default(),
            Expr::Call(call) => {
                let Some(name) = call_name(call) else { return Limits::new() };
                // `TcpStream::connect_timeout(..)` waits up to its limit.
                if (STARTS.contains(&first_word(&name)) || is_constructor(call)) && !names_a_limit(&name) {
                    Limits::new()
                } else if SENDS.contains(&first_word(&name)) {
                    of_call(expr, self.taken(&name, &call.args))
                } else {
                    of_call(expr, self.limits(expr))
                }
            }
            Expr::MethodCall(call) => {
                let name = call.method.to_string();
                if SAME.contains(&name.as_str()) || succeeds(call) {
                    return self.work(&call.receiver);
                }
                // The `Result` of a condition variable tells whether another thread panicked, not whether the time ran out.
                let instant = INSTANT.contains(&name.as_str()) || first_word(&name) == "set" || name.starts_with("wait_timeout");
                if instant || STARTS.contains(&first_word(&name)) {
                    Limits::new()
                } else if SENDS.contains(&first_word(&name)) {
                    of_call(expr, self.taken(&name, &call.args))
                } else {
                    let mut limits = self.limits(expr);
                    if !READS.contains(&first_word(&name)) {
                        let socket = self.owner(&call.receiver).and_then(|local| self.held.get(&local));
                        limits.retain(|key, _| !(self.reads.contains(&key.0) && socket.is_some_and(|held| held.contains_key(key))));
                    }
                    of_call(expr, limits)
                }
            }
            _ => Limits::new(),
        }
    }

    /// The limits of the work whose outcome an expression tells: its result, or the error of it.
    fn outcome(&self, expr: &Expr) -> Limits {
        match peel(expr) {
            Expr::Path(path) => self.told_by(path).map(|outcome| outcome.limits.clone()).unwrap_or_default(),
            // The guard and the `WaitTimeoutResult` of a condition variable, also after a panic of another thread.
            Expr::MethodCall(call) if is_unwrapped_wait(call) => of_call(expr, self.limits(&call.receiver)),
            // `result.err().unwrap()`
            Expr::MethodCall(call) if succeeds(call) && self.is_error(&call.receiver) => self.outcome(&call.receiver),
            Expr::MethodCall(call) if TELLS.iter().any(|tells| call.method == tells) => self.outcome(&call.receiver),
            Expr::MethodCall(call) if SAME.iter().any(|same| call.method == same) => self.outcome(&call.receiver),
            _ => self.work(expr),
        }
    }

    /// The limits that a value holds for work that it is given to.
    fn carried(&self, expr: &Expr) -> Limits {
        match peel(expr) {
            Expr::Struct(_) => self.limits(expr),
            Expr::Path(path) => self.named(path).and_then(|local| self.held.get(&local)).cloned().unwrap_or_default(),
            Expr::MethodCall(call) if ["by_ref", "clone", "expect", "try_clone", "unwrap"].iter().any(|same| call.method == same) => {
                self.carried(&call.receiver)
            }
            // `BufReader::new(stream)`
            Expr::Call(call) if owner(call).is_some_and(|name| name.starts_with("Buf")) => {
                call.args.iter().flat_map(|arg| self.carried(arg)).collect()
            }
            _ => Limits::new(),
        }
    }

    /// What a condition such as `result.is_err()`, or its opposite, says about a result. `None` for another method.
    fn states(&self, call: &ExprMethodCall, negated: bool) -> Option<Expected> {
        let method = call.method.to_string();
        // `result.err().is_some()` says that there is an error.
        let error = self.is_error(&call.receiver);
        Some(match (method.as_str(), negated, error) {
            ("is_ok" | "is_ok_and" | "is_some" | "is_some_and", false, false) | ("is_err" | "is_none", true, false) => Expected::Done,
            ("is_none", false, true) | ("is_some", true, true) => Expected::Done,
            ("is_none", false, false) | ("is_some", true, false) => Expected::Ended,
            ("is_ok" | "is_ok_and" | "is_some" | "is_some_and" | "is_err" | "is_err_and" | "is_none" | "is_none_or", ..) => Expected::Any,
            _ => return None,
        })
    }

    /// Notes that the test goes on when a condition such as `let Some(event) = client.next_event(limit).unwrap()` does
    /// not hold, which is how a wait without an event ends.
    fn passes_without(&mut self, cond: &Expr) {
        match peel(cond) {
            Expr::Binary(e) if matches!(e.op, BinOp::And(_)) => {
                self.passes_without(&e.left);
                self.passes_without(&e.right);
            }
            Expr::Let(e) if is_some(&e.pat) => self.end(self.work(&e.expr)),
            _ => {}
        }
    }

    fn need(&mut self, limits: Limits) {
        self.needed.extend(limits);
    }

    /// Notes that the test expects the limits to end the work.
    fn end(&mut self, limits: Limits) {
        self.ended.extend(limits);
    }

    fn expect(&mut self, expected: Expected, limits: Limits) {
        match expected {
            Expected::Done => self.need(limits),
            Expected::Ended => self.end(limits),
            Expected::Any => {}
        }
    }

    /// Notes that a local holds more limits.
    fn hold(&mut self, target: &Expr, limits: Limits) {
        if let Some(local) = self.owner(target).filter(|_| !limits.is_empty()) {
            self.held.entry(local).or_default().extend(limits);
        }
    }

    /// Notes what an assertion that a condition holds needs.
    fn holds(&mut self, cond: &Expr) {
        match peel(cond) {
            Expr::Binary(e) if matches!(e.op, BinOp::And(_)) => {
                self.holds(&e.left);
                self.holds(&e.right);
            }
            Expr::Binary(e) if matches!(e.op, BinOp::Eq(_)) => self.equal(&e.left, &e.right),
            // `assert!(!timeout.timed_out())` of a condition variable, and `assert!(!watcher.wait(limit))`.
            Expr::Unary(e) if matches!(e.op, UnOp::Not(_)) => match peel(&e.expr) {
                Expr::MethodCall(call) if call.method == "timed_out" => self.need(self.outcome(&call.receiver)),
                // `assert!(!result.is_err())`
                Expr::MethodCall(call) if let Some(expected) = self.states(call, true) => self.expect(expected, self.outcome(&call.receiver)),
                _ => self.end(self.work(&e.expr)),
            },
            Expr::MethodCall(call) if let Some(expected) = self.states(call, false) => self.expect(expected, self.outcome(&call.receiver)),
            Expr::MethodCall(call) if call.method == "timed_out" => self.end(self.outcome(&call.receiver)),
            // `assert!(limits.is_empty())`
            Expr::MethodCall(call) if LOOKS.contains(&first_word(&call.method.to_string())) => {}
            Expr::Macro(e) if e.mac.path.is_ident("matches") => self.matches(&e.mac),
            // `assert!(watcher.wait(limit))`
            Expr::Call(_) | Expr::MethodCall(_) | Expr::Path(_) => self.need(self.work(cond)),
            _ => {}
        }
    }

    /// Notes what an assertion of `matches!(value, pattern)` needs.
    fn matches(&mut self, mac: &Macro) {
        let parts = mac.parse_body_with(|input: ParseStream| Ok((input.parse::<Expr>()?, input.parse::<TokenStream>()?)));
        let Ok((value, pattern)) = parts else { return };
        self.expect(Expected::of(pattern), self.outcome(&value));
    }

    /// Notes what an assertion that two values are equal needs, when one of them is a result or an error.
    fn equal(&mut self, left: &Expr, right: &Expr) {
        for (value, expected) in [(left, right), (right, left)] {
            let tokens = expected.to_token_stream();
            let result = match peel(expected) {
                Expr::Call(call) => call_name(call).is_some_and(|name| ["Err", "Ok", "Some"].contains(&name.as_str())),
                Expr::Path(path) => path.path.is_ident("None"),
                _ => false,
            };
            // `assert_eq!(result.unwrap_err(), RecvTimeoutError::Disconnected)`
            let error = is_variant(expected) && self.is_error(value);
            if result || error || Words::of(tokens.clone()).has("ErrorKind") {
                self.expect(Expected::of(tokens), self.outcome(value));
            } else if let Expr::Binary(_) = peel(value) {
                self.holds(value);
            }
        }
    }
}

impl<'ast> Visit<'ast> for Flow<'_> {
    // The walk over the file reads the functions inside this one.
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_block(&mut self, block: &'ast Block) {
        let (outer, declared) = (self.scope.names.clone(), self.scope.declared);
        // A constant counts in the whole block, also above its line.
        let constants = block.stmts.iter().filter_map(|stmt| match stmt {
            Stmt::Item(Item::Const(item)) => Some((item.ident.to_string(), (*item.expr).clone())),
            _ => None,
        });
        let constants: Vec<(String, Expr)> = constants.collect();
        for (name, _) in &constants {
            self.declare(name, None, Limits::new(), Outcome::default());
        }
        let lengths = settle(constants, &|name| self.durations.get(&self.scope.local(name)).copied());
        self.durations.extend(lengths.into_iter().map(|(name, length)| (self.scope.local(&name), length)));
        visit::visit_block(self, block);
        self.scope.names = outer;
        // The locals of the block end with it.
        self.durations.retain(|local, _| local.1 <= declared);
        self.held.retain(|local, _| local.1 <= declared);
        self.outcomes.retain(|local, _| local.1 <= declared);
        self.closures.retain(|local, _| local.1 <= declared);
    }

    fn visit_expr_closure(&mut self, closure: &'ast ExprClosure) {
        self.inside += 1;
        visit::visit_expr_closure(self, closure);
        self.inside -= 1;
    }

    fn visit_expr_async(&mut self, e: &'ast syn::ExprAsync) {
        self.inside += 1;
        visit::visit_expr_async(self, e);
        self.inside -= 1;
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        let Expr::Path(path) = peel(&call.func) else { return visit::visit_expr_call(self, call) };
        // `drop(clear)` calls nothing.
        if is_drop(&path.path, self.declared.std_mem) && matches!(call.args.first().map(peel), Some(Expr::Path(_))) {
            return;
        }
        call.args.iter().for_each(|arg| self.visit_expr(arg));
        if let Some(name) = path.path.get_ident() {
            self.run(&name.to_string(), &call.args);
        }
    }

    /// Another function that gets a closure can call it.
    fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
        if let Some(name) = e.path.get_ident() {
            self.run(&name.to_string(), &Punctuated::new());
        }
    }

    fn visit_local(&mut self, local: &'ast Local) {
        if let Some(init) = &local.init
            && let (Some(name), Expr::Closure(closure)) = (bound_name(&local.pat), peel(&init.expr))
        {
            // What it sets counts where the function calls it, if it does.
            let (before, assigned) = (self.state(), self.assigned.len());
            self.visit_expr_closure(closure);
            self.go_on_from(before);
            self.assigned.truncate(assigned);
            let closure = LocalClosure::new(closure, &self.scope, &self.durations);
            let local = self.declare(&name, None, Limits::new(), Outcome::default());
            self.closures.insert(local, closure);
            return;
        }
        visit::visit_local(self, local);
        let Some(init) = &local.init else { return };
        // `else { return }` ends the test without a failure.
        if init.diverge.as_ref().is_some_and(|(_, other)| panics(other) || Words::of(other.to_token_stream()).has("Err")) {
            self.expect(Expected::of(local.pat.to_token_stream()), self.work(&init.expr));
        } else if init.diverge.is_some() && is_some(&local.pat) {
            self.end(self.work(&init.expr));
        }
        let held = self.carried(&init.expr);
        // An unwrapped value still tells how the work ended: `Client::next_event` gives `Ok(None)` after its limit.
        let error = self.is_error(&init.expr) || init.diverge.is_some() && Words::of(local.pat.to_token_stream()).has("Err");
        let outcome = Outcome { limits: self.outcome(&init.expr), error };
        let length = self.length(&init.expr);
        let mut names = Names::default();
        names.visit_pat(&local.pat);
        for name in names.0 {
            self.declare(&name, length, held.clone(), outcome.clone());
        }
    }

    fn visit_expr_assign(&mut self, e: &'ast syn::ExprAssign) {
        visit::visit_expr_assign(self, e);
        match &*e.left {
            Expr::Path(path) => {
                let Some(local) = self.named(path) else { return };
                let outcome = Outcome { limits: self.outcome(&e.right), error: self.is_error(&e.right) };
                self.held.insert(local.clone(), self.carried(&e.right));
                self.outcomes.insert(local.clone(), outcome);
                self.assigned.push(local.clone());
                let length = self.length(&e.right);
                set_or_remove(&mut self.durations, local, length);
            }
            Expr::Field(field) => {
                let (Some(owner), Member::Named(name)) = (self.owner(&e.left), &field.member) else { return };
                let name = name.to_string();
                let set = (names_a_limit(&name) && self.is_short(&e.right)).then(|| limit(&e.right));
                let mut held = self.held.remove(&owner).unwrap_or_default();
                held.retain(|(limit, _), _| !self.is_in_field(*limit, &name));
                held.extend(set);
                self.held.insert(owner, held);
                self.fields_of(&e.left, &e.right);
            }
            _ => {}
        }
    }

    fn visit_expr_struct(&mut self, e: &'ast syn::ExprStruct) {
        visit::visit_expr_struct(self, e);
        for field in &e.fields {
            self.field(&field.member, &field.expr);
        }
    }

    fn visit_expr_while(&mut self, e: &'ast syn::ExprWhile) {
        visit::visit_expr_while(self, e);
        self.passes_without(&e.cond);
    }

    fn visit_expr_if(&mut self, e: &'ast syn::ExprIf) {
        self.visit_expr(&e.cond);
        if !e.else_branch.as_ref().is_some_and(|(_, other)| self.fails(other)) {
            self.passes_without(&e.cond);
        }
        let (before, start) = (self.state(), self.assigned.len());
        self.visit_block(&e.then_branch);
        let then = self.go_on_from(before);
        let middle = self.assigned.len();
        if let Some((_, other)) = &e.else_branch {
            self.visit_expr(other);
        }
        // A branch that ends the function leaves the other one alone. A `return` in a closure goes on after its call.
        if self.inside == 0 && leaves(&e.then_branch) {
            return;
        }
        if self.inside == 0 && e.else_branch.as_ref().is_some_and(|(_, other)| ends(other)) {
            self.go_on_from(then);
            return;
        }
        let set = |assigned: &[LocalId]| assigned.iter().cloned().collect();
        let branches =
            Branches { then: set(&self.assigned[start..middle]), other: set(&self.assigned[middle..]), has_other: e.else_branch.is_some() };
        self.join(then, &Words::of(e.cond.to_token_stream()), &branches);
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        visit::visit_expr_method_call(self, call);
        let name = call.method.to_string();
        if succeeds(call) {
            self.need(self.work(&call.receiver));
        } else if name == "set_read_timeout" {
            // A socket has one limit for its reads, and `None` takes it away. A write rarely waits.
            self.limit_reads(&call.receiver, self.taken(&name, &call.args), &call.args);
        } else if first_word(&name) == "set" && name != "set_write_timeout" {
            self.hold(&call.receiver, self.taken(&name, &call.args));
        }
    }

    fn visit_expr_try(&mut self, e: &'ast syn::ExprTry) {
        visit::visit_expr_try(self, e);
        self.need(self.work(&e.expr));
    }

    fn visit_expr_match(&mut self, e: &'ast syn::ExprMatch) {
        visit::visit_expr_match(self, e);
        // Whether an arm takes a timeout: `Err(e)`, `None`, the name of one, or whatever is left.
        let takes_a_timeout = |arm: &&syn::Arm| Expected::of(arm.pat.to_token_stream()) != Expected::Done;
        let mut arms = e.arms.iter().filter(takes_a_timeout).map(|arm| self.fails(&arm.body)).peekable();
        if arms.peek().is_some() && arms.all(|fails| fails) {
            self.need(self.work(&e.expr));
        }
        // `None => {}` for a wait that ends without an event.
        if e.arms.iter().any(|arm| Expected::of(arm.pat.to_token_stream()) == Expected::Ended && !self.fails(&arm.body)) {
            self.end(self.work(&e.expr));
        }
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        let args = evaluated_macro_args(mac);
        args.iter().for_each(|arg| Flow::visit_expr(self, arg));
        let name = mac.path.segments.last().map(|name| name.ident.to_string()).unwrap_or_default();
        match (name.as_str(), args.as_slice()) {
            ("assert", [cond, ..]) => self.holds(cond),
            ("assert_eq", [left, right, ..]) => self.equal(left, right),
            _ => {}
        }
    }
}

/// The names that a pattern binds.
#[derive(Default)]
pub(super) struct Names(pub(super) Vec<String>);

impl<'ast> Visit<'ast> for Names {
    fn visit_pat_ident(&mut self, pat: &'ast syn::PatIdent) {
        self.0.push(pat.ident.to_string());
        visit::visit_pat_ident(self, pat);
    }
}

/// Collects the limits that an expression names or holds.
struct Mentions<'a> {
    flow: &'a Flow<'a>,
    found: Limits,
}

impl Mentions<'_> {
    fn note(&mut self, expr: &Expr) {
        self.found.extend([limit(expr)]);
    }

    /// Notes the arguments that are a limit: by the name of the function, of its parameter or of the argument.
    fn arguments(&mut self, name: &str, args: &Punctuated<Expr, Token![,]>) {
        let parameters = self.flow.declared.parameters.get(name);
        for (i, arg) in args.iter().enumerate().filter(|(_, arg)| self.flow.is_short(arg)) {
            let named = root(arg).is_some_and(|name| names_a_limit(&name));
            let parameter = parameters.is_some_and(|limits| limits.get(i) == Some(&true));
            if named || parameter || names_a_limit(name) {
                self.note(arg);
            }
        }
    }
}

impl<'ast> Visit<'ast> for Mentions<'_> {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_expr_struct(&mut self, e: &'ast syn::ExprStruct) {
        let of_limits = e.path.segments.last().is_some_and(|name| {
            let name = name.ident.to_string();
            LIMIT_TYPES.iter().any(|end| name.ends_with(end))
        });
        for field in &e.fields {
            let Member::Named(name) = &field.member else { continue };
            let name = name.to_string();
            if (names_a_limit(&name) || of_limits && !names_a_pace(&name)) && self.flow.is_short(&field.expr) {
                self.note(&field.expr);
            }
        }
        visit::visit_expr_struct(self, e);
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        let name = call_name(call).unwrap_or_default();
        self.arguments(&name, &call.args);
        // The limits in the closure of a thread are for the thread.
        if name != "spawn" && name != "scope" {
            visit::visit_expr_call(self, call);
        }
    }

    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        let name = call.method.to_string();
        self.arguments(&name, &call.args);
        if first_word(&name) == "spawn" {
            self.visit_expr(&call.receiver);
        } else {
            visit::visit_expr_method_call(self, call);
        }
    }

    /// `waits.long` is one field: the limits in the other fields of `waits` are not for the call that takes it. A limit in
    /// no field, such as the one of a socket, counts for every part of its owner.
    fn visit_expr_field(&mut self, e: &'ast syn::ExprField) {
        let mut base = Mentions { flow: self.flow, found: Limits::new() };
        base.visit_expr(&e.base);
        if let Member::Named(name) = &e.member {
            let name = name.to_string();
            let flow = self.flow;
            base.found.retain(|(limit, _), _| flow.is_in_field(*limit, &name) || !flow.fields.keys().any(|other| flow.is_in_field(*limit, other)));
        }
        self.found.extend(base.found);
    }

    fn visit_expr_path(&mut self, path: &'ast syn::ExprPath) {
        if let Some(limits) = self.flow.named(path).and_then(|local| self.flow.held.get(&local)) {
            self.found.extend(limits.clone());
        }
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        for arg in evaluated_macro_args(mac) {
            Mentions::visit_expr(self, &arg);
        }
    }
}

fn place(expr: &Expr) -> Place {
    let start = expr.span().start();
    (start.line, start.column)
}

/// The entry of a limit that no call works under yet.
fn limit(expr: &Expr) -> ((Place, Place), Span) {
    ((place(expr), place(expr)), expr.span())
}

/// The limits as those of the work of `call`.
fn of_call(call: &Expr, limits: Limits) -> Limits {
    let call = place(call);
    limits.into_iter().map(|((limit, _), span)| ((limit, call), span)).collect()
}

/// Gives a local the length of a duration, or takes away the one that it had.
fn set_or_remove(durations: &mut Durations, local: LocalId, length: Option<Duration>) {
    match length {
        Some(length) => _ = durations.insert(local, length),
        None => _ = durations.remove(&local),
    }
}

/// Whether a call takes the value out of the `Result` of `Condvar::wait_timeout` or `wait_timeout_while`.
fn is_unwrapped_wait(call: &ExprMethodCall) -> bool {
    let unwraps = ["expect", "unwrap", "unwrap_or_else"].iter().any(|name| call.method == name);
    unwraps && matches!(peel(&call.receiver), Expr::MethodCall(wait) if wait.method.to_string().starts_with("wait_timeout"))
}

fn first_word(name: &str) -> &str {
    name.split('_').next().unwrap_or_default()
}

fn names_a_pace(name: &str) -> bool {
    name.split('_').any(|word| PACES.contains(&word.to_ascii_lowercase().as_str()))
}

fn names_a_limit(name: &str) -> bool {
    name.split('_').any(|word| LIMITS.contains(&word.to_ascii_lowercase().as_str())) && !names_a_pace(name)
}

/// The last name in the path of the function that a call names.
fn call_name(call: &ExprCall) -> Option<String> {
    let Expr::Path(path) = peel(&call.func) else { return None };
    path.path.segments.last().map(|name| name.ident.to_string())
}

/// The type or module before the name of the function that a call names.
fn owner(call: &ExprCall) -> Option<String> {
    let Expr::Path(path) = peel(&call.func) else { return None };
    path.path.segments.iter().rev().nth(1).map(|owner| owner.ident.to_string())
}

/// Whether a call is of an associated function, such as `Client::new(limits)`, and not a method of a socket with its type
/// or trait before it, such as `Read::read_exact(&mut stream, &mut reply)`.
fn is_constructor(call: &ExprCall) -> bool {
    let reads = call_name(call).is_some_and(|name| READS.contains(&first_word(&name)));
    owner(call).is_some_and(|owner| {
        let socket = ["BufRead", "Read"].contains(&owner.as_str()) || IO_TYPES.contains(&owner.as_str());
        owner.starts_with(char::is_uppercase) && !(socket && reads)
    })
}

/// Whether a pattern is `Some(..)`.
fn is_some(pat: &Pat) -> bool {
    matches!(pat, Pat::TupleStruct(some) if some.path.is_ident("Some"))
}

/// Whether an expression names a variant with its type: `RecvTimeoutError::Disconnected`, `Error::Peer(3)`. What a constant
/// or a function gives is not known.
fn is_variant(expr: &Expr) -> bool {
    let path = match peel(expr) {
        Expr::Path(path) => &path.path,
        Expr::Struct(value) => &value.path,
        Expr::Call(call) => match peel(&call.func) {
            Expr::Path(path) => &path.path,
            _ => return false,
        },
        _ => return false,
    };
    let last = path.segments.last().map(|name| name.ident.to_string()).unwrap_or_default();
    path.segments.len() > 1 && last.starts_with(char::is_uppercase) && last.contains(char::is_lowercase)
}

/// The local or constant that an expression is, or is a part of.
fn root(expr: &Expr) -> Option<String> {
    match peel(expr) {
        Expr::Path(path) => path.path.get_ident().map(ToString::to_string),
        Expr::Field(e) => root(&e.base),
        Expr::Index(e) => root(&e.expr),
        _ => None,
    }
}

/// Whether a method fails the test on an error: `unwrap`, `expect`, or `unwrap_or_else` with a closure that panics.
fn succeeds(call: &ExprMethodCall) -> bool {
    let panicking = || matches!(call.args.first(), Some(Expr::Closure(closure)) if panics(&closure.body));
    call.method == "unwrap" || call.method == "expect" || call.method == "unwrap_or_else" && panicking()
}

fn panics(expr: &Expr) -> bool {
    let words = Words::of(expr.to_token_stream());
    words.has("panic") || words.has("unreachable")
}

fn is_panic(mac: &Macro) -> bool {
    mac.path.segments.last().is_some_and(|name| name.ident == "panic" || name.ident == "unreachable")
}

/// Whether the last statement of a block ends the function around it.
fn leaves(block: &Block) -> bool {
    match block.stmts.last() {
        Some(Stmt::Expr(last, _)) => ends(last),
        Some(Stmt::Macro(last)) => is_panic(&last.mac),
        _ => false,
    }
}

/// Whether an expression ends the function around it: a `return`, a `panic!`, or a block or an `if` where each way does.
fn ends(expr: &Expr) -> bool {
    match peel(expr) {
        Expr::Return(_) => true,
        Expr::Macro(e) => is_panic(&e.mac),
        Expr::Block(e) => leaves(&e.block),
        Expr::If(e) => leaves(&e.then_branch) && e.else_branch.as_ref().is_some_and(|(_, other)| ends(other)),
        _ => false,
    }
}

/// Whether code has a `return Err(..)` of the function around it.
fn returns_an_error(expr: &Expr) -> bool {
    struct Returns(bool);
    impl<'ast> Visit<'ast> for Returns {
        fn visit_item(&mut self, _: &'ast Item) {}
        fn visit_expr_closure(&mut self, _: &'ast ExprClosure) {}
        fn visit_expr_async(&mut self, _: &'ast syn::ExprAsync) {}
        fn visit_expr_return(&mut self, e: &'ast syn::ExprReturn) {
            self.0 |= matches!(e.expr.as_deref().map(peel), Some(Expr::Call(call)) if call_name(call).is_some_and(|name| name == "Err"));
        }
    }
    let mut returns = Returns(false);
    returns.visit_expr(expr);
    returns.0
}

/// Whether a duration is a limit that a busy runner can reach.
fn is_short(duration: Option<Duration>) -> bool {
    duration.is_some_and(|duration| !duration.is_zero() && duration < ENOUGH)
}

/// The length of a duration that the source gives: `Duration::from_millis(650)`, a product of one and a number, a
/// constant or a local with one, `Some(..)` of one, and a time that is this much later than another, as in
/// `Instant::now() + LIMIT`. `known` gives the length of a constant or a local by its name.
fn duration(expr: &Expr, known: &dyn Fn(&str) -> Option<Duration>) -> Option<Duration> {
    match peel(expr) {
        Expr::Path(path) => known(&path.path.segments.last()?.ident.to_string()),
        Expr::Binary(e) if matches!(e.op, BinOp::Mul(_)) => {
            let times = |duration: &Expr, factor: &Expr| scaled(self::duration(duration, known)?.as_secs_f64(), number(factor)?);
            times(&e.left, &e.right).or_else(|| times(&e.right, &e.left))
        }
        Expr::Binary(e) if matches!(e.op, BinOp::Add(_)) => {
            let right = duration(&e.right, known)?;
            Some(duration(&e.left, known).map_or(right, |left| left.saturating_add(right)))
        }
        Expr::Call(call) => {
            let first = call.args.first()?;
            let unit = match call_name(call)?.as_str() {
                "Some" => return duration(first, known),
                "from_nanos" => 1e-9,
                "from_micros" => 1e-6,
                "from_millis" => 1e-3,
                "from_secs" | "from_secs_f32" | "from_secs_f64" => 1.0,
                "from_mins" => 60.0,
                _ => return None,
            };
            scaled(unit, number(first)?)
        }
        _ => None,
    }
}

fn scaled(unit: f64, count: f64) -> Option<Duration> {
    Duration::try_from_secs_f64(unit * count).ok()
}

fn number(expr: &Expr) -> Option<f64> {
    let Expr::Lit(literal) = peel(expr) else { return None };
    match &literal.lit {
        Lit::Int(n) => n.base10_parse().ok(),
        Lit::Float(n) => n.base10_parse().ok(),
        _ => None,
    }
}
