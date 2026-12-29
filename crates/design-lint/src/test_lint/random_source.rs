//! `random/source`: random values made from the time, the process id or the keys of the standard library's
//! `RandomState`, and random numbers whose error is dropped.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use proc_macro2::Span;
use syn::spanned::Spanned as _;
use syn::visit::{self, Visit};
use syn::{Attribute, Block, Expr, ExprCall, ExprMethodCall, Item, Lit, Macro, Member, Pat, Signature, Stmt};

use super::thread_spawn::leading_exprs;
use super::{RANDOM_SOURCE, Words, finding, for_tests, imports, is_jump, peel};
use crate::report::Finding;
use crate::rules::flatten_use;
use crate::time_bounds::{item_attrs, stmt_attrs};

/// The words of a name whose value no other run may get.
const RANDOM: [&str; 10] = ["entropy", "guid", "id", "key", "nonce", "salt", "secret", "seed", "token", "uuid"];

/// The words of a name for the process itself, whose id is not made up.
const OWN: [&str; 3] = ["pid", "process", "thread"];

/// The functions that give the time or the process id, each after the type or the module that has it.
const CLOCKS: [(&str, &str); 9] = [
    ("Date", "now"),
    ("Local", "now"),
    ("OffsetDateTime", "now_local"),
    ("OffsetDateTime", "now_utc"),
    ("SystemTime", "now"),
    ("Timestamp", "now"),
    ("Utc", "now"),
    ("Zoned", "now"),
    ("process", "id"),
];

/// The functions of the workspace that give the time.
const OWN_CLOCKS: [&str; 2] = ["now_unix", "unix_now"];

/// The functions of `getrandom`, with the one it had before version 0.3.
const SYSTEM: [&str; 5] = ["fill", "fill_uninit", "getrandom", "u32", "u64"];

/// The functions and methods whose arguments a hash reads.
const HASHES: [&str; 3] = ["chain_update", "digest", "hash_one"];

/// The methods of a hash that other types have too.
const WRITES: [&str; 8] = ["update", "write", "write_i64", "write_u128", "write_u32", "write_u64", "write_u8", "write_usize"];

/// Parts of the names of types that hash. `Sha256` and the like are the ones with a number after `Sha`.
const HASHERS: [&str; 5] = ["Digest", "Hasher", "Hmac", "Md5", "RandomState"];

/// The methods that write into a buffer.
const FILLS: [&str; 4] = ["copy_from_slice", "extend", "extend_from_slice", "fill"];

/// The methods that keep the error of a result, or turn it into `None`.
const KEEPS: [&str; 5] = ["and_then", "inspect_err", "map", "map_err", "ok"];

/// Whether a file can hold a finding.
pub(super) fn applies(src: &str) -> bool {
    ["RandomState", "getrandom", "try_fill_bytes", "process"].iter().any(|name| src.contains(name))
        || CLOCKS.iter().any(|(owner, _)| src.contains(owner))
        || OWN_CLOCKS.iter().any(|name| src.contains(name))
}

/// The findings of a file that ships, one for each line.
pub(super) fn check(tree: &syn::File) -> Vec<Finding> {
    if for_tests(&tree.attrs) {
        return Vec::new();
    }
    let mut values = Values { names: Names::default().with(tree.items.iter()), locals: Vec::new(), returns_random: false, findings: Vec::new() };
    values.visit_file(tree);
    let mut findings = values.findings;
    let mut lines = HashSet::new();
    findings.retain(|finding| lines.insert(finding.line));
    findings
}

/// The full paths of the imports in reach, by the name in the file.
#[derive(Clone, Default)]
struct Names(HashMap<String, Vec<String>>);

impl Names {
    /// The names with the imports among `items`, which hide earlier ones.
    fn with<'e>(mut self, items: impl Iterator<Item = &'e Item>) -> Self {
        for item in items.filter(|item| !for_tests(item_attrs(item))) {
            if let Item::Use(item) = item {
                let mut paths = Vec::new();
                flatten_use(&mut Vec::new(), &item.tree, &mut paths);
                self.0.extend(paths.into_iter().filter_map(|(local, path)| local.map(|name| (name, path))));
            }
        }
        self
    }

    fn with_block(self, block: &Block) -> Self {
        self.with(block.stmts.iter().filter_map(|stmt| if let Stmt::Item(item) = stmt { Some(item) } else { None }))
    }

    /// The path with its first segment followed through imports.
    fn resolve(&self, path: &syn::Path) -> Vec<String> {
        let mut segments: Vec<String> = path.segments.iter().map(|s| s.ident.to_string()).collect();
        if path.leading_colon.is_none()
            && let Some(import) = segments.first().and_then(|first| self.0.get(first))
        {
            segments.splice(..1, import.iter().cloned());
        }
        segments
    }

    /// The type or the module of the function that a call names, and the function's name.
    fn call(&self, call: &ExprCall, locals: &[Local]) -> Option<(String, String)> {
        let Expr::Path(p) = peel(&call.func) else { return None };
        // A local hides an import of the same name.
        if calls_local(call, locals) {
            return Some((String::new(), p.path.get_ident()?.to_string()));
        }
        let mut path = self.resolve(&p.path);
        let name = path.pop()?;
        Some((path.pop().unwrap_or_default(), name))
    }

    fn is_clock(&self, call: &ExprCall, locals: &[Local]) -> bool {
        !calls_local(call, locals)
            && self
                .call(call, locals)
                .is_some_and(|(owner, name)| CLOCKS.contains(&(owner.as_str(), name.as_str())) || OWN_CLOCKS.contains(&name.as_str()))
    }

    /// The function that asks the system for random numbers, when `expr` is its result with the error still in it.
    fn asks(&self, expr: &Expr, locals: &[Local]) -> Option<String> {
        match peel(expr) {
            Expr::Call(call) if calls_local(call, locals) => None,
            Expr::Call(call) => {
                let (owner, name) = self.call(call, locals)?;
                (owner == "getrandom" && SYSTEM.contains(&name.as_str()) || name == "try_fill_bytes").then(|| format!("{owner}::{name}"))
            }
            Expr::MethodCall(call) if call.method == "try_fill_bytes" => Some("try_fill_bytes".to_owned()),
            Expr::MethodCall(call) if KEEPS.iter().any(|name| call.method == name) => self.asks(&call.receiver, locals),
            Expr::MethodCall(call) if call.method == "or" && call.args.first().is_some_and(|other| calls_variant(other, "Err")) => {
                self.asks(&call.receiver, locals)
            }
            Expr::MethodCall(call)
                if call.method == "or_else" && call.args.first().is_some_and(|f| closure_returns(f, |value| calls_variant(value, "Err"))) =>
            {
                self.asks(&call.receiver, locals)
            }
            Expr::Path(p) => {
                let name = p.path.get_ident()?.to_string();
                locals.iter().rfind(|local| local.name == name)?.random_result.clone()
            }
            _ => None,
        }
    }

    /// The constructor of the standard library's `RandomState`.
    fn random_state(&self, path: &syn::ExprPath) -> Option<String> {
        if path.qself.is_some() {
            return None;
        }
        let mut segments = self.resolve(&path.path);
        let name = segments.pop()?;
        (matches!(name.as_str(), "new" | "default")
            && matches!(segments.join("::").as_str(), "std::hash::RandomState" | "std::collections::hash_map::RandomState" | "hash_map::RandomState"))
        .then_some(name)
    }
}

/// Whether a call runs what a local holds, such as a closure.
fn calls_local(call: &ExprCall, locals: &[Local]) -> bool {
    matches!(peel(&call.func), Expr::Path(p) if p.path.get_ident().is_some_and(|name| locals.iter().any(|local| *name == local.name)))
}

fn has_cfg(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| attr.path().is_ident("cfg"))
}

/// Whether a macro gives its arguments as text or tokens, and does not run them.
pub(super) fn quotes(mac: &Macro) -> bool {
    mac.path.segments.last().is_some_and(|s| ["quote", "quote_spanned", "stringify"].iter().any(|name| s.ident == name))
}

/// Which argument of a macro is the text whose names it fills in.
fn format_text(mac: &Macro) -> Option<usize> {
    match mac.path.segments.last()?.ident.to_string().as_str() {
        "format" | "format_args" => Some(0),
        "write" | "writeln" => Some(1),
        _ => None,
    }
}

/// The macros besides those of [`format_text`] whose text can take named arguments.
const PRINTS: [&str; 18] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "debug",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "eprint",
    "eprintln",
    "error",
    "info",
    "panic",
    "print",
    "println",
    "todo",
    "trace",
    "unreachable",
    "warn",
];

/// Whether `name = value` among a macro's arguments names an argument and assigns nothing.
fn names_arguments(mac: &Macro) -> bool {
    format_text(mac).is_some() || mac.path.segments.last().is_some_and(|s| PRINTS.iter().any(|name| s.ident == name))
}

/// Whether a macro argument is `name = value`.
fn gives(arg: &Expr, name: &str) -> bool {
    matches!(arg, Expr::Assign(named) if matches!(&*named.left, Expr::Path(p) if p.path.is_ident(name)))
}

/// Whether a name says that its value is random or stands for one thing.
fn is_random(name: &str) -> bool {
    let has = |words: &[&str]| name.split('_').any(|word| words.iter().any(|w| word.eq_ignore_ascii_case(w)));
    has(&RANDOM) && !has(&OWN)
}

/// The name of the variable or the field that an assignment or a method writes to.
fn target(expr: &Expr) -> Option<String> {
    match peel(expr) {
        Expr::Path(p) => p.path.segments.last().map(|s| s.ident.to_string()),
        Expr::Field(f) => match &f.member {
            Member::Named(name) => Some(name.to_string()),
            Member::Unnamed(_) => target(&f.base),
        },
        Expr::Index(i) => target(&i.expr),
        _ => None,
    }
}

/// Whether code names a type that hashes.
fn names_a_hasher(code: impl quote::ToTokens) -> bool {
    let sha = |ident: &str| ident.strip_prefix("Sha").is_some_and(|size| size.starts_with(|c: char| c.is_ascii_digit()));
    Words::of(code.to_token_stream()).idents.iter().any(|ident| sha(ident) || HASHERS.iter().any(|hasher| ident.contains(hasher)))
}

#[derive(Clone)]
struct Local {
    name: String,
    /// Whether it holds the time or the process id.
    clock: bool,
    /// Whether it is a hash.
    hasher: bool,
    /// The source of a random result that can still fail.
    random_result: Option<String>,
}

impl Local {
    fn merge(&mut self, other: &Self) {
        self.clock |= other.clock;
        if self.random_result.is_none() {
            self.random_result.clone_from(&other.random_result);
        }
    }
}

/// The names that a pattern binds.
fn bound(pat: &Pat) -> Vec<String> {
    struct Bound(Vec<String>);
    impl<'ast> Visit<'ast> for Bound {
        fn visit_pat_ident(&mut self, p: &'ast syn::PatIdent) {
            self.0.push(p.ident.to_string());
            visit::visit_pat_ident(self, p);
        }
    }
    let mut bound = Bound(Vec::new());
    bound.visit_pat(pat);
    bound.0
}

/// Looks for the time and the process id in an expression.
struct Reads<'a> {
    names: &'a Names,
    /// The locals around the expression, and at the end those that the expression binds itself.
    locals: Cow<'a, [Local]>,
    found: bool,
}

impl Reads<'_> {
    /// Binds the names of a pattern inside the expression, which hide the locals around it. They need no source: the walk
    /// has seen the value that they get, so a time in it is found already.
    fn hide(&mut self, pat: &Pat) {
        let names = bound(pat).into_iter().map(|name| Local { name, clock: false, hasher: false, random_result: None });
        self.locals.to_mut().extend(names);
    }

    /// Runs a walk whose locals end with it.
    fn nested(&mut self, walk: impl FnOnce(&mut Self)) {
        let outer = self.locals.len();
        walk(self);
        if self.locals.len() > outer {
            self.locals.to_mut().truncate(outer);
        }
    }

    fn local(&mut self, name: &str) {
        self.found |= self.locals.iter().rfind(|local| local.name == name).is_some_and(|local| local.clock);
    }
}

impl<'ast> Visit<'ast> for Reads<'_> {
    fn visit_item(&mut self, _: &'ast Item) {}

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if !for_tests(stmt_attrs(stmt)) {
            visit::visit_stmt(self, stmt);
        }
    }

    fn visit_block(&mut self, block: &'ast Block) {
        self.nested(|reads| visit::visit_block(reads, block));
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        visit::visit_local(self, local);
        // In another build the name stands for the earlier local.
        if !has_cfg(&local.attrs) {
            self.hide(&local.pat);
        }
    }

    fn visit_expr_let(&mut self, e: &'ast syn::ExprLet) {
        visit::visit_expr_let(self, e);
        self.hide(&e.pat);
    }

    fn visit_expr_if(&mut self, e: &'ast syn::ExprIf) {
        self.nested(|reads| {
            reads.visit_expr(&e.cond);
            reads.visit_block(&e.then_branch);
        });
        if let Some((_, other)) = &e.else_branch {
            self.visit_expr(other);
        }
    }

    fn visit_expr_while(&mut self, e: &'ast syn::ExprWhile) {
        self.nested(|reads| visit::visit_expr_while(reads, e));
    }

    fn visit_expr_for_loop(&mut self, e: &'ast syn::ExprForLoop) {
        self.visit_expr(&e.expr);
        self.nested(|reads| {
            reads.hide(&e.pat);
            reads.visit_block(&e.body);
        });
    }

    fn visit_expr_closure(&mut self, e: &'ast syn::ExprClosure) {
        self.nested(|reads| {
            e.inputs.iter().for_each(|input| reads.hide(input));
            reads.visit_expr(&e.body);
        });
    }

    fn visit_arm(&mut self, arm: &'ast syn::Arm) {
        if !for_tests(&arm.attrs) {
            self.nested(|reads| {
                reads.hide(&arm.pat);
                visit::visit_arm(reads, arm);
            });
        }
    }

    fn visit_field_value(&mut self, field: &'ast syn::FieldValue) {
        if !for_tests(&field.attrs) {
            visit::visit_field_value(self, field);
        }
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        self.found |= self.names.is_clock(call, &self.locals);
        visit::visit_expr_call(self, call);
    }

    fn visit_expr_path(&mut self, p: &'ast syn::ExprPath) {
        if let Some(name) = p.path.get_ident() {
            self.local(&name.to_string());
        }
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        if quotes(mac) {
            return;
        }
        let args = mac.parse_body_with(leading_exprs).unwrap_or_default();
        let text = format_text(mac);
        if let Some(Expr::Lit(syn::ExprLit { lit: Lit::Str(text), .. })) = text.and_then(|at| args.get(at)) {
            for part in text.value().replace("{{", "").split('{').skip(1) {
                let name = part.split(['}', ':']).next().unwrap_or_default();
                // In `format!("{now}", now = 5)` the name stands for the argument.
                if !args.iter().any(|arg| gives(arg, name)) {
                    self.local(name);
                }
            }
        }
        for arg in &args {
            match arg {
                Expr::Assign(named) if names_arguments(mac) => self.visit_expr(&named.right),
                _ => self.visit_expr(arg),
            }
        }
    }
}

struct Values {
    names: Names,
    /// The locals in reach, the innermost last.
    locals: Vec<Local>,
    /// Whether the name of the function around the walk says that what it returns is random.
    returns_random: bool,
    findings: Vec<Finding>,
}

impl Values {
    fn reads(&self, expr: &Expr) -> bool {
        let mut reads = Reads { names: &self.names, locals: Cow::Borrowed(&self.locals), found: false };
        reads.visit_expr(expr);
        reads.found
    }

    /// Runs a walk whose locals end with it.
    fn nested(&mut self, walk: impl FnOnce(&mut Self)) {
        let outer = self.locals.len();
        walk(self);
        self.locals.truncate(outer);
    }

    /// Runs a scope that may be skipped.
    fn conditional(&mut self, walk: impl FnOnce(&mut Self)) {
        let before = self.locals.clone();
        self.nested(walk);
        self.merge_locals(&before);
    }

    /// Runs a walk of a loop again while it changes what the locals can hold when the next turn starts.
    fn repeated(&mut self, walk: impl Fn(&mut Self)) {
        // Not the names of the sources: a loop that swaps two results swaps those on every walk.
        let held = |values: &Self| values.locals.iter().map(|local| (local.clock, local.random_result.is_some())).collect::<Vec<_>>();
        let found = self.findings.len();
        loop {
            let start = held(self);
            self.conditional(&walk);
            // Each walk only adds to what the locals held, so this ends.
            if held(self) == start {
                return;
            }
            self.findings.truncate(found);
        }
    }

    /// Adds what the locals held on another way through the code.
    fn merge_locals(&mut self, other: &[Local]) {
        for (local, other) in self.locals.iter_mut().zip(other) {
            local.merge(other);
        }
    }

    /// Starts a branch from the same locals as the other branches and merges its result.
    fn branch(&mut self, start: &[Local], end: &mut Option<Vec<Local>>, walk: impl FnOnce(&mut Self)) {
        self.locals.clone_from_slice(start);
        self.nested(walk);
        if let Some(end) = end {
            for (end, local) in end.iter_mut().zip(&self.locals) {
                end.merge(local);
            }
        } else {
            *end = Some(self.locals.clone());
        }
    }

    /// Runs a walk of a block, whose imports end with it.
    fn block(&mut self, block: &Block, walk: impl FnOnce(&mut Self)) {
        let inner = self.names.clone().with_block(block);
        let outer = std::mem::replace(&mut self.names, inner);
        self.nested(walk);
        self.names = outer;
    }

    fn bind(&mut self, pat: &Pat, clock: bool, hasher: bool) {
        self.locals.extend(bound(pat).into_iter().map(|name| Local { name, clock, hasher, random_result: None }));
    }

    /// Binds a pattern to its value, and each part of a tuple to its own part of the value.
    fn bind_value(&mut self, pat: &Pat, value: &Expr) {
        let untyped = if let Pat::Type(typed) = pat { &*typed.pat } else { pat };
        if let (Pat::Tuple(pats), Expr::Tuple(values)) = (untyped, peel(value))
            && pats.elems.len() == values.elems.len()
            && !pats.elems.iter().any(|pat| matches!(pat, Pat::Rest(_)))
        {
            // The parts of the value do not see the names that the pattern binds.
            let outer = self.locals.len();
            let mut added = Vec::new();
            for (pat, value) in pats.elems.iter().zip(&values.elems) {
                self.bind_value(pat, value);
                added.extend(self.locals.drain(outer..));
            }
            self.locals.extend(added);
            return;
        }
        let clock = self.reads(value);
        if clock && let Some(name) = bound(pat).into_iter().find(|name| is_random(name)) {
            self.clock(&format!("`{name}`"), pat.span());
        }
        let hasher = names_a_hasher(value) || matches!(pat, Pat::Type(typed) if names_a_hasher(&typed.ty));
        if let Pat::Ident(ident) = untyped
            && ident.subpat.is_none()
        {
            let random_result = self.names.asks(value, &self.locals);
            self.locals.push(Local { name: ident.ident.to_string(), clock, hasher, random_result });
        } else {
            self.bind(pat, clock, hasher);
        }
    }

    fn function(&mut self, sig: &Signature, block: &Block) {
        let outer = std::mem::replace(&mut self.returns_random, is_random(&sig.ident.to_string()));
        self.block(block, |values| {
            for input in &sig.inputs {
                if let syn::FnArg::Typed(input) = input {
                    values.bind(&input.pat, false, names_a_hasher(&input.ty));
                }
            }
            block.stmts.iter().for_each(|stmt| values.visit_stmt(stmt));
            if let Some(stmt @ Stmt::Expr(value, None)) = block.stmts.last()
                && !for_tests(stmt_attrs(stmt))
            {
                values.returned(value);
            }
        });
        self.returns_random = outer;
    }

    fn returned(&mut self, value: &Expr) {
        if self.returns_random && self.reads(value) {
            self.clock("the value of the function", value.span());
        }
    }

    fn clock(&mut self, what: &str, span: Span) {
        self.findings.push(finding(
            RANDOM_SOURCE,
            span,
            format!(
                "{what} is made from the time or the process id, which another run can have too; use a number from \
                 `getrandom` and handle its error"
            ),
        ));
    }

    fn dropped(&mut self, call: &str, span: Span) {
        self.findings.push(finding(
            RANDOM_SOURCE,
            span,
            format!("`{call}` can fail, and this drops the error, so the value is not random; return the error or show it"),
        ));
    }

    /// Checks what a call's or a method's arguments go into.
    fn arguments<'e>(&mut self, name: &str, mut args: impl Iterator<Item = &'e Expr>, span: Span) {
        let hashes = HASHES.contains(&name);
        if (hashes || is_random(name)) && args.any(|arg| self.reads(arg)) {
            let what = if hashes { format!("what `{name}` reads") } else { format!("the value for `{name}`") };
            self.clock(&what, span);
        }
    }

    fn assign(&mut self, left: &Expr, right: &Expr, replaces: bool) {
        let clock = self.reads(right);
        let Some(name) = target(left) else { return };
        if clock && is_random(&name) {
            self.clock(&format!("`{name}`"), left.span());
        }
        if let Expr::Path(p) = peel(left)
            && p.path.get_ident().is_some()
            && let Some(index) = self.locals.iter().rposition(|local| local.name == name)
        {
            let random_result = if replaces { self.names.asks(right, &self.locals) } else { None };
            let local = &mut self.locals[index];
            // `n += 1` keeps what `n` had.
            local.clock = clock || !replaces && local.clock;
            local.random_result = random_result;
        }
    }

    /// Whether the receiver of a method is a hash.
    fn is_hasher(&self, receiver: &Expr) -> bool {
        let local = |name: String| self.locals.iter().rfind(|local| local.name == name).is_some_and(|local| local.hasher);
        match peel(receiver) {
            Expr::Path(p) => p.path.get_ident().is_some_and(|name| local(name.to_string())),
            Expr::MethodCall(call) => self.is_hasher(&call.receiver),
            other => names_a_hasher(other),
        }
    }

    fn statement(&mut self, stmt: &Stmt) {
        let dropped = match stmt {
            Stmt::Local(local) => {
                let pat = if let Pat::Type(typed) = &local.pat { &*typed.pat } else { &local.pat };
                local.init.as_ref().filter(|_| matches!(pat, Pat::Wild(_))).map(|init| &*init.expr)
            }
            Stmt::Expr(expr, Some(_)) => Some(expr),
            _ => None,
        };
        if let Some(call) = dropped.and_then(|expr| self.names.asks(expr, &self.locals)) {
            self.dropped(&call, stmt.span());
        }
    }
}

/// Whether a value is an error or `None`, so that the code after it still sees that there is no random number.
fn is_missing(value: &Expr) -> bool {
    match peel(value) {
        Expr::Call(_) => calls_variant(value, "Err"),
        // `map_or_else(Err, Ok)` passes the error on.
        Expr::Path(p) => p.path.segments.last().is_some_and(|s| s.ident == "None" || s.ident == "Err"),
        Expr::Closure(_) => closure_returns(value, is_missing),
        Expr::Block(body) => matches!(body.block.stmts.last(), Some(Stmt::Expr(last, None)) if is_missing(last)),
        _ => false,
    }
}

fn calls_variant(value: &Expr, variant: &str) -> bool {
    matches!(peel(value), Expr::Call(call) if target(&call.func).is_some_and(|name| name == variant))
}

/// Whether a closure's final return value matches the predicate.
fn closure_returns(function: &Expr, matches_value: impl FnOnce(&Expr) -> bool) -> bool {
    let Expr::Closure(closure) = peel(function) else { return false };
    let mut value = &*closure.body;
    loop {
        match peel(value) {
            Expr::Block(body) => match body.block.stmts.last() {
                Some(Stmt::Expr(last, None) | Stmt::Expr(last @ Expr::Return(_), Some(_))) => value = last,
                _ => return false,
            },
            Expr::Return(ret) => match &ret.expr {
                Some(expr) => value = expr,
                None => return false,
            },
            value => return matches_value(value),
        }
    }
}

/// Whether the function given to `unwrap_or_else` or `map_or_else` ends the program.
fn never_returns(function: &Expr, names: &Names) -> bool {
    let Expr::Closure(closure) = peel(function) else { return false };
    let inner;
    let (last, names) = match peel(&closure.body) {
        Expr::Block(body) => {
            inner = names.clone().with_block(&body.block);
            match body.block.stmts.last() {
                Some(Stmt::Expr(last, _)) => (last, &inner),
                Some(Stmt::Macro(_)) => return super::diverges(&body.block),
                _ => return false,
            }
        }
        body => (body, names),
    };
    let ends = |call: &ExprCall| {
        matches!(peel(&call.func), Expr::Path(p) if p.qself.is_none() && matches!(
            names.resolve(&p.path).join("::").as_str(),
            "std::process::abort" | "std::process::exit" | "process::abort" | "process::exit"
        ))
    };
    is_jump(last) && !matches!(last, Expr::Return(_)) || matches!(peel(last), Expr::Call(call) if ends(call))
}

/// Whether the arguments of a call are the hasher of a map or a set.
fn takes_hasher(name: &str) -> bool {
    matches!(name, "with_hasher" | "with_capacity_and_hasher")
}

impl<'ast> Visit<'ast> for Values {
    fn visit_item_mod(&mut self, module: &'ast syn::ItemMod) {
        let items = module.content.as_ref().map_or(&[][..], |(_, items)| items);
        let sees_parent =
            |item: &Item| matches!(item, Item::Use(i) if imports(&i.tree, "").iter().any(|(parent, name, _)| parent == "super" && name == "*"));
        // A module does not see the imports around it.
        let around = if items.iter().any(sees_parent) { self.names.clone() } else { Names::default() };
        let outer = std::mem::replace(&mut self.names, around.with(items.iter()));
        visit::visit_item_mod(self, module);
        self.names = outer;
    }

    fn visit_item(&mut self, item: &'ast Item) {
        if !for_tests(item_attrs(item)) {
            // An item does not see the locals of the function around it.
            let outer = std::mem::take(&mut self.locals);
            visit::visit_item(self, item);
            self.locals = outer;
        }
    }

    fn visit_item_static(&mut self, item: &'ast syn::ItemStatic) {
        if is_random(&item.ident.to_string()) && self.reads(&item.expr) {
            self.clock(&format!("`{}`", item.ident), item.ident.span());
        }
        visit::visit_item_static(self, item);
    }

    fn visit_item_fn(&mut self, f: &'ast syn::ItemFn) {
        self.function(&f.sig, &f.block);
    }

    fn visit_impl_item(&mut self, item: &'ast syn::ImplItem) {
        let attrs: &[Attribute] = match item {
            syn::ImplItem::Const(i) => &i.attrs,
            syn::ImplItem::Fn(i) => &i.attrs,
            _ => &[],
        };
        if !for_tests(attrs) {
            visit::visit_impl_item(self, item);
        }
    }

    fn visit_impl_item_fn(&mut self, f: &'ast syn::ImplItemFn) {
        self.function(&f.sig, &f.block);
    }

    fn visit_trait_item_fn(&mut self, f: &'ast syn::TraitItemFn) {
        if let Some(block) = f.default.as_ref().filter(|_| !for_tests(&f.attrs)) {
            self.function(&f.sig, block);
        }
    }

    fn visit_block(&mut self, block: &'ast Block) {
        self.block(block, |values| visit::visit_block(values, block));
    }

    fn visit_stmt(&mut self, stmt: &'ast Stmt) {
        if !for_tests(stmt_attrs(stmt)) {
            self.statement(stmt);
            let before = has_cfg(stmt_attrs(stmt)).then(|| self.locals.clone());
            visit::visit_stmt(self, stmt);
            // Another build does not have the statement.
            if let Some(before) = before {
                self.merge_locals(&before);
            }
        }
    }

    fn visit_local(&mut self, local: &'ast syn::Local) {
        visit::visit_local(self, local);
        let outer = self.locals.len();
        match &local.init {
            Some(init) => self.bind_value(&local.pat, &init.expr),
            None => self.bind(&local.pat, false, names_a_hasher(&local.pat)),
        }
        if has_cfg(&local.attrs) {
            // In another build the name stands for the earlier local.
            let (earlier, new) = self.locals.split_at_mut(outer);
            for local in new {
                if let Some(other) = earlier.iter().rfind(|other| other.name == local.name) {
                    local.merge(other);
                }
            }
        }
    }

    fn visit_local_init(&mut self, init: &'ast syn::LocalInit) {
        self.visit_expr(&init.expr);
        if let Some((_, other)) = &init.diverge {
            self.conditional(|values| values.visit_expr(other));
        }
    }

    fn visit_expr_let(&mut self, e: &'ast syn::ExprLet) {
        self.visit_expr(&e.expr);
        self.bind_value(&e.pat, &e.expr);
    }

    // A name bound by `if let` reaches the rest of the condition and the then branch.
    fn visit_expr_if(&mut self, e: &'ast syn::ExprIf) {
        let before = self.locals.clone();
        self.visit_expr(&e.cond);
        let otherwise = self.locals[..before.len()].to_vec();
        self.visit_block(&e.then_branch);
        self.locals.truncate(before.len());
        if let Some((_, other)) = &e.else_branch {
            let then = std::mem::replace(&mut self.locals, otherwise);
            self.nested(|values| values.visit_expr(other));
            self.merge_locals(&then);
        } else {
            self.merge_locals(&otherwise);
            self.merge_locals(&before);
        }
    }

    fn visit_expr_while(&mut self, e: &'ast syn::ExprWhile) {
        self.repeated(|values| visit::visit_expr_while(values, e));
    }

    fn visit_expr_loop(&mut self, e: &'ast syn::ExprLoop) {
        self.repeated(|values| visit::visit_expr_loop(values, e));
    }

    fn visit_expr_for_loop(&mut self, e: &'ast syn::ExprForLoop) {
        self.visit_expr(&e.expr);
        let clock = self.reads(&e.expr);
        self.repeated(|values| {
            values.bind(&e.pat, clock, false);
            values.visit_block(&e.body);
        });
    }

    fn visit_expr_match(&mut self, e: &'ast syn::ExprMatch) {
        self.visit_expr(&e.expr);
        let clock = self.reads(&e.expr);
        let start = self.locals.clone();
        let mut end = None;
        for arm in e.arms.iter().filter(|arm| !for_tests(&arm.attrs)) {
            self.branch(&start, &mut end, |values| {
                values.bind(&arm.pat, clock, false);
                visit::visit_arm(values, arm);
            });
        }
        self.locals = end.unwrap_or(start);
    }

    fn visit_expr_closure(&mut self, e: &'ast syn::ExprClosure) {
        // A `return` in a closure is not the function's.
        let outer = std::mem::replace(&mut self.returns_random, false);
        self.conditional(|values| {
            e.inputs.iter().for_each(|input| values.bind(input, false, false));
            values.visit_expr(&e.body);
        });
        self.returns_random = outer;
    }

    fn visit_expr_async(&mut self, e: &'ast syn::ExprAsync) {
        // A `return` in an `async` block is the block's, not the function's.
        let outer = std::mem::replace(&mut self.returns_random, false);
        self.conditional(|values| visit::visit_expr_async(values, e));
        self.returns_random = outer;
    }

    fn visit_expr_return(&mut self, e: &'ast syn::ExprReturn) {
        if let Some(value) = &e.expr {
            self.returned(value);
        }
        visit::visit_expr_return(self, e);
    }

    fn visit_expr_assign(&mut self, e: &'ast syn::ExprAssign) {
        visit::visit_expr_assign(self, e);
        self.assign(&e.left, &e.right, true);
    }

    fn visit_expr_binary(&mut self, e: &'ast syn::ExprBinary) {
        use syn::BinOp::{AddAssign, BitAndAssign, BitOrAssign, BitXorAssign, DivAssign, MulAssign, RemAssign, ShlAssign, ShrAssign, SubAssign};
        if matches!(e.op, syn::BinOp::And(_) | syn::BinOp::Or(_)) {
            self.visit_expr(&e.left);
            let before = self.locals.clone();
            self.visit_expr(&e.right);
            self.merge_locals(&before);
            return;
        }
        visit::visit_expr_binary(self, e);
        if matches!(
            e.op,
            AddAssign(_)
                | BitAndAssign(_)
                | BitOrAssign(_)
                | BitXorAssign(_)
                | DivAssign(_)
                | MulAssign(_)
                | RemAssign(_)
                | ShlAssign(_)
                | ShrAssign(_)
                | SubAssign(_)
        ) {
            self.assign(&e.left, &e.right, false);
        }
    }

    fn visit_field_value(&mut self, field: &'ast syn::FieldValue) {
        if for_tests(&field.attrs) {
            return;
        }
        if let Member::Named(name) = &field.member
            && is_random(&name.to_string())
            && self.reads(&field.expr)
        {
            self.clock(&format!("`{name}`"), field.span());
        }
        visit::visit_field_value(self, field);
    }

    fn visit_expr_call(&mut self, e: &'ast ExprCall) {
        if let Some((_, name)) = self.names.call(e, &self.locals) {
            if name == "drop"
                && let Some(call) = e.args.first().and_then(|arg| self.names.asks(arg, &self.locals))
            {
                self.dropped(&call, e.span());
            }
            if takes_hasher(&name) {
                // The hasher itself may repeat, and the rest of the arguments may not.
                let hasher = |arg: &&Expr| match peel(arg) {
                    Expr::Call(call) => matches!(peel(&call.func), Expr::Path(p) if self.names.random_state(p).is_some()),
                    _ => false,
                };
                let others: Vec<&Expr> = e.args.iter().filter(|arg| !hasher(arg)).collect();
                others.into_iter().for_each(|arg| self.visit_expr(arg));
                return;
            }
            if name == "hash"
                && let Expr::Path(path) = peel(&e.func)
                && matches!(self.names.resolve(&path.path).join("::").as_str(), "Hash::hash" | "std::hash::Hash::hash" | "core::hash::Hash::hash")
                && e.args.first().is_some_and(|arg| self.reads(arg))
            {
                self.clock("what the hash reads", e.span());
            }
            self.arguments(&name, e.args.iter(), e.span());
        }
        visit::visit_expr_call(self, e);
    }

    fn visit_expr_method_call(&mut self, e: &'ast ExprMethodCall) {
        let name = e.method.to_string();
        let replaces = match name.as_str() {
            "unwrap_or_default" => true,
            "or" => e.args.first().is_some_and(|other| calls_variant(other, "Ok")),
            "or_else" => e.args.first().is_some_and(|other| closure_returns(other, |value| calls_variant(value, "Ok"))),
            "map_or" | "map_or_else" | "unwrap_or" | "unwrap_or_else" => {
                !e.args.first().is_some_and(|other| is_missing(other) || never_returns(other, &self.names))
            }
            _ => false,
        };
        if replaces && let Some(call) = self.names.asks(&e.receiver, &self.locals) {
            self.dropped(&call, e.span());
        }
        let reads = e.args.iter().any(|arg| self.reads(arg));
        if name == "hash" && !e.args.is_empty() && self.reads(&e.receiver) || WRITES.contains(&name.as_str()) && reads && self.is_hasher(&e.receiver)
        {
            self.clock("what the hash reads", e.span());
        } else if FILLS.contains(&name.as_str())
            && reads
            && let Some(buffer) = target(&e.receiver).filter(|buffer| is_random(buffer))
        {
            self.clock(&format!("`{buffer}`"), e.span());
        } else {
            self.arguments(&name, e.args.iter(), e.span());
        }
        visit::visit_expr_method_call(self, e);
    }

    // Also a function passed on as a value, as in `get_or_init(RandomState::new)`.
    fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
        if let Some(name) = self.names.random_state(e) {
            self.findings.push(finding(
                RANDOM_SOURCE,
                e.span(),
                format!(
                    "the keys of `RandomState::{name}()` are the same on every page load in a browser; use a number from `getrandom` \
                     and handle its error"
                ),
            ));
        }
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        if quotes(mac) {
            return;
        }
        for arg in mac.parse_body_with(leading_exprs).unwrap_or_default() {
            match &arg {
                Expr::Assign(named) if names_arguments(mac) => Values::visit_expr(self, &named.right),
                _ => Values::visit_expr(self, &arg),
            }
        }
    }
}
